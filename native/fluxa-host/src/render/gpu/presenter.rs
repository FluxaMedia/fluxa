use crate::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

const ATTEMPTS: usize = 8;

static WAKER: OnceLock<PrePresent> = OnceLock::new();

pub(super) fn woken() -> bool {
    WAKER.get().is_some()
}

fn wake() {
    if let Some(waker) = WAKER.get() {
        waker();
    }
}

impl crate::FluxaHost {
    pub fn on_presentable(&self, waker: PrePresent) {
        let _ = WAKER.set(waker);
    }

    pub fn presentable(&self) -> bool {
        self.peek(|state| state.gpu.as_ref().is_none_or(|gpu| gpu.presenter.idle()))
            .unwrap_or(true)
    }
}

pub(super) struct Frame {
    pub(super) surface: Arc<wgpu::Surface<'static>>,
    pub(super) source: wgpu::Texture,
    pub(super) hook: Option<PrePresent>,
    pub(super) commands: Option<wgpu::CommandBuffer>,
    /// The new video picture this frame shows, if it has one.
    pub(super) picture: Option<crate::render::refresh::Picture>,
    pub(super) damage: Option<Vec<[u32; 4]>>,
}

impl Frame {
    fn cover(&mut self, other: Option<Vec<[u32; 4]>>) {
        self.damage = self.damage.take().zip(other).map(|(mut rects, other)| {
            rects.extend(other);
            rects
        });
    }
}

struct Output {
    device: wgpu::Device,
    queue: wgpu::Queue,
    presentation: fluxa_renderer::present::Presentation,
}

impl Output {
    fn submit(&self, frame: &mut Frame) {
        if let Some(commands) = frame.commands.take() {
            let _queue = fluxa_renderer::queue_gate::guard();
            self.queue.submit([commands]);
        }
    }

    fn show(&self, frame: &Frame, copied: impl FnOnce()) -> bool {
        let started = web_time::Instant::now();
        let target = match frame.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(target)
            | wgpu::CurrentSurfaceTexture::Suboptimal(target) => target,
            _ => return false,
        };
        let acquired = web_time::Instant::now();
        let rects = {
            let _queue = fluxa_renderer::queue_gate::guard();
            repaint(&self.device, &frame.surface, frame.damage.clone())
        };
        let commands = self.presentation.encode(
            &self.device,
            &frame.source,
            &target.texture,
            rects
                .as_deref()
                .map(|rects| (rects, unsafe { wgpu::LoadOpDontCare::enabled() })),
        );
        {
            let _queue = fluxa_renderer::queue_gate::guard();
            self.queue.submit([commands]);
        }
        if let Some(hook) = &frame.hook {
            hook();
        }
        copied();
        let drawn = web_time::Instant::now();
        if let Some((due, on_tv_plane)) = frame
            .picture
            .and_then(|picture| Some((picture.due?, picture.on_tv_plane)))
        {
            crate::render::refresh::hold(due, on_tv_plane);
        }
        let held = web_time::Instant::now();
        {
            let _queue = fluxa_renderer::queue_gate::guard();
            self.queue.present(target);
        }
        if let Some(picture) = &frame.picture {
            crate::render::refresh::note_picture(picture, started, acquired);
            note_picture_latency(picture.due, picture.drawing_at);
        }
        // Nothing else can be drawn into the window until this is over.
        let done = web_time::Instant::now();
        if (done - started).as_millis() >= 60 {
            let ms = |from: web_time::Instant, to: web_time::Instant| (to - from).as_millis();
            eprintln!(
                "window frame: {} ms: getting a buffer {}, copying {}, held {}, swap {}",
                ms(started, done),
                ms(started, acquired),
                ms(acquired, drawn),
                ms(drawn, held),
                ms(held, done)
            );
        }
        report_partial_support();
        true
    }
}

#[cfg(target_os = "linux")]
fn repaint(
    device: &wgpu::Device,
    surface: &wgpu::Surface,
    damage: Option<Vec<[u32; 4]>>,
) -> Option<Vec<[u32; 4]>> {
    let surface = unsafe { surface.as_hal::<wgpu::hal::api::Gles>() }?;
    let device = unsafe { device.as_hal::<wgpu::hal::api::Gles>() }?;
    surface.repaint(device.context(), damage)
}

#[cfg(not(target_os = "linux"))]
fn repaint(
    _: &wgpu::Device,
    _: &wgpu::Surface,
    _: Option<Vec<[u32; 4]>>,
) -> Option<Vec<[u32; 4]>> {
    None
}

fn report_partial_support() {
    #[cfg(target_os = "linux")]
    if let Some(supported) = wgpu::hal::gles::partial::support() {
        static REPORTED: std::sync::Once = std::sync::Once::new();
        REPORTED.call_once(|| host_log(format!("Partial screen updates: {supported}")));
    }
}

#[derive(Default)]
struct Slot {
    next: Option<Frame>,
    copying: bool,
    unsubmitted: bool,
    closed: bool,
}

#[derive(Default)]
struct State {
    slot: Mutex<Slot>,
    wake: Condvar,
    submitted: Condvar,
    busy: Mutex<()>,
    failed: AtomicBool,
}

impl State {
    fn run(&self, output: Output) {
        loop {
            {
                let slot = self.slot.lock().unwrap_or_else(|error| error.into_inner());
                let slot = self
                    .wake
                    .wait_while(slot, |slot| slot.next.is_none() && !slot.closed)
                    .unwrap_or_else(|error| error.into_inner());
                if slot.closed {
                    return;
                }
            }
            for attempt in 1..=ATTEMPTS {
                let busy = self.busy.lock().unwrap_or_else(|error| error.into_inner());
                let Some(mut frame) = self.take() else {
                    break;
                };
                output.submit(&mut frame);
                self.mark_submitted();
                let copied = || {
                    self.lock().copying = false;
                    wake();
                };
                if output.show(&frame, copied) {
                    break;
                }
                let mut slot = self.lock();
                slot.copying = false;
                let abandoned = attempt == ATTEMPTS;
                if abandoned {
                    self.failed.store(true, Ordering::Release);
                } else {
                    match &mut slot.next {
                        Some(newer) => newer.cover(frame.damage),
                        None => slot.next = Some(frame),
                    }
                }
                drop(slot);
                drop(busy);
                if abandoned {
                    wake();
                }
                std::thread::sleep(Duration::from_millis(16));
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn mark_submitted(&self) {
        self.lock().unsubmitted = false;
        self.submitted.notify_all();
    }

    fn take(&self) -> Option<Frame> {
        let mut slot = self.lock();
        let next = slot.next.take();
        slot.copying = next.is_some();
        next
    }
}

pub(super) struct Presenter {
    state: Arc<State>,
    queue: wgpu::Queue,
    thread: Option<std::thread::JoinHandle<()>>,
    inline: Option<Output>,
}

impl Presenter {
    pub(super) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let state = Arc::new(State::default());
        let output = Output {
            device: device.clone(),
            queue: queue.clone(),
            presentation: Default::default(),
        };
        let (thread, inline) = Self::start(&state, output);
        Self {
            state,
            queue: queue.clone(),
            thread,
            inline,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start(
        state: &Arc<State>,
        output: Output,
    ) -> (Option<std::thread::JoinHandle<()>>, Option<Output>) {
        let shared = state.clone();
        let thread = std::thread::Builder::new()
            .name("fluxa-present".into())
            .spawn(move || shared.run(output))
            .ok();
        (thread, None)
    }

    #[cfg(target_arch = "wasm32")]
    fn start(
        _: &Arc<State>,
        output: Output,
    ) -> (Option<std::thread::JoinHandle<()>>, Option<Output>) {
        (None, Some(output))
    }

    pub(super) fn show(&self, mut frame: Frame) {
        if let Some(output) = &self.inline {
            output.submit(&mut frame);
            if !output.show(&frame, || {}) {
                self.state.failed.store(true, Ordering::Release);
            }
            return;
        }
        {
            let mut slot = self.state.lock();
            slot.unsubmitted |= frame.commands.is_some() && self.thread.is_some();
            if let Some(older) = slot.next.take() {
                frame.cover(older.damage);
            }
            slot.next = Some(frame);
        }
        self.state.wake.notify_one();
    }

    pub(super) fn settle(&self) {
        let slot = self.state.lock();
        drop(
            self.state
                .submitted
                .wait_while(slot, |slot| slot.unsubmitted && !slot.closed)
                .unwrap_or_else(|error| error.into_inner()),
        );
    }

    pub(super) fn idle(&self) -> bool {
        let settled = woken() || self.state.busy.try_lock().is_ok();
        let slot = self.state.lock();
        settled && slot.next.is_none() && !slot.copying && !slot.unsubmitted
    }

    pub(super) fn exclusive<R>(&self, work: impl FnOnce() -> R) -> R {
        let _busy = self
            .state
            .busy
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let pending = self.state.lock().next.take();
        if let Some(commands) = pending.and_then(|frame| frame.commands) {
            let _queue = fluxa_renderer::queue_gate::guard();
            self.queue.submit([commands]);
        }
        self.state.mark_submitted();
        work()
    }

    pub(super) fn take_failure(&self) -> bool {
        self.state.failed.swap(false, Ordering::AcqRel)
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        {
            let mut slot = self.state.lock();
            slot.closed = true;
            slot.next = None;
        }
        self.state.wake.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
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
        DUE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(ms);
    }
    let now = web_time::Instant::now();
    let mut state = STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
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
        let mut due = DUE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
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
