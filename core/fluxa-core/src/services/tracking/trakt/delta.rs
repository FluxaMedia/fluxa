use super::*;
use crate::services::request;
use serde_json::{Map, Value, json};

const SCHEMA: i64 = 1;
const FULL_RESYNC_SECONDS: i64 = 6 * 60 * 60;

fn stamps(key: &str) -> &'static [&'static str] {
    match key {
        "watchlist_movies" => &["/movies/watchlisted_at"],
        "watchlist_shows" => &["/shows/watchlisted_at"],
        "favorites_movies" => &["/movies/favorited_at"],
        "favorites_shows" => &["/shows/favorited_at"],
        "watched_movies" => &["/movies/watched_at"],
        "history" => &["/episodes/watched_at"],
        "progress" => &[
            "/episodes/watched_at",
            "/shows/hidden_at",
            "/seasons/hidden_at",
            "/shows/dropped_at",
        ],
        "hidden_dropped" => &["/shows/dropped_at", "/episodes/watched_at"],
        "playback" => &["/movies/paused_at", "/episodes/paused_at"],
        _ => &["/all"],
    }
}

fn is_stale(args: &Value) -> bool {
    let now = args.get("nowSeconds").and_then(Value::as_i64).unwrap_or(0);
    args.pointer("/state/schema").and_then(Value::as_i64) != Some(SCHEMA)
        || args
            .pointer("/state/fullAt")
            .and_then(Value::as_i64)
            .is_none_or(|full_at| now - full_at > FULL_RESYNC_SECONDS)
}

pub(crate) fn trakt_activities_request_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let url = format!("{TRAKT_API}/sync/last_activities");
    serde_json::to_string(&request("trakt", &args, "GET", url, Value::Null)).ok()
}

pub(crate) fn trakt_sync_plan_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let requests = args.get("requests")?.as_array()?;
    let activities = args.get("activities").filter(|value| value.is_object());
    let full = activities.is_none() || is_stale(&args);
    let moved = |key: &str| {
        let saved = |path: &str| args.pointer(&format!("/state/activities{path}"));
        args.pointer(&format!("/state/responses/{key}")).is_none()
            || stamps(key)
                .iter()
                .any(|path| activities.and_then(|now| now.pointer(path)) != saved(path))
    };
    let wanted: Vec<&Value> = requests
        .iter()
        .filter(|request| full || request.get("key").and_then(Value::as_str).is_none_or(moved))
        .collect();
    serde_json::to_string(&json!({"full": full, "requests": wanted})).ok()
}

pub(crate) fn trakt_sync_apply_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let full = args.get("full").and_then(Value::as_bool) == Some(true);
    let mut responses: Map<String, Value> = args
        .pointer("/state/responses")
        .and_then(Value::as_object)
        .filter(|_| !full)
        .cloned()
        .unwrap_or_default();
    responses.extend(args.get("responses")?.as_object()?.clone());
    let full_at = if full {
        args.get("nowSeconds")
    } else {
        args.pointer("/state/fullAt")
    };
    serde_json::to_string(&json!({
        "schema": SCHEMA,
        "fullAt": full_at,
        "activities": args.get("activities"),
        "responses": responses,
    }))
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planned(activities: Value, now: i64) -> Vec<String> {
        let state = json!({"schema": SCHEMA, "fullAt": 1000,
            "activities": {"movies": {"watched_at": "a", "watchlisted_at": "a"}},
            "responses": {"watched_movies": [], "watchlist_movies": []}});
        let plan = trakt_sync_plan_json(
            &json!({"state": state, "activities": activities, "nowSeconds": now,
                "requests": [{"key": "watched_movies"}, {"key": "watchlist_movies"}]})
            .to_string(),
        )
        .unwrap();
        serde_json::from_str::<Value>(&plan).unwrap()["requests"]
            .as_array()
            .unwrap()
            .iter()
            .map(|request| request["key"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn only_lists_with_a_newer_stamp_are_read_again() {
        let activities = json!({"movies": {"watched_at": "b", "watchlisted_at": "a"}});
        assert_eq!(planned(activities, 1001), ["watched_movies"]);
    }

    #[test]
    fn an_old_copy_is_read_again_in_full() {
        let activities = json!({"movies": {"watched_at": "a", "watchlisted_at": "a"}});
        assert_eq!(planned(activities, 1000 + FULL_RESYNC_SECONDS + 1).len(), 2);
    }
}
