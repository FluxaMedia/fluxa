use std::collections::HashMap;
use std::sync::Arc;

use parley::FontData;
use swash::FontRef;
use swash::scale::{Render, ScaleContext, Source, StrikeWith, image::Content};
use swash::zeno::{Angle, Format, Transform, Vector};

use crate::{Glyph, Ink, colr, emoji};

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Font(FontKey),
    Emoji(Arc<str>, u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct FontKey {
    blob: u64,
    index: u32,
    glyph: u32,
    px: u32,
    step: u32,
    slant: i8,
}

pub const SUBPIXELS: u32 = 4;
const EMOJI_ASCENT: f32 = 0.85;

#[derive(Clone, Copy, Debug)]
pub struct Slot {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub color: bool,
    pub page: u32,
}

pub struct Upload {
    pub color: bool,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy, Default)]
struct Page {
    shelf_y: u32,
    shelf_h: u32,
    cursor_x: u32,
    used: u64,
}

impl Page {
    fn place(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        if self.cursor_x + width > PAGE {
            if self.shelf_y + self.shelf_h + height > PAGE {
                return None;
            }
            self.shelf_y += self.shelf_h;
            self.shelf_h = 0;
            self.cursor_x = 0;
        }
        if self.shelf_y + height > PAGE {
            return None;
        }
        let at = (self.cursor_x, self.shelf_y);
        self.cursor_x += width;
        self.shelf_h = self.shelf_h.max(height);
        Some(at)
    }
}

pub struct GlyphAtlas {
    slots: HashMap<Key, Option<Slot>>,
    pages: [Page; MASK_PAGES + COLOR_PAGES],
    uploads: Vec<Upload>,
    frame: u64,
    generation: u64,
    flushed: bool,
    scaler: ScaleContext,
}

const PAD: u32 = 1;
const PAGE: u32 = 512;
pub const MASK_SIDE: u32 = 2048;
pub const COLOR_SIDE: u32 = 1024;
const MASK_PAGES: usize = ((MASK_SIDE / PAGE) * (MASK_SIDE / PAGE)) as usize;
const COLOR_PAGES: usize = ((COLOR_SIDE / PAGE) * (COLOR_SIDE / PAGE)) as usize;

impl GlyphAtlas {
    pub fn new() -> Self {
        Self {
            slots: HashMap::new(),
            pages: [Page::default(); MASK_PAGES + COLOR_PAGES],
            uploads: Vec::new(),
            frame: 1,
            generation: 0,
            flushed: false,
            scaler: ScaleContext::new(),
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn begin_frame(&mut self) {
        self.frame += 1;
        self.flushed = false;
    }

    pub fn touch(&mut self, mut pages: u32) {
        while pages != 0 {
            self.pages[pages.trailing_zeros() as usize].used = self.frame;
            pages &= pages - 1;
        }
    }

    pub fn take_uploads(&mut self) -> Vec<Upload> {
        std::mem::take(&mut self.uploads)
    }

    pub fn slot(&mut self, glyph: &Glyph, scale: f32, step: u32) -> Option<Slot> {
        let px = (glyph.size * scale).round().max(1.0) as u32;
        let key = match &glyph.ink {
            Ink::Font { font, id } => Key::Font(FontKey {
                blob: font.data.id(),
                index: font.index,
                glyph: *id,
                px,
                step,
                slant: glyph.slant,
            }),
            Ink::Emoji(cluster) => Key::Emoji(cluster.clone(), px),
        };
        if let Some(&slot) = self.slots.get(&key) {
            if let Some(slot) = slot {
                self.pages[slot.page as usize].used = self.frame;
            }
            return slot;
        }
        let slot = match &glyph.ink {
            Ink::Font { font, id } => self.rasterize(font, *id, px, step, glyph.slant),
            Ink::Emoji(cluster) => self.picture(cluster, px),
        }?;
        self.slots.insert(key, slot);
        slot
    }

    fn picture(&mut self, cluster: &str, px: u32) -> Option<Option<Slot>> {
        let Some((width, height, mut data)) =
            emoji::system().and_then(|rasterize| rasterize(cluster, px))
        else {
            return Some(None);
        };
        for pixel in data.chunks_exact_mut(4) {
            let alpha = u16::from(pixel[3]);
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
        let top = (height as f32 * EMOJI_ASCENT).round() as i32;
        self.store(true, width, height, 0, top, data)
    }

    fn rasterize(
        &mut self,
        font: &FontData,
        id: u32,
        px: u32,
        step: u32,
        slant: i8,
    ) -> Option<Option<Slot>> {
        if let Some(picture) = colr::render(font.data.data(), font.index, id, px) {
            return self.store(
                true,
                picture.width,
                picture.height,
                picture.left,
                picture.top,
                picture.data,
            );
        }
        let Some(font) = FontRef::from_index(font.data.data(), font.index as usize) else {
            return Some(None);
        };
        let mut scaler = self
            .scaler
            .builder(font)
            .size(px as f32)
            .hint(false)
            .build();
        let image = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .format(Format::Alpha)
        .offset(Vector::new(step as f32 / SUBPIXELS as f32, 0.0))
        .transform((slant != 0).then(|| {
            Transform::skew(Angle::from_degrees(f32::from(slant)), Angle::ZERO)
        }))
        .render(&mut scaler, id as u16);
        let Some(image) = image.filter(|image| image.placement.width > 0 && image.placement.height > 0)
        else {
            return Some(None);
        };
        let color = matches!(image.content, Content::Color);
        let pixels: Vec<u8> = match image.content {
            Content::Mask => image.data,
            Content::Color => image
                .data
                .chunks_exact(4)
                .flat_map(|px| {
                    let alpha = u16::from(px[3]);
                    let scaled = |c: u8| ((u16::from(c) * alpha + 127) / 255) as u8;
                    [scaled(px[0]), scaled(px[1]), scaled(px[2]), px[3]]
                })
                .collect(),
            Content::SubpixelMask => image.data.chunks_exact(4).map(|px| px[3]).collect(),
        };
        let placement = image.placement;
        self.store(
            color,
            placement.width,
            placement.height,
            placement.left,
            placement.top,
            pixels,
        )
    }

    fn store(
        &mut self,
        color: bool,
        width: u32,
        height: u32,
        left: i32,
        top: i32,
        data: Vec<u8>,
    ) -> Option<Option<Slot>> {
        if width + PAD > PAGE || height + PAD > PAGE {
            return Some(None);
        }
        let (page, x, y) = self.allocate(color, width + PAD, height + PAD)?;
        self.uploads.push(Upload {
            color,
            x,
            y,
            width,
            height,
            data,
        });
        Some(Some(Slot {
            x,
            y,
            width,
            height,
            left,
            top,
            color,
            page,
        }))
    }

    fn allocate(&mut self, color: bool, width: u32, height: u32) -> Option<(u32, u32, u32)> {
        let (first, count, side) = if color {
            (MASK_PAGES, COLOR_PAGES, COLOR_SIDE)
        } else {
            (0, MASK_PAGES, MASK_SIDE)
        };
        let range = first..first + count;
        let found = range.clone().find_map(|page| {
            self.pages[page]
                .place(width, height)
                .map(|at| (page, at))
        });
        let (page, (x, y)) = match found {
            Some(found) => found,
            None => {
                let oldest = range
                    .clone()
                    .filter(|&page| self.pages[page].used < self.frame)
                    .min_by_key(|&page| self.pages[page].used);
                let page = match oldest {
                    Some(page) => {
                        self.evict(page..page + 1, side, first);
                        page
                    }
                    None => {
                        if std::mem::replace(&mut self.flushed, true) {
                            return None;
                        }
                        self.evict(range, side, first);
                        self.generation += 1;
                        first
                    }
                };
                (page, self.pages[page].place(width, height)?)
            }
        };
        self.pages[page].used = self.frame;
        let (column, row) = origin(page - first, side);
        Some((page as u32, column + x, row + y))
    }

    fn evict(&mut self, pages: std::ops::Range<usize>, side: u32, first: usize) {
        self.slots
            .retain(|_, slot| slot.is_none_or(|slot| !pages.contains(&(slot.page as usize))));
        let color = first != 0;
        for page in pages {
            self.pages[page] = Page::default();
            let (x, y) = origin(page - first, side);
            self.uploads.retain(|upload| {
                upload.color != color
                    || upload.x < x
                    || upload.x >= x + PAGE
                    || upload.y < y
                    || upload.y >= y + PAGE
            });
        }
    }
}

fn origin(index: usize, side: u32) -> (u32, u32) {
    let index = index as u32;
    let across = side / PAGE;
    (index % across * PAGE, index / across * PAGE)
}

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_atlas_reuses_only_the_stalest_page() {
        let mut atlas = GlyphAtlas::new();
        for _ in 0..MASK_PAGES {
            atlas.allocate(false, PAGE, PAGE).unwrap();
        }
        atlas.begin_frame();
        atlas.touch(((1 << MASK_PAGES) - 1) & !(1 << 3));
        let (page, x, y) = atlas.allocate(false, PAGE, PAGE).unwrap();
        assert_eq!((page, x, y), (3, 3 * PAGE, 0));
        assert_eq!(atlas.generation(), 0);
    }

    #[test]
    fn flushes_once_when_every_page_is_in_use() {
        let mut atlas = GlyphAtlas::new();
        for _ in 0..COLOR_PAGES {
            atlas.allocate(true, PAGE, PAGE).unwrap();
        }
        assert!(atlas.allocate(true, PAGE, PAGE).is_some());
        assert_eq!(atlas.generation(), 1);
    }
}
