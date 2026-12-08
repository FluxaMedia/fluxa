use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use egui::epaint::{ClippedShape, PreparedDisc, TessellationOptions, Tessellator};
use fluxa_renderer::egui_wgpu_backend::{
    EguiWgpuBackend, Fingerprint, ScreenDescriptor, fingerprint,
};
use fluxa_renderer::glass::GlassStyle;

#[derive(Clone)]
pub(super) struct SharedBackend(Arc<Mutex<EguiWgpuBackend>>);

impl SharedBackend {
    pub(super) fn new(renderer: EguiWgpuBackend) -> Self {
        Self(Arc::new(Mutex::new(renderer)))
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, EguiWgpuBackend> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

static INTERVALS: Mutex<(Option<web_time::Instant>, Vec<f32>)> = Mutex::new((None, Vec::new()));
static STAGES: Mutex<Vec<[f32; 4]>> = Mutex::new(Vec::new());

pub(super) fn drain_stages() -> Vec<[f32; 4]> {
    std::mem::take(&mut *STAGES.lock().unwrap_or_else(PoisonError::into_inner))
}

pub(super) fn drain_intervals() -> Vec<f32> {
    let mut slot = INTERVALS.lock().unwrap_or_else(PoisonError::into_inner);
    slot.0 = None;
    std::mem::take(&mut slot.1)
}

fn note_present() {
    let now = web_time::Instant::now();
    let mut slot = INTERVALS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(last) = slot.0 {
        slot.1.push((now - last).as_secs_f32() * 1000.0);
    }
    slot.0 = Some(now);
}

pub(super) type Drawn = Option<(Fingerprint, bool, Option<egui::Color32>)>;

pub(super) struct Mesher {
    options: TessellationOptions,
    atlas: [usize; 2],
    discs: Vec<PreparedDisc>,
}

impl Mesher {
    pub(super) fn of(context: &egui::Context) -> Self {
        let options = context.tessellation_options(|options| *options);
        let (atlas, discs) =
            context.fonts(|fonts| (fonts.font_image_size(), fonts.prepared_discs()));
        Self {
            options,
            atlas,
            discs,
        }
    }
}

pub(super) struct Frame {
    pub(super) deltas: egui::TexturesDelta,
    pub(super) shapes: Vec<ClippedShape>,
    pub(super) mesher: Mesher,
    pub(super) passthrough: bool,
    pub(super) backdrop: Option<egui::Color32>,
    pub(super) descriptor: ScreenDescriptor,
    pub(super) clear: wgpu::Color,
    pub(super) surface: Option<Arc<wgpu::Surface<'static>>>,
}

#[derive(Default)]
struct Pending {
    count: Mutex<usize>,
    idle: Condvar,
}

pub(super) struct Presenter {
    sender: SyncSender<Frame>,
    pending: Arc<Pending>,
    failure: Arc<Mutex<Option<String>>>,
    drawn: Arc<Mutex<Drawn>>,
}

impl Presenter {
    pub(super) fn spawn(
        device: wgpu::Device,
        queue: wgpu::Queue,
        renderer: SharedBackend,
        glass: fn(&egui::epaint::PaintCallback) -> Option<GlassStyle>,
    ) -> Self {
        let (sender, receiver) = sync_channel::<Frame>(1);
        let pending = Arc::new(Pending::default());
        let failure = Arc::new(Mutex::new(None));
        let worker_pending = pending.clone();
        let worker_failure = failure.clone();
        let drawn = Arc::new(Mutex::new(None));
        let worker_drawn = drawn.clone();
        let _ = std::thread::Builder::new()
            .name("fluxa-present".to_owned())
            .spawn(move || {
                while let Ok(frame) = receiver.recv() {
                    if let Err(error) =
                        present(&device, &queue, &renderer, glass, &worker_drawn, frame)
                    {
                        *worker_failure
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner) = Some(error);
                    }
                    let mut count = worker_pending
                        .count
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    *count -= 1;
                    worker_pending.idle.notify_all();
                }
            });
        Self {
            sender,
            pending,
            failure,
            drawn,
        }
    }

    pub(super) fn submit(&self, frame: Frame) {
        *self
            .pending
            .count
            .lock()
            .unwrap_or_else(PoisonError::into_inner) += 1;
        if self.sender.send(frame).is_err() {
            *self
                .pending
                .count
                .lock()
                .unwrap_or_else(PoisonError::into_inner) -= 1;
        }
    }

    pub(super) fn flush(&self) {
        let mut count = self
            .pending
            .count
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while *count > 0 {
            count = self
                .pending
                .idle
                .wait(count)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub(super) fn forget(&self) {
        *self.drawn.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub(super) fn take_failure(&self) -> Option<String> {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

fn present(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &SharedBackend,
    glass: fn(&egui::epaint::PaintCallback) -> Option<GlassStyle>,
    drawn: &Mutex<Drawn>,
    mut frame: Frame,
) -> Result<(), String> {
    let mesher = &mut frame.mesher;
    let jobs = Tessellator::new(
        frame.descriptor.pixels_per_point,
        mesher.options,
        mesher.atlas,
        std::mem::take(&mut mesher.discs),
    )
    .tessellate_shapes(std::mem::take(&mut frame.shapes));
    if super::frame::stats_enabled() {
        super::frame::note_paint(&jobs);
    }
    let surface = frame.surface.as_deref().filter(|_| {
        let next =
            fingerprint(&jobs, glass).map(|print| (print, frame.passthrough, frame.backdrop));
        let mut last = drawn.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = !frame.deltas.set.is_empty() || next.is_none() || next != *last;
        *last = next;
        changed
    });
    let t0 = web_time::Instant::now();
    let acquired = surface.map(acquire);
    let t1 = web_time::Instant::now();
    let (texture, commands, failure) = {
        let mut renderer = renderer.lock();
        renderer.apply_texture_deltas(device, queue, &frame.deltas);
        match acquired {
            Some(Ok(texture)) => {
                let view = texture
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let commands = renderer.render_frame(
                    device,
                    queue,
                    &view,
                    frame.clear,
                    &jobs,
                    &frame.descriptor,
                    glass,
                );
                (Some(texture), Some(commands), None)
            }
            Some(Err(error)) => (None, None, Some(error)),
            None => (None, None, None),
        }
    };
    let t2 = web_time::Instant::now();
    if let Some(commands) = commands {
        let _queue = fluxa_renderer::queue_gate::guard();
        queue.submit(std::iter::once(commands));
    }
    let t3 = web_time::Instant::now();
    if let Some(texture) = texture {
        let _queue = fluxa_renderer::queue_gate::guard();
        queue.present(texture);
        if super::frame::stats_enabled() {
            note_present();
            let t4 = web_time::Instant::now();
            let ms = |a: web_time::Instant, b: web_time::Instant| (b - a).as_secs_f32() * 1000.0;
            STAGES.lock().unwrap_or_else(PoisonError::into_inner).push([
                ms(t0, t1),
                ms(t1, t2),
                ms(t2, t3),
                ms(t3, t4),
            ]);
        }
    }
    renderer.lock().free_textures(&frame.deltas.free);
    frame.deltas.clear();
    failure.map_or(Ok(()), Err)
}

fn acquire(surface: &wgpu::Surface<'static>) -> Result<wgpu::SurfaceTexture, String> {
    match surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(texture)
        | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => Ok(texture),
        wgpu::CurrentSurfaceTexture::Timeout => Err("surface timeout".to_owned()),
        wgpu::CurrentSurfaceTexture::Occluded => Err("surface occluded".to_owned()),
        wgpu::CurrentSurfaceTexture::Outdated => Err("surface outdated".to_owned()),
        wgpu::CurrentSurfaceTexture::Lost => Err("surface lost".to_owned()),
        wgpu::CurrentSurfaceTexture::Validation => Err("surface validation error".to_owned()),
    }
}
