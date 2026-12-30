use super::*;
use serde_json::{Value, json};

/// Given a library JSON and a set of just-watched video IDs, update `lastWatchedEpisodes`.
/// Returns the updated library as JSON.
pub(crate) fn remember_last_watched_episodes_json(
    lib_json: &str,
    watched_ids_json: &str,
) -> String {
    let mut lib: Value = serde_json::from_str(lib_json).unwrap_or(json!({}));
    let watched_ids: std::collections::HashSet<String> = serde_json::from_str(watched_ids_json)
        .ok()
        .and_then(|v: Value| {
            v.as_array().map(|arr| {
                arr.iter()
                    .filter_map(|s| s.as_str().map(str::to_string))
                    .collect()
            })
        })
        .unwrap_or_default();
    let progress = lib
        .get("progress")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut last_watched = lib
        .get("lastWatchedEpisodes")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (series_id, raw) in &progress {
        let video_id = raw.get("lastVideoId").and_then(Value::as_str).unwrap_or("");
        if video_id.is_empty() || !watched_ids.contains(video_id) {
            continue;
        }
        let meta = match raw.get("meta") {
            Some(m) if m.get("type").and_then(Value::as_str) == Some("series") => m,
            _ => continue,
        };
        last_watched.insert(series_id.clone(), json!({
            "meta": meta,
            "lastVideoId": video_id,
            "lastEpisodeName": raw.get("lastEpisodeName").cloned().unwrap_or(Value::Null),
            "lastEpisodeSeason": raw.get("lastEpisodeSeason").cloned().unwrap_or(Value::Null),
            "lastEpisodeNumber": raw.get("lastEpisodeNumber").cloned().unwrap_or(Value::Null),
            "lastEpisodeThumbnail": raw.get("lastEpisodeThumbnail").cloned().unwrap_or(Value::Null),
            "watchedAt": format!("{:.3}", jiff::Timestamp::now()),
        }));
    }
    if let Some(obj) = lib.as_object_mut() {
        obj.insert(
            "lastWatchedEpisodes".to_string(),
            Value::Object(last_watched),
        );
    }
    serde_json::to_string(&lib).unwrap_or_else(|_| lib_json.to_string())
}

/// Returns the next episode after (current_season, current_episode).
/// If released_only is true, episodes whose `released` date is in the future
/// (relative to now_ms) are excluded.
pub(crate) fn resolve_next_episode_json(
    videos_json: &str,
    current_season: i64,
    current_episode: i64,
    now_ms: i64,
    released_only: bool,
) -> Option<String> {
    let videos: Vec<Value> = serde_json::from_str(videos_json).ok()?;
    let filtered: Vec<&Value> = videos
        .iter()
        .filter(|v| !released_only || is_episode_released(v, now_ms))
        .collect();
    let next = first_episode_after(
        &filtered.into_iter().cloned().collect::<Vec<_>>(),
        current_season,
        current_episode,
    )?;
    serde_json::to_string(&next).ok()
}

/// Formats a "S1:E2 Episode Name" line from the episode progress fields.
/// Falls back to parsing season/episode from lastVideoId when the explicit
/// season/episode numbers are absent.
pub(crate) fn format_episode_line_json(
    last_episode_name: Option<&str>,
    last_episode_season: Option<i64>,
    last_episode_number: Option<i64>,
    last_video_id: Option<&str>,
) -> String {
    // An anime video ID (`kitsu:44382:8`) has the show, not a season, in the
    // middle; older builds also saved that number as the season.
    let (repaired_id, mut season) = crate::catalog::identity::repair_episode_ref(
        last_video_id,
        last_episode_season,
        last_episode_number,
    );
    let anime = repaired_id
        .as_deref()
        .is_some_and(|id| crate::catalog::identity::anime_part_episode(id).is_some());
    let mut episode = last_episode_number.or_else(|| {
        repaired_id
            .as_deref()
            .and_then(crate::catalog::identity::anime_part_episode)
            .map(|(_, episode)| episode)
    });

    if let Some(show) = last_video_id
        .and_then(crate::catalog::identity::anime_episode)
        .and_then(|(show, _)| show.rsplit_once(':'))
        && season.is_some_and(|season| season.to_string() == show.1)
    {
        season = None;
    }

    if !anime
        && (season.is_none() || episode.is_none())
        && let Some(id) = last_video_id.filter(|id| !id.is_empty())
        && let Some((_, s, e)) = crate::parse_episode_locator(id)
        && s > 0
        && e > 0
    {
        let (s, e) = (i64::from(s), i64::from(e));
        if season.is_none() {
            season = Some(s);
        }
        if episode.is_none() {
            episode = Some(e);
        }
    }

    let code = match (season, episode) {
        (Some(0), Some(e)) => format!("E{e}"),
        (Some(s), Some(e)) => format!("S{s}:E{e}"),
        (None, Some(e)) if anime => format!("E{e}"),
        _ => String::new(),
    };
    let mut name = last_episode_name.map(str::trim).unwrap_or("").to_string();
    if !code.is_empty() {
        while let Some(rest) = name.strip_prefix(&format!("{code} ")) {
            name = rest.trim_start().to_string();
        }
    }
    [code, name]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod anime_episode_line_tests {
    use super::format_episode_line_json;

    #[test]
    fn anime_ids_show_no_season() {
        assert_eq!(
            format_episode_line_json(Some("Backlighting Is the Best"), Some(44382), Some(8), Some("kitsu:44382:8")),
            "E8 Backlighting Is the Best"
        );
        assert_eq!(
            format_episode_line_json(Some("26. Miyuki"), None, None, Some("kitsu:43691:2")),
            "E2 26. Miyuki"
        );
        assert_eq!(
            format_episode_line_json(None, Some(49194), Some(2), Some("tt7263328:49194:2")),
            "E2"
        );
        assert_eq!(format_episode_line_json(Some("Pilot"), Some(1), Some(1), Some("tt1:1:1")), "S1:E1 Pilot");
    }
}
