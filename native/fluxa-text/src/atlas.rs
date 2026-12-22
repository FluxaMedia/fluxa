use std::collections::HashMap;

use swash::FontRef;
use swash::scale::{Render, ScaleContext, Source, StrikeWith, image::Content};
use swash::zeno::{Format, Vector};

use crate::Glyph;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    blob: u64,
    index: u32,
    glyph: u32,
    px: u32,
    step: u32,
}

pub const SUBPIXELS: u32 = 4;

#[derive(Clone, Copy, Debug)]
pub struct Slot {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub color: bool,
}

pub struct Upload {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub struct GlyphAtlas {
    size: u32,
    slots: HashMap<Key, Option<Slot>>,
    shelf_y: u32,
    shelf_h: u32,
    cursor_x: u32,
    uploads: Vec<Upload>,
    generation: u64,
    evicted: bool,
    scaler: ScaleContext,
}

const PAD: u32 = 1;
const MAX_SIZE: u32 = 4096;

impl GlyphAtlas {
    pub fn new() -> Self {
        Self {
            size: 1024,
            slots: HashMap::new(),
            shelf_y: 0,
            shelf_h: 0,
            cursor_x: 0,
            uploads: Vec::new(),
            generation: 0,
            evicted: false,
            scaler: ScaleContext::new(),
        }
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn begin_frame(&mut self) {
        self.evicted = false;
    }

    pub fn take_uploads(&mut self) -> Vec<Upload> {
        std::mem::take(&mut self.uploads)
    }

    pub fn slot(&mut self, glyph: &Glyph, scale: f32, step: u32) -> Option<Slot> {
        let px = (glyph.size * scale).round().max(1.0) as u32;
        let key = Key {
            blob: glyph.font.data.id(),
            index: glyph.font.index,
            glyph: glyph.id,
            px,
            step,
        };
        if let Some(slot) = self.slots.get(&key) {
            return *slot;
        }
        let slot = self.rasterize(glyph, key)?;
        self.slots.insert(key, slot);
        slot
    }

    fn rasterize(&mut self, glyph: &Glyph, key: Key) -> Option<Option<Slot>> {
        let Some(font) = FontRef::from_index(glyph.font.data.data(), glyph.font.index as usize)
        else {
            return Some(None);
        };
        let mut scaler = self
            .scaler
            .builder(font)
            .size(key.px as f32)
            .hint(false)
            .build();
        let image = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .format(Format::Alpha)
        .offset(Vector::new(key.step as f32 / SUBPIXELS as f32, 0.0))
        .render(&mut scaler, glyph.id as u16);
        let Some(image) = image.filter(|image| image.placement.width > 0 && image.placement.height > 0)
        else {
            return Some(None);
        };
        let color = matches!(image.content, Content::Color);
        let pixels: Vec<u8> = match image.content {
            Content::Mask => image.data.iter().flat_map(|a| [*a; 4]).collect(),
            Content::Color => image
                .data
                .chunks_exact(4)
                .flat_map(|px| {
                    let alpha = u16::from(px[3]);
                    let scaled = |c: u8| ((u16::from(c) * alpha + 127) / 255) as u8;
                    [scaled(px[0]), scaled(px[1]), scaled(px[2]), px[3]]
                })
                .collect(),
            Content::SubpixelMask => image.data.chunks_exact(4).flat_map(|px| [px[3]; 4]).collect(),
        };
        let (width, height) = (image.placement.width, image.placement.height);
        let (x, y) = self.allocate(width + PAD, height + PAD)?;
        self.uploads.push(Upload {
            x,
            y,
            width,
            height,
            data: pixels,
        });
        Some(Some(Slot {
            x,
            y,
            width,
            height,
            left: image.placement.left,
            top: image.placement.top,
            color,
        }))
    }

    fn allocate(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        if width > MAX_SIZE || height > MAX_SIZE {
            return None;
        }
        loop {
            if self.cursor_x + width > self.size {
                self.shelf_y += self.shelf_h;
                self.shelf_h = 0;
                self.cursor_x = 0;
            }
            if width > self.size || self.shelf_y + height > self.size {
                if self.size < MAX_SIZE {
                    self.size *= 2;
                } else if std::mem::replace(&mut self.evicted, true) {
                    return None;
                }
                self.slots.clear();
                self.uploads.clear();
                self.shelf_y = 0;
                self.shelf_h = 0;
                self.cursor_x = 0;
                self.generation += 1;
                continue;
            }
            let at = (self.cursor_x, self.shelf_y);
            self.cursor_x += width;
            self.shelf_h = self.shelf_h.max(height);
            return Some(at);
        }
    }
}

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self::new()
    }
}
