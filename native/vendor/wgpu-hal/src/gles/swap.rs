use alloc::sync::Arc;
use glow::HasContext;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

const BLIT_TIMEOUT_NS: i32 = 1_000_000_000;

pub(super) struct Job {
    pub(super) window: khronos_egl::Surface,
    pub(super) renderbuffer: glow::Renderbuffer,
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) fence: glow::Fence,
    pub(super) damage: super::partial::Damage,
    pub(super) extensions: super::partial::Extensions,
}

unsafe impl Send for Job {}

#[derive(Default)]
struct Slot {
    job: Option<Job>,
    busy: bool,
    failed: bool,
    closed: bool,
}

#[derive(Default)]
struct State {
    slot: Mutex<Slot>,
    changed: Condvar,
}

impl State {
    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(
        &self,
        slot: MutexGuard<'a, Slot>,
        pending: impl FnMut(&mut Slot) -> bool,
    ) -> MutexGuard<'a, Slot> {
        self.changed
            .wait_while(slot, pending)
            .unwrap_or_else(PoisonError::into_inner)
    }
}

struct Worker {
    egl: Arc<super::egl::EglInstance>,
    display: khronos_egl::Display,
    context: khronos_egl::Context,
    api: khronos_egl::Enum,
}

unsafe impl Send for Worker {}

impl Worker {
    fn run(self, state: Arc<State>) {
        let mut gl = None;
        let mut history = Default::default();
        loop {
            let job = {
                let slot = state.wait(state.lock(), |slot| slot.job.is_none() && !slot.closed);
                let mut slot = slot;
                slot.job.take()
            };
            let Some(job) = job else {
                break;
            };
            let shown = self.show(&mut gl, &mut history, job);
            let mut slot = state.lock();
            slot.busy = false;
            slot.failed |= !shown;
            drop(slot);
            state.changed.notify_all();
        }
        let _ = self.egl.destroy_context(self.display, self.context);
    }

    fn show(
        &self,
        gl: &mut Option<(glow::Context, glow::Framebuffer)>,
        history: &mut super::partial::History,
        job: Job,
    ) -> bool {
        let current = self.egl.bind_api(self.api).and_then(|()| {
            self.egl.make_current(
                self.display,
                Some(job.window),
                Some(job.window),
                Some(self.context),
            )
        });
        if let Err(error) = current {
            log::error!("make_current(swap) failed: {error}");
            return false;
        }
        if gl.is_none() {
            let loaded = unsafe { glow::Context::from_loader_function(super::egl::gl_address) };
            match unsafe { loaded.create_framebuffer() } {
                Ok(framebuffer) => *gl = Some((loaded, framebuffer)),
                Err(error) => log::error!("swap framebuffer creation failed: {error}"),
            }
        }
        let repair = job.extensions.begin(
            &self.egl,
            self.display,
            job.window,
            history,
            job.damage,
            job.height as u32,
        );
        let whole = [[0, 0, job.width as u32, job.height as u32]];
        let mut blit = None;
        if let Some((gl, framebuffer)) = gl {
            unsafe {
                gl.wait_sync(job.fence, 0, glow::TIMEOUT_IGNORED);
                gl.delete_sync(job.fence);
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(*framebuffer));
                gl.framebuffer_renderbuffer(
                    glow::READ_FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::RENDERBUFFER,
                    Some(job.renderbuffer),
                );
                for &[x, y, w, h] in repair.as_deref().unwrap_or(&whole) {
                    let [x, y, w, h] = [x, y, w, h].map(|value| value as i32);
                    gl.blit_framebuffer(
                        x,
                        y + h,
                        x + w,
                        y,
                        x,
                        job.height - y - h,
                        x + w,
                        job.height - y,
                        glow::COLOR_BUFFER_BIT,
                        glow::NEAREST,
                    );
                }
                gl.framebuffer_renderbuffer(
                    glow::READ_FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::RENDERBUFFER,
                    None,
                );
                blit = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0).ok();
            }
        }
        let swapped = job.extensions.swap(
            &self.egl,
            self.display,
            job.window,
            repair.as_deref(),
            job.height as u32,
        );
        if let (Some((gl, _)), Some(fence)) = (gl.as_ref(), blit) {
            unsafe {
                gl.client_wait_sync(fence, glow::SYNC_FLUSH_COMMANDS_BIT, BLIT_TIMEOUT_NS);
                gl.delete_sync(fence);
            }
        }
        let released = self.egl.make_current(self.display, None, None, None);
        if let Err(error) = swapped.and(released) {
            log::error!("swap_buffers failed: {error}");
            return false;
        }
        gl.is_some()
    }
}

pub(super) struct Swapper {
    state: Arc<State>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Swapper {
    pub(super) fn new(
        egl: Arc<super::egl::EglInstance>,
        display: khronos_egl::Display,
        context: khronos_egl::Context,
        api: khronos_egl::Enum,
    ) -> Option<Self> {
        let state = Arc::new(State::default());
        let worker = Worker {
            egl,
            display,
            context,
            api,
        };
        let shared = state.clone();
        let thread = std::thread::Builder::new()
            .name("wgpu-swap".into())
            .spawn(move || worker.run(shared))
            .ok()?;
        Some(Self {
            state,
            thread: Some(thread),
        })
    }

    pub(super) fn swap(&self, job: Job) -> bool {
        let mut slot = self.state.wait(self.state.lock(), |slot| slot.busy);
        slot.job = Some(job);
        slot.busy = true;
        let ok = !core::mem::take(&mut slot.failed);
        drop(slot);
        self.state.changed.notify_all();
        ok
    }

    pub(super) fn settle(&self) {
        drop(self.state.wait(self.state.lock(), |slot| slot.busy));
    }
}

impl core::fmt::Debug for Swapper {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Swapper")
    }
}

impl Drop for Swapper {
    fn drop(&mut self) {
        self.state.lock().closed = true;
        self.state.changed.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
