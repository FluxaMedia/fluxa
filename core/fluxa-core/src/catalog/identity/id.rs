use super::helpers::{TMDB_ID_PREFIX, imdb_regex};

// pub rather than pub(crate): re-exported under fuzz_targets for the `fuzz/`
// crate (see lib.rs). Not part of the supported public API otherwise.
#[expect(
    clippy::indexing_slicing,
    reason = "length checks guard all split-part indexing"
)]
pub fn parse_episode_locator(raw: &str) -> Option<(String, i32, i32)> {
    if let Some((show, episode)) = anime_episode(raw) {
        return Some((show.to_string(), 1, episode));
    }
    let parts = raw
        .split(':')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    if parts.len() >= 3 {
        let season = parts[parts.len() - 2].parse::<i32>().ok()?;
        let episode = parts[parts.len() - 1].parse::<i32>().ok()?;
        let base_id = parts[..parts.len() - 2].join(":");
        if !base_id.is_empty() {
            return Some((base_id, season, episode));
        }
    }

    if let Some((season, episode, _)) = scan_compact_episode_codes(raw).into_iter().next() {
        return Some((String::new(), season, episode));
    }

    None
}

/// `kitsu:45951:4` is episode 4 of the show `kitsu:45951`, not season 45951.
pub(crate) fn anime_episode(id: &str) -> Option<(&str, i32)> {
    let (show, episode) = id.rsplit_once(':')?;
    let (namespace, number) = show.split_once(':')?;
    if !matches!(namespace, "kitsu" | "mal" | "anilist" | "anidb") || number.contains(':') {
        return None;
    }
    Some((show, episode.parse().ok()?))
}

pub fn first_episode_id(show: &str) -> String {
    let episode = format!("{show}:1");
    if anime_episode(&episode).is_some() {
        episode
    } else {
        format!("{show}:1:1")
    }
}

// Scans `text` for every SxxExx-style code (case-insensitive), yielding each
// match's season, episode, and whether a digit immediately follows the parsed
// episode number — callers that match against a specific target use that to
// reject a longer digit run than what they're looking for (e.g. "S01E100"
// shouldn't count as a match for episode 10).
#[expect(
    clippy::indexing_slicing,
    reason = "cursor bounds are checked before each byte or ASCII slice access"
)]
pub(crate) fn scan_compact_episode_codes(text: &str) -> Vec<(i32, i32, bool)> {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut matches = Vec::new();
    for index in 0..bytes.len() {
        if bytes[index] != b's' {
            continue;
        }
        let mut cursor = index + 1;
        let season_start = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        if season_start == cursor || cursor >= bytes.len() || bytes[cursor] != b'e' {
            continue;
        }
        let episode_start = cursor + 1;
        cursor = episode_start;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        if episode_start == cursor {
            continue;
        }
        let season = lower[season_start..episode_start - 1].parse::<i32>().ok();
        let episode = lower[episode_start..cursor].parse::<i32>().ok();
        let next_is_digit = cursor < bytes.len() && bytes[cursor].is_ascii_digit();
        if let (Some(season), Some(episode)) = (season, episode) {
            matches.push((season, episode, next_is_digit));
        }
    }
    matches
}

pub(crate) fn imdb_id(raw: &str) -> Option<String> {
    imdb_regex()
        .find(raw)
        .map(|matched| matched.as_str().to_string())
}

pub(crate) fn base_content_id(id: &str) -> String {
    parse_episode_locator(id)
        .map(|(base_id, _, _)| {
            if base_id.is_empty() {
                id.to_string()
            } else {
                base_id
            }
        })
        .unwrap_or_else(|| id.to_string())
}

pub(crate) fn normalize_series_lookup_id(raw_id: &str) -> String {
    imdb_id(raw_id).unwrap_or_else(|| base_content_id(raw_id))
}

pub(crate) fn is_tmdb_like_content_id(id: &str) -> bool {
    let base = base_content_id(id);
    base.to_ascii_lowercase().starts_with(TMDB_ID_PREFIX) || base.parse::<i32>().is_ok()
}

pub(crate) fn episode_id(base_id: &str, season: i32, episode: i32) -> String {
    format!("{base_id}:{season}:{episode}")
}

#[expect(
    clippy::indexing_slicing,
    reason = "part lengths are checked before video-id component indexing"
)]
pub(crate) fn parse_video_id_json(id: &str) -> String {
    let parts: Vec<&str> = id.split(':').collect();
    let mut map = serde_json::Map::new();
    if parts.first().map(|p| p.starts_with("tt")).unwrap_or(false) {
        map.insert("imdb".into(), parts[0].into());
        if parts.len() >= 3 {
            if let (Ok(s), Ok(e)) = (parts[1].parse::<i64>(), parts[2].parse::<i64>()) {
                map.insert("season".into(), s.into());
                map.insert("episode".into(), e.into());
                map.insert("isEpisode".into(), true.into());
            } else {
                map.insert("isEpisode".into(), false.into());
            }
        } else {
            map.insert("isEpisode".into(), false.into());
        }
    } else if parts.first().map(|p| *p == "tmdb").unwrap_or(false) && parts.len() >= 2 {
        map.insert("tmdb".into(), parts[1].into());
        if parts.len() >= 4 {
            if let (Ok(s), Ok(e)) = (parts[2].parse::<i64>(), parts[3].parse::<i64>()) {
                map.insert("season".into(), s.into());
                map.insert("episode".into(), e.into());
                map.insert("isEpisode".into(), true.into());
            } else {
                map.insert("isEpisode".into(), false.into());
            }
        } else {
            map.insert("isEpisode".into(), false.into());
        }
    } else {
        map.insert("isEpisode".into(), false.into());
    }
    serde_json::to_string(&serde_json::Value::Object(map))
        .unwrap_or_else(|_| r#"{"isEpisode":false}"#.to_string())
}

/// `kitsu:44382:8` (also `mal:`, `anilist:`, `anidb:`): one show of an anime and
/// its episode. The middle number is the show's ID, never a season. Returns the
/// show (`kitsu:44382`) and the episode.
pub(crate) fn anime_part_episode(id: &str) -> Option<(String, i64)> {
    let parts = id.split(':').collect::<Vec<_>>();
    match parts.as_slice() {
        [prefix @ ("kitsu" | "mal" | "anilist" | "anidb"), show, episode]
            if show.parse::<i64>().is_ok() =>
        {
            Some((format!("{prefix}:{show}"), episode.parse().ok()?))
        }
        _ => None,
    }
}

/// Repairs an episode's video ID and season from saved progress. Builds before
/// this fix took the anime ID of `kitsu:44382:8` for the season, saved season
/// 44382 and synced it, and Continue Watching then asked for
/// `tt15765670:44382:8`. An anime video ID keeps no season; a season of 1000 or
/// more that is not a year is that Kitsu ID, so the video becomes
/// `kitsu:<season>:<episode>` again.
pub(crate) fn repair_episode_ref(
    video_id: Option<&str>,
    season: Option<i64>,
    episode: Option<i64>,
) -> (Option<String>, Option<i64>) {
    if video_id.is_some_and(|id| anime_part_episode(id).is_some()) {
        return (video_id.map(str::to_string), None);
    }
    match (season, episode) {
        (Some(season), Some(episode)) if season >= 1000 && !(1900..=2100).contains(&season) => {
            (Some(format!("kitsu:{season}:{episode}")), None)
        }
        _ => (video_id.map(str::to_string), season),
    }
}

#[cfg(test)]
mod anime_part_tests {
    use super::*;

    #[test]
    fn kitsu_middle_number_is_the_show_not_a_season() {
        assert_eq!(anime_part_episode("kitsu:44382:8"), Some(("kitsu:44382".into(), 8)));
        assert_eq!(anime_part_episode("tt15765670:1:8"), None);
        assert_eq!(anime_part_episode("kitsu:44382"), None);
    }

    #[test]
    fn wrongly_saved_kitsu_seasons_are_repaired() {
        assert_eq!(
            repair_episode_ref(Some("tt15765670:44382:8"), Some(44382), Some(8)),
            (Some("kitsu:44382:8".into()), None)
        );
        assert_eq!(
            repair_episode_ref(Some("kitsu:44382:8"), Some(44382), Some(8)),
            (Some("kitsu:44382:8".into()), None)
        );
        assert_eq!(
            repair_episode_ref(Some("tt1:2:3"), Some(2), Some(3)),
            (Some("tt1:2:3".into()), Some(2))
        );
        assert_eq!(
            repair_episode_ref(Some("tt1:2019:3"), Some(2019), Some(3)),
            (Some("tt1:2019:3".into()), Some(2019))
        );
    }
}
