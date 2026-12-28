use crate::catalog::identity::stream_matches_episode;
use crate::stream_pipeline::parse_values;
use fluxa_streamkit::types::StreamType;
use serde_json::Value;
use std::ops::Range;

const WINDOW: usize = 16;
const MAX_AVERAGE_BITS: u32 = 8;
const MAX_THEME_BITS: f64 = 5.0;
const JOIN_SECONDS: f64 = 2.0;
const THEME_SECONDS: Range<f64> = 40.0..150.0;
const TV_SONG_SECONDS: f64 = 90.0;
const TITLE_CARD_SECONDS: f64 = 20.0;
const SMALLEST_EPISODE_BYTES: u64 = 40_000_000;
const MAX_BYTES_PER_SECOND: f64 = 1_600_000.0;
const SOURCES_TRIED: usize = 2;

pub struct ThemePrint {
    pub start: f64,
    pub item_seconds: f64,
    pub items: Vec<u32>,
}

struct Run {
    current: Range<usize>,
    previous: usize,
    score: f64,
}

fn overlap(current: &[u32], previous: &[u32], shift: isize) -> (usize, usize, usize) {
    let from = shift.max(0) as usize;
    let other = (-shift).max(0) as usize;
    let length = current
        .len()
        .saturating_sub(from)
        .min(previous.len().saturating_sub(other));
    (from, other, length)
}

fn distances(current: &[u32], previous: &[u32], into: &mut Vec<u32>) {
    into.clear();
    into.extend(current.iter().zip(previous).map(|(a, b)| match (a, b) {
        (0, _) | (_, 0) => 16,
        (a, b) => (a ^ b).count_ones(),
    }));
}

fn alike(bits: &[u32], join: usize) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    let mut sum: u32 = bits.iter().take(WINDOW / 2).sum();
    for index in 0..bits.len() {
        sum += bits.get(index + WINDOW / 2).copied().unwrap_or(16);
        sum -= index
            .checked_sub(WINDOW / 2)
            .and_then(|gone| bits.get(gone))
            .copied()
            .unwrap_or(0);
        if index < WINDOW / 2 || sum > MAX_AVERAGE_BITS * WINDOW as u32 {
            continue;
        }
        match found.last_mut() {
            Some(last) if index - last.end <= join => last.end = index + 1,
            _ => found.push(index..index + 1),
        }
    }
    found
}

fn closest(current: &ThemePrint, previous: &ThemePrint) -> Option<Run> {
    let items = |seconds: f64| (seconds / current.item_seconds) as usize;
    let shortest = items(THEME_SECONDS.start);
    let (a, b) = (&current.items, &previous.items);
    let mut bits = Vec::new();
    let mut best: Option<Run> = None;
    for shift in -(b.len() as isize)..a.len() as isize {
        let (from, other, length) = overlap(a, b, shift);
        if length < shortest {
            continue;
        }
        distances(a.get(from..)?, b.get(other..)?, &mut bits);
        for run in alike(&bits, items(JOIN_SECONDS)) {
            if run.len() < shortest {
                continue;
            }
            let total: u32 = bits.get(run.clone())?.iter().sum();
            let score = 16.0 * run.len() as f64 - f64::from(total);
            let average = f64::from(total) / run.len() as f64;
            if average > MAX_THEME_BITS || best.as_ref().is_some_and(|b| b.score >= score) {
                continue;
            }
            best = Some(Run {
                current: run.start + from..run.end + from,
                previous: run.start + other,
                score,
            });
        }
    }
    best
}

pub fn shared_theme(current: &ThemePrint, previous: &ThemePrint) -> Option<Range<f64>> {
    if current.item_seconds <= 0.0 {
        return None;
    }
    let run = closest(current, previous)?;
    let cut = |print: &ThemePrint, index: usize| print.start != 0.0 && index <= WINDOW;
    let length = run.current.len() as f64 * current.item_seconds;
    if cut(current, run.current.start) || cut(previous, run.previous) || length > THEME_SECONDS.end
    {
        return None;
    }
    let start = current.start + run.current.start as f64 * current.item_seconds;
    let song = if length < TV_SONG_SECONDS + TITLE_CARD_SECONDS {
        length.min(TV_SONG_SECONDS)
    } else {
        length
    };
    Some(start..start + song)
}

pub fn nearby_episode<'a>(
    next: Option<&'a Value>,
    videos: &'a [Value],
    season: i64,
    episode: i64,
) -> Option<(i64, &'a str)> {
    let place = |video: &'a Value| {
        let number = |key: &str| video.get(key).and_then(Value::as_i64);
        let same_season = number("season") == Some(season);
        let episode = number("episode").or_else(|| number("number"))?;
        same_season.then_some((episode, video.get("id")?.as_str()?))
    };
    next.and_then(place).or_else(|| {
        videos
            .iter()
            .filter_map(place)
            .filter(|(number, _)| (1..episode).contains(number))
            .max_by_key(|(number, _)| *number)
    })
}

pub fn ready_sources(streams: Vec<Value>, video_id: &str, duration: f64) -> Vec<String> {
    let limit = (duration * MAX_BYTES_PER_SECOND) as u64;
    let mut found: Vec<(u64, String)> = parse_values(streams, "")
        .into_iter()
        .filter(|stream| match stream.stream_type {
            StreamType::Debrid => stream.is_cached() == Some(true),
            StreamType::Http => stream.is_cached() != Some(false),
            _ => false,
        })
        .filter(|stream| stream.request_headers.is_empty())
        .filter(|stream| {
            let name = stream.filename.clone().unwrap_or_default();
            stream_matches_episode(video_id, &[name])
        })
        .filter_map(|stream| {
            let size = stream.size?;
            let url = stream.url.filter(|url| url.starts_with("http"))?;
            (SMALLEST_EPISODE_BYTES..=limit)
                .contains(&size)
                .then_some((size, url))
        })
        .collect();
    found.sort();
    found.dedup();
    found
        .into_iter()
        .take(SOURCES_TRIED)
        .map(|(_, url)| url)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn next_episode_is_preferred_within_the_season() {
        let videos: Vec<Value> = (1..=3)
            .map(|n| json!({"id": format!("tt1:1:{n}"), "season": 1, "episode": n}))
            .collect();
        let next = json!({"id": "tt1:1:3", "season": 1, "episode": 3});
        let other_season = json!({"id": "tt1:2:1", "season": 2, "episode": 1});
        assert_eq!(
            nearby_episode(Some(&next), &videos, 1, 2),
            Some((3, "tt1:1:3"))
        );
        assert_eq!(
            nearby_episode(Some(&other_season), &videos, 1, 3),
            Some((2, "tt1:1:2"))
        );
        assert_eq!(nearby_episode(None, &videos, 1, 1), None);
    }

    #[test]
    fn only_small_ready_sources_of_that_episode_are_read() {
        let source = |id: &str, name: &str, file: &str, size: u64| {
            json!({
                "name": name, "url": format!("https://cdn.example/{id}"),
                "behaviorHints": {"filename": file, "videoSize": size}
            })
        };
        let file = "Example.Show.S01E03.1080p.mkv";
        let mut torrent = source("torrent", "Example", file, 200_000_000);
        torrent["infoHash"] = json!("a".repeat(40));
        torrent.as_object_mut().unwrap().remove("url");
        let streams = vec![
            source("big", "[TB⚡] Example", file, 9_000_000_000),
            source("ready", "[TB⚡] Example", file, 400_000_000),
            source("small", "[TB⚡] Example", file, 300_000_000),
            source("waiting", "[TB⏳] Example", file, 200_000_000),
            source(
                "other",
                "[TB⚡] Example",
                "Example.Show.S01E04.mkv",
                100_000_000,
            ),
            torrent,
        ];
        assert_eq!(
            ready_sources(streams, "tt1:1:3", 1440.0),
            ["https://cdn.example/small", "https://cdn.example/ready"]
        );
    }

    fn noise(seed: u32, length: usize) -> Vec<u32> {
        let mut state = seed;
        (0..length)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state | 1
            })
            .collect()
    }

    fn episode(seed: u32, before: usize, theme: &[u32], after: usize) -> ThemePrint {
        ThemePrint {
            start: 1000.0,
            item_seconds: 0.125,
            items: [noise(seed, before), theme.to_vec(), noise(seed + 7, after)].concat(),
        }
    }

    #[test]
    fn song_is_found_where_it_starts_in_this_episode() {
        let song = noise(99, 720);
        let current = episode(1, 800, &song, 300);
        let previous = episode(2, 560, &song, 500);
        let theme = shared_theme(&current, &previous).unwrap();
        assert!((theme.start - 1100.0).abs() < 1.5, "{theme:?}");
        assert!((theme.end - 1190.0).abs() < 1.5, "{theme:?}");
    }

    #[test]
    fn silence_and_different_songs_do_not_match() {
        let current = episode(1, 800, &[0; 720], 300);
        let previous = episode(2, 560, &[0; 720], 500);
        assert!(shared_theme(&current, &previous).is_none());
        let other = episode(3, 560, &noise(41, 720), 500);
        assert!(shared_theme(&episode(1, 800, &noise(99, 720), 300), &other).is_none());
    }

    #[test]
    fn song_already_playing_when_the_recording_starts_is_not_trusted() {
        let song = noise(99, 720);
        let previous = episode(2, 560, &song, 500);
        assert!(shared_theme(&episode(1, 0, &song, 900), &previous).is_none());
    }

    #[test]
    fn title_card_after_the_song_is_left_to_the_story() {
        let shared = noise(99, 768);
        let current = episode(1, 800, &shared, 300);
        let theme = shared_theme(&current, &episode(2, 560, &shared, 500)).unwrap();
        assert!((theme.end - 1190.0).abs() < 1.5, "{theme:?}");
    }

    #[test]
    fn closer_match_wins_over_a_longer_blurry_one() {
        let shared = noise(99, 768);
        let blurry: Vec<u32> = shared.iter().map(|item| item ^ 0x7f).collect();
        let mut previous = episode(2, 560, &shared[..720], 500);
        previous.items.extend(blurry);
        previous.items.extend(noise(5, 300));
        let theme = shared_theme(&episode(1, 800, &shared, 300), &previous).unwrap();
        assert!((theme.start - 1100.0).abs() < 1.5, "{theme:?}");
    }
}
