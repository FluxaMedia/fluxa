use super::plans::{playback_progress_merge_plan_json, watchlist_toggle_plan_json};
use serde_json::{Value, json};

pub(crate) fn library_apply_mark_watched_json(
    lib_json: &str,
    video_ids_json: &str,
) -> Option<String> {
    use crate::library::state::{
        build_continue_watching_from_progress_json, remember_last_watched_episodes_json,
    };

    let updated_lib_str = remember_last_watched_episodes_json(lib_json, video_ids_json);
    let mut lib: serde_json::Map<String, Value> = serde_json::from_str(&updated_lib_str).ok()?;

    let video_ids: Vec<String> = serde_json::from_str(video_ids_json).unwrap_or_default();
    let watched: std::collections::HashSet<&str> = video_ids.iter().map(String::as_str).collect();

    if let Some(ext_cw) = lib
        .get("externalContinueWatching")
        .and_then(Value::as_array)
        .cloned()
    {
        let filtered: Vec<Value> = ext_cw
            .into_iter()
            .filter(|item| {
                let last_vid = item
                    .get("lastVideoId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                last_vid.is_empty() || !watched.contains(last_vid)
            })
            .collect();
        lib.insert("externalContinueWatching".into(), filtered.into());
    }

    let progress_map = lib
        .get("progress")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let cleaned: serde_json::Map<String, Value> = progress_map
        .into_iter()
        .filter(|(_, entry)| {
            let last_vid = entry
                .get("lastVideoId")
                .and_then(Value::as_str)
                .unwrap_or("");
            last_vid.is_empty() || !watched.contains(last_vid)
        })
        .collect();

    let progress_json = serde_json::to_string(&cleaned).unwrap_or_else(|_| "{}".to_string());
    let cw = build_continue_watching_from_progress_json(&progress_json)
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| Value::Array(Vec::new()));

    lib.insert("progress".into(), Value::Object(cleaned));
    lib.insert("continueWatching".into(), cw);

    serde_json::to_string(&Value::Object(lib)).ok()
}

pub(crate) fn merge_progress_meta_json(
    incoming_meta_json: &str,
    existing_meta_json: &str,
) -> String {
    let incoming: Value = serde_json::from_str(incoming_meta_json).unwrap_or(json!({}));
    let existing: Value = serde_json::from_str(existing_meta_json).unwrap_or(json!({}));

    let is_present = |v: &Value| !v.is_null() && v.as_str() != Some("");

    let pick = |key: &str| -> Value {
        incoming
            .get(key)
            .filter(|v| is_present(v))
            .cloned()
            .or_else(|| existing.get(key).cloned())
            .unwrap_or(Value::Null)
    };

    let mut merged = incoming.clone();
    if let Some(obj) = merged.as_object_mut() {
        obj.insert("poster".into(), pick("poster"));
        obj.insert("background".into(), pick("background"));
        obj.insert("logo".into(), pick("logo"));
    }
    serde_json::to_string(&merged).unwrap_or_else(|_| incoming_meta_json.to_string())
}

pub(crate) fn library_command_plan_json(request_json: &str) -> Option<String> {
    let request: Value = serde_json::from_str(request_json).ok()?;
    let mut library = request.get("library")?.as_object()?.clone();
    let command = request.get("command")?.as_object()?;
    let command_type = command.get("type")?.as_str()?;
    let now_iso = request.get("nowIso").and_then(Value::as_str).unwrap_or("");
    let mut status_mutation = Value::Null;
    let external_action;

    if command_type == "toggleWatchlist" {
        let item = command.get("item")?.clone();
        let id = item.get("id")?.as_str()?;
        let list = library
            .get("watchlist")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let exists = command
            .get("isCurrentlyInWatchlist")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| {
                list.iter()
                    .any(|entry| entry.get("id").and_then(Value::as_str) == Some(id))
            });
        let toggle_plan: Value = watchlist_toggle_plan_json(
            &json!({"item": item.clone(), "isCurrentlyInWatchlist": exists}).to_string(),
        )
        .and_then(|value| serde_json::from_str(&value).ok())?;
        if toggle_plan.get("command").and_then(Value::as_str) == Some("remove") {
            library.insert(
                "watchlist".into(),
                Value::Array(
                    list.into_iter()
                        .filter(|entry| entry.get("id").and_then(Value::as_str) != Some(id))
                        .collect(),
                ),
            );
            status_mutation = json!({"mediaId": id, "status": null, "item": null});
            external_action = json!({"kind": "watchlist", "command": "remove", "item": item});
        } else {
            let mut next = vec![item.clone()];
            next.extend(list);
            library.insert("watchlist".into(), Value::Array(next));
            for field in ["completed", "dropped"] {
                let filtered = library
                    .get(field)
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|entry| entry.get("id").and_then(Value::as_str) != Some(id))
                    .collect();
                library.insert(field.into(), Value::Array(filtered));
            }
            status_mutation = json!({"mediaId": id, "status": "watchlist", "item": item});
            external_action =
                json!({"kind": "watchlist", "command": "add", "item": command.get("item")});
        }
    } else if command_type == "toggleLibraryStatus" {
        let field = command.get("list")?.as_str()?;
        if !matches!(field, "completed" | "dropped" | "liked") {
            return None;
        }
        let mut item = command.get("item")?.clone();
        let id = item.get("id")?.as_str()?.to_string();
        if field == "liked" {
            let list = library
                .get(field)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let exists = list
                .iter()
                .any(|entry| entry.get("id").and_then(Value::as_str) == Some(&id));
            let next = if exists {
                list.into_iter()
                    .filter(|entry| entry.get("id").and_then(Value::as_str) != Some(&id))
                    .collect()
            } else {
                let mut next = vec![item.clone()];
                next.extend(list);
                next
            };
            library.insert(field.into(), Value::Array(next));
            return serde_json::to_string(&json!({
                "library": Value::Object(library),
                "statusMutation": Value::Null,
                "externalAction": json!({
                    "kind": "status",
                    "list": field,
                    "command": if exists { "remove" } else { "add" },
                    "item": item,
                }),
            }))
            .ok();
        }
        let list = library
            .get(field)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let exists = list
            .iter()
            .any(|entry| entry.get("id").and_then(Value::as_str) == Some(&id));
        if exists {
            library.insert(
                field.into(),
                Value::Array(
                    list.into_iter()
                        .filter(|entry| entry.get("id").and_then(Value::as_str) != Some(&id))
                        .collect(),
                ),
            );
            status_mutation = json!({"mediaId": id, "status": null, "item": null});
            external_action =
                json!({"kind": "status", "list": field, "command": "remove", "item": item});
        } else {
            if let Some(object) = item.as_object_mut() {
                object.insert("statusChangedAt".into(), Value::String(now_iso.to_string()));
            }
            let mut next = vec![item.clone()];
            next.extend(list);
            library.insert(field.into(), Value::Array(next));
            for other in [
                "watchlist",
                if field == "completed" {
                    "dropped"
                } else {
                    "completed"
                },
            ] {
                let filtered = library
                    .get(other)
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|entry| entry.get("id").and_then(Value::as_str) != Some(&id))
                    .collect();
                library.insert(other.into(), Value::Array(filtered));
            }
            let mut progress = library
                .get("progress")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            progress.remove(&id);
            let progress_json = Value::Object(progress.clone()).to_string();
            library.insert("progress".into(), Value::Object(progress));
            library.insert(
                "continueWatching".into(),
                crate::library::state::build_continue_watching_from_progress_json(&progress_json)
                    .and_then(|value| serde_json::from_str(&value).ok())
                    .unwrap_or_else(|| json!([])),
            );
            status_mutation = json!({"mediaId": id, "status": field, "item": item});
            external_action = json!({"kind": "status", "list": field, "command": "add", "item": command.get("item")});
        }
    } else if command_type == "markWatched" {
        let ids = command
            .get("videoIds")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let watched_value = command
            .get("watched")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let mut watched = library
            .get("watched")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for id in &ids {
            if let Some(id) = id.as_str() {
                watched.insert(id.into(), Value::Bool(watched_value));
            }
        }
        library.insert("watched".into(), Value::Object(watched));
        if watched_value {
            let updated = library_apply_mark_watched_json(
                &Value::Object(library.clone()).to_string(),
                &Value::Array(ids.clone()).to_string(),
            )?;
            library = serde_json::from_str::<Value>(&updated)
                .ok()?
                .as_object()?
                .clone();
        }
        let series_id = command
            .get("seriesId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let meta = command
            .get("meta")
            .or_else(|| command.get("item"))
            .cloned()
            .unwrap_or(Value::Null);
        let content_type = meta.get("type").and_then(Value::as_str).unwrap_or("series");
        let episode_infos = command.get("episodes").and_then(Value::as_array).into_iter().flatten().enumerate().filter_map(|(index, episode)| {
            let season = episode.get("season").and_then(Value::as_i64)?;
            let number = episode.get("episode").or_else(|| episode.get("number")).and_then(Value::as_i64)?;
            Some(json!({
                "contentId": series_id,
                "contentType": content_type,
                "videoId": episode.get("id"),
                "season": season,
                "episode": number,
                "title": episode.get("name").or_else(|| episode.get("title")).cloned().unwrap_or_else(|| ids.get(index).cloned().unwrap_or(Value::Null)),
            }))
        }).collect::<Vec<_>>();
        let progress_info = library.get("progress").and_then(|value| value.get(series_id)).and_then(|progress| {
            Some(json!({
                "contentId": series_id,
                "contentType": progress.get("meta").and_then(|value| value.get("type")).and_then(Value::as_str).unwrap_or(content_type),
                "videoId": progress.get("lastVideoId")?,
                "positionSeconds": progress.get("timeOffset").cloned().unwrap_or_else(|| json!(0)),
                "durationSeconds": progress.get("duration").cloned().unwrap_or_else(|| json!(0)),
                "lastWatched": progress.get("savedAt"),
                "season": progress.get("lastEpisodeSeason"),
                "episode": progress.get("lastEpisodeNumber"),
            }))
        });
        external_action = json!({"kind": "watched", "watched": watched_value, "videoIds": ids, "seriesId": series_id, "episodeInfos": episode_infos, "meta": meta, "progressInfo": progress_info});
    } else {
        return None;
    }
    Some(json!({"library": library, "statusMutation": status_mutation, "externalAction": external_action}).to_string())
}

pub(crate) fn playback_progress_write_plan_json(request_json: &str) -> Option<String> {
    let request: Value = serde_json::from_str(request_json).ok()?;
    let mut library = request.get("library")?.as_object()?.clone();
    let progress = request.get("progress")?.as_object()?.clone();
    let meta = progress.get("meta")?.as_object()?.clone();
    let content_id = meta.get("id")?.as_str()?.to_string();
    let mut progress_map = library
        .get("progress")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let existing = progress_map
        .get(&content_id)
        .cloned()
        .unwrap_or_else(|| json!({}));
    let merge_request = json!({"existing": existing, "incoming": progress});
    let merge_plan: Value = playback_progress_merge_plan_json(&merge_request.to_string())
        .and_then(|value| serde_json::from_str(&value).ok())
        .unwrap_or_else(|| json!({}));
    let merged_meta: Value = serde_json::from_str(&merge_progress_meta_json(
        &Value::Object(meta.clone()).to_string(),
        &existing
            .get("meta")
            .cloned()
            .unwrap_or_else(|| json!({}))
            .to_string(),
    ))
    .unwrap_or_else(|_| Value::Object(meta.clone()));
    let mut merged = existing.as_object().cloned().unwrap_or_default();
    for source in [Value::Object(progress.clone()), merge_plan] {
        if let Some(object) = source.as_object() {
            for (key, value) in object {
                merged.insert(key.clone(), value.clone());
            }
        }
    }
    merged.insert("meta".into(), merged_meta);
    merged.insert(
        "savedAt".into(),
        request.get("nowIso").cloned().unwrap_or(Value::Null),
    );
    progress_map.insert(content_id.clone(), Value::Object(merged.clone()));
    let progress_json = Value::Object(progress_map.clone()).to_string();
    library.insert("progress".into(), Value::Object(progress_map));
    library.insert(
        "continueWatching".into(),
        crate::library::state::build_continue_watching_from_progress_json(&progress_json)
            .and_then(|value| serde_json::from_str(&value).ok())
            .unwrap_or_else(|| json!([])),
    );
    if let Some(dismissed) = library
        .get_mut("dismissedContinueWatching")
        .and_then(Value::as_object_mut)
    {
        dismissed.remove(&content_id);
    }
    let duration = merged
        .get("duration")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let external_progress = (duration > 0.0).then(|| {
        json!({
            "contentId": content_id,
            "contentType": meta.get("type").and_then(Value::as_str).unwrap_or("movie"),
            "videoId": merged.get("lastVideoId").and_then(Value::as_str).unwrap_or(&content_id),
            "positionSeconds": merged.get("timeOffset").cloned().unwrap_or_else(|| json!(0)),
            "durationSeconds": duration,
            "lastWatched": request.get("nowMs").cloned().unwrap_or_else(|| json!(0)),
            "season": merged.get("lastEpisodeSeason"),
            "episode": merged.get("lastEpisodeNumber"),
        })
    });
    Some(json!({"library": library, "entry": merged, "contentId": content_id, "externalProgress": external_progress}).to_string())
}

pub(crate) fn clear_progress_plan_json(request_json: &str) -> Option<String> {
    let request: Value = serde_json::from_str(request_json).ok()?;
    let mut library = request.get("library")?.as_object()?.clone();
    let content_id = request.get("contentId")?.as_str()?;
    let mut progress = library
        .get("progress")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    progress.remove(content_id);
    let progress = Value::Object(progress);
    let continue_watching =
        crate::library::state::build_continue_watching_from_progress_json(&progress.to_string())
            .and_then(|value| serde_json::from_str(&value).ok())
            .unwrap_or_else(|| json!([]));
    library.insert("progress".into(), progress);
    library.insert("continueWatching".into(), continue_watching);
    Some(json!({"library": library}).to_string())
}

#[cfg(test)]
mod tests {
    use super::{library_command_plan_json, playback_progress_write_plan_json};
    use serde_json::{Value, json};

    fn saved(progress: Value) -> Value {
        let first = json!({
            "meta": {"id": "tt1", "type": "series"}, "lastVideoId": "tt1:1:1",
            "lastStreamUrl": "http://a/1.mkv", "lastStream": {"url": "http://a/1.mkv"},
        });
        let request = json!({
            "library": {"progress": {"tt1": first}}, "progress": progress, "nowIso": "2027-01-01T00:00:00Z",
        });
        let plan = playback_progress_write_plan_json(&request.to_string()).expect("a plan");
        let plan: Value = serde_json::from_str(&plan).expect("valid plan");
        plan.pointer("/library/progress/tt1")
            .cloned()
            .expect("the saved entry")
    }

    #[test]
    fn the_next_episode_does_not_keep_the_source_of_the_one_before() {
        let next = saved(json!({
            "meta": {"id": "tt1", "type": "series"}, "lastVideoId": "tt1:1:2",
            "timeOffset": 275, "duration": 709, "lastStreamUrl": "http://a/2.mkv",
        }));
        assert_eq!(next["lastStreamUrl"], "http://a/2.mkv");
        assert!(next["lastStream"].is_null());
    }

    #[test]
    fn the_same_episode_keeps_its_source_until_another_one_plays() {
        let entry = |url: Value| {
            saved(json!({
                "meta": {"id": "tt1", "type": "series"}, "lastVideoId": "tt1:1:1",
                "timeOffset": 275, "duration": 709, "lastStreamUrl": url,
            }))
        };
        assert_eq!(entry(Value::Null)["lastStream"]["url"], "http://a/1.mkv");
        assert_eq!(
            entry(json!("http://a/1.mkv"))["lastStream"]["url"],
            "http://a/1.mkv"
        );
        assert!(entry(json!("http://b/1.mkv"))["lastStream"].is_null());
    }

    #[test]
    fn liked_toggle_keeps_other_lists_and_asks_the_provider_to_add_then_remove() {
        let plan = |library: &str| {
            let request = format!(
                r#"{{"library":{library},"command":{{"type":"toggleLibraryStatus","list":"liked","item":{{"id":"tt:1","type":"movie"}}}}}}"#
            );
            library_command_plan_json(&request)
                .and_then(|json| serde_json::from_str::<Value>(&json).ok())
                .expect("liked toggle should plan")
        };
        let added = plan(r#"{"watchlist":[{"id":"tt:1"}],"liked":[]}"#);
        assert_eq!(added["library"]["liked"][0]["id"], "tt:1");
        assert_eq!(added["library"]["watchlist"][0]["id"], "tt:1");
        assert_eq!(added["externalAction"]["command"], "add");
        let removed = plan(r#"{"liked":[{"id":"tt:1"}]}"#);
        assert_eq!(removed["library"]["liked"], serde_json::json!([]));
        assert_eq!(removed["externalAction"]["command"], "remove");
    }

    #[test]
    fn library_command_plan_uses_host_resolved_watchlist_identity() {
        let result = library_command_plan_json(
            r#"{"library":{"watchlist":[]},"command":{"type":"toggleWatchlist","item":{"id":"tt:1","type":"movie"},"isCurrentlyInWatchlist":true}}"#,
        )
        .and_then(|json| serde_json::from_str::<Value>(&json).ok())
        .unwrap();

        assert_eq!(result["externalAction"]["command"], "remove");
    }
}
