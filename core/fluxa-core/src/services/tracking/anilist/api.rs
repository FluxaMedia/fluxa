use crate::services::*;

pub(crate) const ANILIST_GRAPHQL: &str = "https://graphql.anilist.co";
pub(crate) const ANILIST_REDIRECT_URI: &str = "fluxa://oauth/anilist";
pub(crate) const ANILIST_SAVE_MUTATION: &str = "mutation($mediaId:Int,$status:MediaListStatus,$progress:Int){SaveMediaListEntry(mediaId:$mediaId,status:$status,progress:$progress){id}}";
const ANILIST_DELETE_MUTATION: &str = "mutation($id:Int){DeleteMediaListEntry(id:$id){deleted}}";
pub(crate) const ANILIST_LIST_QUERY: &str = "query($userId:Int,$chunk:Int){MediaListCollection(userId:$userId,type:ANIME,forceSingleCompletedList:true,chunk:$chunk,perChunk:500){hasNextChunk lists{isCustomList entries{status progress updatedAt media{id idMal format episodes nextAiringEpisode{episode airingAt} seasonYear genres title{english romaji native} coverImage{extraLarge large} bannerImage}}}}}";

pub(crate) const ANILIST_VIEWER_QUERY: &str = "query{Viewer{name avatar{large}}}";

pub(crate) fn anilist_write(args: &Value, command: &Value) -> Option<Vec<Value>> {
    if str_field(command, "type") != "profile" {
        return None;
    }
    Some(vec![request(
        "anilist",
        args,
        "POST",
        ANILIST_GRAPHQL.to_owned(),
        json!({"query": ANILIST_VIEWER_QUERY}),
    )])
}

pub(crate) fn anilist_user_id(token: &str) -> Option<i64> {
    use base64::Engine;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    let claims: Value = serde_json::from_slice(&bytes).ok()?;
    claims.get("sub")?.as_str()?.parse().ok()
}

pub(crate) fn anilist_snapshot(responses: &Value, now_ms: i64) -> Value {
    let entries: Vec<Value> = responses
        .pointer("/list/data/MediaListCollection/lists")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|list| list.get("isCustomList").and_then(Value::as_bool) != Some(true))
        .filter_map(|list| list.get("entries").and_then(Value::as_array))
        .flatten()
        .cloned()
        .collect();
    let synced = crate::services::anilist::anilist_entries_to_sync(&entries, now_ms, None, false);
    let tagged = |key: &str| {
        let items: Vec<Value> = synced
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|mut item| {
                item["source"] = json!("anilist");
                item
            })
            .collect();
        Value::Array(items)
    };
    json!({
        "watchlist": tagged("watchlist"),
        "liked": [],
        "completed": tagged("completed"),
        "watched": synced.get("watched").cloned().unwrap_or(json!({})),
        "dropped": tagged("dropped"),
        "onHold": tagged("onHold"),
        "continueWatching": tagged("watching"),
    })
}

fn anilist_paged(args: &Value, key: &str, query: String) -> Value {
    let mut plan = request(
        "anilist",
        args,
        "POST",
        ANILIST_GRAPHQL.to_owned(),
        json!({"query": query, "variables": {"page": 1}}),
    );
    plan["key"] = json!(key);
    plan
}

fn month_bounds(args: &Value) -> Option<(i64, i64)> {
    let year = args.get("year")?.as_i64()?;
    let month = args.get("month")?.as_i64()?;
    let first = jiff::civil::Date::new(year.try_into().ok()?, month.try_into().ok()?, 1).ok()?;
    let start = jiff::tz::TimeZone::UTC
        .to_timestamp(first.at(0, 0, 0, 0))
        .ok()?
        .as_second();
    Some((start, start + i64::from(first.days_in_month()) * 86_400))
}

pub(crate) fn anilist_calendar_plan_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let year = args.get("year")?.as_i64()?;
    let month = args.get("month")?.as_i64()?;
    let plan = |key: &str, filter: String| {
        let query = format!(
            "query($page:Int){{Page(page:$page,perPage:50){{pageInfo{{hasNextPage}} media(type:ANIME,onList:true,{filter}){{id}}}}}}"
        );
        anilist_paged(&args, key, query)
    };
    let month_start = year * 10_000 + month * 100;
    serde_json::to_string(&json!([
        plan("releasing", "status:RELEASING".to_owned()),
        plan(
            "finished",
            format!("status:FINISHED,endDate_greater:{month_start}")
        ),
    ]))
    .ok()
}

pub(crate) fn anilist_calendar_follow_up(args: &Value) -> Vec<Value> {
    let ids: Vec<i64> = ["releasing", "finished"]
        .iter()
        .filter_map(|key| args.pointer(&format!("/responses/{key}/data/Page/media")))
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|media| media.get("id")?.as_i64())
        .collect();
    let Some((start, end)) = month_bounds(args).filter(|_| !ids.is_empty()) else {
        return Vec::new();
    };
    let after = start - 1;
    let query = format!(
        "query($page:Int){{Page(page:$page,perPage:50){{pageInfo{{hasNextPage}} airingSchedules(mediaId_in:{ids:?},airingAt_greater:{after},airingAt_lesser:{end},sort:TIME){{airingAt episode media{{id title{{romaji english}} coverImage{{large}}}}}}}}}}"
    );
    vec![anilist_paged(args, "airing", query)]
}

pub(crate) fn anilist_save(args: &Value, content_id: &str, fields: Value) -> Option<Value> {
    let media_id: i64 = content_id
        .strip_prefix("anilist:")?
        .split(':')
        .next()?
        .parse()
        .ok()?;
    let mut variables = fields;
    variables["mediaId"] = json!(media_id);
    Some(request(
        "anilist",
        args,
        "POST",
        ANILIST_GRAPHQL.to_owned(),
        json!({"query": ANILIST_SAVE_MUTATION, "variables": variables}),
    ))
}

pub(crate) fn anilist_library_requests(args: &Value) -> Option<Vec<Value>> {
    let user_id = anilist_user_id(str_field(args, "token"))?;
    let mut plan = request(
        "anilist",
        args,
        "POST",
        ANILIST_GRAPHQL.to_owned(),
        json!({"query": ANILIST_LIST_QUERY, "variables": {"userId": user_id, "chunk": 1}}),
    );
    plan["key"] = json!("list");
    Some(vec![plan])
}

pub(crate) fn anilist_library_snapshot(args: &Value, responses: &Value) -> Value {
    anilist_snapshot(
        responses,
        args.get("nowSeconds").and_then(Value::as_i64).unwrap_or(0) * 1000,
    )
}

pub(crate) const ANILIST_ENTRY_QUERY: &str =
    "query($id:Int){Media(id:$id){episodes mediaListEntry{id status progress score notes}}}";

struct AnilistEntry {
    id: Option<i64>,
    annotated: bool,
    total: i64,
    status: Option<String>,
    progress: i64,
}

fn anilist_entry(lookup: &Value) -> AnilistEntry {
    let data = lookup.get("data");
    let list = data
        .and_then(|data| data.pointer("/Media/mediaListEntry"))
        .filter(|list| list.is_object());
    AnilistEntry {
        id: list.and_then(|list| list.get("id")?.as_i64()),
        annotated: list.is_some_and(|list| {
            list["score"].as_f64().is_some_and(|score| score > 0.0)
                || list["notes"]
                    .as_str()
                    .is_some_and(|notes| !notes.is_empty())
        }),
        total: data
            .and_then(|data| data.pointer("/Media/episodes"))
            .and_then(Value::as_i64)
            .unwrap_or(0),
        status: list
            .and_then(|list| list.get("status")?.as_str())
            .map(str::to_owned),
        progress: list
            .and_then(|list| list.get("progress")?.as_i64())
            .unwrap_or(0),
    }
}

fn anilist_scrobble_fields(
    action: &str,
    episode: Option<i64>,
    entry: &AnilistEntry,
) -> Option<Value> {
    let status = entry.status.as_deref();
    match (action, episode) {
        ("start", _) => {
            matches!(status, None | Some("PLANNING")).then(|| json!({"status": "CURRENT"}))
        }
        ("stop", None) => (status != Some("COMPLETED")).then(|| json!({"status": "COMPLETED"})),
        ("stop", Some(episode)) => {
            if entry.progress >= episode {
                return None;
            }
            let episode = if entry.total > 0 {
                episode.min(entry.total)
            } else {
                episode
            };
            let status = if entry.total > 0 && episode >= entry.total {
                "COMPLETED"
            } else if status == Some("REPEATING") {
                "REPEATING"
            } else {
                "CURRENT"
            };
            Some(json!({"status": status, "progress": episode}))
        }
        _ => None,
    }
}

fn anilist_delete(args: &Value, entry_id: i64) -> Value {
    request(
        "anilist",
        args,
        "POST",
        ANILIST_GRAPHQL.to_owned(),
        json!({"query": ANILIST_DELETE_MUTATION, "variables": {"id": entry_id}}),
    )
}

pub(crate) fn anilist_list_change_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let media = format!("anilist:{}", args.get("mediaId")?.as_i64()?);
    let entry = anilist_entry(args.get("lookup")?);
    let episode = args.get("episode").and_then(Value::as_i64);
    let save = |fields: Value| anilist_save(&args, &media, fields);
    let status = entry.status.as_deref();
    let plan = match str_field(&args, "change") {
        "list" if status != Some("PLANNING") => save(json!({"status": "PLANNING"})),
        "unlist" if status == Some("PLANNING") && entry.progress > 0 => {
            save(json!({"status": "CURRENT"}))
        }
        "unlist" if status == Some("PLANNING") => Some(anilist_delete(&args, entry.id?)),
        "watched" => anilist_scrobble_fields("stop", episode, &entry).and_then(save),
        "unwatched" => match (entry.id, episode) {
            (Some(_), Some(episode)) if entry.progress >= episode => {
                save(json!({"status": "CURRENT", "progress": (episode - 1).max(0)}))
            }
            (Some(_), None) if entry.annotated => {
                save(json!({"status": "PLANNING", "progress": 0}))
            }
            (Some(id), None) => Some(anilist_delete(&args, id)),
            _ => None,
        },
        _ => None,
    };
    serde_json::to_string(&plan).ok()
}

pub(crate) fn anilist_scrobble(args: &Value, action: &str, _progress: f64) -> Option<Value> {
    let media_id = args.get("mediaId")?.as_i64()?;
    match str_field(args, "stage") {
        "lookup" => Some(request(
            "anilist",
            args,
            "POST",
            ANILIST_GRAPHQL.to_owned(),
            json!({"query": ANILIST_ENTRY_QUERY, "variables": {"id": media_id}}),
        )),
        "save" => {
            let entry = anilist_entry(args.get("lookup").unwrap_or(&Value::Null));
            let episode = args.get("episode").and_then(Value::as_i64);
            let fields = anilist_scrobble_fields(action, episode, &entry)?;
            anilist_save(args, &format!("anilist:{media_id}"), fields)
        }
        _ => None,
    }
}

pub(crate) fn anilist_auth_request(args: &Value, operation: &str) -> Option<Value> {
    if operation != "exchange" {
        return None;
    }
    Some(request(
        "anilist",
        args,
        "POST",
        "https://anilist.co/api/v2/oauth/token".to_owned(),
        json!({
            "grant_type": "authorization_code",
            "client_id": str_field(args, "clientId"),
            "client_secret": str_field(args, "clientSecret"),
            "redirect_uri": ANILIST_REDIRECT_URI,
            "code": str_field(args, "code"),
        }),
    ))
}

pub(crate) fn anilist_token_state(status: u16, body: &Value) -> &'static str {
    if (200..300).contains(&status) && body.get("access_token").is_some() {
        "success"
    } else {
        "error"
    }
}

pub(crate) fn anilist_authorize_url(args: &Value) -> Option<String> {
    let url = url::Url::parse_with_params(
        "https://anilist.co/api/v2/oauth/authorize",
        [
            ("client_id", str_field(args, "clientId")),
            ("response_type", "code"),
            ("redirect_uri", ANILIST_REDIRECT_URI),
            ("state", str_field(args, "state")),
        ],
    )
    .ok()?;
    Some(url.to_string())
}

pub(crate) fn anilist_headers(_client_id: &str) -> Vec<(&'static str, String)> {
    vec![("Accept", "application/json".to_string())]
}
