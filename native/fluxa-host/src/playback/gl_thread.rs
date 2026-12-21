//! mpv drawing on its own thread (the "Video drawing thread" test setting).
//!
//! Normally Fluxa's UI thread draws each new mpv picture itself (about 10 ms
//! for Hi10P on the TV) inside its own frame, and mpv's video thread waits
//! for that. A busy UI frame then makes mpv late (frames dropped at drawing)
//! and a new picture makes the UI frame slow. Here mpv draws on a thread with
//! its own GL context in the UI context's share group, into one of four
//! textures, and ends each picture with a fence; the UI thread only waits for
//! that fence on the GPU and shows the texture.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use fluxa_mpv::{GlProcAddress, MpvRenderState};
use glow::HasContext;
use khronos_egl as egl;
use web_time::Instant;
use wgpu::hal::api::Gles;

const SLOTS: usize = 6;

/// A GL fence that crosses from the drawing thread to the UI thread. Sync
/// objects belong to the share group, so either context may wait on or
/// delete it.
struct Fence(glow::NativeFence);
unsafe impl Send for Fence {}

#[derive(Default)]
struct Slots {
    /// The newest finished picture and the fence its drawing ends with.
    ready: Option<(usize, Fence)>,
    /// The slots the UI showed in its last four frames; never drawn into (the
    /// presenter thread can still be drawing a frame that names one of them,
    /// and redrawing it then mixed two pictures).
    shown: [Option<usize>; 4],
    /// When each slot's picture was drawn.
    drawn_at: [Option<Instant>; SLOTS],
    /// When mpv wants each slot's picture on screen (its target time).
    due_at: [Option<Instant>; SLOTS],
}

/// "Picture timing": hold a finished picture until this long before its
/// frame is due (microseconds), so pictures reach the screen at the same
/// point of their frame however long they took to draw. Below 0: show each
/// picture as soon as it is drawn. Subtitles over the TV's own video then
/// land early in light scenes and late in heavy ones.
pub(crate) static PRESENT_LEAD_US: AtomicI64 = AtomicI64::new(-1);

/// When the picture the UI last took was due, for the presenter's stats.
pub(crate) static TAKEN_DUE_AT: Mutex<Option<Instant>> = Mutex::new(None);

impl Slots {
    /// Whether the ready picture is still held back for its due time.
    fn held(&self) -> bool {
        let lead = PRESENT_LEAD_US.load(Ordering::Relaxed);
        let Some((slot, _)) = self.ready.as_ref() else {
            return false;
        };
        lead >= 0
            && self.due_at[*slot].is_some_and(|due| {
                Instant::now() + Duration::from_micros(lead as u64) < due
            })
    }
}

/// When the picture the UI last took was drawn; the presenter reads it once
/// the frame showing it is presented, to measure how late pictures (and the
/// subtitles in them) reach the screen.
pub(crate) static TAKEN_DRAWN_AT: Mutex<Option<Instant>> = Mutex::new(None);

pub(super) struct RenderThread {
    slots: Arc<Mutex<Slots>>,
    stop: Arc<AtomicBool>,
    cpu_ns: Arc<Mutex<Vec<u64>>>,
    handle: Option<JoinHandle<()>>,
    /// Until the thread reports in: whether mpv's render context was made.
    /// Making it creates Samsung's player, which needs the UI thread to keep
    /// running, so the UI never waits for this.
    started: Option<mpsc::Receiver<Result<(), (String, MpvRenderState)>>>,
    waker: std::thread::Thread,
    views: Vec<wgpu::TextureView>,
    /// Whether each texture was cleared once through wgpu (see clear).
    cleared: bool,
    _textures: Vec<wgpu::Texture>,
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
        let textures: Vec<wgpu::Texture> = (0..SLOTS)
            .map(|_| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("mpv picture"),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
            })
            .collect();
        let views: Vec<wgpu::TextureView> = textures
            .iter()
            .map(|texture| texture.create_view(&Default::default()))
            .collect();
        let mut names = Vec::new();
        for texture in &textures {
            match unsafe { texture.as_hal::<Gles>() }.map(|hal| hal.inner.clone()) {
                Some(wgpu::hal::gles::TextureInner::Texture { raw, .. }) => names.push(raw),
                _ => return Err(("an mpv picture is not a GL texture".into(), Some(render))),
            }
        }
        let slots = Arc::new(Mutex::new(Slots::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let cpu_ns = Arc::new(Mutex::new(Vec::new()));
        let (started, result) = mpsc::channel();
        let keep = device.clone();
        let thread_slots = slots.clone();
        let thread_stop = stop.clone();
        let thread_cpu = cpu_ns.clone();
        let handle = std::thread::Builder::new()
            .name("mpv-draw".into())
            .spawn(move || {
                let _device = keep;
                run(
                    found,
                    render,
                    proc_address,
                    names,
                    size,
                    thread_slots,
                    thread_stop,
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
            cpu_ns,
            waker: handle.thread().clone(),
            handle: Some(handle),
            started: Some(result),
            views,
            cleared: false,
            _textures: textures,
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

    /// Clears each texture once through wgpu, so it never clears one itself
    /// (after mpv drew into it) the first time it is shown.
    pub(super) fn clear(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self.cleared {
            return;
        }
        self.cleared = true;
        let mut encoder = device.create_command_encoder(&Default::default());
        for view in &self.views {
            drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mpv picture clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            }));
        }
        queue.submit([encoder.finish()]);
    }

    /// The newest picture, once its drawing is done on the GPU (the UI
    /// context waits for the fence before it draws with it).
    pub(super) fn take(&self, device: &wgpu::Device) -> Option<wgpu::TextureView> {
        let (slot, fence) = {
            let mut slots = self.slots.lock().ok()?;
            if slots.held() {
                return None;
            }
            let (slot, fence) = slots.ready.take()?;
            if let Ok(mut due) = TAKEN_DUE_AT.lock() {
                *due = slots.due_at[slot];
            }
            slots.shown = [Some(slot), slots.shown[0], slots.shown[1], slots.shown[2]];
            if let Ok(mut taken) = TAKEN_DRAWN_AT.lock() {
                *taken = slots.drawn_at[slot];
            }
            (slot, fence)
        };
        let _ = super::gl_video::with_gl(device, |gl| unsafe {
            gl.wait_sync(fence.0, 0, glow::TIMEOUT_IGNORED);
            gl.delete_sync(fence.0);
        });
        Some(self.views[slot].clone())
    }

    /// Whether a finished picture is waiting to be shown.
    pub(super) fn has_ready(&self) -> bool {
        self.slots.lock().is_ok_and(|slots| slots.ready.is_some() && !slots.held())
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
            let _ = handle.join();
        }
    }
}

type Started = mpsc::Sender<Result<(), (String, MpvRenderState)>>;

#[allow(clippy::too_many_arguments)]
fn run(
    found: Egl,
    mut render: MpvRenderState,
    proc_address: GlProcAddress,
    names: Vec<glow::NativeTexture>,
    size: [u32; 2],
    slots: Arc<Mutex<Slots>>,
    stop: Arc<AtomicBool>,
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
    let mut framebuffers = Vec::new();
    for name in &names {
        match unsafe { gl.create_framebuffer() } {
            Ok(framebuffer) => unsafe {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(*name),
                    0,
                );
                framebuffers.push(framebuffer);
            },
            Err(error) => {
                let _ = started.send(Err((format!("framebuffer: {error}"), render)));
                return;
            }
        }
    }
    unsafe { gl.bind_framebuffer(glow::FRAMEBUFFER, None) };
    #[cfg(target_os = "linux")]
    super::tbm_probe::run(instance, display, &gl);
    step("mpv render context");
    if let Err(error) = render.create_opengl_context_with(proc_address, true) {
        let _ = started.send(Err((error, render)));
        return;
    }
    render.wake_on_update(Some(std::thread::current()));
    let _ = started.send(Ok(()));
    while !stop.load(Ordering::Acquire) {
        if !render.take_opengl_update() {
            std::thread::park_timeout(Duration::from_millis(20));
            continue;
        }
        let slot = {
            let Ok(slots) = slots.lock() else { break };
            let ready = slots.ready.as_ref().map(|(slot, _)| *slot);
            (0..SLOTS).find(|slot| Some(*slot) != ready && !slots.shown.contains(&Some(*slot)))
        };
        let Some(slot) = slot else {
            // No free target: still let mpv hand out decoder buffers, retry soon.
            render.service_opengl_requests();
            std::thread::park_timeout(Duration::from_millis(4));
            continue;
        };
        let due = render.next_frame_due_in().map(|wait| Instant::now() + wait);
        let began = Instant::now();
        let framebuffer = framebuffers[slot].0.get();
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
        let old = slots
            .lock()
            .ok()
            .and_then(|mut slots| {
                slots.drawn_at[slot] = Some(began);
                slots.due_at[slot] = due;
                slots.ready.replace((slot, Fence(fence)))
            });
        if let Some((_, Fence(old))) = old {
            unsafe { gl.delete_sync(old) };
        }
    }
    render.wake_on_update(None);
    drop(render);
    if let Ok(mut slots) = slots.lock()
        && let Some((_, Fence(fence))) = slots.ready.take()
    {
        unsafe { gl.delete_sync(fence) };
    }
    for framebuffer in framebuffers {
        unsafe { gl.delete_framebuffer(framebuffer) };
    }
    let _ = instance.make_current(display, None, None, None);
    let _ = instance.destroy_context(display, context);
    if let Some(surface) = surface {
        let _ = instance.destroy_surface(display, surface);
    }
    eprintln!("video drawing thread: stopped");
}
