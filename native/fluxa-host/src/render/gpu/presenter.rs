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
    pub(super) damage: Option<Vec<[u32; 4]>>,
    pub(super) dim: bool,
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
        let target = match frame.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(target)
            | wgpu::CurrentSurfaceTexture::Suboptimal(target) => target,
            _ => return false,
        };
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
            frame.dim,
        );
        {
            let _queue = fluxa_renderer::queue_gate::guard();
            self.queue.submit([commands]);
        }
        if let Some(hook) = &frame.hook {
            hook();
        }
        copied();
        {
            let _queue = fluxa_renderer::queue_gate::guard();
            self.queue.present(target);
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
    dim: bool,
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
        {
            let mut slot = self.state.lock();
            if slot.dim != frame.dim {
                slot.dim = frame.dim;
                frame.damage = None;
            }
        }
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
