use super::SIMKL_API;
use crate::services::{provider_library_snapshot_json, request};
use serde_json::{Map, Value, json};

const TYPES: [(&str, &str); 3] = [
    ("shows", "tv_shows"),
    ("movies", "movies"),
    ("anime", "anime"),
];
const FULL_RESYNC_SECONDS: i64 = 7 * 24 * 60 * 60;
const SYNC_SCHEMA: i64 = 5;
const ITEMS_QUERY: &str = "next_watch_info=yes&extended=full_anime_seasons&episode_watched_at=yes";
const STATUSES: [&str; 5] = ["plantowatch", "watching", "completed", "dropped", "hold"];

fn with_rewatch(args: &Value, path: String) -> String {
    if args.get("rewatch").and_then(Value::as_bool) != Some(true) {
        return path;
    }
    let separator = if path.contains('?') { '&' } else { '?' };
    format!("{path}{separator}allow_rewatch=yes")
}

fn keyed(args: &Value, key: &str, path: String) -> Value {
    let mut plan = request(
        "simkl",
        args,
        "GET",
        format!("{SIMKL_API}{path}"),
        Value::Null,
    );
    plan["key"] = json!(key);
    plan
}

pub(crate) fn simkl_calendar_plan_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let number = |key: &str| args.get(key).and_then(Value::as_i64);
    let (year, month) = (number("year")?, number("month")?);
    let offset = (year * 12 + month) - (number("nowYear")? * 12 + number("nowMonth")?);
    if !(-12..=3).contains(&offset) {
        return Some("[]".to_owned());
    }
    let client_id = args.get("clientId").and_then(Value::as_str).unwrap_or("");
    let requests: Vec<Value> = [
        ("shows", "tv"),
        ("anime", "anime"),
        ("movies", "movie_release"),
    ]
    .into_iter()
    .map(|(key, file)| {
        let mut plan = request(
            "simkl",
            &json!({"clientId": client_id}),
            "GET",
            format!(
                "https://data.simkl.in/calendar/v2/{year}/{month}/{file}.json?client_id={client_id}"
            ),
            Value::Null,
        );
        plan["key"] = json!(key);
        plan
    })
    .collect();
    serde_json::to_string(&requests).ok()
}

fn stamp<'a>(activities: &'a Value, domain: Option<&str>, field: &str) -> Option<&'a str> {
    let scope = match domain {
        Some(domain) => activities.get(domain)?,
        None => activities,
    };
    scope.get(field)?.as_str()
}

pub(crate) fn simkl_item_meta_plan_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let id = args.get("simklId").and_then(Value::as_i64)?;
    let kind = match args.get("kind").and_then(Value::as_str)? {
        "anime" => "anime",
        "movie" => "movies",
        _ => "tv",
    };
    let mut requests = vec![{
        let mut plan = keyed(&args, "detail", format!("/{kind}/{id}"));
        plan["key"] = json!("detail");
        plan
    }];
    if kind != "movies" {
        requests.push(keyed(&args, "episodes", format!("/{kind}/episodes/{id}")));
    }
    serde_json::to_string(&requests).ok()
}

pub(crate) fn simkl_sync_plan_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let Some(activities) = args.get("activities").filter(|value| value.is_object()) else {
        let plan = json!({"mode": "activities", "requests": [keyed(&args, "activities", "/sync/activities".into())]});
        return serde_json::to_string(&plan).ok();
    };
    let now = args.get("nowSeconds").and_then(Value::as_i64);
    let stale = args.pointer("/state/schema").and_then(Value::as_i64) != Some(SYNC_SCHEMA)
        || now.is_some_and(|now| {
            args.pointer("/state/fullAt")
                .and_then(Value::as_i64)
                .is_none_or(|full_at| now - full_at > FULL_RESYNC_SECONDS)
        });
    let saved = args
        .get("state")
        .and_then(|state| state.get("activities"))
        .filter(|value| value.is_object() && !stale);
    let Some(saved) = saved else {
        let mut requests: Vec<Value> = TYPES
            .iter()
            .map(|(kind, _)| {
                keyed(
                    &args,
                    &format!("items_{kind}"),
                    with_rewatch(&args, format!("/sync/all-items/{kind}?{ITEMS_QUERY}")),
                )
            })
            .collect();
        requests.push(keyed(&args, "playback", "/sync/playback".into()));
        return serde_json::to_string(&json!({"mode": "full", "requests": requests})).ok();
    };
    if stamp(activities, None, "all") == stamp(saved, None, "all") {
        return serde_json::to_string(&json!({"mode": "cached", "requests": []})).ok();
    }
    let mut requests = Vec::new();
    let mut playback_moved = false;
    for (kind, domain) in TYPES {
        if stamp(activities, Some(domain), "all") == stamp(saved, Some(domain), "all") {
            continue;
        }
        let since = stamp(saved, Some(domain), "all").or_else(|| stamp(saved, None, "all"));
        let path = match since {
            Some(since) => format!("/sync/all-items/{kind}?{ITEMS_QUERY}&date_from={since}"),
            None => format!("/sync/all-items/{kind}?{ITEMS_QUERY}"),
        };
        requests.push(keyed(
            &args,
            &format!("items_{kind}"),
            with_rewatch(&args, path),
        ));
        if stamp(activities, Some(domain), "removed_from_list")
            != stamp(saved, Some(domain), "removed_from_list")
        {
            requests.push(keyed(
                &args,
                &format!("ids_{kind}"),
                format!("/sync/all-items/{kind}?extended=simkl_ids_only"),
            ));
        }
        playback_moved |=
            stamp(activities, Some(domain), "playback") != stamp(saved, Some(domain), "playback");
    }
    if playback_moved {
        requests.push(keyed(&args, "playback", "/sync/playback".into()));
    }
    let mode = if requests.is_empty() {
        "cached"
    } else {
        "delta"
    };
    serde_json::to_string(&json!({"mode": mode, "requests": requests})).ok()
}

fn entry_id(entry: &Value) -> Option<i64> {
    ["show", "movie", "anime"]
        .iter()
        .filter_map(|block| entry.get(block))
        .chain([entry])
        .find_map(|source| source.get("ids")?.get("simkl")?.as_i64())
}

fn response_entries(response: &Value, kind: &str) -> Vec<Value> {
    response
        .get(kind)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn record_rewatch(rewatches: &mut Map<String, Value>, entry: &Value) {
    let (Some(id), Some(rewatch_id)) = (
        entry_id(entry),
        entry.get("rewatch_id").and_then(Value::as_i64),
    ) else {
        return;
    };
    let imdb = ["show", "movie", "anime"]
        .iter()
        .filter_map(|block| entry.get(block))
        .find_map(|source| source.pointer("/ids/imdb")?.as_str());
    let latest = entry.get("last_watched_at").and_then(Value::as_str);
    let key = id.to_string();
    let newer = rewatches
        .get(&key)
        .is_none_or(|old| old.get("lastWatchedAt").and_then(Value::as_str) <= latest);
    if newer {
        rewatches.insert(
            key,
            json!({
                "rewatchId": rewatch_id,
                "status": entry.get("rewatch_status"),
                "imdb": imdb,
                "lastWatchedAt": latest,
            }),
        );
    }
}

pub(crate) fn simkl_sync_apply_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let responses = args.get("responses")?;
    let full = args.get("mode").and_then(Value::as_str) == Some("full");
    let full_at = if full {
        args.get("nowSeconds").and_then(Value::as_i64)
    } else {
        args.pointer("/state/fullAt").and_then(Value::as_i64)
    };
    let previous = args.get("state").filter(|_| !full);
    let mut items = Map::new();
    let mut rewatches = previous
        .and_then(|state| state.get("rewatches"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (kind, _) in TYPES {
        let mut current = previous
            .and_then(|state| state.pointer(&format!("/items/{kind}")))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if let Some(response) = responses.get(format!("items_{kind}")) {
            for entry in response_entries(response, kind) {
                if entry.get("is_rewatch").and_then(Value::as_bool) == Some(true) {
                    record_rewatch(&mut rewatches, &entry);
                    continue;
                }
                let position = entry_id(&entry)
                    .and_then(|id| current.iter().position(|old| entry_id(old) == Some(id)));
                match position {
                    Some(position) => current[position] = entry,
                    None => current.push(entry),
                }
            }
        }
        if let Some(response) = responses.get(format!("ids_{kind}")) {
            let alive: Vec<i64> = response_entries(response, kind)
                .iter()
                .filter_map(entry_id)
                .collect();
            current.retain(|entry| entry_id(entry).is_some_and(|id| alive.contains(&id)));
        }
        items.insert(kind.to_owned(), Value::Array(current));
    }
    let playback = responses
        .get("playback")
        .or_else(|| previous.and_then(|state| state.get("playback")))
        .cloned()
        .unwrap_or_else(|| json!([]));
    let mut buckets = Map::new();
    for (kind, _) in TYPES {
        let entries = items.get(kind).and_then(Value::as_array)?;
        for status in STATUSES {
            let matching: Vec<Value> = entries
                .iter()
                .filter(|entry| entry.get("status").and_then(Value::as_str) == Some(status))
                .cloned()
                .collect();
            buckets.insert(format!("{status}_{kind}"), json!({ kind: matching }));
        }
    }
    buckets.insert("playback".to_owned(), playback.clone());
    let snapshot: Value = serde_json::from_str(&provider_library_snapshot_json(
        &json!({"provider": "simkl", "responses": buckets}).to_string(),
    )?)
    .ok()?;
    serde_json::to_string(&json!({
        "state": {"activities": args.get("activities")?, "items": items, "playback": playback, "rewatches": rewatches, "fullAt": full_at, "schema": SYNC_SCHEMA},
        "snapshot": snapshot
    }))
    .ok()
}

#[cfg(test)]
mod tests;
