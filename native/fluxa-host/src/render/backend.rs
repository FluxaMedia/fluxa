use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fluxa_renderer::egui_wgpu_backend::EguiWgpuBackend;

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
