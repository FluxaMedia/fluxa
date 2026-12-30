use crate::services::request;
use crate::services::simkl::SIMKL_API;
use crate::services::trakt::{TRAKT_API, trakt_playback_items_to_library_json};
use serde_json::{Value, json};

fn api(provider: &str) -> Option<&'static str> {
    match provider {
        "simkl" => Some(SIMKL_API),
        "trakt" => Some(TRAKT_API),
        _ => None,
    }
}

fn content_id(session: &Value) -> Option<String> {
    let mut session = session.clone();
    if let Some(anime) = session.get("anime").cloned() {
        session["show"] = anime;
    }
    let items = trakt_playback_items_to_library_json(&json!([session]).to_string())?;
    let items: Value = serde_json::from_str(&items).ok()?;
    items.get(0)?.get("id")?.as_str().map(str::to_owned)
}

pub(crate) fn playback_removal_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let provider = args.get("provider")?.as_str()?;
    let id = args.get("contentId")?.as_str()?;
    let Some(base) = api(provider) else {
        return Some("[]".to_owned());
    };
    let plan = |method: &str, path: String| {
        request(
            provider,
            &args,
            method,
            format!("{base}{path}"),
            Value::Null,
        )
    };
    let requests: Vec<Value> = match args.get("sessions") {
        None => vec![plan("GET", "/sync/playback".to_owned())],
        Some(sessions) => sessions
            .as_array()
            .into_iter()
            .flatten()
            .filter(|session| content_id(session).as_deref() == Some(id))
            .filter_map(|session| session.get("id")?.as_i64())
            .map(|session| plan("DELETE", format!("/sync/playback/{session}")))
            .collect(),
    };
    serde_json::to_string(&requests).ok()
}

pub(crate) fn hide_dismissed_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let mut items = args.get("items")?.as_array()?.clone();
    let dismissed = args.get("dismissed")?.as_object()?;
    items.retain(|item| {
        let dismissed_at = item
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| dismissed.get(id))
            .and_then(Value::as_str);
        let saved_at = item.get("savedAt").and_then(Value::as_str);
        dismissed_at.is_none_or(|at| saved_at.is_some_and(|saved| saved > at))
    });
    serde_json::to_string(&items).ok()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    #[test]
    fn dismissed_entry_returns_once_it_is_watched_again() {
        let shown = |saved_at: &str| {
            let args = json!({
                "items": [{"id": "tt1", "savedAt": saved_at}],
                "dismissed": {"tt1": "2026-12-26T15:00:00Z"},
            });
            super::hide_dismissed_json(&args.to_string()).unwrap() != "[]"
        };
        assert!(!shown("2026-12-26T14:00:00Z"));
        assert!(shown("2026-12-26T16:00:00Z"));
    }

    #[test]
    fn removal_deletes_every_session_of_the_title() {
        for provider in ["simkl", "trakt"] {
            let args = json!({
                "provider": provider,
                "contentId": "tt1",
                "sessions": [
                    {"id": 7, "progress": 10, "show": {"ids": {"imdb": "tt1"}}, "episode": {"season": 1, "number": 1}},
                    {"id": 8, "progress": 10, "show": {"ids": {"imdb": "tt2"}}, "episode": {"season": 1, "number": 1}},
                    {"id": 9, "progress": 10, "movie": {"ids": {"imdb": "tt1"}}},
                ],
            });
            let requests: Value =
                serde_json::from_str(&super::playback_removal_json(&args.to_string()).unwrap())
                    .unwrap();
            let urls: Vec<&str> = requests
                .as_array()
                .unwrap()
                .iter()
                .map(|request| request["url"].as_str().unwrap())
                .collect();
            assert_eq!(urls.len(), 2);
            assert!(urls[0].ends_with("/sync/playback/7") || urls[0].contains("/sync/playback/7?"));
            assert!(urls[1].contains("/sync/playback/9"));
        }
    }
}
