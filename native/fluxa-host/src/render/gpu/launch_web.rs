#[derive(Default)]
pub(crate) struct LaunchClip;

impl LaunchClip {
    pub(super) fn started() -> Self {
        Self
    }

    pub(super) fn frame(
        &mut self,
        _context: &fluxa_ui::gfx::Context,
        _elapsed: f32,
    ) -> Option<fluxa_ui::gfx::TextureId> {
        None
    }

    pub(super) fn release(&mut self) {}
}
