use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use parley::fontique::FontInfoOverride;
use parley::{
    FontContext, FontData, FontFamily, FontStyle, FontFeatures, FontWeight, InlineBox, Layout, LayoutContext,
    LineHeight, OverflowWrap, PositionedLayoutItem, StyleProperty, VerticalAlign,
};

use crate::emoji;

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
    pub italic: bool,
    pub line_height: Option<f32>,
    pub tracking: f32,
    pub family: Option<&'static str>,
    pub align: Align,
    pub lines: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ink {
    Font { font: FontData, id: u32 },
    Emoji(Arc<str>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    pub ink: Ink,
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub slant: i8,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shaped {
    pub width: f32,
    pub height: f32,
    pub lines: usize,
    pub glyphs: Vec<Glyph>,
    pub rules: Vec<[f32; 3]>,
}

pub struct Shaper {
    stack: String,
    fonts: FontContext,
    layouts: LayoutContext<()>,
    shapes: Memo<Arc<Shaped>>,
    sizes: Memo<(f32, f32)>,
    laid: Laid,
}

type Emoji = Vec<(usize, Arc<str>)>;

struct Laid {
    now: HashMap<u64, (Box<str>, Layout<()>)>,
    old: HashMap<u64, (Box<str>, Layout<()>)>,
}

impl Laid {
    fn take(&mut self, key: u64, text: &str) -> Option<Layout<()>> {
        let (cached, layout) = self.now.remove(&key).or_else(|| self.old.remove(&key))?;
        (&*cached == text).then_some(layout)
    }

    fn put(&mut self, key: u64, text: &str, layout: Layout<()>) {
        if self.now.len() >= MEMO_CAP / 4 {
            self.old = std::mem::take(&mut self.now);
        }
        self.now.insert(key, (text.into(), layout));
    }
}

const MEMO_CAP: usize = 8192;
const EMOJI_ADVANCE: f32 = 1.15;
const REUSED_PROBE: usize = 64;

struct Memo<V> {
    now: HashMap<u64, (Box<str>, V)>,
    old: HashMap<u64, (Box<str>, V)>,
}

impl<V: Clone> Memo<V> {
    fn new() -> Self {
        Self {
            now: HashMap::new(),
            old: HashMap::new(),
        }
    }

    fn get(&mut self, key: u64, text: &str) -> Option<V> {
        if let Some((cached, hit)) = self.now.get(&key)
            && &**cached == text
        {
            return Some(hit.clone());
        }
        let (cached, hit) = self.old.remove(&key)?;
        if &*cached != text {
            return None;
        }
        self.put(key, text, hit.clone());
        Some(hit)
    }

    fn put(&mut self, key: u64, text: &str, value: V) {
        if self.now.len() >= MEMO_CAP {
            self.old = std::mem::take(&mut self.now);
        }
        self.now.insert(key, (text.into(), value));
    }

    fn clear(&mut self) {
        self.now.clear();
        self.old.clear();
    }
}

fn key(text: &str, style: Style, max_width: Option<f32>) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    style.size.to_bits().hash(&mut hasher);
    (style.weight.to_bits(), style.italic).hash(&mut hasher);
    style.line_height.map(f32::to_bits).hash(&mut hasher);
    style.tracking.to_bits().hash(&mut hasher);
    style.family.hash(&mut hasher);
    max_width.map(f32::to_bits).hash(&mut hasher);
    (style.align as u8).hash(&mut hasher);
    style.lines.hash(&mut hasher);
    hasher.finish()
}

fn unwrapped_key(text: &str, style: Style) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    style.size.to_bits().hash(&mut hasher);
    (style.weight.to_bits(), style.italic).hash(&mut hasher);
    style.line_height.map(f32::to_bits).hash(&mut hasher);
    style.tracking.to_bits().hash(&mut hasher);
    style.family.hash(&mut hasher);
    hasher.finish()
}

fn variable_dashes(text: &str) -> impl Iterator<Item = usize> {
    text.match_indices("--").map(|(at, _)| at).filter(|at| {
        text[at + 2..].starts_with(char::is_alphabetic)
            && !text[..*at].ends_with(|ch: char| ch.is_alphanumeric() || ch == '-')
    })
}

impl Shaper {
    pub fn new() -> Self {
        Self {
            stack: String::from("system-ui, sans-serif"),
            fonts: FontContext::new(),
            layouts: LayoutContext::new(),
            shapes: Memo::new(),
            sizes: Memo::new(),
            laid: Laid {
                now: HashMap::new(),
                old: HashMap::new(),
            },
        }
    }

    pub fn set_stack(&mut self, stack: &str) {
        self.stack = stack.to_owned();
    }

    pub fn register(&mut self, data: Vec<u8>) {
        self.fonts.collection.register_fonts(data.into(), None);
    }

    pub fn add(&mut self, data: Vec<u8>) {
        self.register(data);
        self.shapes.clear();
        self.sizes.clear();
        self.laid.now.clear();
        self.laid.old.clear();
    }

    pub fn add_family(&mut self, data: Vec<u8>, family: &str, weight: Option<f32>) {
        self.fonts.collection.register_fonts(
            data.into(),
            Some(FontInfoOverride {
                family_name: Some(family),
                weight: weight.map(FontWeight::new),
                ..Default::default()
            }),
        );
        self.shapes.clear();
        self.sizes.clear();
        self.laid.now.clear();
        self.laid.old.clear();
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
            line_height: None,
            italic: false,
            tracking: 0.0,
            family: None,
            align: Align::Start,
            lines: 0,
        };
        self.shape(
            "Aa العربية עברית 日本語 한국어 हिन्दी ไทย",
            style,
            Some(200.0),
        );
        self.shapes.clear();
        self.sizes.clear();
        self.laid.now.clear();
        self.laid.old.clear();
    }

    pub fn shape(&mut self, text: &str, style: Style, max_width: Option<f32>) -> Arc<Shaped> {
        let key = key(text, style, max_width);
        if let Some(hit) = self.shapes.get(key, text) {
            return hit;
        }
        let shaped = Arc::new(self.fit(text, style, max_width, true));
        self.shapes.put(key, text, shaped.clone());
        shaped
    }

    pub fn measure(&mut self, text: &str, style: Style, max_width: Option<f32>) -> (f32, f32) {
        let key = key(text, style, max_width);
        if let Some(hit) = self.sizes.get(key, text) {
            return hit;
        }
        if let Some((cached, hit)) = self.shapes.now.get(&key)
            && &**cached == text
        {
            return (hit.width, hit.height);
        }
        let size = self.fit_size(text, style, max_width);
        self.sizes.put(key, text, size);
        size
    }

    fn fit_size(&mut self, text: &str, style: Style, max_width: Option<f32>) -> (f32, f32) {
        let base = unwrapped_key(text, style);
        let mut layout = self.unwrapped(base, text, style);
        break_lines(&mut layout, max_width);
        let size = (layout.width(), layout.height());
        let end = (style.lines > 0 && layout.len() > style.lines)
            .then(|| {
                layout
                    .get(style.lines - 1)
                    .map(|line| line.text_range().end)
            })
            .flatten();
        self.laid.put(base, text, layout);
        let Some(end) = end else {
            return size;
        };
        let end = if split_system(text).1.is_empty() {
            end.min(text.len())
        } else {
            text.len()
        };
        let chars: Vec<char> = text[..end].chars().collect();
        let mut length = chars.len();
        let mut probe = self.layout_once(&clipped(&chars, length), style, max_width, false);
        if probe.lines > style.lines {
            length = self.longest_fit(&chars, style, max_width);
            probe = self.layout_once(&clipped(&chars, length), style, max_width, false);
        }
        (probe.width, probe.height)
    }

    fn longest_fit(&mut self, chars: &[char], style: Style, max_width: Option<f32>) -> usize {
        let (mut fits, mut over) = (0, chars.len());
        while over - fits > 1 {
            let middle = (fits + over) / 2;
            let probe = self.layout_once(&clipped(chars, middle), style, max_width, false);
            if probe.lines <= style.lines {
                fits = middle;
            } else {
                over = middle;
            }
        }
        fits
    }

    fn unwrapped(&mut self, key: u64, text: &str, style: Style) -> Layout<()> {
        match self.laid.take(key, text) {
            Some(layout) => layout,
            None => self.build(text, style),
        }
    }

    fn build(&mut self, text: &str, style: Style) -> Layout<()> {
        let (plain, emoji) = split_system(text);
        let text = plain.as_str();
        let mut builder = self
            .layouts
            .ranged_builder(&mut self.fonts, text, 1.0, true);
        let stack = match style.family {
            Some(family) => format!("{family}, {}", self.stack),
            None => self.stack.clone(),
        };
        builder.push_default(StyleProperty::FontFamily(FontFamily::Source(
            stack.as_str().into(),
        )));
        if let Some(factor) = style.line_height {
            builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(factor)));
        }
        if style.tracking != 0.0 {
            builder.push_default(StyleProperty::LetterSpacing(style.tracking));
        }
        builder.push_default(StyleProperty::FontSize(style.size));
        builder.push_default(StyleProperty::FontWeight(FontWeight::new(style.weight)));
        if style.italic {
            builder.push_default(StyleProperty::FontStyle(FontStyle::Italic));
        }
        builder.push_default(StyleProperty::OverflowWrap(OverflowWrap::BreakWord));
        for at in variable_dashes(text) {
            builder.push(
                StyleProperty::FontFeatures(FontFeatures::Source("\"liga\" 0".into())),
                at..at + 2,
            );
        }
        for (id, (index, _)) in emoji.iter().enumerate() {
            builder.push_inline_box(InlineBox {
                id: id as u64,
                index: *index,
                width: style.size * EMOJI_ADVANCE,
                height: style.size,
                baseline: None,
                vertical_align: VerticalAlign::BASELINE,
            });
        }
        builder.build(text)
    }

    fn fit(&mut self, text: &str, style: Style, max_width: Option<f32>, glyphs: bool) -> Shaped {
        let base = unwrapped_key(text, style);
        let mut layout = self.unwrapped(base, text, style);
        let shaped = place(&mut layout, &split_system(text).1, style, max_width, glyphs);
        self.laid.put(base, text, layout);
        if style.lines == 0 || shaped.lines <= style.lines {
            return shaped;
        }
        let chars: Vec<char> = text.chars().collect();
        let length = self.longest_fit(&chars, style, max_width);
        self.layout_once(&clipped(&chars, length), style, max_width, glyphs)
    }

    fn layout_once(
        &mut self,
        text: &str,
        style: Style,
        max_width: Option<f32>,
        glyphs: bool,
    ) -> Shaped {
        let emoji = split_system(text).1;
        if text.len() > REUSED_PROBE {
            return place(&mut self.build(text, style), &emoji, style, max_width, glyphs);
        }
        let base = unwrapped_key(text, style);
        let mut layout = self.unwrapped(base, text, style);
        let shaped = place(&mut layout, &emoji, style, max_width, glyphs);
        self.laid.put(base, text, layout);
        shaped
    }
}

fn split_system(text: &str) -> (String, Emoji) {
    if emoji::system().is_some() {
        emoji::split(text)
    } else {
        (text.to_owned(), Vec::new())
    }
}

fn break_lines(layout: &mut Layout<()>, max_width: Option<f32>) {
    let max_width = max_width.map(|width| match width > 0.0 {
        true => width,
        false => layout.calculate_content_widths().min,
    });
    layout.break_all_lines(max_width);
}

fn place(
    layout: &mut Layout<()>,
    emoji: &[(usize, Arc<str>)],
    style: Style,
    max_width: Option<f32>,
    glyphs: bool,
) -> Shaped {
    break_lines(layout, max_width);
    layout.set_alignment(
        match style.align {
            Align::Start => parley::Alignment::Start,
            Align::Center => parley::Alignment::Center,
            Align::End => parley::Alignment::End,
        },
        parley::AlignmentOptions::default(),
    );

    let mut placed = Vec::new();
    let mut rules = Vec::new();
    for line in layout.lines() {
        if !glyphs {
            break;
        }
        let metrics = line.metrics();
        rules.push([
            metrics.offset,
            metrics.baseline,
            metrics.advance,
        ]);
        for item in line.items() {
            let run = match item {
                PositionedLayoutItem::GlyphRun(run) => run,
                PositionedLayoutItem::InlineBox(inline) => {
                    if let Some((_, cluster)) = emoji.get(inline.id as usize) {
                        placed.push(Glyph {
                            ink: Ink::Emoji(cluster.clone()),
                            x: inline.x,
                            y: inline.y + inline.height,
                            size: style.size,
                            slant: 0,
                        });
                    }
                    continue;
                }
            };
            let font = run.run().font();
            let synthesis = run.run().synthesis();
            let faked = style.italic && synthesis.variation_settings().next().is_some();
            let slant = synthesis
                .skew()
                .or(faked.then_some(14.0))
                .map_or(0, |degrees| degrees as i8);
            let mut x = run.offset();
            let y = run.baseline();
            for glyph in run.glyphs() {
                placed.push(Glyph {
                    ink: Ink::Font {
                        font: font.clone(),
                        id: glyph.id,
                    },
                    x: x + glyph.x,
                    y: y - glyph.y,
                    size: run.run().font_size(),
                    slant,
                });
                x += glyph.advance;
            }
        }
    }
    Shaped {
        width: layout.width(),
        height: layout.height(),
        lines: layout.len(),
        glyphs: placed,
        rules,
    }
}

fn clipped(chars: &[char], length: usize) -> String {
    let mut kept = &chars[..length];
    while kept.last().is_some_and(|c| c.is_whitespace()) {
        kept = &kept[..kept.len() - 1];
    }
    kept.iter().collect::<String>() + "…"
}

impl Default for Shaper {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod spacing_tests {
    use super::*;

    #[test]
    fn line_height_and_tracking_change_the_measured_size() {
        let mut shaper = Shaper::new();
        let plain = Style {
            size: 20.0,
            weight: 400.0,
            line_height: None,
            italic: false,
            tracking: 0.0,
            family: None,
            align: Align::Start,
            lines: 0,
        };
        let loose = Style {
            line_height: Some(3.0),
            tracking: 5.0,
            ..plain
        };
        let (width, height) = shaper.measure("Aa Aa", plain, None);
        let (wider, taller) = shaper.measure("Aa Aa", loose, None);
        assert!(wider > width && taller > height);
    }
}
