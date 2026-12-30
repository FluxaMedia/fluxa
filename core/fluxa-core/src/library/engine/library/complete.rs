use super::*;

pub(crate) fn complete(
    engine: &mut HeadlessEngine,
    effect_type: &str,
    generation: u64,
    result: &EffectResultInput,
) -> Vec<EffectEnvelope> {
    match effect_type {
        "readLibraryState" => {
            if generation == engine.state.runtime.get(GenerationKey::Library) {
                engine.state.library.is_loading = false;
                if result.status.is_ok() {
                    let library_result = serde_json::from_str::<Value>(
                        &crate::library::state::normalize_library_read_result_json(
                            &result.value.to_string(),
                        ),
                    )
                    .unwrap_or_else(|_| serde_json::json!({}));
                    engine.state.library.watchlist = library_result
                        .get("watchlist")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([]));
                    engine.state.library.continue_watching = library_result
                        .get("continueWatching")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([]));
                    engine.state.library.liked = library_result
                        .get("liked")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([]));
                    engine.state.library.watched = library_result
                        .get("watched")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!({}));
                    engine.state.library.dropped = library_result
                        .get("dropped")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([]));
                    engine.state.library.on_hold = library_result
                        .get("onHold")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([]));
                    engine.state.library.completed = library_result
                        .get("completed")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([]));
                    engine.state.library.progress = library_result
                        .get("progress")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!({}));
                    engine.state.library.error = Value::Null;
                } else {
                    engine.state.library.error = normalize_error(result.error.clone());
                }
            }
        }
        "writeLibraryCommand" => {
            if generation == engine.state.runtime.get(GenerationKey::Library) {
                if result.status.is_ok() {
                    engine.state.library.last_write = result.value.clone();
                    engine.state.library.last_write_error = Value::Null;
                    if let Some(value) = engine
                        .state
                        .library
                        .last_write
                        .get("isInWatchlist")
                        .cloned()
                    {
                        detail::set_is_in_watchlist(engine, value);
                    }
                    apply_written_lists(&mut engine.state.library);
                    if let Some(value) = engine
                        .state
                        .library
                        .last_write
                        .get("localWatchedVideoIds")
                        .cloned()
                    {
                        detail::set_local_watched_video_ids(engine, value);
                    }
                    return watchlist_event(engine);
                } else {
                    engine.state.library.last_write_error = normalize_error(result.error.clone());
                }
            }
        }
        "writeFeedback" => {
            if generation == engine.state.runtime.get(GenerationKey::Library) {
                if result.status.is_ok() {
                    detail::set_feedback(
                        engine,
                        result.value.get("feedback").cloned().unwrap_or(Value::Null),
                    );
                    engine.state.library.last_write_error = Value::Null;
                } else {
                    engine.state.library.last_write_error = normalize_error(result.error.clone());
                }
            }
        }
        "clearPlaybackProgress" => {
            if generation == engine.state.runtime.get(GenerationKey::Library) {
                if result.status.is_ok() {
                    detail::clear_saved_playback(engine);
                    engine.state.library.last_write_error = Value::Null;
                    if let Some(dropped_id) = result.value.get("droppedId").and_then(Value::as_str)
                    {
                        home::remove_from_continue_watching(engine, dropped_id);
                        if engine.state.library.saved_playback_progress["meta"]["id"] == dropped_id
                        {
                            engine.state.library.saved_playback_progress = Value::Null;
                        }
                    }
                } else {
                    engine.state.library.last_write_error = normalize_error(result.error.clone());
                }
            }
        }
        "writePlaybackProgress" => {
            if generation == engine.state.runtime.get(GenerationKey::Library) {
                if result.status.is_ok() {
                    engine.state.library.saved_playback_progress =
                        engine.state.library.pending_playback_progress.clone();
                    engine.state.library.pending_playback_progress = Value::Null;
                    engine.state.library.last_write_error = Value::Null;
                    let closing = engine
                        .state
                        .library
                        .saved_playback_progress
                        .get("refreshExternalContinueWatching")
                        .and_then(Value::as_bool)
                        == Some(true);
                    if closing {
                        return home::dispatch_refresh_continue_watching(engine, None, None);
                    }
                } else {
                    engine.state.library.last_write_error = normalize_error(result.error.clone());
                }
            }
        }
        "syncWatchedState" if generation == engine.state.runtime.get(GenerationKey::Library) => {
            if result.status.is_ok() {
                engine.state.library.last_watched_sync = result.value.clone();
                engine.state.library.last_watched_sync_error = Value::Null;
            } else {
                engine.state.library.last_watched_sync_error =
                    normalize_error(result.error.clone());
            }
        }
        _ => {}
    }
    vec![]
}

fn apply_written_lists(library: &mut LibraryState) {
    for (key, list) in [
        ("watchlist", &mut library.watchlist),
        ("liked", &mut library.liked),
        ("completed", &mut library.completed),
        ("dropped", &mut library.dropped),
        ("watched", &mut library.watched),
    ] {
        if let Some(value) = library.last_write.get(key) {
            *list = value.clone();
        }
    }
}

fn watchlist_event(engine: &mut HeadlessEngine) -> Vec<EffectEnvelope> {
    let command = &engine.state.library.last_command;
    if command.get("type").and_then(Value::as_str) != Some("toggleWatchlist") {
        return vec![];
    }
    let Some(in_watchlist) = engine
        .state
        .library
        .last_write
        .get("isInWatchlist")
        .and_then(Value::as_bool)
    else {
        return vec![];
    };
    let field = |name| {
        command
            .pointer(&format!("/item/{name}"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
    };
    let (Some(id), Some(content_type)) = (field("id"), field("type")) else {
        return vec![];
    };
    let action = if in_watchlist {
        "libraryAdd"
    } else {
        "libraryRemove"
    };
    crate::addons::engine::events::library_event(engine, &content_type, &id, action)
}
