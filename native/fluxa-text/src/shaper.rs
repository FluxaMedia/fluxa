use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use parley::fontique::FontInfoOverride;
use parley::{
    FontContext, FontData, FontFamily, FontFeatures, FontWeight, InlineBox, Layout, LayoutContext,
    OverflowWrap, PositionedLayoutItem, StyleProperty, VerticalAlign,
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
    pub line_height: f32,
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
const BOLD: f32 = 700.0;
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
    style.weight.to_bits().hash(&mut hasher);
    max_width.map(f32::to_bits).hash(&mut hasher);
    (style.align as u8).hash(&mut hasher);
    style.lines.hash(&mut hasher);
    hasher.finish()
}

fn unwrapped_key(text: &str, style: Style) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    style.size.to_bits().hash(&mut hasher);
    style.weight.to_bits().hash(&mut hasher);
    hasher.finish()
}

fn math_letter(c: char) -> Option<(char, bool)> {
    let code = u32::from(c);
    let (base, offset, bold) = match code {
        0x1D400..=0x1D6A3 => {
            let (style, at) = ((code - 0x1D400) / 52, (code - 0x1D400) % 52);
            let (base, at) = if at < 26 { ('A', at) } else { ('a', at - 26) };
            (base, at, matches!(style, 0 | 2 | 4 | 7 | 9 | 11))
        }
        0x1D7CE..=0x1D7FF => {
            let (style, at) = ((code - 0x1D7CE) / 10, (code - 0x1D7CE) % 10);
            ('0', at, matches!(style, 0 | 3))
        }
        _ => return None,
    };
    Some((char::from_u32(u32::from(base) + offset)?, bold))
}

fn plain_letters(text: &str, emoji: &mut Emoji) -> (String, Vec<Range<usize>>) {
    let mut plain = String::with_capacity(text.len());
    let mut bold: Vec<Range<usize>> = Vec::new();
    let mut boxes = emoji.iter_mut().peekable();
    for (at, c) in text.char_indices() {
        if let Some((index, _)) = boxes.next_if(|(index, _)| *index == at) {
            *index = plain.len();
        }
        let (letter, heavy) = math_letter(c).unwrap_or((c, false));
        let from = plain.len();
        plain.push(letter);
        if heavy {
            match bold.last_mut() {
                Some(run) if run.end == from => run.end = plain.len(),
                _ => bold.push(from..plain.len()),
            }
        }
    }
    (plain, bold)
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
        let end = if split_system(text).1.is_empty() && !text.chars().any(|c| math_letter(c).is_some()) {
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
        let (plain, mut emoji) = split_system(text);
        let (plain, bold) = plain_letters(&plain, &mut emoji);
        let text = plain.as_str();
        let mut builder = self
            .layouts
            .ranged_builder(&mut self.fonts, text, 1.0, true);
        builder.push_default(StyleProperty::FontFamily(FontFamily::Source(
            self.stack.as_str().into(),
        )));
        builder.push_default(StyleProperty::FontSize(style.size));
        builder.push_default(StyleProperty::FontWeight(FontWeight::new(style.weight)));
        builder.push_default(StyleProperty::OverflowWrap(OverflowWrap::BreakWord));
        for run in bold {
            builder.push(StyleProperty::FontWeight(FontWeight::new(BOLD)), run);
        }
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
        let (plain, mut emoji) = split_system(text);
        plain_letters(&plain, &mut emoji);
        let shaped = place(&mut layout, &emoji, style, max_width, glyphs);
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
    for line in layout.lines() {
        if !glyphs {
            break;
        }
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
                        });
                    }
                    continue;
                }
            };
            let font = run.run().font();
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
mod tests {
    use super::*;

    #[test]
    fn math_bold_reads_as_bold_plain_letters() {
        let mut emoji = Vec::new();
        let (plain, bold) = plain_letters("\u{1D5EA}\u{1D5D8}\u{1D5D5} \u{1D5E7}\u{1D7ED} +", &mut emoji);
        assert_eq!(plain, "WEB T1 +");
        assert_eq!(bold, [0..3, 4..6]);
    }

    #[test]
    fn an_emoji_after_math_letters_keeps_its_place() {
        let mut emoji = vec![(8, "\u{1F680}".into())];
        let (plain, _) = plain_letters("\u{1D5EA}\u{1D5D8}\u{FFFC}", &mut emoji);
        assert_eq!(&plain[emoji[0].0..], "\u{FFFC}");
    }
}
