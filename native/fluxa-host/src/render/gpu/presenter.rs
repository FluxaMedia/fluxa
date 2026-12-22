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
}

struct Output {
    device: wgpu::Device,
    queue: wgpu::Queue,
    presentation: fluxa_renderer::present::Presentation,
}

impl Output {
    fn show(&self, frame: &Frame, copied: impl FnOnce()) -> bool {
        let target = match frame.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(target)
            | wgpu::CurrentSurfaceTexture::Suboptimal(target) => target,
            _ => return false,
        };
        let commands = self
            .presentation
            .encode(&self.device, &frame.source, &target.texture);
        {
            let _queue = fluxa_renderer::queue_gate::guard();
            self.queue.submit([commands]);
        }
        copied();
        if let Some(hook) = &frame.hook {
            hook();
        }
        let _queue = fluxa_renderer::queue_gate::guard();
        self.queue.present(target);
        true
    }
}

#[derive(Default)]
struct Slot {
    next: Option<Frame>,
    copying: bool,
    closed: bool,
}

#[derive(Default)]
struct State {
    slot: Mutex<Slot>,
    wake: Condvar,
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
                let Some(frame) = self.take() else {
                    break;
                };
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
                    slot.next.get_or_insert(frame);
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

    fn take(&self) -> Option<Frame> {
        let mut slot = self.lock();
        let next = slot.next.take();
        slot.copying = next.is_some();
        next
    }
}

pub(super) struct Presenter {
    state: Arc<State>,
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
        if cfg!(target_arch = "wasm32") {
            return Self {
                state,
                thread: None,
                inline: Some(output),
            };
        }
        let shared = state.clone();
        let thread = std::thread::Builder::new()
            .name("fluxa-present".into())
            .spawn(move || shared.run(output))
            .ok();
        Self {
            state,
            thread,
            inline: None,
        }
    }

    pub(super) fn show(&self, frame: Frame) {
        if let Some(output) = &self.inline {
            if !output.show(&frame, || {}) {
                self.state.failed.store(true, Ordering::Release);
            }
            return;
        }
        self.state.lock().next = Some(frame);
        self.state.wake.notify_one();
    }

    pub(super) fn idle(&self) -> bool {
        let settled = woken() || self.state.busy.try_lock().is_ok();
        let slot = self.state.lock();
        settled && slot.next.is_none() && !slot.copying
    }

    pub(super) fn exclusive<R>(&self, work: impl FnOnce() -> R) -> R {
        let _busy = self
            .state
            .busy
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.state.lock().next = None;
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
