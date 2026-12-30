//! mpv drawing on its own thread (the "Video drawing thread" test setting).
//!
//! Normally Fluxa's UI thread draws each new mpv picture itself (about 10 ms
//! for Hi10P on the TV) inside its own frame, and mpv's video thread waits
//! for that. A busy UI frame then makes mpv late (frames dropped at drawing)
//! and a new picture makes the UI frame slow. Here mpv draws on a thread with
//! its own GL context in the UI context's share group, into one of four
//! textures, and ends each picture with a fence; the UI thread only waits for
//! that fence on the GPU and shows the texture.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use fluxa_mpv::{GlProcAddress, MpvRenderState};
use glow::HasContext;
use khronos_egl as egl;
use web_time::Instant;
use wgpu::hal::api::Gles;

/// Finished pictures that may wait for their time.
const WAITING: usize = 2;
/// Four shown, the waiting ones, and one to draw into.
const SLOTS: usize = 4 + WAITING + 1;
/// A picture never waits longer than this after it was drawn, whatever its
/// due time says.
const LONGEST_WAIT: Duration = Duration::from_millis(80);
/// How long the UI may take to pick up a picture whose time has come before
/// newer ones replace it. Anything shorter races the UI for each picture.
const UI_BUSY: Duration = Duration::from_millis(60);

/// A GL fence that crosses from the drawing thread to the UI thread. Sync
/// objects belong to the share group, so either context may wait on or
/// delete it.
struct Fence(glow::NativeFence);
unsafe impl Send for Fence {}

/// A finished picture that was not shown yet.
struct Picture {
    slot: usize,
    /// What its drawing ends with.
    fence: Fence,
    drawn_at: Instant,
    /// When mpv was done with it (the GPU may still be at it).
    ready_at: Instant,
    /// When mpv wants it on screen (its target time).
    due: Option<Due>,
}

#[derive(Clone, Copy)]
pub(crate) struct Due {
    pub(crate) at: Instant,
    /// The TV shows the video itself: the picture only carries subtitles.
    pub(crate) on_tv_plane: bool,
}

#[derive(Default)]
struct Slots {
    /// Finished pictures, oldest first.
    ready: VecDeque<Picture>,
    /// The slots the UI showed in its last four frames; never drawn into (the
    /// presenter thread can still be drawing a frame that names one of them,
    /// and redrawing it then mixed two pictures).
    shown: [Option<usize>; 4],
    /// What the drawing thread made for each slot, until the UI takes it over.
    made: [Option<glow::NativeTexture>; SLOTS],
}

/// "Picture timing": hold a finished picture until this long before its
/// frame is due (microseconds), so pictures reach the screen at the same
/// point of their frame however long they took to draw. Below 0: show each
/// picture as soon as it is drawn. Subtitles over the TV's own video then
/// land early in light scenes and late in heavy ones. Only for video the TV
/// shows itself: pictures mpv draws whole (Hi10P) are finished about 100 ms
/// before they are due and are shown at once, as they always were.
pub(crate) static PRESENT_LEAD_US: AtomicI64 = AtomicI64::new(-1);

/// Finished pictures that were replaced without being shown.
static UNSEEN: AtomicU32 = AtomicU32::new(0);

/// The picture the UI last took, for the frame that shows it.
pub(crate) static TAKEN: Mutex<Option<crate::render::refresh::Picture>> = Mutex::new(None);

/// When a picture may be shown: at once, or shortly before it is due.
fn time_of(due: Option<Due>, drawn_at: Instant, lead_us: i64) -> Instant {
    let Some(due) = due.filter(|due| due.on_tv_plane && lead_us >= 0) else {
        return drawn_at;
    };
    due.at
        .checked_sub(Duration::from_micros(lead_us as u64))
        .unwrap_or(drawn_at)
        .clamp(drawn_at, drawn_at + LONGEST_WAIT)
}

impl Picture {
    fn time(&self) -> Instant {
        time_of(self.due, self.drawn_at, PRESENT_LEAD_US.load(Ordering::Relaxed))
    }

    fn held(&self) -> bool {
        Instant::now() < self.time()
    }

    /// Its time came long ago and the UI did not take it: it may give way.
    fn passed_over(&self) -> bool {
        Instant::now() > self.time() + UI_BUSY
    }
}

impl Slots {
    /// The picture to show next, if its time has come. Subtitles over the
    /// TV's video: the newest, older ones are late. Whole pictures: the
    /// oldest; skipping to the newest lost 4 to 7 of 240 Hi10P pictures every
    /// 10 s, whenever two were finished within one frame of the UI.
    fn next(&self) -> Option<usize> {
        let newest = self.ready.iter().rposition(|picture| !picture.held())?;
        if self.ready[newest].due.is_some_and(|due| due.on_tv_plane) {
            Some(newest)
        } else {
            self.ready.iter().position(|picture| !picture.held())
        }
    }
}


pub(super) struct RenderThread {
    slots: Arc<Mutex<Slots>>,
    stop: Arc<AtomicBool>,
    /// The pictures go out through the TV's video path, none come here.
    outside: Arc<AtomicBool>,
    /// When the UI last drew the player.
    looked: Mutex<Instant>,
    cpu_ns: Arc<Mutex<Vec<u64>>>,
    handle: Option<JoinHandle<()>>,
    /// Until the thread reports in: whether mpv's render context was made.
    /// Making it creates Samsung's player, which needs the UI thread to keep
    /// running, so the UI never waits for this.
    started: Option<mpsc::Receiver<Result<(), (String, MpvRenderState)>>>,
    waker: std::thread::Thread,
    size: [u32; 2],
    views: [Option<wgpu::TextureView>; SLOTS],
}

struct Egl {
    instance: *const egl::DynamicInstance<egl::EGL1_4>,
    display: egl::Display,
    share: egl::Context,
}
unsafe impl Send for Egl {}

impl RenderThread {
    /// Starts the thread and creates mpv's render context on it. On failure
    /// the render state comes back, for drawing on the UI thread instead.
    pub(super) fn start(
        device: &wgpu::Device,
        size: [u32; 2],
        render: MpvRenderState,
        proc_address: GlProcAddress,
    ) -> Result<Self, (String, Option<MpvRenderState>)> {
        eprintln!("video drawing thread: starting");
        let found = unsafe { device.as_hal::<Gles>() }.and_then(|hal| {
            let context = hal.context();
            Some(Egl {
                instance: context.egl_instance()? as *const _,
                display: *context.raw_display()?,
                share: unsafe { egl::Context::from_ptr(context.raw_context()) },
            })
        });
        let Some(found) = found else {
            return Err(("the GL context is not an owned EGL context".into(), Some(render)));
        };
        let slots = Arc::new(Mutex::new(Slots::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let outside = Arc::new(AtomicBool::new(false));
        let cpu_ns = Arc::new(Mutex::new(Vec::new()));
        let (started, result) = mpsc::channel();
        let keep = device.clone();
        let thread_slots = slots.clone();
        let thread_stop = stop.clone();
        let thread_outside = outside.clone();
        let thread_cpu = cpu_ns.clone();
        let handle = std::thread::Builder::new()
            .name("mpv-draw".into())
            .spawn(move || {
                let _device = keep;
                run(
                    found,
                    render,
                    proc_address,
                    size,
                    thread_slots,
                    thread_stop,
                    thread_outside,
                    thread_cpu,
                    started,
                );
            })
            .map_err(|error| error.to_string());
        let handle = match handle {
            Ok(handle) => handle,
            Err(error) => return Err((error, None)),
        };
        Ok(Self {
            slots,
            stop,
            outside,
            looked: Mutex::new(Instant::now()),
            cpu_ns,
            waker: handle.thread().clone(),
            handle: Some(handle),
            started: Some(result),
            size,
            views: Default::default(),
        })
    }

    /// Whether the thread has reported in since the last call: Ok once it
    /// draws, or the error and, if it could keep it, mpv's render state for
    /// drawing on the UI thread instead.
    pub(super) fn poll_start(&mut self) -> Option<Result<(), (String, Option<MpvRenderState>)>> {
        let result = match self.started.as_ref()?.try_recv() {
            Ok(Ok(())) => Ok(()),
            Ok(Err((error, render))) => Err((error, Some(render))),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(("the drawing thread ended before starting".into(), None))
            }
        };
        self.started = None;
        Some(result)
    }

    /// Gives wgpu a texture the drawing thread made; from then on wgpu frees it.
    fn adopt(&self, device: &wgpu::Device, name: glow::NativeTexture) -> Option<wgpu::TextureView> {
        let (format, usage) = (
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let size = wgpu::Extent3d {
            width: self.size[0],
            height: self.size[1],
            depth_or_array_layers: 1,
        };
        let raw = unsafe {
            device.as_hal::<Gles>()?.texture_from_raw(
                name.0,
                &wgpu::hal::TextureDescriptor {
                    label: Some("mpv picture"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUses::COLOR_TARGET | wgpu::TextureUses::RESOURCE,
                    memory_flags: wgpu::hal::MemoryFlags::empty(),
                    view_formats: Vec::new(),
                },
                None,
            )
        };
        let texture = unsafe {
            device.create_texture_from_hal::<Gles>(
                raw,
                &wgpu::TextureDescriptor {
                    label: Some("mpv picture"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                },
                wgpu::TextureUses::UNINITIALIZED,
            )
        };
        Some(texture.create_view(&Default::default()))
    }

    /// The newest picture, once its drawing is done on the GPU (the UI
    /// context waits for the fence before it draws with it).
    pub(super) fn take(&mut self, device: &wgpu::Device) -> Option<wgpu::TextureView> {
        if let Ok(mut looked) = self.looked.lock() {
            *looked = Instant::now();
        }
        let (slot, made, fence, passed) = {
            let mut slots = self.slots.lock().ok()?;
            let next = slots.next()?;
            let passed: Vec<Fence> = slots.ready.drain(..next).map(|old| old.fence).collect();
            let picture = slots.ready.pop_front()?;
            let slot = picture.slot;
            slots.shown = [Some(slot), slots.shown[0], slots.shown[1], slots.shown[2]];
            if let Ok(mut taken) = TAKEN.lock() {
                *taken = Some(crate::render::refresh::Picture {
                    due: picture.due.map(|due| due.at),
                    on_tv_plane: picture.due.is_some_and(|due| due.on_tv_plane),
                    drawing_at: picture.drawn_at,
                    ready_at: picture.ready_at,
                    taken_at: Instant::now(),
                    framed_at: Instant::now(),
                });
            }
            (slot, slots.made[slot].take(), picture.fence, passed)
        };
        UNSEEN.fetch_add(passed.len() as u32, Ordering::Relaxed);
        let _ = super::gl_video::with_gl(device, |gl| unsafe {
            gl.wait_sync(fence.0, 0, glow::TIMEOUT_IGNORED);
            gl.delete_sync(fence.0);
            for old in passed {
                gl.delete_sync(old.0);
            }
        });
        if let Some(name) = made {
            self.views[slot] = self.adopt(device, name);
        }
        self.views[slot].clone()
    }

    pub(super) fn outside(&self) -> bool {
        self.outside.load(Ordering::Relaxed)
    }

    /// Whether a finished picture is waiting to be shown. With the pictures
    /// going elsewhere, the window still needs a look now and then.
    pub(super) fn has_ready(&self) -> bool {
        const LOOK: Duration = Duration::from_millis(500);
        if self.outside() && self.looked.lock().is_ok_and(|looked| looked.elapsed() >= LOOK) {
            return true;
        }
        self.slots.lock().is_ok_and(|slots| slots.next().is_some())
    }

    /// CPU time of each picture drawn since the last call.
    pub(super) fn drain_cpu(&self, into: &mut Vec<u64>) {
        if let Ok(mut cpu) = self.cpu_ns.lock() {
            into.append(&mut cpu);
        }
    }

    /// Stops the thread; mpv's render context is freed on it.
    pub(super) fn stop(mut self) {
        self.stop.store(true, Ordering::Release);
        self.waker.unpark();
        if self.started.is_some() {
            // Still making mpv's render context: never wait for that here.
            eprintln!("video drawing thread: stopped before it started");
            return;
        }
        if let Some(handle) = self.handle.take() {
            // It waits for mpv's core, which may need the main loop to get there.
            let _ = fluxa_mpv::while_serving(|| handle.join());
        }
    }
}

/// Logs every 10 s how early mpv hands out pictures and how many were never
/// shown.
#[derive(Default)]
struct Pace {
    due_in: Vec<f32>,
    drawn: u32,
    since: Option<Instant>,
}

impl Pace {
    fn note(&mut self, due_in: Option<Duration>, now: Instant) {
        self.drawn += 1;
        self.due_in.extend(due_in.map(|due| due.as_secs_f32() * 1000.0));
        if now.duration_since(*self.since.get_or_insert(now)).as_secs() < 10 {
            return;
        }
        self.due_in.sort_by(f32::total_cmp);
        let at = |tenths: usize| {
            let last = self.due_in.len().saturating_sub(1);
            self.due_in.get(last * tenths / 10).copied().unwrap_or(0.0)
        };
        eprintln!(
            "video drawing 10s: {} pictures drawn, {} never shown | drawing starts {:.0}/{:.0}/{:.0} ms (p10/p50/p90) before due",
            self.drawn,
            UNSEEN.swap(0, Ordering::Relaxed),
            at(1),
            at(5),
            at(9),
        );
        *self = Self {
            since: Some(now),
            ..Self::default()
        };
    }
}

/// The pictures for the window, 8 MB each, made when first drawn into: while the TV's
/// video path shows the video only one is ever used. Made on this thread, since
/// making all seven held the UI for 70 to 270 ms at every start.
struct Targets<'a> {
    gl: &'a glow::Context,
    slots: &'a Mutex<Slots>,
    size: [u32; 2],
    framebuffers: [Option<glow::NativeFramebuffer>; SLOTS],
}

impl Targets<'_> {
    fn get(&mut self, slot: usize) -> glow::NativeFramebuffer {
        if let Some(made) = self.framebuffers[slot] {
            return made;
        }
        let began = Instant::now();
        let gl = self.gl;
        let [width, height] = self.size.map(|side| side as i32);
        let (texture, framebuffer) = unsafe {
            let texture = gl.create_texture().expect("a GL texture");
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, width, height);
            gl.bind_texture(glow::TEXTURE_2D, None);
            let framebuffer = gl.create_framebuffer().expect("a GL framebuffer");
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            (texture, framebuffer)
        };
        if let Ok(mut slots) = self.slots.lock() {
            slots.made[slot] = Some(texture);
        }
        self.framebuffers[slot] = Some(framebuffer);
        let took = began.elapsed().as_millis();
        eprintln!("video drawing thread: window picture {slot} made in {took} ms");
        framebuffer
    }
}

/// Shows an empty picture in the window, so the video below it is seen.
fn see_through(gl: &glow::Context, framebuffer: glow::NativeFramebuffer, slots: &Mutex<Slots>) {
    let fence = unsafe {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
        gl.disable(glow::SCISSOR_TEST);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        let fence = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0);
        gl.flush();
        fence
    };
    if let (Ok(fence), Ok(mut slots)) = (fence, slots.lock()) {
        let now = Instant::now();
        slots.ready.push_back(Picture {
            slot: 0,
            fence: Fence(fence),
            drawn_at: now,
            ready_at: now,
            due: None,
        });
    }
}

type Started = mpsc::Sender<Result<(), (String, MpvRenderState)>>;

#[allow(clippy::too_many_arguments)]
fn run(
    found: Egl,
    mut render: MpvRenderState,
    proc_address: GlProcAddress,
    size: [u32; 2],
    slots: Arc<Mutex<Slots>>,
    stop: Arc<AtomicBool>,
    outside: Arc<AtomicBool>,
    cpu_ns: Arc<Mutex<Vec<u64>>>,
    started: Started,
) {
    let instance = unsafe { &*found.instance };
    let display = found.display;
    let step = |name: &str| eprintln!("video drawing thread: {name}");
    step("running");
    let made = (|| -> Result<(egl::Context, Option<egl::Surface>), String> {
        step("bind");
        instance
            .bind_api(egl::OPENGL_ES_API)
            .map_err(|e| format!("bind GLES: {e}"))?;
        step("config");
        let id = instance
            .query_context(display, found.share, egl::CONFIG_ID)
            .map_err(|e| format!("query config: {e}"))?;
        let config = instance
            .choose_first_config(display, &[egl::CONFIG_ID, id, egl::NONE])
            .map_err(|e| format!("choose config: {e}"))?
            .ok_or("no matching EGL config")?;
        // Share groups need matching robust access; wgpu tries EGL 1.5 robust
        // access, then the EXT one, then none, so try them in that order.
        const ROBUST_ACCESS_EXT: egl::Int = 0x30BF;
        // The video goes before the menus: with a menu open, pictures were late.
        const PRIORITY_LEVEL: egl::Int = 0x3100;
        const PRIORITY_HIGH: egl::Int = 0x3101;
        let first = instance
            .query_string(Some(display), egl::EXTENSIONS)
            .is_ok_and(|names| names.to_string_lossy().contains("EGL_IMG_context_priority"));
        step("context");
        let mut failure = None;
        let mut context = None;
        for robust in [
            Some(egl::CONTEXT_OPENGL_ROBUST_ACCESS),
            Some(ROBUST_ACCESS_EXT),
            None,
        ] {
            let mut attributes = vec![egl::CONTEXT_MAJOR_VERSION, 3];
            if let Some(robust) = robust {
                attributes.extend([robust, egl::TRUE as egl::Int]);
            }
            if first {
                attributes.extend([PRIORITY_LEVEL, PRIORITY_HIGH]);
            }
            attributes.push(egl::NONE);
            match instance.create_context(display, config, Some(found.share), &attributes) {
                Ok(made) => {
                    context = Some(made);
                    break;
                }
                Err(error) => failure = Some(error),
            }
        }
        let context = context.ok_or_else(|| {
            format!("create shared context: {}", failure.map_or(String::new(), |e| e.to_string()))
        })?;
        let level = instance.query_context(display, context, PRIORITY_LEVEL).ok();
        eprintln!("video drawing thread: high priority {}", if level == Some(PRIORITY_HIGH) { "given" } else { "not given" });
        step("current");
        if instance
            .make_current(display, None, None, Some(context))
            .is_ok()
        {
            return Ok((context, None));
        }
        let surface = instance
            .create_pbuffer_surface(display, config, &[egl::WIDTH, 1, egl::HEIGHT, 1, egl::NONE])
            .map_err(|e| format!("pbuffer: {e}"))?;
        instance
            .make_current(display, Some(surface), Some(surface), Some(context))
            .map_err(|e| format!("make current: {e}"))?;
        Ok((context, Some(surface)))
    })();
    let (context, surface) = match made {
        Ok(made) => made,
        Err(error) => {
            let _ = started.send(Err((error, render)));
            return;
        }
    };
    step("gl");
    let gl = unsafe {
        glow::Context::from_loader_function(|name| wgpu::hal::gles::gl_address(name))
    };
    let mut targets = Targets {
        gl: &gl,
        slots: &slots,
        size,
        framebuffers: [None; SLOTS],
    };
    #[cfg(target_os = "linux")]
    super::tbm_probe::run(instance, display, &gl);
    step("mpv render context");
    if let Err(error) = render.create_opengl_context_with(proc_address, true) {
        let _ = started.send(Err((error, render)));
        return;
    }
    render.wake_on_update(Some(std::thread::current()));
    let _ = started.send(Ok(()));
    let mut update = false;
    let mut pace = Pace::default();
    // Decided at the first picture: only then is it known who shows the video.
    let mut path: Option<super::video_path::VideoPath> = None;
    let mut path_tried =
        !super::video_path::wanted() && !super::video_path::second_plane_wanted();
    // The window still covers the video plane, until our first picture is there.
    let mut covered = false;
    if path_tried {
        // Every picture goes into the window: not one by one while it plays.
        (0..SLOTS).for_each(|slot| {
            targets.get(slot);
        });
    }
    let mut colors = 0;
    let mut one_pass_failed = false;
    let mut untold = 0;
    let mut probe = None;
    let mut probe_tried = !super::video_path::Probe::wanted();
    while !stop.load(Ordering::Acquire) {
        update |= render.take_opengl_update();
        if covered && path.as_ref().is_some_and(|path| path.shown()) {
            covered = false;
            outside.store(true, Ordering::Relaxed);
            see_through(&gl, targets.get(0), &slots);
        }
        // The TV can take the second plane back while nothing moves.
        let gone = path.as_ref().is_some_and(|path| path.second_plane() && !path.alive());
        if !update && !gone {
            std::thread::park_timeout(Duration::from_millis(20));
            continue;
        }
        if !probe_tried
            && let Some((_, on_tv_plane)) = render.next_frame_due_in()
        {
            probe_tried = true;
            if !on_tv_plane {
                probe = super::video_path::Probe::start(size);
            }
            if probe.is_some() {
                outside.store(true, Ordering::Relaxed);
                see_through(&gl, targets.get(0), &slots);
            }
        }
        if let Some(running) = &probe {
            if running.works() {
                // Drawn as ever, for the load, but into a target nobody shows.
                update = false;
                let hidden = targets.get(1).0.get();
                if let Err(error) =
                    render.render_opengl_frame(hidden, size[0] as i32, size[1] as i32)
                {
                    eprintln!("video drawing thread: {error}");
                }
                render.report_swap();
                continue;
            }
            probe = None;
            outside.store(false, Ordering::Relaxed);
        }
        // The first frame of a video the TV decodes is always late: its pictures only come
        // once the sound runs. Waiting for one in time opened the plane 0.7 s after the sound.
        let second = !path_tried
            && super::video_path::second_plane_wanted()
            && render.next_frame_decoded_by_tv();
        // Opening takes 0.3 to 0.5 s. Begun at the first picture with a time, the sound ran
        // by then and the first ten pictures were over; mpv waits for this one to be drawn.
        let ours = !path_tried
            && super::video_path::wanted()
            && render.next_frame_from_processor();
        if !path_tried
            && let Some((_, on_tv_plane)) = render
                .next_frame_due_in()
                .or((second || ours).then_some((Duration::ZERO, false)))
        {
            path_tried = true;
            if second {
                // If that fails, into the window; the main plane is the decoder's.
                path = super::video_path::VideoPath::open_second_plane(
                    instance, display, &gl, size,
                );
                covered = path.is_some();
                if covered {
                    // Black 0: this plane does not take it off. White as bright as
                    // on the main plane, matched by eye.
                    let set = render.set_yuv_levels(0.0, 212.0);
                    eprintln!("video path: levels of the second plane ({set:?})");
                }
            } else if !on_tv_plane && super::video_path::wanted() {
                path = super::video_path::VideoPath::open(instance, display, &gl, size);
            }
            if path.is_some() && !covered {
                outside.store(true, Ordering::Relaxed);
                see_through(&gl, targets.get(0), &slots);
            }
        }
        if std::mem::take(&mut one_pass_failed)
            && let Some(old) = path.take()
        {
            let second = old.second_plane();
            old.close(&gl);
            covered = false;
            if second {
                eprintln!("video path: not on the second plane, drawing into the window instead");
            } else {
                path = super::video_path::VideoPath::open_two_pass(instance, display, &gl, size);
            }
            outside.store(path.is_some(), Ordering::Relaxed);
        }
        if path.as_ref().is_some_and(|path| !path.alive())
            && let Some(lost) = path.take()
        {
            eprintln!("video drawing thread: the TV took its video path back");
            outside.store(false, Ordering::Relaxed);
            covered = false;
            lost.close(&gl);
        }
        if let Some(path) = path.as_ref() {
            let Some(index) = path.take() else {
                render.service_opengl_requests();
                // Most of a heavy picture is its subtitles, and they need no buffer.
                if path.one_pass()
                    && render.prepare_next_frame()
                {
                    unsafe { gl.flush() };
                    continue;
                }
                std::thread::park_timeout(Duration::from_millis(2));
                continue;
            };
            update = false;
            let began = Instant::now();
            let due = render.next_frame_due_at();
            pace.note(due.map(|due| due.saturating_duration_since(began)), began);
            let framebuffer = path.framebuffer(index);
            let (width, height) = (size[0] as i32, size[1] as i32);
            if path.second_plane() {
                use_color_space(&mut render, &mut colors);
            }
            let drawn = if path.one_pass() {
                render.render_opengl_yuv_frame(framebuffer, width, height)
            } else {
                render.render_opengl_frame(framebuffer, width, height)
            };
            match drawn {
                Ok(true) => {}
                Ok(false) => {
                    path.give_back(index);
                    continue;
                }
                Err(error) => {
                    eprintln!("video drawing thread: {error}");
                    path.give_back(index);
                    one_pass_failed = path.one_pass();
                    continue;
                }
            }
            if let Ok(mut cpu) = cpu_ns.lock() {
                cpu.push(began.elapsed().as_nanos() as u64);
            }
            // It came after the question above. Without its time it was shown at once,
            // and the next one looked two pictures away.
            let due = due.or_else(|| {
                let at = render.drawn_frame_due_at()?;
                if untold < 20 {
                    untold += 1;
                    eprintln!("video path: a picture came while it was asked for");
                }
                Some(at)
            });
            path.give(index, due);
            render.report_swap();
            continue;
        }
        let (slot, passed) = {
            let Ok(mut slots) = slots.lock() else { break };
            let full = slots.ready.len() >= WAITING;
            let passed = (full && slots.ready.front().is_some_and(Picture::passed_over))
                .then(|| slots.ready.pop_front())
                .flatten();
            let free = (slots.ready.len() < WAITING).then(|| {
                (0..SLOTS).find(|slot| {
                    !slots.shown.contains(&Some(*slot))
                        && slots.ready.iter().all(|picture| picture.slot != *slot)
                })
            });
            (free.flatten(), passed)
        };
        if let Some(old) = passed {
            UNSEEN.fetch_add(1, Ordering::Relaxed);
            unsafe { gl.delete_sync(old.fence.0) };
        }
        let Some(slot) = slot else {
            // No free target: still let mpv hand out decoder buffers, retry soon.
            render.service_opengl_requests();
            std::thread::park_timeout(Duration::from_millis(4));
            continue;
        };
        update = false;
        let began = Instant::now();
        let due = render.next_frame_due_in().map(|(wait, on_tv_plane)| Due {
            at: began + wait,
            on_tv_plane,
        });
        pace.note(due.map(|due| due.at - began), began);
        let framebuffer = targets.get(slot).0.get();
        match render.render_opengl_frame(framebuffer, size[0] as i32, size[1] as i32) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(error) => {
                eprintln!("video drawing thread: {error}");
                continue;
            }
        }
        let fence = unsafe { gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) };
        unsafe { gl.flush() };
        if let Ok(mut cpu) = cpu_ns.lock() {
            cpu.push(began.elapsed().as_nanos() as u64);
        }
        render.report_swap();
        let Ok(fence) = fence else { continue };
        if let Ok(mut slots) = slots.lock() {
            slots.ready.push_back(Picture {
                slot,
                fence: Fence(fence),
                drawn_at: began,
                ready_at: Instant::now(),
                due,
            });
        }
    }
    if let Some(path) = path.take() {
        path.close(&gl);
    }
    drop(probe);
    render.wake_on_update(None);
    drop(render);
    if let Ok(mut slots) = slots.lock() {
        for picture in slots.ready.drain(..) {
            unsafe { gl.delete_sync(picture.fence.0) };
        }
        for unused in slots.made.iter_mut().filter_map(Option::take) {
            unsafe { gl.delete_texture(unused) };
        }
    }
    for framebuffer in targets.framebuffers.into_iter().flatten() {
        unsafe { gl.delete_framebuffer(framebuffer) };
    }
    let _ = instance.make_current(display, None, None, None);
    let _ = instance.destroy_context(display, context);
    if let Some(surface) = surface {
        let _ = instance.destroy_surface(display, surface);
    }
    eprintln!("video drawing thread: stopped");
}

/// The TV leaves its colour space setting to its main video plane and shows colours
/// stronger on the second, so mpv corrects both in our pictures there. `current` is the table in use.
fn use_color_space(render: &mut MpvRenderState, current: &mut u32) {
    use super::{tv_look, video_path::TV_COLORS};
    let (key, look) = tv_look::for_second_plane(TV_COLORS.load(Ordering::Relaxed));
    if key == *current {
        return;
    }
    *current = key;
    let set = match &look {
        Some(look) => render.set_color_table(look.size, look.scale, &look.texels),
        None => render.set_color_table(0, 0.0, &[]),
    };
    eprintln!(
        "video path: colours for the second plane {} ({set:?})",
        if look.is_some() { "on" } else { "off" }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shows pictures drawn `early` ms before they are due, one every 41.7 ms,
    /// to a frame loop that looks every 4 ms. Returns how many were shown.
    fn shown_of_100(early: f64, on_tv_plane: bool, lead_us: i64) -> usize {
        let start = Instant::now();
        let at = |ms: f64| start + Duration::from_secs_f64(ms / 1000.0);
        let mut ready: VecDeque<(Instant, Due)> = VecDeque::new();
        let (mut drawn, mut shown) = (0, 0);
        for step in 0..1100 {
            let now = at(step as f64 * 4.0);
            let time = |(drawn_at, due): &(Instant, Due)| time_of(Some(*due), *drawn_at, lead_us);
            let wants_to_draw = drawn < 100 && now >= at(drawn as f64 * 41.708);
            if wants_to_draw
                && ready.len() >= WAITING
                && ready.front().is_some_and(|front| now > time(front) + UI_BUSY)
            {
                ready.pop_front();
            }
            if wants_to_draw && ready.len() < WAITING {
                let due = Due {
                    at: at(drawn as f64 * 41.708 + early),
                    on_tv_plane,
                };
                ready.push_back((now, due));
                drawn += 1;
            }
            if let Some(next) = ready.iter().position(|picture| now >= time(picture)) {
                ready.drain(..=next);
                shown += 1;
            }
        }
        shown
    }

    #[test]
    fn every_picture_is_shown_however_early_it_is_drawn() {
        for early in [20.0, 41.0, 60.0, 100.0, 150.0, 900.0] {
            for lead in [-1, 0, 16_000, 33_000] {
                assert_eq!(shown_of_100(early, true, lead), 100, "TV video, {early} ms, {lead} us");
                assert_eq!(shown_of_100(early, false, lead), 100, "Hi10P, {early} ms, {lead} us");
            }
        }
    }

    #[test]
    fn only_subtitles_over_the_tvs_video_are_held() {
        let now = Instant::now();
        let due = |on_tv_plane| {
            Some(Due {
                at: now + Duration::from_millis(40),
                on_tv_plane,
            })
        };
        let ms = Duration::from_millis;
        assert_eq!(time_of(due(true), now, 16_000), now + ms(24));
        assert_eq!(time_of(due(false), now, 16_000), now);
        assert_eq!(time_of(due(true), now, -1), now);
        assert_eq!(time_of(due(true), now, 60_000), now);
        assert_eq!(time_of(None, now, 16_000), now);
    }
}
