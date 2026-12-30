use serde_json::Value;

use crate::poster_sashes::{ordered, swapped};

pub const ORDER_KEY: &str = "posterRatingOrder";
pub const SOURCES: [&str; 9] = [
    "imdb",
    "tomatoes",
    "letterboxd",
    "metacritic",
    "trakt",
    "popcorn",
    "tmdb",
    "rogerebert",
    "myanimelist",
];

pub fn toggle_key(source: &str) -> Option<&'static str> {
    match source {
        "imdb" => Some("posterLogoImdb"),
        "tomatoes" => Some("posterLogoTomatoes"),
        "letterboxd" => Some("posterLogoLetterboxd"),
        "metacritic" => Some("posterLogoMetacritic"),
        "trakt" => Some("posterLogoTrakt"),
        "popcorn" => Some("posterLogoPopcorn"),
        "tmdb" => Some("posterLogoTmdb"),
        "rogerebert" => Some("posterLogoRogerebert"),
        "myanimelist" => Some("posterLogoMyanimelist"),
        _ => None,
    }
}

pub fn enabled(values: &Value, source: &str) -> bool {
    toggle_key(source)
        .and_then(|key| values.get(key))
        .and_then(Value::as_bool)
        .unwrap_or_else(|| SOURCES[..5].contains(&source))
}

pub fn rows(values: &Value) -> Vec<(&'static str, bool)> {
    ordered(values, ORDER_KEY, &SOURCES)
        .into_iter()
        .map(|source| (source, enabled(values, source)))
        .collect()
}

pub fn moved(values: &Value, source: &str, delta: isize) -> Option<String> {
    swapped(ordered(values, ORDER_KEY, &SOURCES), source, delta)
}
