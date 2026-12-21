use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use fluxa_text::{GlyphAtlas, Shaped};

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    Solid(Rgba),
    Linear {
        stops: [(f32, Rgba); 4],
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
        let count = stops.len().min(4).max(1);
        let pick = |slot: usize| {
            let index = if stops.len() <= 4 {
                slot.min(stops.len() - 1)
            } else {
                (slot * (stops.len() - 1) + 1) / 3
            };
            stops[index]
        };
        let mut picked = [(1.0, Rgba::TRANSPARENT); 4];
        for (slot, entry) in picked.iter_mut().enumerate() {
            *entry = if slot < count {
                pick(slot)
            } else {
                (1.0, pick(count - 1).1)
            };
        }
        let radians = angle_degrees.to_radians();
        Self::Linear {
            stops: picked,
            dir: [radians.sin(), -radians.cos()],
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
            } => Self::Quad {
                rect,
                radii,
                fill: fill.faded(opacity),
                border: border.map(|border| Border {
                    color: border.color.faded(opacity),
                    ..border
                }),
                picture,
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
    color0: [f32; 4],
    color1: [f32; 4],
    color2: [f32; 4],
    color3: [f32; 4],
    stops: [f32; 4],
    border: [f32; 4],
    params: [f32; 4],
    uv: [f32; 4],
}

const MODE_FILL: f32 = 0.0;
const MODE_PICTURE: f32 = 1.0;
const MODE_GLYPH: f32 = 2.0;

struct Entry {
    node: Node,
    visible: bool,
    texture: TextureKey,
    built: Option<Vec<Instance>>,
}

pub struct Batch {
    pub texture: TextureKey,
    pub range: Range<u32>,
}

#[derive(Default)]
pub struct Scene {
    entries: BTreeMap<NodeId, Entry>,
    scale: f32,
    generation: u64,
    dirty: bool,
    instances: Vec<Instance>,
    batches: Vec<Batch>,
}

impl Scene {
    pub fn new() -> Self {
        Self {
            dirty: true,
            ..Self::default()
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
            self.dirty = true;
        }
    }

    pub fn remove(&mut self, id: NodeId) {
        self.dirty |= self.entries.remove(&id).is_some();
    }

    pub fn clear(&mut self) {
        self.dirty |= !self.entries.is_empty();
        self.entries.clear();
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

    pub fn batches(&self) -> &[Batch] {
        &self.batches
    }

    pub fn prepare(&mut self, scale: f32, atlas: &mut GlyphAtlas) -> bool {
        if self.scale != scale {
            self.scale = scale;
            for entry in self.entries.values_mut() {
                entry.built = None;
            }
            self.dirty = true;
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
            }
            for entry in self.entries.values_mut() {
                if entry.visible && entry.built.is_none() {
                    entry.built = Some(build(&entry.node, scale, atlas));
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
        self.batches.clear();
        for (_, entry) in order {
            let built = entry.built.as_deref().unwrap_or_default();
            if built.is_empty() {
                continue;
            }
            let start = self.instances.len() as u32;
            self.instances.extend_from_slice(built);
            let end = self.instances.len() as u32;
            match self.batches.last_mut() {
                Some(last) if last.texture == entry.texture => last.range.end = end,
                _ => self.batches.push(Batch {
                    texture: entry.texture,
                    range: start..end,
                }),
            }
        }
        self.dirty = false;
        true
    }
}

fn physical(rect: Rect, scale: f32) -> [f32; 4] {
    [
        rect.x * scale,
        rect.y * scale,
        rect.w * scale,
        rect.h * scale,
    ]
}

fn build(node: &Node, scale: f32, atlas: &mut GlyphAtlas) -> Vec<Instance> {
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
        } => {
            let (colors, stops, dir) = match *fill {
                Fill::Solid(color) => ([color.premultiplied(); 4], [1.0; 4], [0.0, 0.0]),
                Fill::Linear { stops, dir } => (
                    stops.map(|(_, color)| color.premultiplied()),
                    stops.map(|(at, _)| at),
                    dir,
                ),
            };
            let (mode, uv) = match picture {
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
            vec![Instance {
                rect: physical(*rect, scale),
                clip,
                radii: radii.map(|r| r * scale),
                color0: colors[0],
                color1: colors[1],
                color2: colors[2],
                color3: colors[3],
                stops,
                border: border.map_or([0.0; 4], |b| b.color.premultiplied()),
                params: [
                    border.map_or(0.0, |b| b.width * scale),
                    dir[0],
                    dir[1],
                    mode,
                ],
                uv,
            }]
        }
        Primitive::Text {
            origin,
            shaped,
            color,
        } => {
            let color = color.premultiplied();
            let atlas_size = atlas.size() as f32;
            shaped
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
                        color0: color,
                        color1: color,
                        color2: color,
                        color3: color,
                        stops: [1.0; 4],
                        border: [0.0; 4],
                        params: [0.0, 0.0, 0.0, MODE_GLYPH],
                        uv: [
                            slot.x as f32 / atlas_size,
                            slot.y as f32 / atlas_size,
                            (slot.x + slot.width) as f32 / atlas_size,
                            (slot.y + slot.height) as f32 / atlas_size,
                        ],
                    })
                })
                .collect()
        }
    }
}
