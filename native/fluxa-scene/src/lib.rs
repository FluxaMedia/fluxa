use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use fluxa_text::{GlyphAtlas, SUBPIXELS, Shaped};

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
}

impl Fill {
    pub fn faded(self, opacity: f32) -> Self {
        match self {
            Self::Solid(color) => Self::Solid(color.faded(opacity)),
            Self::Linear { stops, dir } => Self::Linear {
                stops: stops.map(|(at, color)| (at, color.faded(opacity))),
                dir,
            },
        }
    }

    pub const NONE: Self = Self::Solid(Rgba::TRANSPARENT);

    pub fn linear(stops: &[(f32, Rgba)], angle_degrees: f32) -> Self {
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
        let radians = angle_degrees.to_radians();
        Self::Linear {
            stops: picked,
            dir: [radians.sin(), -radians.cos()],
        }
    }

    pub fn sample(&self, t: f32) -> [f32; 4] {
        match *self {
            Self::Solid(color) => color.premultiplied(),
            Self::Linear { stops, .. } => {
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
    Text {
        origin: [f32; 2],
        shaped: Arc<Shaped>,
        color: Rgba,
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
                backdrop,
            },
            Self::Text {
                origin,
                shaped,
                color,
            } => Self::Text {
                origin,
                shaped,
                color: color.faded(opacity),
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

    pub fn turned(self, pivot: [f32; 2], angle: f32) -> Self {
        Self::Turned {
            pivot,
            angle,
            inner: Box::new(self),
        }
    }

    fn texture(&self) -> TextureKey {
        match self {
            Self::Quad {
                picture: Some(picture),
                ..
            } => picture.texture,
            Self::Text { .. } => GLYPH_TEXTURE,
            Self::Turned { inner, .. } => inner.texture(),
            Self::Quad { .. } | Self::Hole { .. } => 0,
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
}

pub const RAMP_TEXELS: u32 = 11;

impl Instance {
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

struct Entry {
    node: Node,
    visible: bool,
    texture: TextureKey,
    built: Option<Built>,
    bounds: Option<Rect>,
}

struct Built {
    instances: Vec<Instance>,
    ramp: Option<Ramp>,
    rounded: Option<Ramp>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backdrop {
    pub region: [f32; 4],
    pub radius: f32,
}

pub struct Batch {
    pub texture: TextureKey,
    pub range: Range<u32>,
    pub backdrop: Option<Backdrop>,
    pub erase: bool,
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
        }
    }

    pub fn set(&mut self, id: NodeId, node: Node) {
        let texture = node.primitive.texture();
        match self.entries.get_mut(&id) {
            Some(entry) if entry.node == node => return,
            Some(entry) => {
                entry.node = node;
                entry.texture = texture;
                entry.built = None;
            }
            None => {
                self.entries.insert(
                    id,
                    Entry {
                        node,
                        visible: true,
                        texture,
                        built: None,
                        bounds: None,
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
        }
    }

    pub fn remove(&mut self, id: NodeId) {
        if let Some(entry) = self.entries.remove(&id) {
            if let Some(bounds) = entry.bounds {
                self.damage.add(bounds);
            }
            self.dirty = true;
        }
    }

    pub fn clear(&mut self) {
        self.dirty |= !self.entries.is_empty();
        self.damage.add_all();
        self.entries.clear();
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
            .filter_map(|(id, entry)| match &entry.node.primitive {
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

    pub fn ramps(&self) -> &[Ramp] {
        &self.ramps
    }

    pub fn batches(&self) -> &[Batch] {
        &self.batches
    }

    fn backdrop(&self, node: &Node) -> Option<Backdrop> {
        let Primitive::Quad {
            rect,
            picture: None,
            backdrop,
            ..
        } = &node.primitive
        else {
            return None;
        };
        if !self.glass || *backdrop <= 0.0 {
            return None;
        }
        let x0 = rect.x.max(node.clip.x) * self.scale;
        let y0 = rect.y.max(node.clip.y) * self.scale;
        let x1 = rect.right().min(node.clip.right()) * self.scale;
        let y1 = rect.bottom().min(node.clip.bottom()) * self.scale;
        (x1 > x0 && y1 > y0).then_some(Backdrop {
            region: [x0, y0, x1, y1],
            radius: backdrop * self.scale,
        })
    }

    pub fn prepare(&mut self, scale: f32, atlas: &mut GlyphAtlas) -> bool {
        if self.scale != scale {
            self.scale = scale;
            for entry in self.entries.values_mut() {
                entry.built = None;
            }
            self.damage.add_all();
            self.dirty = true;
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
        loop {
            let generation = atlas.generation();
            if self.generation != generation {
                self.generation = generation;
                for entry in self.entries.values_mut() {
                    entry.built = None;
                }
                self.damage.add_all();
            }
            for entry in self.entries.values_mut() {
                if entry.visible && entry.built.is_none() {
                    let built = build(&entry.node, scale, self.glass, atlas);
                    let bounds = bounds_of(&built.instances);
                    if entry.bounds != bounds {
                        if let Some(old) = entry.bounds {
                            self.damage.add(old);
                        }
                        entry.bounds = bounds;
                    }
                    if let Some(new) = bounds {
                        self.damage.add(new);
                    }
                    entry.built = Some(built);
                }
            }
            if atlas.generation() == generation {
                break;
            }
        }
        let mut order: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.visible)
            .collect();
        order.sort_by_key(|(id, entry)| (entry.node.layer, **id));
        self.instances.clear();
        self.ramps.clear();
        self.batches.clear();
        let mut rounded_row: Option<usize> = None;
        for (_, entry) in order {
            let Some(built) = entry.built.as_ref() else {
                continue;
            };
            if built.instances.is_empty() {
                continue;
            }
            let start = self.instances.len() as u32;
            self.instances.extend_from_slice(&built.instances);
            if let Some(rounded) = built.rounded {
                if rounded_row.is_none_or(|row| self.ramps[row] != rounded) {
                    rounded_row = Some(self.ramps.len());
                    self.ramps.push(rounded);
                }
                let row = rounded_row.map_or(0.0, |row| (row + 1) as f32);
                for instance in &mut self.instances[start as usize..] {
                    instance.params[3] = row;
                }
            }
            if let Some(ramp) = built.ramp {
                self.ramps.push(ramp);
                if let Some(instance) = self.instances.last_mut() {
                    instance.params[2] = self.ramps.len() as f32;
                }
            }
            let end = self.instances.len() as u32;
            let backdrop = self.backdrop(&entry.node);
            let erase = matches!(entry.node.primitive, Primitive::Hole { .. });
            match self.batches.last_mut() {
                Some(last)
                    if backdrop.is_none()
                        && last.backdrop.is_none()
                        && last.texture == entry.texture
                        && last.erase == erase =>
                {
                    last.range.end = end
                }
                _ => self.batches.push(Batch {
                    texture: entry.texture,
                    range: start..end,
                    backdrop,
                    erase,
                }),
            }
        }
        self.dirty = false;
        true
    }
}

fn bounds_of(instances: &[Instance]) -> Option<Rect> {
    instances
        .iter()
        .filter_map(|instance| {
            let [x, y, w, h] = instance.rect;
            let [left, top, right, bottom] = instance.clip;
            let (sin, cos) = instance.angle.sin_cos();
            let wide = (w * cos).abs() + (h * sin).abs();
            let tall = (w * sin).abs() + (h * cos).abs();
            let (x, y, w, h) = (x + (w - wide) * 0.5, y + (h - tall) * 0.5, wide, tall);
            damage::intersect(
                Rect::new(x - 1.0, y - 1.0, w + 2.0, h + 2.0),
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

fn build(node: &Node, scale: f32, glass: bool, atlas: &mut GlyphAtlas) -> Built {
    let clip = [
        node.clip.x * scale,
        node.clip.y * scale,
        node.clip.right() * scale,
        node.clip.bottom() * scale,
    ];
    let rounded = node.rounded.as_deref().map(|shapes| rounded_row(shapes, scale));
    build_primitive(&node.primitive, clip, rounded, scale, glass, atlas)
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
            }
        }
        Primitive::Text {
            origin,
            shaped,
            color,
        } => {
            let color = color.premultiplied();
            let atlas_size = atlas.size() as f32;
            let instances = shaped
                .glyphs
                .iter()
                .filter_map(|glyph| {
                    let steps = ((origin[0] + glyph.x) * scale * SUBPIXELS as f32).round() as i32;
                    let slot = atlas.slot(glyph, scale, steps.rem_euclid(SUBPIXELS as i32) as u32)?;
                    let x = (steps.div_euclid(SUBPIXELS as i32) + slot.left) as f32;
                    let y = ((origin[1] + glyph.y) * scale).round() - slot.top as f32;
                    Some(Instance {
                        rect: [x, y, slot.width as f32, slot.height as f32],
                        clip,
                        radii: [0.0; 4],
                        color,
                        border: [0.0; 4],
                        params: [0.0, MODE_GLYPH, 0.0, 0.0],
                        uv: [
                            slot.x as f32 / atlas_size,
                            slot.y as f32 / atlas_size,
                            (slot.x + slot.width) as f32 / atlas_size,
                            (slot.y + slot.height) as f32 / atlas_size,
                        ],
                        angle: 0.0,
                    })
                })
                .collect();
            Built {
                instances,
                ramp: None,
                rounded,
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
