use crate::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};

const ATTEMPTS: usize = 8;

pub(super) struct Frame {
    pub(super) surface: Arc<wgpu::Surface<'static>>,
    pub(super) source: wgpu::Texture,
    pub(super) hook: Option<PrePresent>,
}

struct Output {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl Output {
    fn show(&self, frame: &Frame) -> bool {
        let target = match frame.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(target)
            | wgpu::CurrentSurfaceTexture::Suboptimal(target) => target,
            _ => return false,
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("fluxa-scene-present"),
            });
        encoder.copy_texture_to_texture(
            frame.source.as_image_copy(),
            target.texture.as_image_copy(),
            frame.source.size(),
        );
        {
            let _queue = fluxa_renderer::queue_gate::guard();
            self.queue.submit([encoder.finish()]);
        }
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
                if output.show(&frame) {
                    break;
                }
                let mut slot = self.slot.lock().unwrap_or_else(|error| error.into_inner());
                if attempt == ATTEMPTS {
                    self.failed.store(true, Ordering::Release);
                } else {
                    slot.next.get_or_insert(frame);
                }
                drop(slot);
                drop(busy);
                std::thread::sleep(Duration::from_millis(16));
            }
        }
    }

    fn take(&self) -> Option<Frame> {
        self.slot
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .next
            .take()
    }
}

pub(super) struct Presenter {
    state: Arc<State>,
    thread: Option<std::thread::JoinHandle<()>>,
    #[cfg(target_arch = "wasm32")]
    output: Output,
}

impl Presenter {
    pub(super) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let state = Arc::new(State::default());
        let output = Output {
            device: device.clone(),
            queue: queue.clone(),
        };
        #[cfg(not(target_arch = "wasm32"))]
        let thread = {
            let state = state.clone();
            std::thread::Builder::new()
                .name("fluxa-present".into())
                .spawn(move || state.run(output))
                .ok()
        };
        Self {
            state,
            #[cfg(not(target_arch = "wasm32"))]
            thread,
            #[cfg(target_arch = "wasm32")]
            thread: None,
            #[cfg(target_arch = "wasm32")]
            output,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn show(&self, frame: Frame) {
        self.state
            .slot
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .next = Some(frame);
        self.state.wake.notify_one();
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn show(&self, frame: Frame) {
        if !self.output.show(&frame) {
            self.state.failed.store(true, Ordering::Release);
        }
    }

    pub(super) fn idle(&self) -> bool {
        self.state.busy.try_lock().is_ok()
            && self
                .state
                .slot
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .next
                .is_none()
    }

    pub(super) fn exclusive<R>(&self, work: impl FnOnce() -> R) -> R {
        let _busy = self
            .state
            .busy
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.state.take();
        work()
    }

    pub(super) fn take_failure(&self) -> bool {
        self.state.failed.swap(false, Ordering::AcqRel)
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        {
            let mut slot = self
                .state
                .slot
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            slot.closed = true;
            slot.next = None;
        }
        self.state.wake.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
