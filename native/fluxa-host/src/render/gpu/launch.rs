use std::io::Cursor;

use image_webp::WebPDecoder;

const CLIP: &[u8] = include_bytes!("../../../assets/launch.webp");

#[derive(Default)]
pub(crate) struct LaunchClip {
    decoder: Option<WebPDecoder<Cursor<&'static [u8]>>>,
    texture: Option<egui::TextureHandle>,
    shown_until: f32,
    last: f32,
}

impl LaunchClip {
    pub(super) fn frame(
        &mut self,
        context: &egui::Context,
        elapsed: f32,
    ) -> Option<egui::TextureId> {
        if elapsed < self.last || self.texture.is_none() {
            self.decoder = WebPDecoder::new(Cursor::new(CLIP)).ok();
            self.shown_until = 0.0;
        }
        self.last = elapsed;
        if let Some(image) = self.advance(elapsed) {
            match &mut self.texture {
                Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                None => {
                    self.texture = Some(context.load_texture(
                        "fluxa-launch",
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
        }
        self.texture.as_ref().map(egui::TextureHandle::id)
    }

    fn advance(&mut self, elapsed: f32) -> Option<egui::ColorImage> {
        let decoder = self.decoder.as_mut()?;
        let mut pixels = vec![0; decoder.output_buffer_size()?];
        let mut moved = false;
        while self.shown_until <= elapsed {
            let Ok(millis) = decoder.read_frame(&mut pixels) else {
                break;
            };
            self.shown_until += millis as f32 / 1000.0;
            moved = true;
        }
        let (width, height) = decoder.dimensions();
        let size = [width as usize, height as usize];
        moved.then(|| {
            if decoder.has_alpha() {
                egui::ColorImage::from_rgba_premultiplied(size, &pixels)
            } else {
                egui::ColorImage::from_rgb(size, &pixels)
            }
        })
    }

    pub(super) fn release(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_clip_ends_on_the_finished_wordmark() {
        let mut clip = LaunchClip {
            decoder: WebPDecoder::new(Cursor::new(CLIP)).ok(),
            ..LaunchClip::default()
        };
        let image = clip.advance(10.0).expect("frames decode");
        assert_eq!(image.size, [602, 256]);
        assert!((clip.shown_until - 2.8).abs() < 0.001);
        assert!(image.pixels.iter().any(|pixel| pixel.r() > 240));
        assert_eq!(image.pixels[0], fluxa_geom::Color32::from_rgb(6, 6, 6));
    }
}
