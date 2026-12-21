use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use fluxa_text::{GlyphAtlas, Shaped};

mod damage;

pub use damage::{Damage, area};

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
    Shadow {
        rect: Rect,
        radius: f32,
        blur: f32,
        color: Rgba,
    },
    Text {
        origin: [f32; 2],
        shaped: Arc<Shaped>,
        color: Rgba,
    },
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
            Self::Text {
                origin,
                shaped,
                color,
            } => Self::Text {
                origin,
                shaped,
                color: color.faded(opacity),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub layer: i32,
    pub clip: Rect,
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
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Ramp {
    pub colors: [[f32; 4]; MAX_STOPS],
    pub stops: [[f32; 4]; 2],
    pub dir: [f32; 4],
}

pub const RAMP_TEXELS: u32 = 11;

const RUN_GAP: u32 = 4;

impl Instance {
    fn touches(&self, [x, y, w, h]: [u32; 4]) -> bool {
        let [left, top, width, height] = self.rect;
        let [clip_left, clip_top, clip_right, clip_bottom] = self.clip;
        (left - 1.0).max(clip_left) < (x + w) as f32
            && (left + width + 1.0).min(clip_right) > x as f32
            && (top - 1.0).max(clip_top) < (y + h) as f32
            && (top + height + 1.0).min(clip_bottom) > y as f32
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
    backdrop: Option<Backdrop>,
}

struct Built {
    instances: Vec<Instance>,
    ramp: Option<Ramp>,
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
        let texture = match &node.primitive {
            Primitive::Quad {
                picture: Some(picture),
                ..
            } => picture.texture,
            Primitive::Text { .. } => GLYPH_TEXTURE,
            _ => 0,
        };
        match self.entries.get_mut(&id) {
            Some(entry) if entry.node == node => return,
            Some(entry) => {
                if entry.node.layer != node.layer || entry.texture != texture {
                    self.order.remove(&(entry.node.layer, id));
                    self.order.insert((node.layer, id));
                    self.restructure = true;
                }
                entry.node = node;
                entry.texture = texture;
                entry.built = None;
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
        let mut rebuilt = Vec::new();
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
        self.restructure = self.restructure || !rebuilt.into_iter().all(|id| self.patch(id));
        if self.restructure {
            self.assemble();
            self.restructure = false;
        }
        self.dirty = false;
        true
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
            || backdrop(&entry.node, self.glass, self.scale) != slot.backdrop
        {
            return false;
        }
        if slot.len == 0 {
            return true;
        }
        let range = slot.start..slot.start + slot.len;
        self.instances[range.start as usize..range.end as usize]
            .copy_from_slice(&built.instances);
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

    fn assemble(&mut self) {
        self.instances.clear();
        self.ramps.clear();
        self.batches.clear();
        for (_, id) in &self.order {
            let Some(entry) = self.entries.get_mut(id) else {
                continue;
            };
            entry.slot = None;
            let Some(built) = entry.built.as_ref().filter(|_| entry.visible) else {
                continue;
            };
            let start = self.instances.len() as u32;
            self.instances.extend_from_slice(&built.instances);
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
            entry.slot = Some(Slot {
                start,
                len: end - start,
                ramp,
                backdrop,
            });
            if start == end {
                continue;
            }
            match self.batches.last_mut() {
                Some(last)
                    if backdrop.is_none()
                        && last.backdrop.is_none()
                        && last.texture == entry.texture =>
                {
                    last.range.end = end
                }
                _ => self.batches.push(Batch {
                    texture: entry.texture,
                    range: start..end,
                    backdrop,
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
    } = &node.primitive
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

fn bounds_of(instances: &[Instance]) -> Option<Rect> {
    instances
        .iter()
        .filter_map(|instance| {
            let [x, y, w, h] = instance.rect;
            let [left, top, right, bottom] = instance.clip;
            let reach = if instance.params[1] == MODE_SHADOW {
                instance.params[0] + 1.0
            } else {
                1.0
            };
            damage::intersect(
                Rect::new(x - reach, y - reach, w + reach * 2.0, h + reach * 2.0),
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

fn build(node: &Node, scale: f32, glass: bool, atlas: &mut GlyphAtlas) -> Built {
    let clip = [
        node.clip.x * scale,
        node.clip.y * scale,
        node.clip.right() * scale,
        node.clip.bottom() * scale,
    ];
    match &node.primitive {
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
                }],
                ramp,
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
            }],
            ramp: None,
        },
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
                    let slot = atlas.slot(glyph, scale)?;
                    let x = ((origin[0] + glyph.x) * scale).round() + slot.left as f32;
                    let y = ((origin[1] + glyph.y) * scale).round() - slot.top as f32;
                    Some(Instance {
                        rect: [x, y, slot.width as f32, slot.height as f32],
                        clip,
                        radii: [0.0; 4],
                        color,
                        border: [0.0; 4],
                        params: [0.0, if slot.color { MODE_EMOJI } else { MODE_GLYPH }, 0.0, 0.0],
                        uv: [
                            slot.x as f32 / atlas_size,
                            slot.y as f32 / atlas_size,
                            (slot.x + slot.width) as f32 / atlas_size,
                            (slot.y + slot.height) as f32 / atlas_size,
                        ],
                    })
                })
                .collect();
            Built {
                instances,
                ramp: None,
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
