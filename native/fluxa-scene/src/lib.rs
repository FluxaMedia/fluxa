use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use fluxa_text::{COLOR_SIDE, GlyphAtlas, MASK_SIDE, SUBPIXELS, Shaped};

mod damage;
mod textures;

pub use damage::{Damage, area};
pub use textures::{
    ColorImage, TextureHandle, TextureId, TextureManager, TextureOptions, TexturesDelta, Upload,
};

pub type NodeId = u64;
pub type TextureKey = u64;

pub const GLYPH_TEXTURE: TextureKey = u64::MAX >> 1;
pub const EXTERNAL: TextureKey = 1 << 63;

pub fn external(managed: bool, id: u64) -> TextureKey {
    EXTERNAL | (id << 1) | u64::from(!managed)
}

pub fn is_external(key: TextureKey) -> bool {
    key & EXTERNAL != 0
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn moved(self, scale: f32, [x, y]: [f32; 2]) -> Self {
        Self {
            x: self.x * scale + x,
            y: self.y * scale + y,
            w: self.w * scale,
            h: self.h * scale,
        }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    pub const TRANSPARENT: Self = Self([0; 4]);
    pub const WHITE: Self = Self([255; 4]);

    pub fn faded(self, opacity: f32) -> Self {
        let [r, g, b, a] = self.0;
        Self([r, g, b, (a as f32 * opacity.clamp(0.0, 1.0)).round() as u8])
    }

    fn premultiplied(self) -> [f32; 4] {
        let [r, g, b, a] = self.0.map(|c| c as f32 / 255.0);
        [r * a, g * a, b * a, a]
    }
}

pub const MAX_STOPS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    Solid(Rgba),
    Linear {
        stops: [(f32, Rgba); MAX_STOPS],
        dir: [f32; 2],
    },
    Swept {
        stops: [(f32, Rgba); MAX_STOPS],
        sweep: Sweep,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sweep {
    Ellipse,
    Circle,
    Conic(f32),
}

impl Fill {
    pub fn faded(self, opacity: f32) -> Self {
        match self {
            Self::Solid(color) => Self::Solid(color.faded(opacity)),
            Self::Linear { stops, dir } => Self::Linear {
                stops: stops.map(|(at, color)| (at, color.faded(opacity))),
                dir,
            },
            Self::Swept { stops, sweep } => Self::Swept {
                stops: stops.map(|(at, color)| (at, color.faded(opacity))),
                sweep,
            },
        }
    }

    pub const NONE: Self = Self::Solid(Rgba::TRANSPARENT);

    pub fn linear(stops: &[(f32, Rgba)], angle_degrees: f32) -> Self {
        let radians = angle_degrees.to_radians();
        Self::Linear {
            stops: Self::ramp_of(stops),
            dir: [radians.sin(), -radians.cos()],
        }
    }

    pub fn swept(stops: &[(f32, Rgba)], sweep: Sweep) -> Self {
        Self::Swept {
            stops: Self::ramp_of(stops),
            sweep,
        }
    }

    fn ramp_of(stops: &[(f32, Rgba)]) -> [(f32, Rgba); MAX_STOPS] {
        let count = stops.len().clamp(1, MAX_STOPS);
        let last = stops
            .get(count - 1)
            .map_or(Rgba::TRANSPARENT, |stop| stop.1);
        let mut picked = [(1.0, last); MAX_STOPS];
        let mut floor = 0.0f32;
        for (slot, stop) in picked.iter_mut().zip(&stops[..count.min(stops.len())]) {
            floor = stop.0.clamp(floor, 1.0);
            *slot = (floor, stop.1);
        }
        picked
    }

    pub fn sample(&self, t: f32) -> [f32; 4] {
        match *self {
            Self::Solid(color) => color.premultiplied(),
            Self::Linear { stops, .. } | Self::Swept { stops, .. } => {
                let mut segment = 0;
                for k in 0..MAX_STOPS - 1 {
                    if t >= stops[k + 1].0 {
                        segment = k + 1;
                    }
                }
                let segment = segment.min(MAX_STOPS - 2);
                let (from_at, from) = stops[segment];
                let (to_at, to) = stops[segment + 1];
                let f = ((t - from_at) / (to_at - from_at).max(0.00001)).clamp(0.0, 1.0);
                let from = from.premultiplied();
                let to = to.premultiplied();
                std::array::from_fn(|i| from[i] + (to[i] - from[i]) * f)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    pub matrix: [[f32; 4]; 3],
    pub alpha: f32,
}

impl Tone {
    pub const IDENTITY: Self = Self {
        matrix: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
        alpha: 1.0,
    };

    pub fn bits(self) -> ([[u32; 4]; 3], u32) {
        (
            self.matrix.map(|row| row.map(f32::to_bits)),
            self.alpha.to_bits(),
        )
    }

    pub fn then(self, next: Self) -> Self {
        let matrix = std::array::from_fn(|row| {
            std::array::from_fn(|column| {
                let mixed: f32 = (0..3)
                    .map(|k| next.matrix[row][k] * self.matrix[k][column])
                    .sum();
                if column == 3 {
                    mixed + next.matrix[row][3]
                } else {
                    mixed
                }
            })
        });
        Self {
            matrix,
            alpha: self.alpha * next.alpha,
        }
    }

    fn linear(rows: [[f32; 3]; 3], offset: f32) -> Self {
        Self {
            matrix: rows.map(|[r, g, b]| [r, g, b, offset]),
            alpha: 1.0,
        }
    }

    fn scaled(amount: f32, offset: f32) -> Self {
        Self::linear(
            [[amount, 0.0, 0.0], [0.0, amount, 0.0], [0.0, 0.0, amount]],
            offset,
        )
    }

    pub fn brightness(amount: f32) -> Self {
        Self::scaled(amount, 0.0)
    }

    pub fn contrast(amount: f32) -> Self {
        Self::scaled(amount, 0.5 - 0.5 * amount)
    }

    pub fn invert(amount: f32) -> Self {
        let amount = amount.clamp(0.0, 1.0);
        Self::scaled(1.0 - 2.0 * amount, amount)
    }

    pub fn opacity(amount: f32) -> Self {
        Self {
            alpha: amount.clamp(0.0, 1.0),
            ..Self::IDENTITY
        }
    }

    pub fn saturate(s: f32) -> Self {
        Self::linear(
            [
                [0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s],
                [0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s],
                [0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s],
            ],
            0.0,
        )
    }

    pub fn sepia(amount: f32) -> Self {
        let keep = 1.0 - amount.clamp(0.0, 1.0);
        let full = [
            [0.393, 0.769, 0.189],
            [0.349, 0.686, 0.168],
            [0.272, 0.534, 0.131],
        ];
        Self::linear(
            std::array::from_fn(|row| {
                std::array::from_fn(|column| {
                    let own = if row == column { 1.0 } else { 0.0 };
                    full[row][column] + (own - full[row][column]) * keep
                })
            }),
            0.0,
        )
    }

    pub fn hue_rotate(degrees: f32) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let mix = |base: f32, by_cos: f32, by_sin: f32| base + by_cos * cos + by_sin * sin;
        Self::linear(
            [
                [mix(0.213, 0.787, -0.213), mix(0.715, -0.715, -0.715), mix(0.072, -0.072, 0.928)],
                [mix(0.213, -0.213, 0.143), mix(0.715, 0.285, 0.140), mix(0.072, -0.072, -0.283)],
                [mix(0.213, -0.213, -0.787), mix(0.715, -0.715, 0.715), mix(0.072, 0.928, 0.072)],
            ],
            0.0,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub width: f32,
    pub color: Rgba,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture {
    pub texture: TextureKey,
    pub uv: Rect,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Primitive {
    Quad {
        rect: Rect,
        radii: [f32; 4],
        fill: Fill,
        border: Option<Border>,
        picture: Option<Picture>,
        backdrop: f32,
    },
    Shadow {
        rect: Rect,
        radius: f32,
        blur: f32,
        color: Rgba,
    },
    Ring {
        rect: Rect,
        radii: [f32; 4],
        widths: [f32; 4],
        sides: u8,
        dash: f32,
        color: Rgba,
    },
    Inset {
        rect: Rect,
        radii: [f32; 4],
        offset: [f32; 2],
        spread: f32,
        blur: f32,
        color: Rgba,
    },
    Text {
        origin: [f32; 2],
        shaped: Arc<Shaped>,
        color: Rgba,
        scale: f32,
    },
    Toned {
        tone: Tone,
        inner: Box<Primitive>,
    },
    Layered {
        effects: Arc<[Effect]>,
        inner: Box<Primitive>,
    },
    Turned {
        pivot: [f32; 2],
        angle: f32,
        inner: Box<Primitive>,
    },
    Hole {
        rect: Rect,
        radius: f32,
        plane: Arc<Plane>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plane {
    pub url: String,
    pub contain: bool,
    pub anchor: [f32; 2],
    pub video: bool,
}

impl Plane {
    pub fn video() -> Self {
        Self {
            url: String::new(),
            contain: false,
            anchor: [0.5, 0.5],
            video: true,
        }
    }
}

impl Primitive {
    pub fn faded(self, opacity: f32) -> Self {
        if opacity >= 1.0 {
            return self;
        }
        match self {
            Self::Quad {
                rect,
                radii,
                fill,
                border,
                picture,
                backdrop,
            } => Self::Quad {
                rect,
                radii,
                fill: fill.faded(opacity),
                border: border.map(|border| Border {
                    color: border.color.faded(opacity),
                    ..border
                }),
                picture,
                backdrop: backdrop * opacity.max(0.0),
            },
            Self::Shadow {
                rect,
                radius,
                blur,
                color,
            } => Self::Shadow {
                rect,
                radius,
                blur,
                color: color.faded(opacity),
            },
            Self::Ring {
                rect,
                radii,
                widths,
                sides,
                dash,
                color,
            } => Self::Ring {
                rect,
                radii,
                widths,
                sides,
                dash,
                color: color.faded(opacity),
            },
            Self::Inset {
                rect,
                radii,
                offset,
                spread,
                blur,
                color,
            } => Self::Inset {
                rect,
                radii,
                offset,
                spread,
                blur,
                color: color.faded(opacity),
            },
            Self::Text {
                origin,
                shaped,
                color,
                scale,
            } => Self::Text {
                origin,
                shaped,
                color: color.faded(opacity),
                scale,
            },
            Self::Toned { tone, inner } => Self::Toned {
                tone,
                inner: Box::new(inner.faded(opacity)),
            },
            Self::Layered { effects, inner } => Self::Layered {
                effects,
                inner: Box::new(inner.faded(opacity)),
            },
            Self::Turned {
                pivot,
                angle,
                inner,
            } => Self::Turned {
                pivot,
                angle,
                inner: Box::new(inner.faded(opacity)),
            },
            hole @ Self::Hole { .. } => hole,
        }
    }

    pub fn moved(&self, scale: f32, shift: [f32; 2]) -> Self {
        let mut moved = self.clone();
        moved.shift(scale, shift);
        moved
    }

    fn shift(&mut self, by: f32, shift: [f32; 2]) {
        let point = |at: &mut [f32; 2]| *at = [at[0] * by + shift[0], at[1] * by + shift[1]];
        match self {
            Self::Quad {
                rect,
                radii,
                border,
                ..
            } => {
                *rect = rect.moved(by, shift);
                *radii = radii.map(|radius| radius * by);
                if let Some(border) = border {
                    border.width *= by;
                }
            }
            Self::Shadow {
                rect, radius, blur, ..
            } => {
                *rect = rect.moved(by, shift);
                *radius *= by;
                *blur *= by;
            }
            Self::Ring {
                rect,
                radii,
                widths,
                dash,
                ..
            } => {
                *rect = rect.moved(by, shift);
                *radii = radii.map(|radius| radius * by);
                *widths = widths.map(|width| width * by);
                *dash *= by;
            }
            Self::Inset {
                rect,
                radii,
                offset,
                spread,
                blur,
                ..
            } => {
                *rect = rect.moved(by, shift);
                *radii = radii.map(|radius| radius * by);
                *offset = offset.map(|value| value * by);
                *spread *= by;
                *blur *= by;
            }
            Self::Text { origin, scale, .. } => {
                point(origin);
                *scale *= by;
            }
            Self::Toned { inner, .. } => inner.shift(by, shift),
            Self::Layered { effects, inner } => {
                if by != 1.0 {
                    *effects = effects.iter().map(|effect| effect.scaled(by)).collect();
                }
                inner.shift(by, shift);
            }
            Self::Turned { pivot, inner, .. } => {
                point(pivot);
                inner.shift(by, shift);
            }
            Self::Hole { rect, radius, .. } => {
                *rect = rect.moved(by, shift);
                *radius *= by;
            }
        }
    }

    pub fn turned(self, pivot: [f32; 2], angle: f32) -> Self {
        Self::Turned {
            pivot,
            angle,
            inner: Box::new(self),
        }
    }

    pub fn layers(&self) -> Option<&Arc<[Effect]>> {
        match self {
            Self::Layered { effects, .. } => Some(effects),
            Self::Turned { inner, .. } | Self::Toned { inner, .. } => inner.layers(),
            _ => None,
        }
    }

    pub fn unlayered(&self) -> &Primitive {
        match self {
            Self::Layered { inner, .. } => inner.unlayered(),
            other => other,
        }
    }

    fn texture(&self) -> TextureKey {
        match self {
            Self::Quad {
                picture: Some(picture),
                ..
            } => picture.texture,
            Self::Text { .. } => GLYPH_TEXTURE,
            Self::Turned { inner, .. }
            | Self::Toned { inner, .. }
            | Self::Layered { inner, .. } => inner.texture(),
            Self::Quad { .. }
            | Self::Shadow { .. }
            | Self::Ring { .. }
            | Self::Inset { .. }
            | Self::Hole { .. } => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rounded {
    pub rect: Rect,
    pub radii: [f32; 4],
}

pub const MAX_ROUNDED: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub layer: i32,
    pub clip: Rect,
    pub rounded: Option<Arc<[Rounded]>>,
    pub primitive: Primitive,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Instance {
    rect: [f32; 4],
    clip: [f32; 4],
    radii: [f32; 4],
    color: [f32; 4],
    border: [f32; 4],
    params: [f32; 4],
    uv: [f32; 4],
    angle: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Ramp {
    pub colors: [[f32; 4]; MAX_STOPS],
    pub stops: [[f32; 4]; 2],
    pub dir: [f32; 4],
    pub tone: [[f32; 4]; 3],
}

pub const RAMP_TEXELS: u32 = 14;

const RUN_GAP: u32 = 4;
const COVER_AREA: f32 = 160_000.0;

type Order = (i32, NodeId);

impl Instance {
    fn extent(&self) -> [f32; 4] {
        let [x, y, w, h] = self.rect;
        let (sin, cos) = if self.angle == 0.0 {
            (0.0, 1.0)
        } else {
            self.angle.sin_cos()
        };
        let wide = (w * cos).abs() + (h * sin).abs();
        let tall = (w * sin).abs() + (h * cos).abs();
        let reach = if self.params[1] == MODE_SHADOW {
            self.params[0] + 1.0
        } else {
            1.0
        };
        let left = x + (w - wide) * 0.5 - reach;
        let top = y + (h - tall) * 0.5 - reach;
        [left, top, left + wide + reach * 2.0, top + tall + reach * 2.0]
    }

    fn touches(&self, [x, y, w, h]: [u32; 4]) -> bool {
        let [left, top, right, bottom] = self.extent();
        let [clip_left, clip_top, clip_right, clip_bottom] = self.clip;
        left.max(clip_left) < (x + w) as f32
            && right.min(clip_right) > x as f32
            && top.max(clip_top) < (y + h) as f32
            && bottom.min(clip_bottom) > y as f32
    }

    pub fn solid(rect: [f32; 4], clip: [f32; 4], color: [f32; 4]) -> Self {
        Self {
            rect,
            clip,
            color,
            params: [0.0, MODE_FILL, 0.0, 0.0],
            ..Zeroable::zeroed()
        }
    }
}

const MODE_FILL: f32 = 0.0;
const MODE_PICTURE: f32 = 1.0;
const MODE_GLYPH: f32 = 2.0;
const MODE_BACKDROP: f32 = 3.0;
const MODE_SHADOW: f32 = 4.0;
const MODE_EMOJI: f32 = 5.0;
const MODE_RING: f32 = 6.0;
const MODE_INSET: f32 = 7.0;

struct Entry {
    node: Node,
    visible: bool,
    texture: TextureKey,
    built: Option<Built>,
    bounds: Option<Rect>,
    slot: Option<Slot>,
}

#[derive(Clone, Copy)]
struct Slot {
    start: u32,
    len: u32,
    ramp: Option<u32>,
    rounded: Option<u32>,
    backdrop: Option<Backdrop>,
    erase: bool,
    features: u32,
}

struct Built {
    instances: Vec<Instance>,
    ramp: Option<Ramp>,
    rounded: Option<Ramp>,
    pages: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Filter {
    Blur(f32),
    Shadow {
        offset: [f32; 2],
        blur: f32,
        color: Rgba,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effect {
    pub key: u64,
    pub filter: Filter,
}

impl Effect {
    pub fn scaled(self, by: f32) -> Self {
        let filter = match self.filter {
            Filter::Blur(blur) => Filter::Blur(blur * by),
            Filter::Shadow {
                offset,
                blur,
                color,
            } => Filter::Shadow {
                offset: offset.map(|side| side * by),
                blur: blur * by,
                color,
            },
        };
        Self { filter, ..self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backdrop {
    pub region: [f32; 4],
    pub radius: f32,
}

pub const GLYPHS: u32 = 1;
pub const IMAGES: u32 = 2;
pub const RAMPS_USED: u32 = 4;
pub const ROUNDED_CLIP: u32 = 8;
pub const SHADOWS: u32 = 16;
pub const SOFT_EDGES: u32 = 32;
pub const TURNED_QUADS: u32 = 64;

pub struct Batch {
    pub features: u32,
    pub texture: TextureKey,
    pub range: Range<u32>,
    pub backdrop: Option<Backdrop>,
    pub erase: bool,
    pub layers: Option<Arc<[Effect]>>,
    pub bounds: [f32; 4],
}

#[derive(Default)]
pub struct Scene {
    entries: BTreeMap<NodeId, Entry>,
    scale: f32,
    glass: bool,
    generation: u64,
    dirty: bool,
    damage: Damage,
    outside: Vec<Rect>,
    instances: Vec<Instance>,
    ramps: Vec<Ramp>,
    batches: Vec<Batch>,
    order: BTreeSet<(i32, NodeId)>,
    covers: Vec<(Order, [f32; 4])>,
    restructure: bool,
    pending: Range<u32>,
}

impl Scene {
    pub fn new() -> Self {
        Self {
            dirty: true,
            damage: Damage::everything(),
            glass: true,
            ..Self::default()
        }
    }

    pub fn set_glass(&mut self, glass: bool) {
        if self.glass != glass {
            self.glass = glass;
            for entry in self.entries.values_mut() {
                entry.built = None;
            }
            self.dirty = true;
            self.restructure = true;
        }
    }

    pub fn set(&mut self, id: NodeId, node: Node) {
        let texture = node.primitive.texture();
        match self.entries.get_mut(&id) {
            Some(entry) if entry.node == node => return,
            Some(entry) => {
                let repaint = entry.node.clip != node.clip
                    || entry.node.rounded != node.rounded
                    || entry.node.primitive != node.primitive;
                if entry.node.layer != node.layer {
                    self.order.remove(&(entry.node.layer, id));
                    self.order.insert((node.layer, id));
                    self.restructure = true;
                }
                if entry.texture != texture {
                    self.restructure = true;
                }
                entry.node = node;
                entry.texture = texture;
                if repaint {
                    entry.built = None;
                }
            }
            None => {
                self.order.insert((node.layer, id));
                self.restructure = true;
                self.entries.insert(
                    id,
                    Entry {
                        node,
                        visible: true,
                        texture,
                        built: None,
                        bounds: None,
                        slot: None,
                    },
                );
            }
        }
        self.dirty = true;
    }

    pub fn set_visible(&mut self, id: NodeId, visible: bool) {
        if let Some(entry) = self.entries.get_mut(&id)
            && entry.visible != visible
        {
            entry.visible = visible;
            entry.built = None;
            if let Some(bounds) = entry.bounds.take() {
                self.damage.add(bounds);
            }
            self.dirty = true;
            self.restructure = true;
        }
    }

    pub fn remove(&mut self, id: NodeId) {
        if let Some(entry) = self.entries.remove(&id) {
            if let Some(bounds) = entry.bounds {
                self.damage.add(bounds);
            }
            self.order.remove(&(entry.node.layer, id));
            self.dirty = true;
            self.restructure = true;
        }
    }

    pub fn clear(&mut self) {
        self.dirty |= !self.entries.is_empty();
        self.restructure |= !self.entries.is_empty();
        self.damage.add_all();
        self.entries.clear();
        self.order.clear();
    }

    pub fn invalidate(&mut self, logical: Rect) {
        self.outside.push(logical);
    }

    pub fn invalidate_texture(&mut self, key: TextureKey) {
        for entry in self.entries.values() {
            if entry.texture == key
                && let Some(bounds) = entry.bounds
            {
                self.damage.add(bounds);
            }
        }
    }

    pub fn invalidate_all(&mut self) {
        self.damage.add_all();
    }

    pub fn take_damage(&mut self) -> Damage {
        std::mem::take(&mut self.damage)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn holes(&self) -> impl Iterator<Item = (Rect, f32, Rect, &Plane)> {
        let mut holes: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.visible)
            .filter_map(|(id, entry)| match entry.node.primitive.unlayered() {
                Primitive::Hole {
                    rect,
                    radius,
                    plane,
                } => Some(((entry.node.layer, *id), (*rect, *radius, entry.node.clip, &**plane))),
                _ => None,
            })
            .collect();
        holes.sort_by_key(|(order, _)| *order);
        holes.into_iter().map(|(_, hole)| hole)
    }

    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }

    pub fn take_upload(&mut self) -> Range<u32> {
        std::mem::take(&mut self.pending)
    }

    pub fn ramps(&self) -> &[Ramp] {
        &self.ramps
    }

    pub fn batches(&self) -> &[Batch] {
        &self.batches
    }

    pub fn runs(&self, range: Range<u32>, scissor: [u32; 4]) -> Vec<Range<u32>> {
        let mut runs: Vec<Range<u32>> = Vec::new();
        for at in range {
            if !self.instances[at as usize].touches(scissor) {
                continue;
            }
            match runs.last_mut() {
                Some(last) if at - last.end <= RUN_GAP => last.end = at + 1,
                _ => runs.push(at..at + 1),
            }
        }
        runs
    }

    pub fn prepare(&mut self, scale: f32, atlas: &mut GlyphAtlas) -> bool {
        if self.scale != scale {
            self.scale = scale;
            for entry in self.entries.values_mut() {
                entry.built = None;
            }
            self.damage.add_all();
            self.dirty = true;
            self.restructure = true;
        }
        for rect in std::mem::take(&mut self.outside) {
            self.damage.add(Rect::new(
                rect.x * scale,
                rect.y * scale,
                rect.w * scale,
                rect.h * scale,
            ));
        }
        if !self.dirty && self.generation == atlas.generation() {
            return false;
        }
        atlas.begin_frame();
        for built in self.entries.values().filter_map(|entry| entry.built.as_ref()) {
            atlas.touch(built.pages);
        }
        let mut rebuilt: Vec<NodeId> = Vec::new();
        loop {
            let generation = atlas.generation();
            if self.generation != generation {
                self.generation = generation;
                for entry in self.entries.values_mut() {
                    entry.built = None;
                }
                self.damage.add_all();
            }
            for (id, entry) in &mut self.entries {
                if entry.visible && entry.built.is_none() {
                    rebuilt.push(*id);
                    let built = build(&entry.node, scale, self.glass, atlas);
                    entry.built = Some(built);
                }
            }
            if atlas.generation() == generation {
                break;
            }
        }
        rebuilt.sort_unstable();
        rebuilt.dedup();
        let covers = self.covering();
        let moved = covers != self.covers;
        self.covers = covers;
        for (id, entry) in &mut self.entries {
            let fresh = rebuilt.binary_search(id).is_ok();
            let Some(built) = entry.built.as_ref().filter(|_| fresh || moved && entry.visible) else {
                continue;
            };
            let bounds = bounds_of(&uncovered(
                &built.instances,
                (entry.node.layer, *id),
                &self.covers,
            ));
            if entry.bounds != bounds {
                if let Some(old) = entry.bounds {
                    self.damage.add(old);
                }
                entry.bounds = bounds;
            } else if !fresh {
                continue;
            }
            if let Some(new) = bounds {
                self.damage.add(new);
            }
        }
        self.restructure = self.restructure || moved;
        self.restructure = self.restructure || !rebuilt.into_iter().all(|id| self.patch(id));
        if self.restructure {
            self.assemble();
            self.restructure = false;
        }
        self.dirty = false;
        true
    }

    fn covering(&self) -> Vec<(Order, [f32; 4])> {
        let frosted = self.entries.values().any(|entry| {
            entry.visible
                && (backdrop(&entry.node, self.glass, self.scale).is_some()
                    || entry.node.primitive.layers().is_some())
        });
        if frosted {
            return Vec::new();
        }
        self.order
            .iter()
            .filter_map(|&key| {
                let entry = self.entries.get(&key.1).filter(|entry| entry.visible)?;
                Some((key, cover_of(entry.built.as_ref()?)?))
            })
            .collect()
    }

    fn patch(&mut self, id: NodeId) -> bool {
        let Some(entry) = self.entries.get(&id) else {
            return false;
        };
        let (Some(slot), Some(built)) = (entry.slot, entry.built.as_ref()) else {
            return false;
        };
        if built.instances.len() != slot.len as usize
            || built.ramp.is_some() != slot.ramp.is_some()
            || features_of(built) != slot.features
            || built.rounded != slot.rounded.map(|at| self.ramps[at as usize])
            || backdrop(&entry.node, self.glass, self.scale) != slot.backdrop
            || matches!(entry.node.primitive.unlayered(), Primitive::Hole { .. }) != slot.erase
            || entry.node.primitive.layers().is_some()
        {
            return false;
        }
        if slot.len == 0 {
            return true;
        }
        let range = slot.start..slot.start + slot.len;
        self.instances[range.start as usize..range.end as usize].copy_from_slice(&uncovered(
            &built.instances,
            (entry.node.layer, id),
            &self.covers,
        ));
        if let Some(at) = slot.rounded {
            for instance in &mut self.instances[range.start as usize..range.end as usize] {
                instance.params[3] = (at + 1) as f32;
            }
        }
        if let (Some(at), Some(ramp)) = (slot.ramp, built.ramp) {
            self.ramps[at as usize] = ramp;
            self.instances[range.end as usize - 1].params[2] = (at + 1) as f32;
        }
        self.pending = if self.pending.is_empty() {
            range
        } else {
            self.pending.start.min(range.start)..self.pending.end.max(range.end)
        };
        true
    }

    fn damage_reordered(&mut self) {
        let drawn: Vec<(u32, Rect)> = self
            .order
            .iter()
            .filter_map(|(_, id)| {
                let entry = self.entries.get(id).filter(|entry| entry.visible)?;
                let slot = entry.slot.filter(|slot| slot.len > 0)?;
                Some((slot.start, entry.bounds?))
            })
            .collect();
        if drawn.is_sorted_by_key(|(start, _)| *start) {
            return;
        }
        let mut tails: Vec<usize> = Vec::new();
        let mut before = vec![None; drawn.len()];
        for (index, (start, _)) in drawn.iter().enumerate() {
            let at = tails.partition_point(|&tail| drawn[tail].0 < *start);
            before[index] = at.checked_sub(1).map(|previous| tails[previous]);
            match tails.get_mut(at) {
                Some(tail) => *tail = index,
                None => tails.push(index),
            }
        }
        let mut kept = vec![false; drawn.len()];
        let mut next = tails.last().copied();
        while let Some(index) = next {
            kept[index] = true;
            next = before[index];
        }
        for ((_, bounds), kept) in drawn.iter().zip(kept) {
            if !kept {
                self.damage.add(*bounds);
            }
        }
    }

    fn assemble(&mut self) {
        self.damage_reordered();
        self.instances.clear();
        self.ramps.clear();
        self.batches.clear();
        let mut rounded_row: Option<usize> = None;
        for &(layer, ref id) in &self.order {
            let Some(entry) = self.entries.get_mut(id) else {
                continue;
            };
            entry.slot = None;
            let Some(built) = entry.built.as_ref().filter(|_| entry.visible) else {
                continue;
            };
            let start = self.instances.len() as u32;
            self.instances.extend_from_slice(&uncovered(
                &built.instances,
                (layer, *id),
                &self.covers,
            ));
            let mut row_at = None;
            if let Some(rounded) = built.rounded {
                if rounded_row.is_none_or(|row| self.ramps[row] != rounded) {
                    rounded_row = Some(self.ramps.len());
                    self.ramps.push(rounded);
                }
                row_at = rounded_row.map(|row| row as u32);
                let row = row_at.map_or(0.0, |row| (row + 1) as f32);
                for instance in &mut self.instances[start as usize..] {
                    instance.params[3] = row;
                }
            }
            let mut ramp = None;
            if let Some(colors) = built.ramp
                && let Some(instance) = self.instances[start as usize..].last_mut()
            {
                ramp = Some(self.ramps.len() as u32);
                self.ramps.push(colors);
                instance.params[2] = self.ramps.len() as f32;
            }
            let end = self.instances.len() as u32;
            let backdrop = backdrop(&entry.node, self.glass, self.scale);
            let erase = matches!(entry.node.primitive.unlayered(), Primitive::Hole { .. });
            let layers: Option<Arc<[Effect]>> = entry
                .node
                .primitive
                .layers()
                .map(|effects| effects.iter().map(|effect| effect.scaled(self.scale)).collect());
            let bounds = match layers {
                Some(_) => visible_extent(&self.instances[start as usize..]),
                None => [0.0; 4],
            };
            let features = features_of(built);
            entry.slot = Some(Slot {
                features,
                start,
                len: end - start,
                ramp,
                rounded: row_at,
                backdrop,
                erase,
            });
            if start == end {
                continue;
            }
            match self.batches.last_mut() {
                Some(last)
                    if backdrop.is_none()
                        && last.backdrop.is_none()
                        && last.texture == entry.texture
                        && last.features == features
                        && last.erase == erase
                        && last.layers == layers =>
                {
                    last.range.end = end;
                    last.bounds = joined(last.bounds, bounds);
                }
                _ => self.batches.push(Batch {
                    features,
                    texture: entry.texture,
                    range: start..end,
                    backdrop,
                    erase,
                    layers,
                    bounds,
                }),
            }
        }
        self.pending = 0..self.instances.len() as u32;
    }
}

fn backdrop(node: &Node, glass: bool, scale: f32) -> Option<Backdrop> {
    let Primitive::Quad {
        rect,
        picture: None,
        backdrop,
        ..
    } = node.primitive.unlayered()
    else {
        return None;
    };
    if !glass || *backdrop <= 0.0 {
        return None;
    }
    let x0 = rect.x.max(node.clip.x) * scale;
    let y0 = rect.y.max(node.clip.y) * scale;
    let x1 = rect.right().min(node.clip.right()) * scale;
    let y1 = rect.bottom().min(node.clip.bottom()) * scale;
    (x1 > x0 && y1 > y0).then_some(Backdrop {
        region: [x0, y0, x1, y1],
        radius: backdrop * scale,
    })
}

pub fn joined(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    if a[2] <= a[0] || a[3] <= a[1] {
        return b;
    }
    if b[2] <= b[0] || b[3] <= b[1] {
        return a;
    }
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn visible_extent(instances: &[Instance]) -> [f32; 4] {
    instances.iter().fold([0.0; 4], |bounds, instance| {
        let [x0, y0, x1, y1] = instance.extent();
        let [left, top, right, bottom] = instance.clip;
        joined(
            bounds,
            [x0.max(left), y0.max(top), x1.min(right), y1.min(bottom)],
        )
    })
}

fn features_of(built: &Built) -> u32 {
    let mut features = 0;
    if built.ramp.is_some() {
        features |= RAMPS_USED;
    }
    if built.rounded.is_some() {
        features |= ROUNDED_CLIP;
    }
    for instance in &built.instances {
        let mode = instance.params[1];
        if mode == MODE_GLYPH || mode == MODE_EMOJI {
            features |= GLYPHS;
        } else if mode == MODE_PICTURE || mode == MODE_BACKDROP {
            features |= IMAGES;
        } else if mode == MODE_SHADOW {
            features |= SHADOWS;
        } else if mode == MODE_INSET {
            features |= SHADOWS | SOFT_EDGES;
        } else if mode == MODE_RING {
            features |= SOFT_EDGES;
        }
        if instance.angle != 0.0 {
            features |= TURNED_QUADS | SOFT_EDGES;
        }
        if mode == MODE_SHADOW
            || instance.params[0] > 0.0
            || instance.radii != [0.0; 4]
            || instance.rect.iter().any(|edge| edge.fract() != 0.0)
        {
            features |= SOFT_EDGES;
        }
    }
    features
}

fn cover_of(built: &Built) -> Option<[f32; 4]> {
    let [quad] = built.instances.as_slice() else {
        return None;
    };
    let opaque = quad.params[1] == MODE_FILL
        && quad.params[0] == 0.0
        && quad.color[3] >= 1.0
        && quad.radii == [0.0; 4]
        && quad.angle == 0.0;
    if !opaque || built.ramp.is_some() || built.rounded.is_some() {
        return None;
    }
    let [x, y, w, h] = quad.rect;
    let left = x.max(quad.clip[0]).ceil();
    let top = y.max(quad.clip[1]).ceil();
    let right = (x + w).min(quad.clip[2]).floor();
    let bottom = (y + h).min(quad.clip[3]).floor();
    ((right - left).max(0.0) * (bottom - top).max(0.0) >= COVER_AREA)
        .then_some([left, top, right, bottom])
}

fn uncovered<'a>(
    instances: &'a [Instance],
    key: Order,
    covers: &[(Order, [f32; 4])],
) -> std::borrow::Cow<'a, [Instance]> {
    let mut above = covers
        .iter()
        .filter(|(over, [left, top, right, bottom])| {
            *over > key
                && instances.iter().any(|instance| {
                    let [x0, y0, x1, y1] = instance.extent();
                    x0 < *right && x1 > *left && y0 < *bottom && y1 > *top
                })
        })
        .peekable();
    if above.peek().is_none() {
        return instances.into();
    }
    let mut out = instances.to_vec();
    for (_, [left, top, right, bottom]) in above {
        for instance in &mut out {
            let [x0, y0, x1, y1] = instance.extent();
            let clip = &mut instance.clip;
            let (x0, y0) = (x0.max(clip[0]), y0.max(clip[1]));
            let (x1, y1) = (x1.min(clip[2]), y1.min(clip[3]));
            let wide = *left <= x0 && *right >= x1;
            let tall = *top <= y0 && *bottom >= y1;
            if wide && tall {
                clip[2] = clip[0];
                clip[3] = clip[1];
            } else if wide && *top <= y0 && *bottom > y0 {
                clip[1] = *bottom;
            } else if wide && *bottom >= y1 && *top < y1 {
                clip[3] = *top;
            } else if tall && *left <= x0 && *right > x0 {
                clip[0] = *right;
            } else if tall && *right >= x1 && *left < x1 {
                clip[2] = *left;
            }
        }
    }
    out.into()
}

fn bounds_of(instances: &[Instance]) -> Option<Rect> {
    instances
        .iter()
        .filter_map(|instance| {
            let [x0, y0, x1, y1] = instance.extent();
            let [left, top, right, bottom] = instance.clip;
            damage::intersect(
                Rect::new(x0, y0, x1 - x0, y1 - y0),
                Rect::new(left, top, right - left, bottom - top),
            )
        })
        .reduce(|a, b| damage::merge(Some(a), b))
}

fn physical(rect: Rect, scale: f32) -> [f32; 4] {
    [
        rect.x * scale,
        rect.y * scale,
        rect.w * scale,
        rect.h * scale,
    ]
}

fn rounded_row(shapes: &[Rounded], scale: f32) -> Ramp {
    let mut row = Ramp::zeroed();
    let shapes = &shapes[shapes.len().saturating_sub(MAX_ROUNDED)..];
    for (slot, shape) in shapes.iter().enumerate() {
        row.colors[slot * 2] = physical(shape.rect, scale);
        row.colors[slot * 2 + 1] = shape.radii.map(|radius| radius * scale);
    }
    row.stops[0][0] = shapes.len() as f32;
    row
}

fn painted(ramp: &Ramp, [x, y, w, h]: [f32; 4], clip: [f32; 4]) -> [f32; 4] {
    let at = |stop: usize| ramp.stops[stop / 4][stop % 4];
    let clear = |stop: &usize| ramp.colors[*stop][3] <= 0.0;
    let leading = (0..MAX_STOPS).take_while(clear).count();
    if leading == MAX_STOPS {
        return [clip[0], clip[1], clip[0], clip[1]];
    }
    let trailing = (0..MAX_STOPS).rev().take_while(clear).count();
    let from = if leading > 0 { at(leading - 1) } else { 0.0 };
    let to = if trailing > 0 { at(MAX_STOPS - trailing) } else { 1.0 };
    let [dx, dy, kind, _] = ramp.dir;
    if kind != 0.0 {
        return clip;
    }
    let (axis, start, length) = if dx.abs() < 1e-4 {
        (dy, y, h)
    } else if dy.abs() < 1e-4 {
        (dx, x, w)
    } else {
        return clip;
    };
    let (from, to) = if axis > 0.0 { (from, to) } else { (1.0 - to, 1.0 - from) };
    let low = if from > 0.0 { (start + from * length).floor() } else { f32::MIN };
    let high = if to < 1.0 { (start + to * length).ceil() } else { f32::MAX };
    let mut out = clip;
    let across = usize::from(dx.abs() < 1e-4);
    out[across] = out[across].max(low);
    out[across + 2] = out[across + 2].min(high).max(out[across]);
    out
}

fn build(node: &Node, scale: f32, glass: bool, atlas: &mut GlyphAtlas) -> Built {
    let clip = [
        node.clip.x * scale,
        node.clip.y * scale,
        node.clip.right() * scale,
        node.clip.bottom() * scale,
    ];
    let rounded = node.rounded.as_deref().map(|shapes| rounded_row(shapes, scale));
    let mut built = build_primitive(&node.primitive, clip, rounded, scale, glass, atlas);
    if let Primitive::Quad { border: None, radii: [0.0, 0.0, 0.0, 0.0], .. } = node.primitive.unlayered() {
        for quad in &mut built.instances {
            quad.rect = whole_pixels(quad.rect);
        }
    }
    built
}

fn whole_pixels([x, y, w, h]: [f32; 4]) -> [f32; 4] {
    let span = |start: f32, length: f32| {
        let from = start.round();
        let least = if length > 0.0 { 1.0 } else { 0.0 };
        (from, ((start + length).round() - from).max(least))
    };
    let (left, width) = span(x, w);
    let (top, height) = span(y, h);
    [left, top, width, height]
}

fn build_primitive(
    primitive: &Primitive,
    clip: [f32; 4],
    rounded: Option<Ramp>,
    scale: f32,
    glass: bool,
    atlas: &mut GlyphAtlas,
) -> Built {
    match primitive {
        Primitive::Layered { inner, .. } => {
            build_primitive(inner, clip, rounded, scale, glass, atlas)
        }
        Primitive::Toned { tone, inner } => {
            let mut built = build_primitive(inner, clip, rounded, scale, glass, atlas);
            let row = built.rounded.get_or_insert_with(Ramp::zeroed);
            row.stops[0][1] = 1.0;
            row.stops[0][2] = tone.alpha;
            row.tone = tone.matrix;
            built
        }
        Primitive::Turned {
            pivot,
            angle,
            inner,
        } => {
            let mut built = build_primitive(inner, clip, rounded, scale, glass, atlas);
            let (sin, cos) = angle.sin_cos();
            for instance in &mut built.instances {
                let [x, y, w, h] = instance.rect;
                let dx = x + w * 0.5 - pivot[0] * scale;
                let dy = y + h * 0.5 - pivot[1] * scale;
                instance.rect[0] = pivot[0] * scale + dx * cos - dy * sin - w * 0.5;
                instance.rect[1] = pivot[1] * scale + dx * sin + dy * cos - h * 0.5;
                instance.angle += angle;
            }
            built
        }
        Primitive::Quad {
            rect,
            radii,
            fill,
            border,
            picture,
            backdrop,
        } => {
            let (color, ramp) = match *fill {
                Fill::Solid(color) => (color.premultiplied(), None),
                Fill::Linear { stops, dir } => {
                    let mut ramp = Ramp {
                        colors: stops.map(|(_, color)| color.premultiplied()),
                        stops: [[1.0; 4]; 2],
                        dir: [dir[0], dir[1], 0.0, 0.0],
                        tone: [[0.0; 4]; 3],
                    };
                    for (slot, (at, _)) in stops.iter().enumerate() {
                        ramp.stops[slot / 4][slot % 4] = *at;
                    }
                    ([0.0; 4], Some(ramp))
                }
                Fill::Swept { stops, sweep } => {
                    let (kind, from) = match sweep {
                        Sweep::Ellipse => (1.0, 0.0),
                        Sweep::Circle => (2.0, 0.0),
                        Sweep::Conic(from) => (3.0, from.to_radians()),
                    };
                    let mut ramp = Ramp {
                        colors: stops.map(|(_, color)| color.premultiplied()),
                        stops: [[1.0; 4]; 2],
                        dir: [0.0, 0.0, kind, from],
                        tone: [[0.0; 4]; 3],
                    };
                    for (slot, (at, _)) in stops.iter().enumerate() {
                        ramp.stops[slot / 4][slot % 4] = *at;
                    }
                    ([0.0; 4], Some(ramp))
                }
            };
            let frosted = glass && *backdrop > 0.0 && picture.is_none();
            let (mode, uv) = match picture {
                _ if frosted => (MODE_BACKDROP, [0.0; 4]),
                Some(picture) => (
                    MODE_PICTURE,
                    [
                        picture.uv.x,
                        picture.uv.y,
                        picture.uv.right(),
                        picture.uv.bottom(),
                    ],
                ),
                None => (MODE_FILL, [0.0; 4]),
            };
            let clip = match (&ramp, mode != MODE_BACKDROP && border.is_none()) {
                (Some(ramp), true) => painted(ramp, physical(*rect, scale), clip),
                _ => clip,
            };
            Built {
                instances: vec![Instance {
                    rect: physical(*rect, scale),
                    clip,
                    radii: radii.map(|r| r * scale),
                    color,
                    border: border.map_or([0.0; 4], |b| b.color.premultiplied()),
                    params: [border.map_or(0.0, |b| b.width * scale), mode, 0.0, 0.0],
                    uv,
                    angle: 0.0,
                }],
                ramp,
                rounded,
                pages: 0,
            }
        }
        Primitive::Hole {
            rect,
            radius,
            plane,
        } => {
            let instances = (!plane.contain)
                .then(|| Instance {
                    radii: [radius * scale; 4],
                    ..Instance::solid(physical(*rect, scale), clip, [0.0, 0.0, 0.0, 1.0])
                })
                .into_iter()
                .collect();
            Built {
                instances,
                ramp: None,
                rounded,
                pages: 0,
            }
        }
        Primitive::Shadow {
            rect,
            radius,
            blur,
            color,
        } => Built {
            instances: vec![Instance {
                rect: physical(*rect, scale),
                clip,
                radii: [radius * scale; 4],
                color: color.premultiplied(),
                border: [0.0; 4],
                params: [blur * scale, MODE_SHADOW, 0.0, 0.0],
                uv: [0.0; 4],
                angle: 0.0,
            }],
            ramp: None,
            rounded,
            pages: 0,
        },
        Primitive::Ring {
            rect,
            radii,
            widths,
            sides,
            dash,
            color,
        } => Built {
            instances: vec![Instance {
                rect: physical(*rect, scale),
                clip,
                radii: radii.map(|r| r * scale),
                color: color.premultiplied(),
                border: [dash * scale, 0.0, 0.0, 0.0],
                params: [f32::from(*sides), MODE_RING, 0.0, 0.0],
                uv: widths.map(|width| width * scale),
                angle: 0.0,
            }],
            ramp: None,
            rounded,
            pages: 0,
        },
        Primitive::Inset {
            rect,
            radii,
            offset,
            spread,
            blur,
            color,
        } => Built {
            instances: vec![Instance {
                rect: physical(*rect, scale),
                clip,
                radii: radii.map(|r| r * scale),
                color: color.premultiplied(),
                border: [0.0; 4],
                params: [0.0, MODE_INSET, 0.0, 0.0],
                uv: [offset[0], offset[1], *spread, *blur].map(|value| value * scale),
                angle: 0.0,
            }],
            ramp: None,
            rounded,
            pages: 0,
        },
        Primitive::Text {
            origin,
            shaped,
            color,
            scale: grown,
        } => {
            let color = color.premultiplied();
            let resting = *grown == 1.0;
            let mut pages = 0;
            let instances = shaped
                .glyphs
                .iter()
                .filter_map(|glyph| {
                    let (slot, x, y, stretch) = if resting {
                        let steps = ((origin[0] + glyph.x) * scale * SUBPIXELS as f32).round() as i32;
                        let slot = atlas.slot(glyph, scale, steps.rem_euclid(SUBPIXELS as i32) as u32)?;
                        let x = (steps.div_euclid(SUBPIXELS as i32) + slot.left) as f32;
                        let y = ((origin[1] + glyph.y) * scale).round() - slot.top as f32;
                        (slot, x, y, 1.0)
                    } else {
                        let wanted = (glyph.size * scale).round().max(1.0) * grown;
                        let stretch = wanted / (glyph.size * scale * grown).round().max(1.0);
                        let slot = atlas.slot(glyph, scale * grown, 0)?;
                        let x = (origin[0] + glyph.x * grown) * scale + slot.left as f32 * stretch;
                        let y = (origin[1] + glyph.y * grown) * scale - slot.top as f32 * stretch;
                        (slot, x, y, stretch)
                    };
                    pages |= 1 << slot.page;
                    let side = if slot.color { COLOR_SIDE } else { MASK_SIDE } as f32;
                    Some(Instance {
                        rect: [x, y, slot.width as f32 * stretch, slot.height as f32 * stretch],
                        clip,
                        radii: [0.0; 4],
                        color,
                        border: [0.0; 4],
                        params: [0.0, if slot.color { MODE_EMOJI } else { MODE_GLYPH }, 0.0, 0.0],
                        uv: [
                            slot.x as f32 / side,
                            slot.y as f32 / side,
                            (slot.x + slot.width) as f32 / side,
                            (slot.y + slot.height) as f32 / side,
                        ],
                        angle: 0.0,
                    })
                })
                .collect();
            Built {
                instances,
                ramp: None,
                rounded,
                pages,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray(level: u8) -> Rgba {
        Rgba([level, level, level, 255])
    }

    #[test]
    fn eight_stops_are_kept_as_given() {
        let input: Vec<_> = (0..8).map(|i| (i as f32 / 7.0, gray(i * 30))).collect();
        let Fill::Linear { stops, .. } = Fill::linear(&input, 180.0) else {
            panic!("expected a linear fill");
        };
        assert_eq!(stops.to_vec(), input);
    }

    #[test]
    fn positions_are_sorted_and_clamped() {
        let input = [
            (-0.5, gray(0)),
            (0.6, gray(10)),
            (0.4, gray(20)),
            (2.0, gray(30)),
        ];
        let Fill::Linear { stops, .. } = Fill::linear(&input, 90.0) else {
            panic!("expected a linear fill");
        };
        let at: Vec<f32> = stops.iter().map(|stop| stop.0).collect();
        assert_eq!(at, [0.0, 0.6, 0.6, 1.0, 1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn sample_hits_interior_stops() {
        let input: Vec<_> = (0..8).map(|i| (i as f32 / 7.0, gray(i * 30))).collect();
        let fill = Fill::linear(&input, 180.0);
        let got = fill.sample(3.0 / 7.0);
        assert!((got[0] - 90.0 / 255.0).abs() < 1e-4);
        let mid = fill.sample(0.5 * (3.0 / 7.0 + 4.0 / 7.0));
        assert!((mid[0] - 105.0 / 255.0).abs() < 1e-4);
    }

    fn quad(x: f32, color: u8) -> Node {
        Node {
            layer: 0,
            clip: Rect::new(0.0, 0.0, 200.0, 100.0),
            rounded: None,
            primitive: Primitive::Quad {
                rect: Rect::new(x, 10.0, 20.0, 20.0),
                radii: [0.0; 4],
                fill: Fill::Solid(Rgba([color, 0, 0, 255])),
                border: None,
                picture: None,
                backdrop: 0.0,
            },
        }
    }

    fn frosted(radius: f32) -> Node {
        Node {
            layer: 1,
            clip: Rect::new(0.0, 0.0, 200.0, 200.0),
            rounded: None,
            primitive: Primitive::Quad {
                rect: Rect::new(10.0, 10.0, 100.0, 50.0),
                radii: [8.0; 4],
                fill: Fill::Solid(Rgba([0, 0, 0, 90])),
                border: None,
                picture: None,
                backdrop: radius,
            },
        }
    }

    fn settled() -> (Scene, GlyphAtlas) {
        let mut scene = Scene::new();
        let mut atlas = GlyphAtlas::new();
        scene.set(1, quad(0.0, 1));
        scene.set(2, quad(100.0, 1));
        scene.prepare(1.0, &mut atlas);
        assert!(scene.take_damage().is_full());
        (scene, atlas)
    }

    fn panel(rect: Rect) -> Node {
        Node {
            layer: 1,
            clip: Rect::new(0.0, 0.0, 1000.0, 1000.0),
            rounded: None,
            primitive: Primitive::Quad {
                rect,
                radii: [0.0; 4],
                fill: Fill::Solid(Rgba([0, 0, 0, 255])),
                border: None,
                picture: None,
                backdrop: 0.0,
            },
        }
    }

    #[test]
    fn content_under_an_opaque_panel_is_neither_drawn_nor_damaged() {
        let mut scene = Scene::new();
        let mut atlas = GlyphAtlas::new();
        scene.set(1, quad(20.0, 1));
        scene.set(2, panel(Rect::new(0.0, 0.0, 600.0, 600.0)));
        scene.prepare(1.0, &mut atlas);
        scene.take_damage();
        scene.set(1, quad(60.0, 1));
        scene.prepare(1.0, &mut atlas);
        assert!(scene.take_damage().is_empty());
        scene.remove(2);
        scene.prepare(1.0, &mut atlas);
        assert!(!scene.take_damage().is_empty());
        assert_eq!(scene.instances()[0].clip, [0.0, 0.0, 200.0, 100.0]);
    }

    #[test]
    fn square_quads_meet_on_whole_pixels() {
        let mut scene = Scene::new();
        let mut atlas = GlyphAtlas::new();
        scene.set(1, panel(Rect::new(0.0, 0.0, 390.0, 590.8)));
        scene.set(2, panel(Rect::new(0.0, 590.8, 390.0, 0.4)));
        scene.prepare(1.0, &mut atlas);
        let rects: Vec<_> = scene.instances().iter().map(|quad| quad.rect).collect();
        assert_eq!(rects, [[0.0, 0.0, 390.0, 591.0], [0.0, 591.0, 390.0, 1.0]]);
    }

    #[test]
    fn idle_scene_has_no_damage() {
        let (mut scene, mut atlas) = settled();
        scene.set(1, quad(0.0, 1));
        assert!(!scene.prepare(1.0, &mut atlas));
        assert!(scene.take_damage().is_empty());
    }

    #[test]
    fn changed_node_damages_only_its_bounds() {
        let (mut scene, mut atlas) = settled();
        scene.set(2, quad(100.0, 2));
        scene.prepare(1.0, &mut atlas);
        assert_eq!(scene.take_damage().scissors([200, 100]), vec![[99, 9, 22, 22]]);
    }

    #[test]
    fn moved_node_damages_old_and_new_bounds() {
        let (mut scene, mut atlas) = settled();
        scene.set(1, quad(40.0, 1));
        scene.prepare(1.0, &mut atlas);
        assert_eq!(scene.take_damage().scissors([200, 100]), vec![[0, 9, 21, 22], [39, 9, 22, 22]]);
    }

    #[test]
    fn shifting_every_layer_damages_nothing() {
        let (mut scene, mut atlas) = settled();
        scene.set(1, Node { layer: 5, ..quad(0.0, 1) });
        scene.set(2, Node { layer: 5, ..quad(100.0, 1) });
        scene.prepare(1.0, &mut atlas);
        assert!(scene.take_damage().is_empty());
    }

    #[test]
    fn raising_one_node_damages_only_that_node() {
        let (mut scene, mut atlas) = settled();
        scene.set(1, Node { layer: 3, ..quad(0.0, 1) });
        scene.prepare(1.0, &mut atlas);
        assert_eq!(scene.take_damage().scissors([200, 100]).len(), 1);
    }

    #[test]
    fn removed_and_hidden_nodes_damage_their_bounds() {
        let (mut scene, mut atlas) = settled();
        scene.remove(1);
        scene.set_visible(2, false);
        scene.prepare(1.0, &mut atlas);
        assert_eq!(scene.take_damage().scissors([200, 100]).len(), 2);
    }

    #[test]
    fn scale_change_damages_everything() {
        let (mut scene, mut atlas) = settled();
        scene.prepare(2.0, &mut atlas);
        assert!(scene.take_damage().is_full());
    }

    #[test]
    fn outside_invalidation_is_scaled() {
        let (mut scene, mut atlas) = settled();
        scene.invalidate(Rect::new(10.0, 10.0, 10.0, 10.0));
        scene.prepare(1.0, &mut atlas);
        assert_eq!(scene.take_damage().scissors([200, 100]), vec![[10, 10, 10, 10]]);
    }

    #[test]
    fn backdrop_quad_gets_its_own_batch() {
        let mut scene = Scene::new();
        scene.set(1, frosted(0.0));
        scene.set(2, frosted(12.0));
        scene.set(3, frosted(0.0));
        scene.prepare(2.0, &mut GlyphAtlas::new());
        let batches = scene.batches();
        assert_eq!(batches.len(), 3);
        let backdrop = batches[1].backdrop.unwrap();
        assert_eq!(backdrop.region, [20.0, 20.0, 220.0, 120.0]);
        assert_eq!(backdrop.radius, 24.0);
    }

    #[test]
    fn disabled_glass_draws_a_plain_fill() {
        let mut scene = Scene::new();
        scene.set_glass(false);
        scene.set(1, frosted(12.0));
        scene.prepare(1.0, &mut GlyphAtlas::new());
        assert_eq!(scene.batches().len(), 1);
        assert!(scene.batches()[0].backdrop.is_none());
    }
}
