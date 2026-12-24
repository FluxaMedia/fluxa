use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use egui::epaint::{ClippedShape, PreparedDisc, TessellationOptions, Tessellator};
use fluxa_renderer::egui_wgpu_backend::{
    EguiWgpuBackend, Fingerprint, ScreenDescriptor, fingerprint,
};
use fluxa_renderer::glass::GlassStyle;

#[derive(Clone)]
pub(crate) struct SharedBackend(Arc<Mutex<EguiWgpuBackend>>);

impl SharedBackend {
    pub(crate) fn new(renderer: EguiWgpuBackend) -> Self {
        Self(Arc::new(Mutex::new(renderer)))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, EguiWgpuBackend> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

static INTERVALS: Mutex<(Option<web_time::Instant>, Vec<f32>)> = Mutex::new((None, Vec::new()));
static STAGES: Mutex<Vec<[f32; 4]>> = Mutex::new(Vec::new());

pub(crate) fn drain_stages() -> Vec<[f32; 4]> {
    std::mem::take(&mut *STAGES.lock().unwrap_or_else(PoisonError::into_inner))
}

pub(crate) fn drain_intervals() -> Vec<f32> {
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

pub(crate) type Drawn = Option<(Fingerprint, bool, Option<egui::Color32>)>;

pub(crate) struct Mesher {
    options: TessellationOptions,
    atlas: [usize; 2],
    discs: Vec<PreparedDisc>,
}

impl Mesher {
    pub(crate) fn of(context: &egui::Context) -> Self {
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

pub(crate) struct Frame {
    pub(crate) deltas: egui::TexturesDelta,
    pub(crate) shapes: Vec<ClippedShape>,
    pub(crate) mesher: Mesher,
    pub(crate) passthrough: bool,
    pub(crate) backdrop: Option<egui::Color32>,
    pub(crate) descriptor: ScreenDescriptor,
    pub(crate) clear: wgpu::Color,
    pub(crate) surface: Option<Arc<wgpu::Surface<'static>>>,
    /// The new video picture this frame shows, if it has one.
    pub(crate) picture: Option<crate::render::refresh::Picture>,
}

#[derive(Default)]
struct Pending {
    count: Mutex<usize>,
    idle: Condvar,
}

pub(crate) struct Presenter {
    sender: SyncSender<Frame>,
    pending: Arc<Pending>,
    failure: Arc<Mutex<Option<String>>>,
    drawn: Arc<Mutex<Drawn>>,
}

impl Presenter {
    pub(crate) fn spawn(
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

    pub(crate) fn submit(&self, frame: Frame) {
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

    pub(crate) fn flush(&self) {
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

    pub(crate) fn forget(&self) {
        *self.drawn.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub(crate) fn take_failure(&self) -> Option<String> {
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
    let started = web_time::Instant::now();
    let mesher = &mut frame.mesher;
    let jobs = Tessellator::new(
        frame.descriptor.pixels_per_point,
        mesher.options,
        mesher.atlas,
        std::mem::take(&mut mesher.discs),
    )
    .tessellate_shapes(std::mem::take(&mut frame.shapes));
    if crate::render::frame::stats_enabled() {
        crate::render::frame::note_paint(&jobs);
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
    let mut locked = t1;
    let (texture, commands, failure) = {
        let mut renderer = renderer.lock();
        locked = web_time::Instant::now();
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
    let mut held = web_time::Duration::ZERO;
    if let Some(commands) = commands {
        let _queue = fluxa_renderer::queue_gate::guard();
        queue.submit(std::iter::once(commands));
    }
    let t3 = web_time::Instant::now();
    if let Some(texture) = texture {
        if let Some((due, on_tv_plane)) = frame
            .picture
            .and_then(|picture| Some((picture.due?, picture.on_tv_plane)))
        {
            crate::render::refresh::hold(due, on_tv_plane);
            held = t3.elapsed();
        }
        let _queue = fluxa_renderer::queue_gate::guard();
        queue.present(texture);
        if let Some(picture) = frame.picture {
            crate::render::refresh::note_picture(&picture, started, t1);
            note_picture_latency(picture.due, picture.drawing_at);
        }
        if crate::render::frame::stats_enabled() {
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
    // The UI waits here for its turn ("queue" in the lines about slow frames).
    let done = web_time::Instant::now();
    if (done - started).as_millis() >= 60 {
        let ms = |from: web_time::Instant, to: web_time::Instant| (to - from).as_millis();
        eprintln!(
            "window frame: {} ms: shapes {}, renderer lock {}, drawing {}, GPU queue {}, held {}, swap {}",
            ms(started, done), ms(started, t0), ms(t1, locked), ms(locked, t2), ms(t2, t3),
            held.as_millis(), ms(t3, done).saturating_sub(held.as_millis())
        );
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


/// How long after mpv drew a picture the frame showing it was handed to the
/// display, logged every 10 s ("picture to screen"). Over the TV's own video
/// plane this is most of how late subtitles are (plus the compositor's
/// vsync); it sets the right "TV subtitle lead".
fn note_picture_latency(due: Option<web_time::Instant>, drawn: web_time::Instant) {
    static STATE: Mutex<(Vec<f32>, Option<web_time::Instant>)> = Mutex::new((Vec::new(), None));
    static DUE: Mutex<Vec<f32>> = Mutex::new(Vec::new());
    if let Some(due) = due {
        let now = web_time::Instant::now();
        let ms = if now >= due { (now - due).as_secs_f32() } else { -(due - now).as_secs_f32() } * 1000.0;
        DUE.lock().unwrap_or_else(PoisonError::into_inner).push(ms);
    }
    let now = web_time::Instant::now();
    let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    state.0.push((now - drawn).as_secs_f32() * 1000.0);
    let since = *state.1.get_or_insert(now);
    if (now - since).as_secs() >= 10 {
        let values = &mut state.0;
        if !values.is_empty() {
            values.sort_by(f32::total_cmp);
            let avg = values.iter().sum::<f32>() / values.len() as f32;
            eprintln!(
                "picture to screen 10s: avg {avg:.1} ms, p50 {:.1}, p90 {:.1}, max {:.1} ({} pictures)",
                values[values.len() / 2],
                values[values.len() * 9 / 10],
                values[values.len() - 1],
                values.len()
            );
        }
        values.clear();
        let mut due = DUE.lock().unwrap_or_else(PoisonError::into_inner);
        if !due.is_empty() {
            due.sort_by(f32::total_cmp);
            let avg = due.iter().sum::<f32>() / due.len() as f32;
            eprintln!(
                "picture vs due 10s: avg {avg:+.1} ms, p10 {:+.1}, p50 {:+.1}, p90 {:+.1} ({} pictures, negative = early)",
                due[due.len() / 10],
                due[due.len() / 2],
                due[due.len() * 9 / 10],
                due.len()
            );
            due.clear();
        }
        state.1 = Some(now);
    }
}
