use std::io::Cursor;

use image_webp::WebPDecoder;

const CLIP: &[u8] = include_bytes!("../../../assets/launch.webp");

struct Decoded {
    millis: u32,
    image: fluxa_ui::gfx::ColorImage,
}

#[cfg(not(target_arch = "wasm32"))]
type Frames = std::sync::mpsc::Receiver<Decoded>;
#[cfg(target_arch = "wasm32")]
type Frames = Box<dyn Iterator<Item = Decoded> + Send>;

#[derive(Default)]
pub(crate) struct LaunchClip {
    frames: Option<Frames>,
    texture: Option<fluxa_ui::gfx::TextureHandle>,
    shown_until: f32,
    last: f32,
}

fn clip() -> impl Iterator<Item = Decoded> {
    let mut decoder = WebPDecoder::new(Cursor::new(CLIP)).ok();
    std::iter::from_fn(move || {
        let decoder = decoder.as_mut()?;
        let mut pixels = vec![0; decoder.output_buffer_size()?];
        let millis = decoder.read_frame(&mut pixels).ok()?;
        let (width, height) = decoder.dimensions();
        let size = [width as usize, height as usize];
        let image = if decoder.has_alpha() {
            fluxa_ui::gfx::ColorImage::from_rgba_premultiplied(size, &pixels)
        } else {
            fluxa_ui::gfx::ColorImage::from_rgb(size, &pixels)
        };
        Some(Decoded { millis, image })
    })
    .fuse()
}

#[cfg(not(target_arch = "wasm32"))]
fn decode_ahead() -> Frames {
    let (sender, receiver) = std::sync::mpsc::sync_channel(4);
    std::thread::spawn(move || {
        for frame in clip() {
            if sender.send(frame).is_err() {
                break;
            }
        }
    });
    receiver
}

#[cfg(target_arch = "wasm32")]
fn decode_ahead() -> Frames {
    Box::new(clip())
}

#[cfg(not(target_arch = "wasm32"))]
fn ready(frames: &mut Frames) -> Option<Decoded> {
    frames.try_recv().ok()
}

#[cfg(target_arch = "wasm32")]
fn ready(frames: &mut Frames) -> Option<Decoded> {
    frames.next()
}

impl LaunchClip {
    pub(super) fn started() -> Self {
        Self {
            frames: Some(decode_ahead()),
            ..Self::default()
        }
    }

    pub(super) fn frame(
        &mut self,
        context: &fluxa_ui::gfx::Context,
        elapsed: f32,
    ) -> Option<fluxa_ui::gfx::TextureId> {
        if elapsed < self.last || self.frames.is_none() {
            self.frames = Some(decode_ahead());
            self.shown_until = 0.0;
        }
        self.last = elapsed;
        if let Some(image) = self.advance(elapsed) {
            match &mut self.texture {
                Some(texture) => texture.set(image, fluxa_ui::gfx::TextureOptions::LINEAR),
                None => {
                    self.texture =
                        Some(context.load_texture(image, fluxa_ui::gfx::TextureOptions::LINEAR));
                }
            }
        }
        self.texture.as_ref().map(fluxa_ui::gfx::TextureHandle::id)
    }

    fn advance(&mut self, elapsed: f32) -> Option<fluxa_ui::gfx::ColorImage> {
        let frames = self.frames.as_mut()?;
        let mut latest = None;
        while self.shown_until <= elapsed {
            let Some(frame) = ready(frames) else {
                break;
            };
            self.shown_until += frame.millis as f32 / 1000.0;
            latest = Some(frame.image);
        }
        latest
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
            frames: Some(decode_ahead()),
            ..LaunchClip::default()
        };
        let mut image = None;
        for _ in 0..500 {
            image = clip.advance(10.0).or(image);
            if (clip.shown_until - 2.8).abs() < 0.001 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let image = image.expect("frames decode");
        assert_eq!(image.size, [602, 256]);
        assert!((clip.shown_until - 2.8).abs() < 0.001);
        assert!(image.pixels.iter().any(|pixel| pixel[0] > 240));
        assert_eq!(image.pixels[0], [6, 6, 6, 255]);
    }
}
