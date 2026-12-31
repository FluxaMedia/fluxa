use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use fluxa_mpv::{GlProcAddress, MpvRenderState};
use glow::HasContext;
use khronos_egl as egl;
use web_time::Instant;
use wgpu::hal::api::Gles;

const WAITING: usize = 2;
const SLOTS: usize = 4 + WAITING + 1;
const LONGEST_WAIT: Duration = Duration::from_millis(80);
const UI_BUSY: Duration = Duration::from_millis(60);

struct Fence(glow::NativeFence);
unsafe impl Send for Fence {}

struct Picture {
    slot: usize,
    fence: Fence,
    drawn_at: Instant,
    due: Option<Due>,
}

#[derive(Clone, Copy)]
pub(crate) struct Due {
    pub(crate) at: Instant,
    pub(crate) on_tv_plane: bool,
}

#[derive(Default)]
struct Slots {
    ready: VecDeque<Picture>,
    shown: [Option<usize>; 4],
    made: [Option<glow::NativeTexture>; SLOTS],
}

const PRESENT_LEAD_US: i64 = 16_000;

static UNSEEN: AtomicU32 = AtomicU32::new(0);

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
        time_of(self.due, self.drawn_at, PRESENT_LEAD_US)
    }

    fn held(&self) -> bool {
        Instant::now() < self.time()
    }

    fn passed_over(&self) -> bool {
        Instant::now() > self.time() + UI_BUSY
    }
}

impl Slots {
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
    outside: Arc<AtomicBool>,
    looked: Mutex<Instant>,
    cpu_ns: Arc<Mutex<Vec<u64>>>,
    handle: Option<JoinHandle<()>>,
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
            return Err((
                "the GL context is not an owned EGL context".into(),
                Some(render),
            ));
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

    pub(super) fn has_ready(&self) -> bool {
        const LOOK: Duration = Duration::from_millis(500);
        if self.outside()
            && self
                .looked
                .lock()
                .is_ok_and(|looked| looked.elapsed() >= LOOK)
        {
            return true;
        }
        self.slots.lock().is_ok_and(|slots| slots.next().is_some())
    }

    pub(super) fn drain_cpu(&self, into: &mut Vec<u64>) {
        if let Ok(mut cpu) = self.cpu_ns.lock() {
            into.append(&mut cpu);
        }
    }

    pub(super) fn stop(mut self) {
        self.stop.store(true, Ordering::Release);
        self.waker.unpark();
        if self.started.is_some() {
            eprintln!("video drawing thread: stopped before it started");
            return;
        }
        if let Some(handle) = self.handle.take() {
            let _ = fluxa_mpv::while_serving(|| handle.join());
        }
    }
}

#[derive(Default)]
struct Pace {
    due_in: Vec<f32>,
    drawn: u32,
    since: Option<Instant>,
}

impl Pace {
    fn note(&mut self, due_in: Option<Duration>, now: Instant) {
        self.drawn += 1;
        self.due_in
            .extend(due_in.map(|due| due.as_secs_f32() * 1000.0));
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
        const ROBUST_ACCESS_EXT: egl::Int = 0x30BF;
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
            format!(
                "create shared context: {}",
                failure.map_or(String::new(), |e| e.to_string())
            )
        })?;
        let level = instance
            .query_context(display, context, PRIORITY_LEVEL)
            .ok();
        eprintln!(
            "video drawing thread: high priority {}",
            if level == Some(PRIORITY_HIGH) {
                "given"
            } else {
                "not given"
            }
        );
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
    let gl =
        unsafe { glow::Context::from_loader_function(|name| wgpu::hal::gles::gl_address(name)) };
    let mut targets = Targets {
        gl: &gl,
        slots: &slots,
        size,
        framebuffers: [None; SLOTS],
    };
    step("mpv render context");
    if let Err(error) = render.create_opengl_context_with(proc_address, true) {
        let _ = started.send(Err((error, render)));
        return;
    }
    render.wake_on_update(Some(std::thread::current()));
    let _ = started.send(Ok(()));
    let mut update = false;
    let mut pace = Pace::default();
    let mut path: Option<super::video_path::VideoPath> = None;
    let mut path_tried = !super::video_path::wanted();
    if path_tried {
        (0..SLOTS).for_each(|slot| {
            targets.get(slot);
        });
    }
    let mut one_pass_failed = false;
    let mut untold = 0;
    while !stop.load(Ordering::Acquire) {
        update |= render.take_opengl_update();
        if !update {
            std::thread::park_timeout(Duration::from_millis(20));
            continue;
        }
        let ours = !path_tried && super::video_path::wanted() && render.next_frame_from_processor();
        if !path_tried
            && let Some((_, on_tv_plane)) = render
                .next_frame_due_in()
                .or(ours.then_some((Duration::ZERO, false)))
        {
            path_tried = true;
            if !on_tv_plane {
                path = super::video_path::VideoPath::open(instance, display, &gl, size);
            }
            if path.is_some() {
                outside.store(true, Ordering::Relaxed);
                see_through(&gl, targets.get(0), &slots);
            }
        }
        if std::mem::take(&mut one_pass_failed)
            && let Some(old) = path.take()
        {
            old.close(&gl);
            path = super::video_path::VideoPath::open_two_pass(instance, display, &gl, size);
            outside.store(path.is_some(), Ordering::Relaxed);
        }
        if path.as_ref().is_some_and(|path| !path.alive())
            && let Some(lost) = path.take()
        {
            eprintln!("video drawing thread: the TV took its video path back");
            outside.store(false, Ordering::Relaxed);
            lost.close(&gl);
        }
        if let Some(path) = path.as_ref() {
            let Some(index) = path.take() else {
                render.service_opengl_requests();
                if path.one_pass() && render.prepare_next_frame() {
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
                due,
            });
        }
    }
    if let Some(path) = path.take() {
        path.close(&gl);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
                && ready
                    .front()
                    .is_some_and(|front| now > time(front) + UI_BUSY)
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
                assert_eq!(
                    shown_of_100(early, true, lead),
                    100,
                    "TV video, {early} ms, {lead} us"
                );
                assert_eq!(
                    shown_of_100(early, false, lead),
                    100,
                    "Hi10P, {early} ms, {lead} us"
                );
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
