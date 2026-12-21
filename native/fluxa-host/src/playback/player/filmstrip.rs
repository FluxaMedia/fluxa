use super::*;

const SLOT_PATIENCE: Duration = Duration::from_secs(3);
const FRAMES_KEPT: usize = 48;

#[derive(Default)]
pub(super) struct Filmstrip {
    wanted: Vec<f64>,
    frames: Vec<(f64, fluxa_ui::gfx::TextureHandle)>,
    pending: Option<(f64, Instant)>,
    failed: Vec<f64>,
    chapters: bool,
}

impl Filmstrip {
    pub(super) fn want_chapters(&mut self, starts: Vec<f64>) {
        if !self.chapters {
            self.frames.clear();
            self.failed.clear();
            self.pending = None;
        }
        self.chapters = true;
        self.wanted = starts;
    }

    pub(super) fn want(&mut self, slots: Option<Vec<f64>>) {
        if self.chapters {
            self.chapters = false;
            self.frames.clear();
            self.failed.clear();
            self.pending = None;
        }
        self.wanted = slots.unwrap_or_default();
        if self.wanted.is_empty() {
            self.pending = None;
        }
    }

    pub(super) fn active(&self) -> bool {
        !self.wanted.is_empty()
    }

    pub(super) fn textures(&self) -> Vec<(f64, fluxa_ui::gfx::TextureId, fluxa_geom::Vec2)> {
        self.frames
            .iter()
            .map(|(slot, texture)| {
                (
                    *slot,
                    texture.id(),
                    fluxa_geom::Vec2::new(texture.size()[0] as f32, texture.size()[1] as f32),
                )
            })
            .collect()
    }

    pub(super) fn accept(
        &mut self,
        thumbnail: Thumbnail,
        context: &fluxa_ui::gfx::Context,
    ) -> Option<Thumbnail> {
        if !self.active() {
            return Some(thumbnail);
        }
        let Some((slot, _)) = self.pending else {
            return None;
        };
        let spacing = match self.wanted.as_slice() {
            [first, second, ..] if !self.chapters => second - first,
            _ => f64::MAX,
        };
        if (thumbnail.time - slot).abs() > spacing {
            return None;
        }
        let image = fluxa_ui::gfx::ColorImage::from_rgba_unmultiplied(thumbnail.size, &thumbnail.rgba);
        let texture =
            context.load_texture(image, fluxa_ui::gfx::TextureOptions::LINEAR);
        self.frames.retain(|(at, _)| (at - slot).abs() >= 0.01);
        self.frames.push((slot, texture));
        if self.frames.len() > FRAMES_KEPT {
            let _ = self.frames.remove(0);
        }
        self.pending = None;
        None
    }

    pub(super) fn next(&mut self) -> Option<f64> {
        if let Some((slot, since)) = self.pending {
            if since.elapsed() < SLOT_PATIENCE {
                return None;
            }
            self.failed.push(slot);
            self.pending = None;
        }
        let slot = self.wanted.iter().copied().find(|slot| {
            let known = |at: &f64| (at - slot).abs() < 0.01;
            !self.frames.iter().any(|(at, _)| known(at)) && !self.failed.iter().any(known)
        })?;
        self.pending = Some((slot, Instant::now()));
        Some(slot)
    }
}
