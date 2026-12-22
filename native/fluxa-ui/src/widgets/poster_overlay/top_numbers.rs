use super::*;
use std::sync::RwLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberStyle {
    Outline,
    Solid,
    Ghost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberColor {
    White,
    Gray,
    Accent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TopNumbers {
    pub all_rows: bool,
    pub count: usize,
    pub style: NumberStyle,
    pub color: NumberColor,
    pub scale: f32,
    pub beside: bool,
}

static TOP_NUMBERS: RwLock<Option<TopNumbers>> = RwLock::new(None);

pub fn set_top_numbers(numbers: Option<TopNumbers>) {
    *TOP_NUMBERS.write().unwrap() = numbers;
}

fn current_numbers() -> Option<TopNumbers> {
    *TOP_NUMBERS.read().unwrap()
}

const TRENDING_WORDS: [&str; 6] = ["trending", "top", "popular", "trend", "popüler", "en çok"];

pub fn poster_rank(title: &str, kind: HomeRowKind, index: usize) -> Option<usize> {
    rank_for(title, kind, index)
}

pub fn top_numbers_key() -> u64 {
    let mut hasher = crate::FastHasher::default();
    top_numbers_revision(&mut hasher);
    std::hash::Hasher::finish(&hasher)
}

pub(super) fn top_numbers_revision(hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    current_numbers()
        .map(|numbers| {
            (
                numbers.style as u8,
                numbers.color as u8,
                numbers.scale.to_bits(),
                numbers.beside,
            )
        })
        .hash(hasher);
}

pub(crate) fn rank_for(title: &str, kind: HomeRowKind, index: usize) -> Option<usize> {
    let numbers = current_numbers()?;
    if kind != HomeRowKind::Poster || index >= numbers.count {
        return None;
    }
    let title = title.to_lowercase();
    (numbers.all_rows || TRENDING_WORDS.iter().any(|word| title.contains(word)))
        .then_some(index + 1)
}

impl crate::SettingsModel {
    pub fn top_numbers(&self) -> Option<TopNumbers> {
        if !self.bool_value("posterTopNumbers") {
            return None;
        }
        Some(TopNumbers {
            all_rows: self.str_value("posterTopNumbersRows") == Some("all"),
            count: self
                .str_value("posterTopNumbersCount")
                .and_then(|count| count.parse().ok())
                .unwrap_or(10),
            style: match self.str_value("posterTopNumbersStyle") {
                Some("solid") => NumberStyle::Solid,
                Some("ghost") => NumberStyle::Ghost,
                _ => NumberStyle::Outline,
            },
            color: match self.str_value("posterTopNumbersColor") {
                Some("gray") => NumberColor::Gray,
                Some("accent") => NumberColor::Accent,
                _ => NumberColor::White,
            },
            scale: match self.str_value("posterTopNumbersSize") {
                Some("small") => 0.8,
                Some("large") => 1.2,
                _ => 1.0,
            },
            beside: self.str_value("posterTopNumbersPosition") != Some("overlay"),
        })
    }
}

fn beside_size(card_height: f32, scale: f32) -> f32 {
    card_height * 0.8 * scale
}

pub(crate) fn lead_width(card_height: f32, rank: usize) -> f32 {
    let Some(numbers) = current_numbers().filter(|numbers| numbers.beside) else {
        return 0.0;
    };
    rank.to_string().len() as f32 * beside_size(card_height, numbers.scale) * 0.5
}

fn number(canvas: &mut Canvas, rank: usize, size: f32, anchor: Pos2, numbers: TopNumbers) {
    let tone = match numbers.color {
        NumberColor::White => text_primary(),
        NumberColor::Gray => crate::vars::paint("top-number-gray"),
        NumberColor::Accent => crate::geometry::metrics::theme().accent,
    };
    let label = canvas.regular(&rank.to_string(), size);
    let pos = anchor - Vec2::new(label.size().x, label.size().y * 0.92);
    match numbers.style {
        NumberStyle::Outline => {
            let reach = (size * 0.03).max(1.5);
            for step in 0..12 {
                let angle = step as f32 * std::f32::consts::TAU / 12.0;
                canvas.text(&label, pos + Vec2::angled(angle) * reach, tone);
            }
            canvas.text(&label, pos, crate::geometry::metrics::theme().background);
        }
        NumberStyle::Solid => canvas.text(&label, pos, tone),
        NumberStyle::Ghost => canvas.text(&label, pos, tone.gamma_multiply(0.35)),
    }
}

pub(crate) fn number_beside(canvas: &mut Canvas, poster: Rect, rank: usize) {
    let Some(numbers) = current_numbers().filter(|numbers| numbers.beside) else {
        return;
    };
    let size = beside_size(poster.height(), numbers.scale);
    let anchor = Pos2::new(poster.left() + size * 0.06, poster.bottom());
    number(canvas, rank, size, anchor, numbers);
}

pub(crate) fn number_over(canvas: &mut Canvas, poster: Rect, rank: usize) {
    let Some(numbers) = current_numbers().filter(|numbers| !numbers.beside) else {
        return;
    };
    let size = poster.height() * 0.34 * numbers.scale;
    let anchor = Pos2::new(
        poster.left() + size * 0.2 + size * 0.5 * rank.to_string().len() as f32,
        poster.bottom() - size * 0.05,
    );
    number(canvas, rank, size, anchor, numbers);
}
