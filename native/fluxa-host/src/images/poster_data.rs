use std::collections::HashSet;
use std::sync::{Arc, mpsc::Receiver};
use std::time::Duration;

use serde_json::Value;
use web_time::Instant;

use crate::RendererState;

const TRENDING_REFRESH: Duration = Duration::from_secs(6 * 60 * 60);
const MDBLIST_BATCH: usize = 200;
const TEXTLESS_BATCH: usize = 24;

#[derive(Default)]
pub(crate) struct PosterData {
    enrichment: Arc<fluxa_ui::Enrichment>,
    trending_rx: Option<Receiver<Vec<Value>>>,
    trending_at: Option<(Instant, String)>,
    graded_rx: Vec<Receiver<Vec<Value>>>,
    textless_rx: Vec<Receiver<Vec<Value>>>,
    textless_requested: HashSet<String>,
    cert_rx: Vec<Receiver<Vec<Value>>>,
    cert_requested: HashSet<String>,
    cinema_rx: Vec<Receiver<Vec<Value>>>,
    cinema_requested: HashSet<String>,
    cert_country: String,
    requested: HashSet<String>,
    mdblist_key: String,
    dirty: bool,
}

fn preset(name: &str) -> &'static [(&'static str, &'static str)] {
    match name {
        "clean" => &[
            ("posterRatingPosition", "clean"),
            ("posterSashStyle", "chip"),
            ("posterNotchStyle", "frosted"),
            ("posterTopGradient", "low"),
            ("posterScoreScale", "ten"),
        ],
        "classic" => &[
            ("posterRatingPosition", "bar"),
            ("posterSashStyle", "diagonal"),
            ("posterTopGradient", "off"),
            ("posterScoreScale", "ten"),
        ],
        "cinema" => &[
            ("posterRatingPosition", "band"),
            ("posterSashStyle", "notch"),
            ("posterNotchStyle", "black"),
            ("posterTopGradient", "high"),
            ("posterScoreScale", "hundred"),
        ],
        "tinted" => &[
            ("posterRatingPosition", "band"),
            ("posterSashStyle", "notch"),
            ("posterNotchStyle", "tinted"),
            ("posterBandStyle", "light"),
            ("posterTopGradient", "off"),
            ("posterScoreScale", "hundred"),
        ],
        "medal" => &[
            ("posterRatingPosition", "divider"),
            ("posterSashStyle", "diagonal"),
            ("posterNotchStyle", "tinted"),
            ("posterTopGradient", "off"),
        ],
        _ => &[],
    }
}

fn apply_preset(state: &mut RendererState) {
    let name = state
        .settings
        .str_value("posterPreset")
        .unwrap_or("custom")
        .to_owned();
    for (key, value) in preset(&name) {
        crate::menus::stream_badges::set_setting(state, key, Value::String((*value).to_owned()));
    }
    if name != "custom" {
        crate::menus::stream_badges::set_setting(
            state,
            "posterPreset",
            Value::String("custom".to_owned()),
        );
    }
}

pub(crate) fn tick(state: &mut RendererState) {
    apply_preset(state);
    let data = &mut state.poster_data;
    let mut changed = false;
    if let Some(results) = data.trending_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
        data.trending_rx = None;
        if !results.is_empty() {
            Arc::make_mut(&mut data.enrichment).set_trending(&results);
            changed = true;
        }
    }
    data.graded_rx.retain(|rx| match rx.try_recv() {
        Ok(items) => {
            Arc::make_mut(&mut data.enrichment).add_mdblist(&items);
            changed = true;
            false
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => true,
        Err(_) => false,
    });
    data.textless_rx.retain(|rx| match rx.try_recv() {
        Ok(items) => {
            Arc::make_mut(&mut data.enrichment).add_textless(&items);
            changed = true;
            false
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => true,
        Err(_) => false,
    });
    data.cinema_rx.retain(|rx| match rx.try_recv() {
        Ok(items) => {
            Arc::make_mut(&mut data.enrichment).add_cinema_releases(&items);
            changed = true;
            false
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => true,
        Err(_) => false,
    });
    data.cert_rx.retain(|rx| match rx.try_recv() {
        Ok(items) => {
            Arc::make_mut(&mut data.enrichment).add_certifications(&items);
            changed = true;
            false
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => true,
        Err(_) => false,
    });
    data.dirty |= changed;
    if data.dirty
        && let Some(gpu) = state.gpu.as_ref()
    {
        fluxa_ui::set_poster_enrichment(
            &gpu.ui,
            data.enrichment.clone(),
        );
        gpu.ui.request_repaint();
        data.dirty = false;
    }

    let Some(session) = state.session.as_ref() else {
        return;
    };
    let tmdb_key = state
        .settings
        .str_value("tmdbApiKey")
        .unwrap_or_default()
        .trim();
    let trending_source = state
        .settings
        .str_value("posterTrendingSource")
        .unwrap_or("week");
    let trending_key = format!("{tmdb_key}:{trending_source}");
    let stale = data
        .trending_at
        .as_ref()
        .is_none_or(|(at, key)| *key != trending_key || at.elapsed() > TRENDING_REFRESH);
    if !tmdb_key.is_empty() && stale && data.trending_rx.is_none() {
        data.trending_at = Some((Instant::now(), trending_key));
        data.trending_rx = Some(
            session
                .executor()
                .fetch_trending(tmdb_key.to_owned(), trending_source.to_owned()),
        );
    }

    let country = state
        .settings
        .str_value("posterAgeCountry")
        .filter(|country| *country != "auto")
        .unwrap_or_default();
    if country != data.cert_country {
        data.cert_country = country.to_owned();
        data.cert_requested.clear();
        Arc::make_mut(&mut data.enrichment).clear_certifications();
    }
    if !country.is_empty()
        && !tmdb_key.is_empty()
        && state.settings.bool_value("posterAgeRating")
        && data.cert_rx.len() < 2
    {
        let mut titles = Vec::new();
        fluxa_ui::each_card(|card| {
            let Some(key) = card.overlay.art_key() else {
                return;
            };
            if titles.len() >= TEXTLESS_BATCH
                || data.enrichment.has_certification(&key)
                || !data.cert_requested.insert(key.clone())
            {
                return;
            }
            titles.push((
                key,
                card.overlay.series,
                card.overlay.tmdb,
                card.overlay.imdb.clone(),
            ));
        });
        if !titles.is_empty() {
            data.cert_rx.push(session.executor().fetch_certifications(
                tmdb_key.to_owned(),
                country.to_owned(),
                titles,
            ));
        }
    }

    if state.settings.bool_value("posterStatusBadge")
        && !tmdb_key.is_empty()
        && data.cinema_rx.len() < 2
    {
        let mut titles = Vec::new();
        fluxa_ui::each_card(|card| {
            let Some(key) = card.overlay.art_key() else {
                return;
            };
            if titles.len() >= TEXTLESS_BATCH
                || card.overlay.series
                || !card.overlay.cinema_candidate
                || !data.cinema_requested.insert(key.clone())
            {
                return;
            }
            titles.push((key, card.overlay.tmdb, card.overlay.imdb.clone()));
        });
        if !titles.is_empty() {
            data.cinema_rx.push(
                session
                    .executor()
                    .fetch_cinema_releases(tmdb_key.to_owned(), titles),
            );
        }
    }

    if state.settings.bool_value("posterTextless")
        && !tmdb_key.is_empty()
        && data.textless_rx.len() < 2
    {
        let language = state.settings.str_value("language").unwrap_or("en");
        let mut titles = Vec::new();
        fluxa_ui::each_card(|card| {
            let Some(key) = card.overlay.art_key() else {
                return;
            };
            if titles.len() >= TEXTLESS_BATCH
                || data.enrichment.has_textless(&key)
                || !data.textless_requested.insert(key.clone())
            {
                return;
            }
            titles.push((
                key,
                card.overlay.series,
                card.overlay.tmdb,
                card.overlay.imdb.clone(),
            ));
        });
        if !titles.is_empty() {
            data.textless_rx.push(session.executor().fetch_textless_art(
                tmdb_key.to_owned(),
                language.to_owned(),
                titles,
            ));
        }
    }

    let mdblist_key = state
        .settings
        .str_value("mdblistApiKey")
        .unwrap_or_default()
        .trim();
    if mdblist_key != data.mdblist_key {
        data.mdblist_key = mdblist_key.to_owned();
        data.requested.clear();
    }
    if mdblist_key.is_empty() || data.graded_rx.len() >= 2 {
        return;
    }
    let mut movies = Vec::new();
    let mut shows = Vec::new();
    fluxa_ui::each_card(|card| {
        let Some(imdb) = card.overlay.imdb.as_deref() else {
            return;
        };
        if data.enrichment.has_graded(imdb) || !data.requested.insert(imdb.to_owned()) {
            return;
        }
        let series = matches!(card.item_type.as_deref(), Some("series" | "tv" | "show"));
        let batch = if series { &mut shows } else { &mut movies };
        if batch.len() < MDBLIST_BATCH {
            batch.push(imdb.to_owned());
        } else {
            data.requested.remove(imdb);
        }
    });
    for (media_type, ids) in [("movie", movies), ("show", shows)] {
        if !ids.is_empty() {
            data.graded_rx.push(session.executor().fetch_mdblist_media(
                mdblist_key.to_owned(),
                media_type,
                ids,
            ));
        }
    }
}
