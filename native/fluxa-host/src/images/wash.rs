use fluxa_ui::gfx::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};
use web_time::Instant;

pub(super) struct Wash {
    texture: TextureHandle,
    source: Option<String>,
    from: Vec<u8>,
    to: Vec<u8>,
    start: Instant,
    seconds: f32,
    settled: bool,
}

fn picture(pixels: &[u8]) -> ColorImage {
    ColorImage::from_rgba_premultiplied(fluxa_artwork::WASH_SIZE, pixels)
}

impl Wash {
    pub(super) fn new(context: &Context, source: Option<String>, pixels: Vec<u8>) -> Self {
        Self {
            texture: context.load_texture(picture(&pixels), TextureOptions::LINEAR),
            source,
            from: Vec::new(),
            to: pixels,
            start: Instant::now(),
            seconds: 0.0,
            settled: true,
        }
    }

    pub(super) fn id(&self) -> TextureId {
        self.texture.id()
    }

    pub(super) fn shows(&self, source: Option<&String>) -> bool {
        self.source.as_ref() == source
    }

    pub(super) fn turn(&mut self, source: Option<String>, pixels: Vec<u8>, seconds: f32) {
        self.from = self.mixed();
        self.to = pixels;
        self.source = source;
        self.start = Instant::now();
        self.seconds = seconds;
        self.settled = false;
    }

    fn progress(&self) -> f32 {
        if self.seconds <= 0.0 {
            return 1.0;
        }
        (self.start.elapsed().as_secs_f32() / self.seconds).min(1.0)
    }

    fn mixed(&self) -> Vec<u8> {
        let t = self.progress();
        if self.settled || t >= 1.0 {
            return self.to.clone();
        }
        let eased = t * t * (3.0 - 2.0 * t);
        self.from
            .iter()
            .zip(&self.to)
            .map(|(from, to)| {
                let (from, to) = (f32::from(*from), f32::from(*to));
                (from + (to - from) * eased).round() as u8
            })
            .collect()
    }

    pub(super) fn advance(&mut self, context: &Context) {
        if self.settled {
            return;
        }
        self.texture
            .set(picture(&self.mixed()), TextureOptions::LINEAR);
        self.settled = self.progress() >= 1.0;
        context.request_repaint();
    }
}
