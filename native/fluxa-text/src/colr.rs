use skrifa::color::{
    Brush, ColorPainter, ColorStop, CompositeMode, Extend, Transform as ColrTransform,
};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::types::BoundingBox;
use skrifa::{FontRef, GlyphId, MetadataProvider};
use tiny_skia::{
    BlendMode, Color, FillRule, GradientStop, LinearGradient, Mask, Paint, Path, PathBuilder,
    Pixmap, PixmapPaint, Point, RadialGradient, Rect, Shader, SpreadMode, SweepGradient, Transform,
};

const LARGEST_SIDE: f32 = 512.0;

pub(crate) struct Picture {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub data: Vec<u8>,
}

pub(crate) fn render(data: &[u8], index: u32, id: u32, px: u32) -> Option<Picture> {
    let font = FontRef::from_index(data, index).ok()?;
    let glyph = GlyphId::new(id);
    let color = font
        .color_glyphs()
        .get_with_format(glyph, skrifa::color::ColorGlyphFormat::ColrV1)?;
    let size = Size::new(px as f32);
    let bounds = color
        .bounding_box(LocationRef::default(), size)
        .unwrap_or_else(|| {
            let advance = font
                .glyph_metrics(size, LocationRef::default())
                .advance_width(glyph)
                .unwrap_or(px as f32);
            BoundingBox {
                x_min: 0.0,
                y_min: px as f32 * -0.25,
                x_max: advance,
                y_max: px as f32 * 0.95,
            }
        });
    let left = bounds.x_min.floor();
    let top = bounds.y_max.ceil();
    let width = bounds.x_max.ceil() - left;
    let height = top - bounds.y_min.floor();
    if !(1.0..=LARGEST_SIDE).contains(&width) || !(1.0..=LARGEST_SIDE).contains(&height) {
        return None;
    }
    let (width, height) = (width as u32, height as u32);
    let upem = font
        .metrics(Size::unscaled(), LocationRef::default())
        .units_per_em;
    let scale = px as f32 / f32::from(upem.max(1));
    let palette = font
        .color_palettes()
        .get(0)
        .map(|palette| {
            palette
                .colors()
                .iter()
                .map(|c| [c.red, c.green, c.blue, c.alpha])
                .collect()
        })
        .unwrap_or_default();
    let mut canvas = Canvas {
        font,
        palette,
        transforms: vec![Transform::from_row(scale, 0.0, 0.0, -scale, -left, top)],
        clips: Vec::new(),
        layers: vec![(Pixmap::new(width, height)?, BlendMode::SourceOver)],
    };
    color.paint(LocationRef::default(), &mut canvas).ok()?;
    let (pixmap, _) = canvas.layers.swap_remove(0);
    Some(Picture {
        width,
        height,
        left: left as i32,
        top: top as i32,
        data: pixmap.take(),
    })
}

struct Canvas<'a> {
    font: FontRef<'a>,
    palette: Vec<[u8; 4]>,
    transforms: Vec<Transform>,
    clips: Vec<Mask>,
    layers: Vec<(Pixmap, BlendMode)>,
}

impl Canvas<'_> {
    fn transform(&self) -> Transform {
        self.transforms.last().copied().unwrap_or_default()
    }

    fn color(&self, index: u16, alpha: f32) -> Color {
        let [r, g, b, a] = self
            .palette
            .get(usize::from(index))
            .copied()
            .unwrap_or([0, 0, 0, 255]);
        let alpha = (f32::from(a) * alpha.clamp(0.0, 1.0)).round() as u8;
        Color::from_rgba8(r, g, b, alpha)
    }

    fn stops(&self, stops: &[ColorStop]) -> Vec<GradientStop> {
        stops
            .iter()
            .map(|stop| GradientStop::new(stop.offset, self.color(stop.palette_index, stop.alpha)))
            .collect()
    }

    fn shader(&self, brush: Brush<'_>) -> Option<Shader<'static>> {
        let transform = self.transform();
        match brush {
            Brush::Solid {
                palette_index,
                alpha,
            } => Some(Shader::SolidColor(self.color(palette_index, alpha))),
            Brush::LinearGradient {
                p0,
                p1,
                color_stops,
                extend,
            } => LinearGradient::new(
                Point::from_xy(p0.x, p0.y),
                Point::from_xy(p1.x, p1.y),
                self.stops(color_stops),
                spread(extend),
                transform,
            ),
            Brush::RadialGradient {
                c0,
                r0,
                c1,
                r1,
                color_stops,
                extend,
            } => RadialGradient::new(
                Point::from_xy(c0.x, c0.y),
                r0.max(0.0),
                Point::from_xy(c1.x, c1.y),
                r1.max(0.0),
                self.stops(color_stops),
                spread(extend),
                transform,
            ),
            Brush::SweepGradient {
                c0,
                start_angle,
                end_angle,
                color_stops,
                extend,
            } => SweepGradient::new(
                Point::from_xy(c0.x, c0.y),
                start_angle,
                end_angle,
                self.stops(color_stops),
                spread(extend),
                transform.pre_concat(Transform::from_row(1.0, 0.0, 0.0, -1.0, 0.0, 2.0 * c0.y)),
            ),
        }
    }

    fn outline(&self, id: GlyphId) -> Option<Path> {
        let mut pen = Pen(PathBuilder::new());
        self.font
            .outline_glyphs()
            .get(id)?
            .draw(
                DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
                &mut pen,
            )
            .ok()?;
        pen.0.finish()
    }

    fn clip(&mut self, path: Option<Path>) {
        let transform = self.transform();
        let Some((layer, _)) = self.layers.first() else {
            return;
        };
        let (width, height) = (layer.width(), layer.height());
        let mask = match (self.clips.last(), path) {
            (Some(outer), Some(path)) => {
                let mut mask = outer.clone();
                mask.intersect_path(&path, FillRule::Winding, true, transform);
                Some(mask)
            }
            (None, Some(path)) => Mask::new(width, height).map(|mut mask| {
                mask.fill_path(&path, FillRule::Winding, true, transform);
                mask
            }),
            (_, None) => Mask::new(width, height),
        };
        if let Some(mask) = mask {
            self.clips.push(mask);
        }
    }
}

impl ColorPainter for Canvas<'_> {
    fn push_transform(&mut self, t: ColrTransform) {
        let next = self
            .transform()
            .pre_concat(Transform::from_row(t.xx, t.yx, t.xy, t.yy, t.dx, t.dy));
        self.transforms.push(next);
    }

    fn pop_transform(&mut self) {
        self.transforms.pop();
    }

    fn push_clip_glyph(&mut self, glyph_id: GlyphId) {
        let path = self.outline(glyph_id);
        self.clip(path);
    }

    fn push_clip_box(&mut self, clip_box: BoundingBox<f32>) {
        let path = Rect::from_ltrb(
            clip_box.x_min,
            clip_box.y_min,
            clip_box.x_max,
            clip_box.y_max,
        )
        .map(PathBuilder::from_rect);
        self.clip(path);
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn fill(&mut self, brush: Brush<'_>) {
        let Some(shader) = self.shader(brush) else {
            return;
        };
        let Some((layer, _)) = self.layers.last_mut() else {
            return;
        };
        let Some(area) = Rect::from_xywh(0.0, 0.0, layer.width() as f32, layer.height() as f32)
        else {
            return;
        };
        let paint = Paint {
            shader,
            ..Paint::default()
        };
        layer.fill_rect(area, &paint, Transform::identity(), self.clips.last());
    }

    fn push_layer(&mut self, mode: CompositeMode) {
        let Some((layer, _)) = self.layers.last() else {
            return;
        };
        if let Some(next) = Pixmap::new(layer.width(), layer.height()) {
            self.layers.push((next, blend(mode)));
        }
    }

    fn pop_layer(&mut self) {
        if self.layers.len() < 2 {
            return;
        }
        let Some((top, blend_mode)) = self.layers.pop() else {
            return;
        };
        let Some((below, _)) = self.layers.last_mut() else {
            return;
        };
        let paint = PixmapPaint {
            blend_mode,
            ..PixmapPaint::default()
        };
        below.draw_pixmap(0, 0, top.as_ref(), &paint, Transform::identity(), None);
    }
}

struct Pen(PathBuilder);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.quad_to(cx, cy, x, y);
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.0.cubic_to(ax, ay, bx, by, x, y);
    }

    fn close(&mut self) {
        self.0.close();
    }
}

fn spread(extend: Extend) -> SpreadMode {
    match extend {
        Extend::Repeat => SpreadMode::Repeat,
        Extend::Reflect => SpreadMode::Reflect,
        _ => SpreadMode::Pad,
    }
}

fn blend(mode: CompositeMode) -> BlendMode {
    match mode {
        CompositeMode::Clear => BlendMode::Clear,
        CompositeMode::Src => BlendMode::Source,
        CompositeMode::Dest => BlendMode::Destination,
        CompositeMode::DestOver => BlendMode::DestinationOver,
        CompositeMode::SrcIn => BlendMode::SourceIn,
        CompositeMode::DestIn => BlendMode::DestinationIn,
        CompositeMode::SrcOut => BlendMode::SourceOut,
        CompositeMode::DestOut => BlendMode::DestinationOut,
        CompositeMode::SrcAtop => BlendMode::SourceAtop,
        CompositeMode::DestAtop => BlendMode::DestinationAtop,
        CompositeMode::Xor => BlendMode::Xor,
        CompositeMode::Plus => BlendMode::Plus,
        CompositeMode::Screen => BlendMode::Screen,
        CompositeMode::Overlay => BlendMode::Overlay,
        CompositeMode::Darken => BlendMode::Darken,
        CompositeMode::Lighten => BlendMode::Lighten,
        CompositeMode::ColorDodge => BlendMode::ColorDodge,
        CompositeMode::ColorBurn => BlendMode::ColorBurn,
        CompositeMode::HardLight => BlendMode::HardLight,
        CompositeMode::SoftLight => BlendMode::SoftLight,
        CompositeMode::Difference => BlendMode::Difference,
        CompositeMode::Exclusion => BlendMode::Exclusion,
        CompositeMode::Multiply => BlendMode::Multiply,
        CompositeMode::HslHue => BlendMode::Hue,
        CompositeMode::HslSaturation => BlendMode::Saturation,
        CompositeMode::HslColor => BlendMode::Color,
        CompositeMode::HslLuminosity => BlendMode::Luminosity,
        _ => BlendMode::SourceOver,
    }
}
