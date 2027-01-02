use super::helpers::{parse, str_field};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

const RESOLVED_HIGH_RATIO: f64 = 0.995;
const RESOLVED_MAX_POSITION_MS: f64 = 1000.0;
const FINISHED_RATIO: f64 = 0.95;

pub(crate) fn library_to_watchlist_json(args_json: &str) -> Option<String> {
    let args = parse(args_json)?;
    let library = args.get("library")?.as_array()?.clone();
    let watchlist: Vec<Value> = library
        .iter()
        .map(|item| {
            let mut out = Map::new();
            out.insert(
                "id".into(),
                item.get("content_id").cloned().unwrap_or(Value::Null),
            );
            out.insert(
                "name".into(),
                item.get("name").cloned().unwrap_or(Value::Null),
            );
            out.insert(
                "type".into(),
                item.get("content_type").cloned().unwrap_or(Value::Null),
            );
            for (dst, src) in [
                ("poster", "poster"),
                ("background", "background"),
                ("description", "description"),
                ("releaseInfo", "release_info"),
                ("imdbRating", "imdb_rating"),
            ] {
                if let Some(v) = item.get(src).filter(|v| !v.is_null()) {
                    out.insert(dst.into(), v.clone());
                }
            }
            if let Some(genres) = item.get("genres").and_then(Value::as_array)
                && !genres.is_empty()
            {
                out.insert("genres".into(), Value::Array(genres.clone()));
            }
            out.insert("inWatchlist".into(), Value::Bool(true));
            Value::Object(out)
        })
        .collect();
    Some(Value::Array(watchlist).to_string())
}

pub(super) fn episode_video<'a>(meta: &'a Value, entry: &Value) -> Option<&'a Value> {
    let video_id = entry.get("video_id").and_then(Value::as_str);
    let season = entry.get("season").and_then(Value::as_i64);
    let episode = entry.get("episode").and_then(Value::as_i64);
    meta.get("videos")?.as_array()?.iter().find(|video| {
        video_id.is_some() && video.get("id").and_then(Value::as_str) == video_id
            || season.is_some()
                && video.get("season").and_then(Value::as_i64) == season
                && video_episode_number(video) == episode
    })
}

pub(crate) fn progress_meta_needs_json(args_json: &str) -> Option<String> {
    let args = parse(args_json)?;
    let watch_progress = args.get("watchProgress")?.as_array()?.clone();
    let library = args
        .get("library")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let library_by_identity: std::collections::HashMap<String, &Value> = library
        .iter()
        .filter_map(|item| {
            let id = item.get("content_id")?.as_str()?.trim();
            let content_type = item.get("content_type")?.as_str()?.trim();
            (!id.is_empty() && !content_type.is_empty())
                .then(|| (format!("{}:{id}", content_type.to_ascii_lowercase()), item))
        })
        .collect();

    let mut seen = HashSet::new();
    let needs: Vec<Value> = watch_progress
        .iter()
        .filter_map(|e| {
            let content_id = e.get("content_id")?.as_str()?.trim();
            let content_type = e.get("content_type")?.as_str()?.trim();
            if content_id.is_empty() || content_type.is_empty() || !seen.insert((content_id, content_type)) {
                return None;
            }
            let library_item = library_by_identity.get(&format!("{}:{content_id}", content_type.to_ascii_lowercase()));
            let useful_name = library_item
                .and_then(|item| item.get("name"))
                .and_then(Value::as_str)
                .map(str::trim)
                .is_some_and(|name| !name.is_empty() && !name.eq_ignore_ascii_case(content_id));
            let has_artwork = library_item.is_some_and(|item| {
                ["poster", "background"].into_iter().any(|field| {
                    item.get(field).and_then(Value::as_str).is_some_and(|value| !value.trim().is_empty())
                })
            });
            let is_series = matches!(content_type.to_ascii_lowercase().as_str(), "series" | "show" | "tv" | "anime");
            let has_episode = e.get("video_id").and_then(Value::as_str).is_some_and(|value| !value.trim().is_empty())
                || (e.get("season").and_then(Value::as_i64).is_some() && e.get("episode").and_then(Value::as_i64).is_some());
            if useful_name && has_artwork && !(is_series && has_episode) {
                return None;
            }
            let progress_key = e.get("progress_key").and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| match (e.get("season").and_then(Value::as_i64), e.get("episode").and_then(Value::as_i64)) {
                    (Some(season), Some(episode)) => format!("{content_id}_s{season}e{episode}"),
                    _ => content_id.to_string(),
                });
            Some(json!({ "contentId": content_id, "contentType": content_type, "progressKey": progress_key }))
        })
        .collect();
    let mut needs = needs;
    for item in &library {
        let (Some(id), Some(content_type)) = (
            item.get("content_id")
                .and_then(Value::as_str)
                .map(str::trim),
            item.get("content_type")
                .and_then(Value::as_str)
                .map(str::trim),
        ) else {
            continue;
        };
        let has_genres = item
            .get("genres")
            .and_then(Value::as_array)
            .is_some_and(|genres| !genres.is_empty());
        if id.is_empty()
            || content_type.is_empty()
            || has_genres
            || !seen.insert((id, content_type))
        {
            continue;
        }
        needs.push(json!({ "contentId": id, "contentType": content_type, "progressKey": id }));
    }
    Some(Value::Array(needs).to_string())
}

fn is_resolved_up_next(position: f64, duration: f64) -> bool {
    if position < RESOLVED_MAX_POSITION_MS {
        return true;
    }
    duration > 0.0 && position / duration >= RESOLVED_HIGH_RATIO
}

fn video_episode_number(video: &Value) -> Option<i64> {
    video
        .get("episode")
        .or_else(|| video.get("number"))
        .and_then(Value::as_i64)
}

/// Finds the next released episode after `(current_season, current_episode)` in
/// an addon's episode list, matching Nuvio's own client-side Up Next resolution.
fn find_next_episode(
    current_season: i64,
    current_episode: i64,
    videos: &[Value],
) -> Option<&Value> {
    videos
        .iter()
        .filter(|video| {
            let season = video.get("season").and_then(Value::as_i64).unwrap_or(0);
            let episode = video_episode_number(video).unwrap_or(0);
            season > current_season || (season == current_season && episode > current_episode)
        })
        .min_by_key(|video| {
            (
                video.get("season").and_then(Value::as_i64).unwrap_or(0),
                video_episode_number(video).unwrap_or(0),
            )
        })
}

/// Resolves the live Continue Watching sync feed the same way `progress_entry`
/// resolves the one-time account import: an episode at/above the completion
/// ratio is rolled forward to the next released episode (Nuvio's own client
/// does this before ever surfacing a row, so a finished S1E2 never shows up as
/// an "almost done" resume card, it becomes a progress-less S1E3 Up Next row).
/// Entries still genuinely in progress pass through unchanged; a resolved
/// entry with no next episode in the addon's video list is dropped.
pub(crate) fn resolve_continue_watching_json(args_json: &str) -> Option<String> {
    let args = parse(args_json)?;
    let progress = args.get("progress")?.as_array()?;
    let history = args
        .get("history")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let resolved = resolve_continue_watching(
        progress,
        progress,
        args.get("addonMetas").and_then(Value::as_object),
        history,
    );
    serde_json::to_string(&Value::Array(resolved)).ok()
}

pub(super) fn resolve_continue_watching(
    progress: &[Value],
    rows: &[Value],
    addon_metas: Option<&Map<String, Value>>,
    history: &[Value],
) -> Vec<Value> {
    let empty = Map::new();
    let addon_metas = addon_metas.unwrap_or(&empty);
    progress
        .iter()
        .filter_map(|entry| {
            let content_id = str_field(entry, "content_id")?;
            let position = entry.get("position").and_then(Value::as_f64).unwrap_or(0.0);
            let duration = entry.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
            let season = entry.get("season").and_then(Value::as_i64);
            let episode = entry.get("episode").and_then(Value::as_i64);
            let watched_since = season
                .zip(episode)
                .and_then(|current| watched_since(entry, content_id, history, current));
            let anchor = match (watched_since, season.zip(episode)) {
                (Some(watched), _) => watched,
                (None, Some(current)) if is_resolved_up_next(position, duration) => current,
                _ => return Some(entry.clone()),
            };
            let videos = addon_metas
                .get(content_id)
                .and_then(|m| m.get("videos"))
                .and_then(Value::as_array)?;
            let next = find_next_episode(anchor.0, anchor.1, videos)?;
            Some(up_next_entry(entry, rows, content_id, next, anchor))
        })
        .collect()
}

fn watched_since(
    entry: &Value,
    content_id: &str,
    history: &[Value],
    current: (i64, i64),
) -> Option<(i64, i64)> {
    let since = entry
        .get("last_watched")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    history
        .iter()
        .filter(|item| str_field(item, "content_id") == Some(content_id))
        .filter(|item| item.get("watched_at").and_then(Value::as_i64).unwrap_or(0) >= since)
        .filter_map(|item| {
            Some((
                item.get("season").and_then(Value::as_i64)?,
                item.get("episode").and_then(Value::as_i64)?,
            ))
        })
        .filter(|watched| *watched >= current)
        .max()
}

/// Position and length of an episode that was started but not finished.
fn unfinished(rows: &[Value], content_id: &str, season: i64, episode: i64) -> Option<(i64, i64)> {
    let row = rows.iter().find(|row| {
        str_field(row, "content_id") == Some(content_id)
            && row.get("season").and_then(Value::as_i64) == Some(season)
            && row.get("episode").and_then(Value::as_i64) == Some(episode)
    })?;
    let position = row.get("position").and_then(Value::as_i64)?;
    let duration = row.get("duration").and_then(Value::as_i64)?;
    (position as f64 >= RESOLVED_MAX_POSITION_MS
        && (position as f64) < duration as f64 * FINISHED_RATIO)
        .then_some((position, duration))
}

fn up_next_entry(
    entry: &Value,
    rows: &[Value],
    content_id: &str,
    next: &Value,
    anchor: (i64, i64),
) -> Value {
    let next_season = next
        .get("season")
        .and_then(Value::as_i64)
        .unwrap_or(anchor.0);
    let next_episode = video_episode_number(next).unwrap_or(anchor.1 + 1);
    let next_video_id = str_field(next, "id")
        .map(str::to_string)
        .unwrap_or_else(|| format!("{content_id}:{next_season}:{next_episode}"));
    let (position, duration) =
        unfinished(rows, content_id, next_season, next_episode).unwrap_or((0, 0));
    let mut out = entry.clone();
    if let Value::Object(map) = &mut out {
        map.insert("video_id".into(), Value::String(next_video_id));
        map.insert("season".into(), json!(next_season));
        map.insert("episode".into(), json!(next_episode));
        map.insert("position".into(), json!(position));
        map.insert("duration".into(), json!(duration));
        map.insert(
            "progress_key".into(),
            Value::String(format!("{content_id}_s{next_season}e{next_episode}")),
        );
    }
    out
}
