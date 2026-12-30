use crate::services::*;

pub(crate) const SIMKL_SCOPE: &str = "media:read media:write";
pub(crate) const SIMKL_API: &str = "https://api.simkl.com";
pub(crate) const SIMKL_REDIRECT_URI: &str = "fluxa://oauth/simkl";
pub(crate) const SIMKL_APP_NAME: &str = "fluxa";

pub(crate) fn simkl_bucket(responses: &Value, status: &str) -> (String, String) {
    let shows = concat(&[
        responses
            .get(format!("{status}_shows"))
            .and_then(|value| value.get("shows"))
            .cloned()
            .unwrap_or(json!([])),
        responses
            .get(format!("{status}_anime"))
            .and_then(|value| value.get("anime"))
            .and_then(Value::as_array)
            .map(|anime| {
                Value::Array(
                    anime
                        .iter()
                        .map(|entry| {
                            let mut entry = entry.clone();
                            entry["anime"] = json!(true);
                            if let Some(show) = entry.get("show").or_else(|| entry.get("anime")) {
                                entry["show"] = show.clone();
                            }
                            entry
                        })
                        .collect(),
                )
            })
            .unwrap_or(json!([])),
    ]);
    let movies = responses
        .get(format!("{status}_movies"))
        .and_then(|value| value.get("movies"))
        .cloned()
        .unwrap_or(json!([]));
    (shows.to_string(), movies.to_string())
}

pub(crate) fn simkl_library_snapshot(_args: &Value, responses: &Value) -> Value {
    let items = |status: &str| {
        let (shows, movies) = simkl_bucket(responses, status);
        parsed(simkl_library_to_items_json(&shows, &movies))
    };
    let (completed_shows, completed_movies) = simkl_bucket(responses, "completed");
    let (watching_shows, watching_movies) = simkl_bucket(responses, "watching");
    let watching = parsed(simkl_watching_to_items_json(
        &watching_shows,
        &watching_movies,
    ));
    let continue_watching = parsed(simkl_merge_playback_progress_json(
        &watching.to_string(),
        &response_str(responses, "playback"),
    ));
    let watched_episodes =
        |status: &str| simkl_watched_episodes(&simkl_bucket(responses, status).0);
    let dropped = items("dropped");
    let mut continue_watching = continue_watching;
    if let (Some(items), Some(dropped)) = (continue_watching.as_array_mut(), dropped.as_array()) {
        items.retain(|item| !dropped.iter().any(|entry| entry["id"] == item["id"]));
    }
    json!({
        "watchlist": items("plantowatch"),
        "liked": [],
        "completed": items("completed"),
        "watched": merge_maps(&[
            parsed(simkl_watched_to_ids_json(&completed_shows, &completed_movies)),
            watched_episodes("watching"),
            watched_episodes("hold"),
            watched_episodes("dropped"),
            watched_episodes("plantowatch"),
        ]),
        "dropped": dropped,
        "onHold": items("hold"),
        "continueWatching": continue_watching,
    })
}

pub(crate) fn simkl_watchlist_removal_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let item = args.get("item")?;
    let id = str_field(item, "id");
    let removal = simkl_toggle_watchlist(&args, item, id, true)?;
    let body = &removal["body"];
    let kind = if body.get("movies").is_some() {
        "movies"
    } else {
        "shows"
    };
    let Some(lookup) = args.get("lookup") else {
        let url = format!("{SIMKL_API}/sync/watched");
        let lookup = request("simkl", &args, "POST", url, body[kind].clone());
        return serde_json::to_string(&[lookup]).ok();
    };
    let entry = lookup.get(0)?;
    let listed = entry.get("list").and_then(Value::as_str);
    let watched = entry.get("last_watched_at").is_some_and(|at| !at.is_null());
    let requests = match (listed, watched) {
        (Some("plantowatch") | None, false) => vec![removal],
        (Some("plantowatch"), true) => {
            let mut body = body.clone();
            body[kind][0]["to"] = json!("watching");
            let url = format!("{SIMKL_API}/sync/add-to-list");
            vec![request("simkl", &args, "POST", url, body)]
        }
        _ => Vec::new(),
    };
    serde_json::to_string(&requests).ok()
}

pub(crate) fn simkl_toggle_watchlist(
    args: &Value,
    item: &Value,
    id: &str,
    remove: bool,
) -> Option<Value> {
    let body = simkl_watchlist_body_json(
        &json!({
            "id": id,
            "providerIds": item.get("providerIds"),
            "contentType": content_type(item),
            "command": if remove { "remove" } else { "add" },
        })
        .to_string(),
    )?;
    let path = if remove {
        "sync/history/remove"
    } else {
        "sync/add-to-list"
    };
    Some(request(
        "simkl",
        args,
        "POST",
        format!("{SIMKL_API}/{path}"),
        serde_json::from_str(&body).ok()?,
    ))
}

pub(crate) fn simkl_mark_watched(args: &Value, change: &WatchedChange) -> Option<Value> {
    let suffix = if change.watched { "" } else { "/remove" };
    let rewatch = change.rewatch && change.watched;
    Some(request(
        "simkl",
        args,
        "POST",
        format!(
            "{SIMKL_API}/sync/history{suffix}{}",
            if rewatch { "?allow_rewatch=yes" } else { "" }
        ),
        serde_json::from_str(&simkl_mark_watched_body_json(
            &json!({
                "videoIds": change.video_ids,
                "providerIds": change.command.get("providerIds"),
                "rewatch": rewatch,
                "rewatchId": change.command.get("rewatchId"),
                "meta": {"type": if change.is_series { "series" } else { "movie" }},
            })
            .to_string(),
        )?)
        .ok()?,
    ))
}

pub(crate) fn simkl_auth_request(args: &Value, operation: &str) -> Option<Value> {
    let client_id = str_field(args, "clientId");
    let (path, body) = match operation {
        "start" => (
            "device",
            json!({"client_id": client_id, "scope": SIMKL_SCOPE}),
        ),
        "exchange" => (
            "token",
            json!({
                "grant_type": "authorization_code",
                "code": str_field(args, "code"),
                "code_verifier": str_field(args, "codeVerifier"),
                "redirect_uri": SIMKL_REDIRECT_URI,
                "client_id": client_id,
            }),
        ),
        "poll" => (
            "token",
            json!({
                "grant_type": "urn:ietf:params:oauth:grant-type:device_code",
                "device_code": str_field(args, "code"),
                "client_id": client_id,
            }),
        ),
        "refresh" => (
            "token",
            json!({
                "grant_type": "refresh_token",
                "refresh_token": str_field(args, "refreshToken"),
                "client_id": client_id,
            }),
        ),
        _ => return None,
    };
    Some(request(
        "simkl",
        args,
        "POST",
        format!("{SIMKL_API}/oauth2/{path}"),
        body,
    ))
}

pub(crate) fn simkl_token_state(status: u16, body: &Value) -> &'static str {
    if (200..300).contains(&status) && body.get("access_token").is_some() {
        return "success";
    }
    match str_field(body, "error") {
        "authorization_pending" => "pending",
        "slow_down" => "slow_down",
        _ => "error",
    }
}

pub(crate) fn simkl_authorize_url(args: &Value) -> Option<String> {
    let challenge = crate::services::auth::oauth::pkce_challenge(str_field(args, "codeVerifier"))?;
    let url = url::Url::parse_with_params(
        "https://simkl.com/oauth2/authorize",
        [
            ("response_type", "code"),
            ("client_id", str_field(args, "clientId")),
            ("redirect_uri", SIMKL_REDIRECT_URI),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("state", str_field(args, "state")),
            ("scope", SIMKL_SCOPE),
        ],
    )
    .ok()?;
    Some(url.to_string())
}

pub(crate) fn simkl_headers(client_id: &str) -> Vec<(&'static str, String)> {
    vec![
        ("simkl-api-key", client_id.to_string()),
        ("User-Agent", USER_AGENT.to_string()),
    ]
}

pub(crate) fn simkl_prepare_url(url: String, _args: &Value) -> String {
    let separator = if url.contains('?') { '&' } else { '?' };
    format!(
        "{url}{separator}app-name={SIMKL_APP_NAME}&app-version={}",
        env!("CARGO_PKG_VERSION")
    )
}

pub(crate) fn simkl_scrobble(args: &Value, action: &str, progress: f64) -> Option<Value> {
    let mut target = simkl_target(str_field(args, "itemId"))?;
    if let Some(ids) = args.get("providerIds").and_then(simkl_ids_from_provider) {
        target.ids = ids;
    }
    let body = match target
        .episode
        .filter(|_| str_field(args, "metaType") != "movie")
    {
        Some(episode) => json!({
            "show": {"ids": target.ids},
            "episode": {"season": target.season, "number": episode},
            "progress": progress,
        }),
        None => json!({"movie": {"ids": target.ids}, "progress": progress}),
    };
    let rewatch = action == "stop" && args.get("rewatch").and_then(Value::as_bool) == Some(true);
    let mut query = Vec::new();
    if rewatch {
        query.push("allow_rewatch=yes".to_owned());
    }
    if action != "pause"
        && let Some(percent) = args.get("minProgress").and_then(Value::as_i64)
    {
        query.push(format!("min_progress={}", percent.clamp(50, 100)));
    }
    Some(request(
        "simkl",
        args,
        "POST",
        format!(
            "{SIMKL_API}/scrobble/{action}{}",
            if query.is_empty() {
                String::new()
            } else {
                format!("?{}", query.join("&"))
            }
        ),
        body,
    ))
}

pub(crate) fn simkl_write(args: &Value, command: &Value) -> Option<Vec<Value>> {
    if !matches!(str_field(command, "type"), "simklAccount" | "profile") {
        return None;
    }
    Some(vec![request(
        "simkl",
        args,
        "GET",
        format!("{SIMKL_API}/users/settings"),
        Value::Null,
    )])
}
