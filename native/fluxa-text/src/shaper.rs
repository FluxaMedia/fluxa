use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use parley::fontique::FontInfoOverride;
use parley::{
    FontContext, FontData, FontFamily, FontWeight, Layout, LayoutContext, PositionedLayoutItem,
    StyleProperty,
};

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u8)]
pub enum Align {
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub size: f32,
    pub weight: f32,
    pub line_height: f32,
    pub align: Align,
    pub lines: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    pub font: FontData,
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub size: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shaped {
    pub width: f32,
    pub height: f32,
    pub lines: usize,
    pub glyphs: Vec<Glyph>,
}

pub struct Shaper {
    stack: String,
    fonts: FontContext,
    layouts: LayoutContext<()>,
    cache: HashMap<u64, (Box<str>, Arc<Shaped>)>,
}

fn key(text: &str, style: Style, max_width: Option<f32>) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    style.size.to_bits().hash(&mut hasher);
    style.weight.to_bits().hash(&mut hasher);
    max_width.map(f32::to_bits).hash(&mut hasher);
    (style.align as u8).hash(&mut hasher);
    style.lines.hash(&mut hasher);
    hasher.finish()
}

impl Shaper {
    pub fn new() -> Self {
        Self {
            stack: String::from("system-ui, sans-serif"),
            fonts: FontContext::new(),
            layouts: LayoutContext::new(),
            cache: HashMap::new(),
        }
    }

    pub fn set_stack(&mut self, stack: &str) {
        self.stack = stack.to_owned();
    }

    pub fn register(&mut self, data: Vec<u8>) {
        self.fonts.collection.register_fonts(data.into(), None);
    }

    pub fn register_as(&mut self, data: Vec<u8>, family: &str, weight: f32) {
        self.fonts.collection.register_fonts(
            data.into(),
            Some(FontInfoOverride {
                family_name: Some(family),
                weight: Some(FontWeight::new(weight)),
                ..Default::default()
            }),
        );
    }

    pub fn warm(&mut self) {
        let style = Style {
            size: 14.0,
            weight: 400.0,
            line_height: 1.2,
            align: Align::Start,
            lines: 0,
        };
        self.shape("Aa العربية עברית 日本語 한국어 हिन्दी ไทย", style, Some(200.0));
        self.cache.clear();
    }

    pub fn shape(&mut self, text: &str, style: Style, max_width: Option<f32>) -> Arc<Shaped> {
        let key = key(text, style, max_width);
        if let Some((cached, hit)) = self.cache.get(&key)
            && &**cached == text
        {
            return hit.clone();
        }
        let mut shaped = self.layout_once(text, style, max_width);
        if style.lines > 0 && shaped.lines > style.lines {
            let mut kept: Vec<char> = text.chars().collect();
            while !kept.is_empty() {
                kept.pop();
                while kept.last().is_some_and(|c| c.is_whitespace()) {
                    kept.pop();
                }
                let clipped: String = kept.iter().collect::<String>() + "…";
                shaped = self.layout_once(&clipped, style, max_width);
                if shaped.lines <= style.lines {
                    break;
                }
            }
        }
        if self.cache.len() > 4096 {
            self.cache.clear();
        }
        let shaped = Arc::new(shaped);
        self.cache.insert(key, (text.into(), shaped.clone()));
        shaped
    }

    fn layout_once(&mut self, text: &str, style: Style, max_width: Option<f32>) -> Shaped {
        let mut builder = self
            .layouts
            .ranged_builder(&mut self.fonts, text, 1.0, true);
        builder.push_default(StyleProperty::FontFamily(FontFamily::Source(
            self.stack.as_str().into(),
        )));
        builder.push_default(StyleProperty::FontSize(style.size));
        builder.push_default(StyleProperty::FontWeight(FontWeight::new(style.weight)));
        let mut layout: Layout<()> = builder.build(text);
        layout.break_all_lines(max_width);
        layout.set_alignment(
            match style.align {
                Align::Start => parley::Alignment::Start,
                Align::Center => parley::Alignment::Center,
                Align::End => parley::Alignment::End,
            },
            parley::AlignmentOptions::default(),
        );

        let mut glyphs = Vec::new();
        for line in layout.lines() {
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(run) = item else {
                    continue;
                };
                let font = run.run().font();
                let mut x = run.offset();
                let y = run.baseline();
                for glyph in run.glyphs() {
                    glyphs.push(Glyph {
                        font: font.clone(),
                        id: glyph.id,
                        x: x + glyph.x,
                        y: y - glyph.y,
                        size: run.run().font_size(),
                    });
                    x += glyph.advance;
                }
            }
        }
        Shaped {
            width: layout.width(),
            height: layout.height(),
            lines: layout.len(),
            glyphs,
        }
    }
}

impl Default for Shaper {
    fn default() -> Self {
        Self::new()
    }
}
