use super::*;

const SHOWN_ARTWORK: [&[&str]; 2] = [
    &["background", "backgroundUrl", "backdrop", "backdropUrl"],
    &["logo", "logoUrl", "clearLogo"],
];

fn keep_shown_artwork(shown: &Value, meta: &mut Value) {
    let Some(meta) = meta.as_object_mut() else {
        return;
    };
    for keys in SHOWN_ARTWORK {
        let Some(url) = keys
            .iter()
            .filter_map(|key| shown.get(key)?.as_str())
            .find(|url| !url.trim().is_empty())
        else {
            continue;
        };
        for key in keys {
            meta.remove(*key);
        }
        meta.insert(keys[0].to_owned(), url.into());
    }
}

pub(crate) fn complete(
    engine: &mut HeadlessEngine,
    effect_type: &str,
    generation: u64,
    result: &EffectResultInput,
) -> Vec<EffectEnvelope> {
    match effect_type {
        "fetchMetaDetail" => {
            if generation == engine.state.runtime.get(GenerationKey::Detail) {
                engine.state.detail.is_loading = false;
                if result.status.is_ok() {
                    let mut meta = crate::catalog::identity::split_channel_schedule(
                        result.value.get("meta").cloned().unwrap_or(Value::Null),
                    );
                    if let Some(kind) = meta.get("type").and_then(Value::as_str)
                        && !kind.is_empty()
                        && engine.state.detail.id
                            == meta.get("id").and_then(Value::as_str).unwrap_or_default()
                    {
                        engine.state.detail.content_type = kind.to_owned();
                    }
                    keep_shown_artwork(&engine.state.detail.meta, &mut meta);
                    engine.state.detail.meta = meta;
                    engine.state.detail.error = Value::Null;
                    merge_trailers(engine);
                    remap_local_watched(engine);
                } else {
                    engine.state.detail.error = normalize_error(result.error.clone());
                }
            }
        }
        "fetchDetailRatings" => {
            if generation == engine.state.runtime.get(GenerationKey::Detail)
                && result.status.is_ok()
            {
                engine.state.detail.mdblist_ratings = result.value.clone();
            }
        }
        "fetchMetaTrailers" => {
            if generation == engine.state.runtime.get(GenerationKey::Detail)
                && result.status.is_ok()
            {
                engine.state.detail.supplemental_trailers = result.value.clone();
                merge_trailers(engine);
            }
        }
        "readPlaybackProgress" => {
            if generation == engine.state.runtime.get(GenerationKey::Detail) {
                engine.state.detail.saved_playback = if result.status.is_ok() {
                    result.value.clone()
                } else {
                    Value::Null
                };
            }
        }
        "readDetailLocalState" => {
            if generation == engine.state.runtime.get(GenerationKey::Detail) {
                if result.status.is_ok() {
                    engine.state.detail.saved_playback = result
                        .value
                        .get("savedPlayback")
                        .cloned()
                        .unwrap_or(Value::Null);
                    engine.state.detail.local_watched_video_ids = result
                        .value
                        .get("localWatchedVideoIds")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([]));
                    engine.state.detail.provider_watched_video_ids =
                        engine.state.detail.local_watched_video_ids.clone();
                    engine.state.detail.trakt_seasons = result
                        .value
                        .get("traktSeasons")
                        .cloned()
                        .unwrap_or(Value::Null);
                    remap_local_watched(engine);
                    engine.state.detail.is_in_watchlist = result
                        .value
                        .get("isInWatchlist")
                        .cloned()
                        .unwrap_or(Value::Bool(false));
                    engine.state.detail.feedback =
                        result.value.get("feedback").cloned().unwrap_or(Value::Null);
                    engine.state.detail.has_stream_providers = result
                        .value
                        .get("hasStreamProviders")
                        .cloned()
                        .unwrap_or(Value::Bool(false));
                    engine.state.detail.user_addons = result
                        .value
                        .get("userAddons")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([]));
                } else {
                    engine.state.detail.error = normalize_error(result.error.clone());
                }
            }
        }
        "fetchDetailSecondary" => {
            if generation == engine.state.runtime.get(GenerationKey::Detail) {
                if result.status.is_ok() {
                    let value = &result.value;
                    if let Some(ids) = value.get("watchedVideoIds") {
                        engine.state.detail.watched_video_ids = ids.clone();
                    }
                    if let Some(items) = value.get("similarItems") {
                        engine.state.detail.similar_items = items.clone();
                    }
                    if let Some(items) = value.get("franchiseItems") {
                        engine.state.detail.franchise_items = items.clone();
                    }
                    if value_array_is_empty(&engine.state.detail.trailers)
                        && let Some(trailers) = value.get("trailers")
                    {
                        engine.state.detail.trailers = trailers.clone();
                    }
                    if let Some(ratings) = value.get("omdbRatings") {
                        engine.state.detail.omdb_ratings = ratings.clone();
                    }
                    if let Some(artwork) = value.get("fanartArtwork") {
                        engine.state.detail.fanart_artwork = artwork.clone();
                    }
                } else {
                    engine.state.detail.error = normalize_error(result.error.clone());
                }
            }
        }
        "prefetchDetailStreams" => {
            if generation == engine.state.runtime.get(GenerationKey::Detail) {
                if result.status.is_ok() {
                    engine.state.detail.last_prefetch = result.value.clone();
                } else {
                    engine.state.detail.last_prefetch_error = normalize_error(result.error.clone());
                }
            }
        }
        "fetchDetailStreams" => {
            if generation == engine.state.runtime.get(GenerationKey::DetailStreams) {
                engine.state.detail.is_loading_streams = false;
                if result.status.is_ok() {
                    engine.state.detail.streams = result
                        .value
                        .get("streams")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([]));
                    engine.state.detail.visible_streams = visible_streams(
                        &engine.state.detail.streams,
                        engine.state.detail.selected_addon.as_str(),
                    );
                    engine.state.detail.available_addons = result
                        .value
                        .get("availableAddons")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([]));
                    engine.state.detail.loading_addon_names = serde_json::json!([]);
                    engine.state.detail.failed_addons = result
                        .value
                        .get("failedAddons")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([]));
                    engine.state.detail.resolved_request_id = result
                        .value
                        .get("resolvedRequestId")
                        .cloned()
                        .unwrap_or(Value::Null);
                    engine.state.detail.has_stream_providers = result
                        .value
                        .get("hasStreamProviders")
                        .cloned()
                        .unwrap_or(Value::Bool(false));
                    engine.state.detail.streams_error = Value::Null;
                } else {
                    engine.state.detail.streams_error = normalize_error(result.error.clone());
                    engine.state.detail.loading_addon_names = serde_json::json!([]);
                }
            }
        }
        "fetchMetaDetailLookup" => {
            if generation == engine.state.runtime.get(GenerationKey::Lookup) {
                let characters = std::mem::take(&mut engine.state.lookup.characters);
                if result.status.is_ok() {
                    *engine.state.lookup = LookupState {
                        trailers: normalize_meta_trailers(&result.value),
                        meta_detail: result.value.clone(),
                        characters,
                        // No addon knew the title, or none could be reached.
                        error: if result.value.is_null() {
                            normalize_error(Value::Null)
                        } else {
                            Value::Null
                        },
                    };
                } else {
                    *engine.state.lookup = LookupState {
                        trailers: serde_json::json!([]),
                        meta_detail: Value::Null,
                        characters,
                        error: normalize_error(result.error.clone()),
                    };
                }
            }
        }
        "fetchCharacters" if result.status.is_ok() => {
            engine.state.lookup.characters = result.value.clone();
        }
        "fetchSeasonEpisodes" if generation == engine.state.runtime.get(GenerationKey::Detail) => {
            engine.state.detail.season_loading = Value::Null;
            if result.status.is_ok() {
                engine.state.detail.season_episodes = result
                    .value
                    .get("episodes")
                    .cloned()
                    .unwrap_or_else(|| result.value.clone());
                engine.state.detail.error = Value::Null;
            } else {
                engine.state.detail.error = normalize_error(result.error.clone());
            }
        }
        _ => {}
    }
    vec![]
}
