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
