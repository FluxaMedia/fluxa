use super::*;
use fluxa_core::preferences::continue_shelf::{self, ProgressLabel};

pub(crate) fn core_home_card(item: &serde_json::Value) -> HomeCard {
    core_home_card_for_kind(item, HomeRowKind::Poster)
}

pub(crate) fn core_home_card_for_kind(item: &serde_json::Value, kind: HomeRowKind) -> HomeCard {
    core_home_card_with_raw(item, kind, CardRaw::from(item.clone()))
}

pub(crate) fn shared_cards(
    holder: Option<std::sync::Arc<serde_json::Value>>,
    key: &'static str,
    items: &[serde_json::Value],
    from: usize,
    kind: HomeRowKind,
) -> Vec<HomeCard> {
    let source = holder
        .as_ref()
        .and_then(|holder| holder.get(key))
        .and_then(serde_json::Value::as_array);
    items
        .iter()
        .enumerate()
        .skip(from)
        .map(|(index, item)| {
            let shared = holder.as_ref().filter(|_| {
                source
                    .and_then(|source| source.get(index))
                    .is_some_and(|candidate| std::ptr::eq(candidate, item))
            });
            match shared {
                Some(holder) => {
                    core_home_card_with_raw(item, kind, CardRaw::at(holder, key, index))
                }
                None => core_home_card_for_kind(item, kind),
            }
        })
        .collect()
}

pub(crate) fn core_home_card_with_raw(
    item: &serde_json::Value,
    kind: HomeRowKind,
    raw: CardRaw,
) -> HomeCard {
    let progress = item
        .get("resumeProgressPercent")
        .and_then(serde_json::Value::as_f64)
        .map(|value| value as f32 / 100.0)
        .or_else(|| {
            let offset = item.get("timeOffset").and_then(serde_json::Value::as_f64)?;
            let duration = item.get("duration").and_then(serde_json::Value::as_f64)?;
            (duration > 0.0).then_some((offset / duration) as f32)
        })
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
    let progress = if progress > 0.0 {
        progress.max(0.02)
    } else {
        progress
    };
    HomeCard {
        id: value_string(item, "id"),
        item_type: value_string(item, "type"),
        title: first_value_string(item, &["name", "title"])
            .unwrap_or_else(|| "Untitled".to_owned()),
        subtitle: first_value_string(item, &["episodeLabel", "lastEpisodeName", "releaseLabel"])
            .or_else(|| value_display(item, "year"))
            .or_else(|| {
                value_display(item, "releaseInfo").filter(|_| matches!(kind, HomeRowKind::Continue))
            })
            .unwrap_or_default(),
        progress,
        artwork_url: if matches!(kind, HomeRowKind::Continue) {
            first_value_string(
                item,
                continue_shelf::artwork_keys(&serde_json::Value::Null),
            )
        } else {
            first_value_string(
                item,
                &[
                    "poster",
                    "posterUrl",
                    "resolvedPosterUrl",
                    "artworkUrl",
                    "background",
                    "backgroundUrl",
                    "backdrop",
                    "backdropUrl",
                ],
            )
        },
        collection_shape: if matches!(kind, HomeRowKind::Collection) {
            first_value_string(item, &["reason", "shape", "tileShape"])
        } else {
            None
        },
        hide_title: item
            .get("hideTitle")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        motion_url: if matches!(kind, HomeRowKind::Collection) {
            value_string(item, "focusGifUrl")
        } else {
            None
        },
        motion_enabled: item
            .get("focusGifEnabled")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true),
        overlay: if matches!(kind, HomeRowKind::Collection) {
            Default::default()
        } else {
            crate::widgets::poster_overlay::poster_facts(item)
        },
        logo_url: first_value_string(item, &["logo", "logoUrl", "clearLogo", "titleLogo"]),
        backdrop_url: first_value_string(
            item,
            &["background", "backgroundUrl", "backdrop", "backdropUrl"],
        ),
        poster_shape: value_string(item, "posterShape"),
        trailers: super::home_snapshot::trailer_urls(item),
        meta: hero_meta_line(item, "en"),
        synopsis: first_value_string(item, &["description", "overview"]).unwrap_or_default(),
        raw,
        row_kind: kind,
        detail: String::new(),
        episodes: String::new(),
        upcoming: matches!(kind, HomeRowKind::Continue)
            && item
                .get("upcoming")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
    }
}

fn compact_duration(seconds: i64) -> String {
    let minutes = (seconds.max(0) + 59) / 60;
    match minutes {
        0..60 => format!("{minutes}m"),
        60..2880 if minutes % 60 == 0 => format!("{}h", minutes / 60),
        60..2880 => format!("{}h {}m", minutes / 60, minutes % 60),
        _ => format!("{}d", minutes / 1440),
    }
}

pub(crate) fn continue_detail(
    item: &serde_json::Value,
    language: &str,
    label: ProgressLabel,
) -> (String, String) {
    if item
        .get("upcoming")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        let airs_at = item.get("airsAt").and_then(serde_json::Value::as_i64);
        let now = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as i64)
            .unwrap_or(0);
        let airs = airs_at
            .map(|at| {
                localized("home.cw.airs_in", language)
                    .replace("%s", &compact_duration((at - now) / 1000))
            })
            .unwrap_or_default();
        return (airs, String::new());
    }
    let mut detail = String::new();
    let offset = item.get("timeOffset").and_then(serde_json::Value::as_f64);
    let duration = item.get("duration").and_then(serde_json::Value::as_f64);
    if let (Some(offset), Some(duration)) = (offset, duration)
        && offset > 0.0
        && duration > offset
    {
        let percent = (offset / duration * 100.0).round() as i64;
        let percent = percent.max(1);
        let (key, value) = match label {
            ProgressLabel::TimeLeft => (
                "home.cw.time_left",
                compact_duration((duration - offset) as i64),
            ),
            ProgressLabel::TimeWatched => {
                ("home.cw.time_watched", compact_duration(offset as i64))
            }
            ProgressLabel::PercentLeft => (
                "home.cw.percent_left",
                format!("{}%", (100 - percent).max(1)),
            ),
            ProgressLabel::PercentWatched => {
                ("home.cw.percent_watched", format!("{percent}%"))
            }
        };
        detail = localized(key, language).replace("%s", &value);
    }
    let is_episode = item.get("lastVideoId").is_some_and(|id| id.is_string())
        || item
            .get("lastEpisodeNumber")
            .is_some_and(|number| number.is_number());
    if detail.is_empty() && is_episode && offset.unwrap_or(0.0) <= 0.0 {
        detail = localized("auto.up_next", language);
    }
    let episodes = match item.get("newEpisodes").and_then(serde_json::Value::as_i64) {
        Some(count) if count > 9 => "9+".to_owned(),
        Some(count) if count > 0 => format!("+{count}"),
        _ => String::new(),
    };
    (detail, episodes)
}

pub(crate) fn value_string(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
}

pub(crate) fn value_display(value: &serde_json::Value, key: &str) -> Option<String> {
    value.get(key).and_then(|raw| match raw {
        serde_json::Value::String(value) => Some(value.clone()),
        serde_json::Value::Number(value) => Some(value.to_string()),
        _ => None,
    })
}

pub(crate) fn first_value_string(value: &serde_json::Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| value_string(value, key))
}

pub(crate) fn mdblist_ratings(value: &serde_json::Value) -> Vec<(String, String)> {
    let Some(mdblist) = value
        .get("mdblistRatings")
        .and_then(serde_json::Value::as_object)
    else {
        return Vec::new();
    };
    let sources = [
        ("imdb", "IMDb", 1),
        ("tmdb", "TMDB", 0),
        ("trakt", "Trakt", 0),
        ("tomatoes", "Rotten Tomatoes", 0),
        ("popcorn", "Audience", 0),
        ("metacritic", "Metacritic", 2),
        ("metacriticuser", "Metacritic Users", 1),
        ("letterboxd", "Letterboxd", 1),
        ("myanimelist", "MyAnimeList", 1),
    ];
    sources
        .into_iter()
        .filter_map(|(key, label, precision)| {
            let value = mdblist.get(key).and_then(serde_json::Value::as_f64)?;
            let value = match precision {
                0 => format!("{}%", value.round() as i64),
                1 => format!("{value:.1}"),
                _ => format!("{}", value.round() as i64),
            };
            Some((label.to_owned(), value))
        })
        .collect()
}

fn series_counts(value: &serde_json::Value, language: &str) -> (Option<String>, Option<String>) {
    let videos = value
        .get("videos")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut seasons = std::collections::BTreeSet::new();
    let mut episodes = 0;
    for video in videos {
        let season = video
            .get("season")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        if season > 0 {
            seasons.insert(season);
            episodes += 1;
        }
    }
    let counted = |count: usize, one: &str, many: &str| {
        (count > 0).then(|| {
            let key = if count == 1 { one } else { many };
            format!("{count} {}", localized(key, language))
        })
    };
    (
        counted(seasons.len(), "auto.season", "auto.seasons"),
        counted(episodes, "auto.episode", "auto.episodes"),
    )
}

pub(crate) fn hero_meta_line(value: &serde_json::Value, language: &str) -> String {
    let series = matches!(
        value_string(value, "type").as_deref(),
        Some("series" | "tv" | "show")
    )
    .then(|| localized("auto.series", language));
    let year = value
        .get("year")
        .and_then(serde_json::Value::as_i64)
        .map(|year| year.to_string())
        .or_else(|| value_string(value, "year"));
    let runtime = value_string(value, "runtime").or_else(|| {
        value
            .get("duration")
            .and_then(serde_json::Value::as_i64)
            .filter(|duration| *duration > 0)
            .map(|duration| format!("{}min", duration / 60))
    });
    let genres = value
        .get("genres")
        .and_then(serde_json::Value::as_array)
        .map(|genres| {
            genres
                .iter()
                .filter_map(serde_json::Value::as_str)
                .filter(|genre| !genre.eq_ignore_ascii_case("tv movie"))
                .take(2)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .filter(|genres| !genres.is_empty());
    let (seasons, episodes) = if series.is_some() {
        series_counts(value, language)
    } else {
        (None, None)
    };
    [series, seasons, episodes, year, runtime, genres]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(test)]
mod tests {
    use super::{ProgressLabel, continue_detail};
    use serde_json::json;

    #[test]
    fn new_episode_badge_stops_at_nine() {
        let badge = |count| continue_detail(&json!({"newEpisodes": count}), "en", ProgressLabel::TimeLeft).1;
        assert_eq!(badge(3), "+3");
        assert_eq!(badge(9), "+9");
        assert_eq!(badge(12), "9+");
        assert_eq!(badge(0), "");
    }
}
