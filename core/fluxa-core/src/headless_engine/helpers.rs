use super::state::EngineState;
use crate::runtime::constants::GUEST_PROFILE_ID;
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Serialize)]
struct NormalizedTrailer {
    id: String,
    title: String,
    #[serde(rename = "type")]
    item_type: String,
    url: String,
    thumbnail: Option<String>,
}

pub(crate) fn normalize_error(error: Value) -> Value {
    if error.is_null() {
        json!({ "code": "generic" })
    } else {
        error
    }
}

pub(crate) fn error_code(error: &Value) -> String {
    error["code"]
        .as_str()
        .or_else(|| error.as_str())
        .unwrap_or("generic")
        .to_string()
}

pub(crate) fn active_profile_id(state: &EngineState, profile: &Value) -> String {
    profile["id"]
        .as_str()
        .or_else(|| state.profile.active_profile_id.as_str())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(GUEST_PROFILE_ID)
        .to_string()
}

pub(crate) fn visible_streams(streams: &Value, selected_addon: Option<&str>) -> Value {
    let Some(selected_addon) = selected_addon
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return streams.clone();
    };
    let selected_lower = selected_addon.to_lowercase();
    let filtered = streams
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter(|stream| {
                    stream["addonName"]
                        .as_str()
                        .map(|addon_name| addon_name.trim().to_lowercase() == selected_lower)
                        .unwrap_or(false)
                })
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json!(filtered)
}

pub(crate) fn value_array_is_empty(value: &Value) -> bool {
    value.as_array().map(Vec::is_empty).unwrap_or(true)
}

pub(crate) fn with_normalized_meta_trailers(mut meta: Value) -> Value {
    let trailers = normalize_meta_trailers(&meta);
    if !value_array_is_empty(&trailers)
        && let Some(obj) = meta.as_object_mut()
    {
        obj.insert("trailers".to_string(), trailers);
    }
    meta
}

pub(crate) fn normalize_meta_trailers(meta: &Value) -> Value {
    let entries = |key: &str| {
        meta.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let streams: Vec<Value> = entries("trailerStreams")
        .filter_map(normalize_meta_trailer)
        .collect();
    let mut trailers: Vec<Value> = Vec::new();
    for mut trailer in entries("trailers")
        .filter_map(normalize_meta_trailer)
        .chain(streams.iter().cloned())
        .chain(entries("links").filter_map(normalize_meta_link_trailer))
    {
        if trailers
            .iter()
            .any(|known| known.get("url") == trailer.get("url"))
        {
            continue;
        }
        let unnamed = trailer.get("title") == trailer.get("type");
        if let Some(named) = streams
            .iter()
            .find(|stream| unnamed && stream.get("url") == trailer.get("url"))
        {
            trailer["title"] = named["title"].clone();
        }
        trailers.push(trailer);
    }
    trailers.sort_by_key(is_youtube_trailer);
    Value::Array(trailers)
}

pub(crate) fn merge_supplemental_trailers(mut meta: Value, supplements: &[Value]) -> Value {
    let mut trailers: Vec<Value> = Vec::new();
    let own = normalize_meta_trailers(&meta);
    let own = own.as_array().into_iter().flatten();
    for trailer in supplements
        .iter()
        .filter_map(Value::as_array)
        .flatten()
        .chain(own)
    {
        if !trailers
            .iter()
            .any(|known| known.get("url") == trailer.get("url"))
        {
            trailers.push(trailer.clone());
        }
    }
    trailers.sort_by_key(is_youtube_trailer);
    if let Some(obj) = meta.as_object_mut()
        && !trailers.is_empty()
    {
        obj.insert("trailers".to_string(), Value::Array(trailers));
    }
    meta
}

pub(crate) fn is_youtube_trailer(trailer: &Value) -> bool {
    ["url", "link"]
        .iter()
        .find_map(|key| trailer.get(*key).and_then(Value::as_str))
        .is_some_and(crate::player::subtitles::trailer_subtitles::is_youtube_url)
}

fn normalize_meta_trailer(trailer: &Value) -> Option<Value> {
    let youtube_id = non_blank_str(trailer, "ytId")
        .or_else(|| {
            non_blank_str(trailer, "source")
                .filter(|value| !value.starts_with("http://") && !value.starts_with("https://"))
        })
        .map(|value| {
            value
                .split(['?', '&', '#'])
                .next()
                .unwrap_or_default()
                .to_string()
        })
        .filter(|value| !value.is_empty());
    let url = non_blank_str(trailer, "externalUrl")
        .or_else(|| non_blank_str(trailer, "url"))
        .or_else(|| {
            youtube_id
                .as_ref()
                .map(|value| format!("https://www.youtube.com/watch?v={value}"))
        })?;
    let id = youtube_id
        .clone()
        .or_else(|| non_blank_str(trailer, "id"))
        .unwrap_or_else(|| url.clone());
    let item_type = non_blank_str(trailer, "type").unwrap_or_else(|| "Trailer".to_string());
    let title = non_blank_str(trailer, "name")
        .or_else(|| non_blank_str(trailer, "title"))
        .or_else(|| non_blank_str(trailer, "description"))
        .unwrap_or_else(|| item_type.clone());
    let thumbnail = non_blank_str(trailer, "thumbnail").or_else(|| {
        youtube_id
            .as_ref()
            .map(|value| format!("https://i.ytimg.com/vi/{value}/hqdefault.jpg"))
    });
    serde_json::to_value(NormalizedTrailer {
        id,
        title,
        item_type,
        url,
        thumbnail,
    })
    .ok()
}

fn normalize_meta_link_trailer(link: &Value) -> Option<Value> {
    let url = non_blank_str(link, "trailers")?;
    let item_type = non_blank_str(link, "type").unwrap_or_else(|| "Trailer".to_string());
    let title = non_blank_str(link, "provider")
        .or_else(|| non_blank_str(link, "name"))
        .or_else(|| non_blank_str(link, "title"))
        .unwrap_or_else(|| item_type.clone());
    serde_json::to_value(NormalizedTrailer {
        id: url.clone(),
        title,
        item_type,
        url,
        thumbnail: non_blank_str(link, "thumbnail"),
    })
    .ok()
}

pub(crate) fn non_blank_str(value: &Value, key: &str) -> Option<String> {
    value[key]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

pub(crate) fn should_sync_watched_state(profile: Option<&Value>, meta: Option<&Value>) -> bool {
    let Some(meta) = meta else { return false };
    if meta["id"]
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .is_none()
    {
        return false;
    }
    let Some(profile) = profile else { return false };
    let is_guest = profile["isGuest"].as_bool().unwrap_or(false);
    let has_tracker_token = [
        "traktAccessToken",
        "simklAccessToken",
        "mdblistAccessToken",
        "mdblistApiKey",
    ]
    .iter()
    .any(|key| {
        profile[key]
            .as_str()
            .is_some_and(|value| !value.trim().is_empty())
    });
    !is_guest || has_tracker_token
}

pub(crate) fn upsert_by_key(target: &mut Value, key: &str, value: &str, item: Value) {
    if !target.is_array() {
        *target = json!([]);
    }
    let Some(items) = target.as_array_mut() else {
        return;
    };
    if let Some(existing) = items
        .iter_mut()
        .find(|existing| existing[key].as_str() == Some(value))
    {
        *existing = item;
    } else {
        items.push(item);
    }
}

#[cfg(test)]
mod trailer_tests {
    use super::{merge_supplemental_trailers, normalize_meta_trailers};
    use serde_json::json;

    #[test]
    fn links_become_direct_trailers() {
        let meta = json!({ "links": [
            { "trailers": "https://example.com/a.mp4", "provider": "Provider A" },
            { "trailers": "https://example.com/a.mp4", "provider": "Provider B" },
            { "name": "Genre" }
        ]});
        let trailers = normalize_meta_trailers(&meta);
        assert_eq!(trailers.as_array().unwrap().len(), 1);
        assert_eq!(trailers[0]["url"], "https://example.com/a.mp4");
        assert_eq!(trailers[0]["title"], "Provider A");
    }

    #[test]
    fn direct_trailer_streams_come_before_youtube_ones() {
        let meta = json!({
            "trailers": [{ "source": "abcdefghijk", "type": "Trailer" }],
            "trailerStreams": [
                { "title": "Official Trailer", "ytId": "abcdefghijk" },
                { "title": "Trailer 4K", "url": "https://example.com/trailer.mp4" }
            ]
        });
        let trailers = normalize_meta_trailers(&meta);
        assert_eq!(trailers.as_array().unwrap().len(), 2);
        assert_eq!(trailers[0]["url"], "https://example.com/trailer.mp4");
        assert_eq!(trailers[0]["title"], "Trailer 4K");
        assert_eq!(trailers[1]["title"], "Official Trailer");
    }

    #[test]
    fn supplemental_trailers_keep_primary_meta() {
        let meta = json!({ "id": "tt1", "name": "Show", "trailers": [{ "ytId": "abc" }] });
        let extra = normalize_meta_trailers(&json!({
            "links": [{ "trailers": "https://example.com/a.mp4", "provider": "A" }]
        }));
        let merged = merge_supplemental_trailers(meta, &[extra]);
        assert_eq!(merged["name"], "Show");
        assert_eq!(merged["trailers"].as_array().unwrap().len(), 2);
        assert_eq!(merged["trailers"][0]["url"], "https://example.com/a.mp4");
        assert_eq!(merged["trailers"][1]["id"], "abc");
    }

    #[test]
    fn normalizing_twice_keeps_ids_and_thumbnails() {
        let once = normalize_meta_trailers(&json!({ "trailers": [{ "ytId": "abc" }] }));
        let twice = normalize_meta_trailers(&json!({ "trailers": once.clone() }));
        assert_eq!(once, twice);
    }

    #[test]
    fn youtube_id_drops_query_suffix() {
        let meta = json!({ "trailers": [{ "ytId": "abc123?si=", "type": "Trailer" }] });
        let trailers = normalize_meta_trailers(&meta);
        let first = &trailers[0];
        assert_eq!(first["id"], "abc123");
        assert_eq!(first["url"], "https://www.youtube.com/watch?v=abc123");
        assert_eq!(
            first["thumbnail"],
            "https://i.ytimg.com/vi/abc123/hqdefault.jpg"
        );
    }
}
