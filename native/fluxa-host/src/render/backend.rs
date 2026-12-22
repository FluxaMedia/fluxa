use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fluxa_renderer::textures::Textures;

#[derive(Clone)]
pub(crate) struct SharedTextures(Arc<Mutex<Textures>>);

impl SharedTextures {
    pub(crate) fn new(renderer: Textures) -> Self {
        Self(Arc::new(Mutex::new(renderer)))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Textures> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
