use crate::*;
use crate::render::backend::SharedTextures;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

const ATTEMPTS: usize = 8;
const GAP: Duration = Duration::from_millis(20);

pub(super) struct Stage {
    pub(super) scene: fluxa_scene::Scene,
    pub(super) renderer: fluxa_renderer::scene::SceneRenderer,
    pub(super) atlas: fluxa_text::GlyphAtlas,
}

pub(super) struct Coast {
    pub(super) motion: fluxa_ui::Motion,
    pub(super) stage: Arc<Mutex<Stage>>,
    pub(super) textures: SharedTextures,
    pub(super) surface: Arc<wgpu::Surface<'static>>,
    pub(super) hook: Option<PrePresent>,
    pub(super) started: Instant,
    pub(super) scale: f32,
    pub(super) clear: wgpu::Color,
    pub(super) size: [u32; 2],
}

impl Coast {
    fn draw(&self, output: &Output) -> (Option<Frame>, bool) {
        let Ok(mut stage) = self.stage.try_lock() else {
            return (None, true);
        };
        let (offsets, moving) = self.motion.at(self.started.elapsed().as_secs_f64());
        let Stage { scene, renderer, atlas } = &mut *stage;
        for (group, offset) in offsets {
            scene.set_offset(group, offset);
        }
        let textures = self.textures.lock();
        let commands = renderer.render(
            &output.device,
            &output.queue,
            scene,
            atlas,
            self.scale,
            self.clear,
            self.size,
            &textures,
        );
        let frame = commands.and_then(|commands| {
            Some(Frame {
                surface: self.surface.clone(),
                source: renderer.frame()?.clone(),
                hook: self.hook.clone(),
                commands: Some(commands),
            })
        });
        (frame, moving)
    }
}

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
    unsubmitted: bool,
    closed: bool,
    coast: Option<Coast>,
    coasts: u64,
    shown: Option<Instant>,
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
    fn wait(&self) -> Option<bool> {
        let mut slot = self.lock();
        loop {
            if slot.closed {
                return None;
            }
            if slot.next.is_some() {
                return Some(false);
            }
            slot = match (&slot.coast, slot.shown) {
                (Some(_), Some(shown)) => {
                    let Some(left) = GAP.checked_sub(shown.elapsed()).filter(|left| !left.is_zero()) else {
                        return Some(true);
                    };
                    self.wake
                        .wait_timeout(slot, left)
                        .unwrap_or_else(|error| error.into_inner())
                        .0
                }
                _ => self.wake.wait(slot).unwrap_or_else(|error| error.into_inner()),
            };
        }
    }

    fn coast(&self, output: &Output) {
        let _busy = self.busy.lock().unwrap_or_else(|error| error.into_inner());
        let (coast, generation) = {
            let mut slot = self.lock();
            if slot.next.is_some() {
                return;
            }
            (slot.coast.take(), slot.coasts)
        };
        let Some(coast) = coast else {
            return;
        };
        let (frame, moving) = coast.draw(output);
        if let Some(mut frame) = frame {
            output.submit(&mut frame);
            output.show(&frame, || {});
        }
        let mut slot = self.lock();
        slot.shown = Some(Instant::now());
        if moving && slot.coasts == generation {
            slot.coast = Some(coast);
        }
    }

    fn run(&self, output: Output) {
        while let Some(idle) = self.wait() {
            if idle {
                self.coast(&output);
                continue;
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
                    self.lock().shown = Some(Instant::now());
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
            slot.next = Some(frame);
        }
        self.state.wake.notify_one();
    }

    pub(super) fn follow(&self, coast: Option<Coast>) {
        if self.thread.is_none() {
            return;
        }
        {
            let mut slot = self.state.lock();
            slot.coasts += 1;
            slot.coast = coast;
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
        self.follow(None);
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
            slot.coast = None;
        }
        self.state.wake.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
