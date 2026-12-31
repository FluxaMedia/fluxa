use std::collections::HashSet;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::player::streams::stream_policy::{stream_behavior_text, stream_text};

const MIB: u64 = 1 << 20;
const HOUR: u64 = 3600;
const GRACE: u64 = 24 * HOUR;
const MIN_FREE: u64 = 200 * MIB;

fn key(text: &str) -> String {
    Sha256::digest(text.as_bytes())[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn release(stream: &Value, url: &str) -> String {
    let filename =
        stream_text(stream, "filename").or_else(|| stream_behavior_text(stream, "filename"));
    if let Some(filename) = filename {
        let size = stream.pointer("/behaviorHints/videoSize");
        return format!("{filename}:{}", size.unwrap_or(&Value::Null));
    }
    if let Some(hash) = stream_text(stream, "infoHash") {
        return format!("{hash}:{}", stream.get("fileIdx").unwrap_or(&Value::Null));
    }
    url.split(['?', '#']).next().unwrap_or(url).to_owned()
}

pub(crate) fn file_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let text = |name: &str| args.get(name).and_then(Value::as_str).unwrap_or_default();
    let free = args.get("freeBytes").and_then(Value::as_u64);
    if text("videoId").is_empty() || free.is_some_and(|free| free < MIN_FREE) {
        return None;
    }
    let release = release(args.get("stream").unwrap_or(&Value::Null), text("url"));
    let name = format!(
        "{}-{}-{}.sheets",
        key(text("profileId")),
        key(text("videoId")),
        key(&release)
    );
    Some(json!(name).to_string())
}

fn watched_keys(item: &Value) -> Vec<String> {
    let text = |name: &str| {
        item.get(name)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    };
    let number = |name: &str| item.get(name).and_then(Value::as_i64);
    let episode = text("id")
        .zip(number("lastEpisodeSeason").zip(number("lastEpisodeNumber")))
        .map(|(id, (season, episode))| format!("{id}:{season}:{episode}"));
    [
        text("id").map(str::to_owned),
        text("lastVideoId").map(str::to_owned),
        episode,
    ]
    .into_iter()
    .flatten()
    .map(|id| key(&id))
    .collect()
}

pub(crate) fn prune_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let number = |value: &Value, name: &str| value.get(name).and_then(Value::as_u64);
    let now = number(&args, "now")?;
    let profile = key(args.get("profileId").and_then(Value::as_str)?);
    let watching: HashSet<String> = args
        .get("watching")?
        .as_array()?
        .iter()
        .flat_map(watched_keys)
        .collect();
    let cap = match args.get("form").and_then(Value::as_str) {
        Some("tv") => 50 * MIB,
        Some("mobile") => 150 * MIB,
        _ => 500 * MIB,
    };

    let mut remove = Vec::new();
    let mut kept = Vec::new();
    for file in args.get("files")?.as_array()? {
        let name = file.get("name").and_then(Value::as_str)?;
        let age = now.saturating_sub(number(file, "modified").unwrap_or(0));
        let Some(stem) = name.strip_suffix(".sheets") else {
            if name.ends_with(".tmp") && age > HOUR {
                remove.push(name);
            }
            continue;
        };
        let mut parts = stem.split('-');
        let mine = parts.next() == Some(profile.as_str());
        let watched = parts.next().is_some_and(|video| watching.contains(video));
        if mine && !watched && age > GRACE {
            remove.push(name);
        } else {
            kept.push((age, name, number(file, "bytes").unwrap_or(0)));
        }
    }
    kept.sort();
    let used: u64 = kept.iter().map(|(_, _, bytes)| bytes).sum();
    let limit = number(&args, "freeBytes").map_or(cap, |free| cap.min((free + used) / 10));
    let mut total = 0;
    for (_, name, bytes) in kept {
        total += bytes;
        if total > limit {
            remove.push(name);
        }
    }
    Some(json!(remove).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(profile: &str, video: &str, stream: Value, url: &str) -> String {
        let args = json!({"profileId": profile, "videoId": video, "stream": stream, "url": url});
        serde_json::from_str(&file_json(&args.to_string()).unwrap()).unwrap()
    }

    fn prune(args: Value) -> Vec<String> {
        serde_json::from_str(&prune_json(&args.to_string()).unwrap()).unwrap()
    }

    #[test]
    fn fresh_link_to_the_same_release_reuses_its_file() {
        let stream = json!({"behaviorHints": {"filename": "Example.mkv", "videoSize": 5}});
        let first = name("p", "tt1", stream.clone(), "https://example.com/a?token=1");
        assert_eq!(
            first,
            name("p", "tt1", stream, "https://example.com/b?token=2")
        );
        let other = json!({"behaviorHints": {"filename": "Example.Extended.mkv"}});
        assert_ne!(
            first,
            name("p", "tt1", other, "https://example.com/a?token=1")
        );
        let hls = "https://example.com/one/index.m3u8";
        assert_ne!(
            name("p", "tt1", json!({}), hls),
            name("p", "tt1", json!({}), "https://example.com/two/index.m3u8")
        );
    }

    #[test]
    fn files_go_once_their_episode_leaves_continue_watching() {
        let file = |video: &str, profile: &str, modified: u64| {
            json!({
                "name": name(profile, video, json!({}), "https://example.com/v"),
                "bytes": MIB,
                "modified": modified,
            })
        };
        let now = 10 * GRACE;
        let seen = file("tt1:1:1", "p", 0);
        let files = json!([
            seen,
            file("tt1:1:2", "p", 0),
            file("tt2:3:4", "p", 0),
            file("tt3", "p", now - HOUR),
            file("tt4", "q", 0),
            {"name": "left.123.tmp", "bytes": 1, "modified": 0},
        ]);
        let removed = prune(json!({
            "now": now,
            "profileId": "p",
            "form": "tv",
            "files": files,
            "watching": [
                {"id": "tt1", "lastVideoId": "tt1:1:2"},
                {"id": "tt2", "lastEpisodeSeason": 3, "lastEpisodeNumber": 4},
            ],
        }));
        assert_eq!(removed, [seen["name"].as_str().unwrap(), "left.123.tmp"]);
    }

    #[test]
    fn oldest_files_go_first_over_the_limit() {
        let files: Vec<Value> = (0..8)
            .map(|day| {
                json!({
                    "name": name("p", &format!("tt{day}"), json!({}), "https://example.com/v"),
                    "bytes": 10 * MIB,
                    "modified": day * HOUR,
                })
            })
            .collect();
        let watching: Vec<Value> = (0..8)
            .map(|day| json!({"id": format!("tt{day}")}))
            .collect();
        let args = |free: u64| {
            json!({
                "now": 9 * HOUR, "profileId": "p", "form": "tv", "freeBytes": free,
                "files": files, "watching": watching,
            })
        };
        let removed = prune(args(64 << 30));
        assert_eq!(
            removed,
            [2, 1, 0].map(|day| files[day]["name"].as_str().unwrap())
        );
        assert_eq!(prune(args(120 * MIB)).len(), 6);
    }
}
