use super::helpers::parse;
use super::progress_sync::*;
use serde_json::{Value, json};

pub(crate) fn provider_library_snapshot_json(args_json: &str) -> Option<String> {
    let args = parse(args_json)?;
    let library = args.get("library")?.as_array()?.clone();
    let rows = args.get("progress")?.as_array()?;
    let progress = super::delta_state::projection(rows);
    let metas = args.get("metas").and_then(Value::as_object);
    let mut watchlist: Value = serde_json::from_str(&library_to_watchlist_json(
        &json!({"library": library.clone()}).to_string(),
    )?)
    .ok()?;
    for entry in watchlist
        .as_array_mut()?
        .iter_mut()
        .filter_map(Value::as_object_mut)
    {
        let Some(meta) = entry
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| metas?.get(id))
        else {
            continue;
        };
        for field in ["genres", "releaseInfo", "imdbRating"] {
            let missing = entry.get(field).is_none_or(|value| value.is_null());
            if let Some(value) = meta.get(field).filter(|value| missing && !value.is_null()) {
                entry.insert(field.to_owned(), value.clone());
            }
        }
    }
    let history = args
        .get("watched")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let watching = Value::Array(resolve_continue_watching(&progress, rows, metas, history));
    let library_by_id: std::collections::HashMap<&str, &Value> = library
        .iter()
        .filter_map(|item| Some((item.get("content_id")?.as_str()?, item)))
        .collect();
    let watching = watching
        .as_array()?
        .iter()
        .map(|entry| {
            let mut out = entry.as_object().cloned().unwrap_or_default();
            if let Some(content_id) = entry.get("content_id").and_then(Value::as_str) {
                if let Some(meta) = metas.and_then(|metas| metas.get(content_id)) {
                    for field in [
                        "name",
                        "poster",
                        "background",
                        "description",
                        "releaseInfo",
                        "genres",
                    ] {
                        if let Some(value) = meta.get(field).filter(|value| !value.is_null()) {
                            out.insert(field.to_owned(), value.clone());
                        }
                    }
                    if let Some(logo) = meta.get("logo").filter(|value| !value.is_null()) {
                        out.insert("titleLogo".to_owned(), logo.clone());
                    }
                    if let Some(video) = episode_video(meta, entry) {
                        let text = |field| {
                            video
                                .get(field)
                                .and_then(Value::as_str)
                                .filter(|value| !value.trim().is_empty())
                        };
                        if let Some(thumbnail) = text("thumbnail") {
                            out.insert("lastEpisodeThumbnail".into(), json!(thumbnail));
                        }
                        if let Some(name) = text("name").or_else(|| text("title")) {
                            out.insert("lastEpisodeName".into(), json!(name));
                        }
                    }
                }
                if let Some(item) = library_by_id.get(content_id) {
                    for (target, source) in [
                        ("name", "name"),
                        ("poster", "poster"),
                        ("background", "background"),
                        ("description", "description"),
                        ("releaseInfo", "release_info"),
                        ("genres", "genres"),
                    ] {
                        if let Some(value) = item.get(source).filter(|value| !value.is_null()) {
                            out.insert(target.to_owned(), value.clone());
                        }
                    }
                }
                out.insert("id".into(), json!(content_id));
            }
            if let Some(content_type) = entry.get("content_type") {
                out.insert("type".into(), content_type.clone());
            }
            out.insert(
                "timeOffset".into(),
                json!(
                    entry
                        .get("position")
                        .and_then(Value::as_i64)
                        .unwrap_or_default()
                        / 1000
                ),
            );
            out.insert(
                "duration".into(),
                json!(
                    entry
                        .get("duration")
                        .and_then(Value::as_i64)
                        .unwrap_or_default()
                        / 1000
                ),
            );
            let (video_id, season) = crate::catalog::identity::repair_episode_ref(
                entry.get("video_id").and_then(Value::as_str),
                entry.get("season").and_then(Value::as_i64),
                entry.get("episode").and_then(Value::as_i64),
            );
            if let Some(video_id) = video_id {
                out.insert("videoId".into(), json!(video_id));
                out.insert("lastVideoId".into(), json!(video_id));
            }
            if let Some(season) = season {
                out.insert("lastEpisodeSeason".into(), json!(season));
            }
            if let Some(episode) = entry.get("episode").filter(|value| !value.is_null()) {
                out.insert("lastEpisodeNumber".into(), episode.clone());
            }
            Value::Object(out)
        })
        .collect::<Vec<_>>();
    let watched = args
        .get("watched")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item.get("content_id")?.as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            let key = match (
                item.get("season").and_then(Value::as_i64),
                item.get("episode").and_then(Value::as_i64),
            ) {
                (Some(season), Some(episode)) => {
                    match crate::catalog::identity::repair_episode_ref(
                        None,
                        Some(season),
                        Some(episode),
                    ) {
                        (Some(kitsu), None) => kitsu,
                        _ => format!("{id}:{season}:{episode}"),
                    }
                }
                _ => id.to_owned(),
            };
            Some((key, Value::Bool(true)))
        })
        .collect::<serde_json::Map<_, _>>();
    let positions = args
        .get("progress")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let video = entry.get("video_id")?.as_str()?;
            let seconds = |key: &str| Some(entry.get(key)?.as_i64()? / 1000);
            let duration = seconds("duration").filter(|duration| *duration > 0)?;
            Some((
                video.to_owned(),
                json!({"timeOffset": seconds("position")?, "duration": duration}),
            ))
        })
        .collect::<serde_json::Map<_, _>>();
    serde_json::to_string(&json!({
        "progress": positions,
        "watchlist": watchlist,
        "continueWatching": watching,
        "liked": [],
        "watched": watched,
        "dropped": [],
        "completed": [],
    }))
    .ok()
}
