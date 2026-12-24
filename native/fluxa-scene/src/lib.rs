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
            Self::Quad { .. } | Self::Shadow { .. } | Self::Hole { .. } => 0,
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
    group: f32,
}

pub const MAX_GROUPS: usize = 64;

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
    fn extent(&self, [dx, dy]: [f32; 2]) -> [f32; 4] {
        let [x, y, w, h] = self.rect;
        let (x, y) = (x + dx, y + dy);
        let (sin, cos) = self.angle.sin_cos();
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

    fn clip_at(&self, [dx, dy]: [f32; 2]) -> [f32; 4] {
        let [left, top, right, bottom] = self.clip;
        [left + dx, top + dy, right + dx, bottom + dy]
    }

    fn touches(&self, [x, y, w, h]: [u32; 4], by: [f32; 2]) -> bool {
        let [left, top, right, bottom] = self.extent(by);
        let [clip_left, clip_top, clip_right, clip_bottom] = self.clip_at(by);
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

struct Entry {
    node: Node,
    visible: bool,
    texture: TextureKey,
    built: Option<Built>,
    bounds: Option<Rect>,
    slot: Option<Slot>,
    group: usize,
}

#[derive(Clone, Copy)]
struct Slot {
    start: u32,
    len: u32,
    ramp: Option<u32>,
    rounded: Option<u32>,
    backdrop: Option<Backdrop>,
    erase: bool,
}

struct Built {
    instances: Vec<Instance>,
    ramp: Option<Ramp>,
    rounded: Option<Ramp>,
    pages: u32,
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
    wanted: BTreeMap<usize, [f32; 2]>,
    offsets: [[f32; 2]; MAX_GROUPS],
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            scale: 0.0,
            glass: true,
            generation: 0,
            dirty: true,
            damage: Damage::everything(),
            outside: Vec::new(),
            instances: Vec::new(),
            ramps: Vec::new(),
            batches: Vec::new(),
            order: BTreeSet::new(),
            restructure: false,
            pending: 0..0,
            wanted: BTreeMap::new(),
            offsets: [[0.0; 2]; MAX_GROUPS],
        }
    }
}

impl Scene {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn assign(&mut self, id: NodeId, group: usize) {
        let group = if group < MAX_GROUPS { group } else { 0 };
        if let Some(entry) = self.entries.get_mut(&id)
            && entry.group != group
        {
            entry.group = group;
            entry.built = None;
            self.dirty = true;
            self.restructure = true;
        }
    }

    pub fn set_offset(&mut self, group: usize, logical: [f32; 2]) {
        if group > 0 && group < MAX_GROUPS {
            self.wanted.insert(group, logical);
        }
    }

    pub fn offsets(&self) -> &[[f32; 2]; MAX_GROUPS] {
        &self.offsets
    }

    fn shift(&mut self, scale: f32) {
        let mut moved = [false; MAX_GROUPS];
        for (&group, logical) in &self.wanted {
            let offset = logical.map(|axis| (axis * scale).round());
            moved[group] = self.offsets[group] != offset;
            self.offsets[group] = offset;
        }
        if !moved.contains(&true) {
            return;
        }
        for entry in self.entries.values_mut() {
            let Some(built) = entry.built.as_ref().filter(|_| moved[entry.group]) else {
                continue;
            };
            let bounds = bounds_of(&built.instances, self.offsets[entry.group]);
            for touched in [entry.bounds, bounds].into_iter().flatten() {
                self.damage.add(touched);
            }
            entry.bounds = bounds;
            self.restructure |= entry.slot.is_some_and(|slot| slot.backdrop.is_some());
        }
        self.dirty = true;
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
                        group: 0,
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
        let scale = if self.scale > 0.0 { self.scale } else { 1.0 };
        let mut holes: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.visible)
            .filter_map(|(id, entry)| match &entry.node.primitive {
                Primitive::Hole {
                    rect,
                    radius,
                    plane,
                } => {
                    let [dx, dy] = self.offsets[entry.group];
                    let shown = Rect::new(rect.x + dx / scale, rect.y + dy / scale, rect.w, rect.h);
                    let clip = entry.node.clip;
                    let clip = Rect::new(clip.x + dx / scale, clip.y + dy / scale, clip.w, clip.h);
                    Some(((entry.node.layer, *id), (shown, *radius, clip, &**plane)))
                }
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
            let instance = &self.instances[at as usize];
            if !instance.touches(scissor, self.offsets[instance.group as usize]) {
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
        self.shift(scale);
        if !self.dirty && self.generation == atlas.generation() {
            return false;
        }
        atlas.begin_frame();
        for built in self.entries.values().filter_map(|entry| entry.built.as_ref()) {
            atlas.touch(built.pages);
        }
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
                    let bounds = bounds_of(&built.instances, self.offsets[entry.group]);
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
            || built.rounded != slot.rounded.map(|at| self.ramps[at as usize])
            || backdrop(&entry.node, self.glass, self.scale, self.offsets[entry.group])
                != slot.backdrop
            || matches!(entry.node.primitive, Primitive::Hole { .. }) != slot.erase
        {
            return false;
        }
        if slot.len == 0 {
            return true;
        }
        let range = slot.start..slot.start + slot.len;
        self.instances[range.start as usize..range.end as usize]
            .copy_from_slice(&built.instances);
        for instance in &mut self.instances[range.start as usize..range.end as usize] {
            instance.group = entry.group as f32;
        }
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
            for instance in &mut self.instances[start as usize..] {
                instance.group = entry.group as f32;
            }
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
            let backdrop = backdrop(&entry.node, self.glass, self.scale, self.offsets[entry.group]);
            let erase = matches!(entry.node.primitive, Primitive::Hole { .. });
            entry.slot = Some(Slot {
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
        self.pending = 0..self.instances.len() as u32;
    }
}

fn backdrop(node: &Node, glass: bool, scale: f32, [dx, dy]: [f32; 2]) -> Option<Backdrop> {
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
    let x0 = rect.x.max(node.clip.x) * scale + dx;
    let y0 = rect.y.max(node.clip.y) * scale + dy;
    let x1 = rect.right().min(node.clip.right()) * scale + dx;
    let y1 = rect.bottom().min(node.clip.bottom()) * scale + dy;
    (x1 > x0 && y1 > y0).then_some(Backdrop {
        region: [x0, y0, x1, y1],
        radius: backdrop * scale,
    })
}

fn bounds_of(instances: &[Instance], by: [f32; 2]) -> Option<Rect> {
    instances
        .iter()
        .filter_map(|instance| {
            let [x0, y0, x1, y1] = instance.extent(by);
            let [left, top, right, bottom] = instance.clip_at(by);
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
                    group: 0.0,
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
                group: 0.0,
            }],
            ramp: None,
            rounded,
            pages: 0,
        },
        Primitive::Text {
            origin,
            shaped,
            color,
        } => {
            let color = color.premultiplied();
            let mut pages = 0;
            let instances = shaped
                .glyphs
                .iter()
                .filter_map(|glyph| {
                    let steps = ((origin[0] + glyph.x) * scale * SUBPIXELS as f32).round() as i32;
                    let slot = atlas.slot(glyph, scale, steps.rem_euclid(SUBPIXELS as i32) as u32)?;
                    let x = (steps.div_euclid(SUBPIXELS as i32) + slot.left) as f32;
                    let y = ((origin[1] + glyph.y) * scale).round() - slot.top as f32;
                    pages |= 1 << slot.page;
                    let side = if slot.color { COLOR_SIDE } else { MASK_SIDE } as f32;
                    Some(Instance {
                        rect: [x, y, slot.width as f32, slot.height as f32],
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
                        group: 0.0,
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

    #[test]
    fn a_moved_group_damages_both_places_and_uploads_nothing() {
        let (mut scene, mut atlas) = settled();
        scene.assign(1, 1);
        scene.prepare(1.0, &mut atlas);
        scene.take_damage();
        scene.take_upload();
        scene.set_offset(1, [50.0, 0.0]);
        scene.prepare(1.0, &mut atlas);
        assert!(scene.take_upload().is_empty());
        assert_eq!(scene.take_damage().scissors([200, 100]).len(), 2);
        assert_eq!(scene.runs(0..2, [50, 10, 10, 10]), vec![0..1]);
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
