use super::*;

impl EffectExecutor {
    pub(in super::super) async fn sync_watched_state(
        &self,
        payload: &Value,
    ) -> Result<Value, String> {
        let profile = payload.get("profile").cloned().unwrap_or(Value::Null);
        let library_source = str_field(&profile, "integrationLibrarySource");
        let meta = payload.get("meta").cloned().unwrap_or(Value::Null);
        let meta_id = str_field(&meta, "id");
        let video_ids: Vec<Value> = payload
            .get("episodes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|episode| episode.get("id").cloned())
            .collect();
        let command = json!({
            "type": "markWatched",
            "seriesId": meta_id,
            "providerIds": meta.get("providerIds"),
            "videoIds": if video_ids.is_empty() { json!([meta_id]) } else { json!(video_ids) },
            "watched": payload.get("watched").and_then(Value::as_bool).unwrap_or(true),
            "addonEpisodes": meta.get("videos"),
        });
        for provider in connected_with(&profile, "watchedSync") {
            let provider = provider.as_str();
            if provider == library_source || self.provider_credentials(provider, &profile).is_none()
            {
                continue;
            }
            if let Err(error) = self
                .push_provider_command(provider, &profile, &command)
                .await
            {
                crate::report!("[fluxa-native] {provider} watched sync failed: {error}");
            }
        }
        Ok(json!({}))
    }

    pub(super) async fn anilist_scrobble(
        &self,
        client: &Client,
        mut args: Value,
        payload: &Value,
        profile: &Value,
    ) {
        let mut action = str_field(payload, "actionName").to_owned();
        if action == "stop" {
            let progress = payload.get("progress").and_then(Value::as_f64);
            let threshold = profile
                .get("scrobbleWatchedPercent")
                .and_then(|value| {
                    value
                        .as_f64()
                        .or_else(|| value.as_str()?.trim().parse().ok())
                })
                .unwrap_or(80.0)
                .clamp(50.0, 100.0);
            if progress.is_some_and(|progress| progress < threshold) {
                action = "pause".to_owned();
            }
        }
        if action == "pause" {
            return;
        }
        let is_movie = str_field(payload, "metaType") == "movie";
        let resolver = self.anime_id_resolver(client).await;
        let Some(target) = fluxa_aggmeta::anilist_target::anilist_target(
            &resolver,
            str_field(payload, "itemId"),
            is_movie,
        ) else {
            return;
        };
        args["action"] = json!(action);
        args["mediaId"] = json!(target.media_id);
        args["episode"] = json!(target.episode);
        args["progress"] = json!(100.0);
        args["stage"] = json!("lookup");
        let Some(plan) = core_value("providerScrobbleRequest", args.clone()) else {
            return;
        };
        let lookup = match send(client, &plan).await {
            Ok((status, body)) if (200..300).contains(&status) => body,
            Ok((status, body)) => {
                crate::report!("[fluxa-native] anilist lookup rejected ({status}): {body}");
                return;
            }
            Err(error) => {
                crate::report!("[fluxa-native] anilist lookup failed: {error}");
                return;
            }
        };
        args["stage"] = json!("save");
        args["lookup"] = lookup;
        let Some(plan) = core_value("providerScrobbleRequest", args).filter(Value::is_object)
        else {
            return;
        };
        match send(client, &plan).await {
            Ok((status, _)) if (200..300).contains(&status) => {}
            Ok((status, body)) => {
                crate::report!("[fluxa-native] anilist scrobble rejected ({status}): {body}")
            }
            Err(error) => crate::report!("[fluxa-native] anilist scrobble failed: {error}"),
        }
    }

    pub(in super::super) async fn scrobble(&self, payload: &Value) -> Result<Value, String> {
        if self.report_media_server(payload).await {
            return Ok(json!({}));
        }
        let profile_id = self.active_profile_id(payload.get("profile"))?;
        let profile = payload
            .get("profile")
            .filter(|profile| profile.is_object())
            .cloned()
            .or_else(|| {
                self.storage
                    .read_json("profiles")
                    .ok()
                    .flatten()?
                    .as_array()?
                    .iter()
                    .find(|profile| str_field(profile, "id") == profile_id)
                    .cloned()
            })
            .unwrap_or(Value::Null);
        let client = http_client()?;
        for provider in connected_with(&profile, "scrobble") {
            let provider = provider.as_str();
            let Some(mut args) = self.provider_credentials(provider, &profile) else {
                continue;
            };
            if provider == "anilist" {
                self.anilist_scrobble(&client, args, payload, &profile)
                    .await;
                continue;
            }
            args["action"] = payload.get("actionName").cloned().unwrap_or(Value::Null);
            args["itemId"] = payload.get("itemId").cloned().unwrap_or(Value::Null);
            args["metaType"] = payload.get("metaType").cloned().unwrap_or(Value::Null);
            args["progress"] = payload.get("progress").cloned().unwrap_or(Value::Null);
            args["providerIds"] = payload.get("providerIds").cloned().unwrap_or(Value::Null);
            let mut item_id = str_field(payload, "itemId").to_owned();
            let mut addon_episodes = payload["addonEpisodes"].clone();
            if matches!(provider, "trakt" | "mdblist") && is_anime_id(&item_id) {
                let content_type = str_field(payload, "metaType");
                match self
                    .anime_to_imdb(&anime_show_id(&item_id), content_type, &json!([item_id]))
                    .await
                {
                    Ok((ids, videos)) => {
                        item_id = ids[0].as_str().unwrap_or_default().to_owned();
                        args["itemId"] = ids[0].clone();
                        addon_episodes = videos;
                    }
                    Err(error) => {
                        crate::report!("[fluxa-native] {provider} scrobble skipped: {error}");
                        continue;
                    }
                }
            }
            if provider == "trakt" && str_field(payload, "metaType") != "movie" {
                let series_id = core_value("traktShowIdFromEpisodeId", json!({"videoId": item_id}))
                    .and_then(|id| id.as_str().map(str::to_owned))
                    .unwrap_or_default();
                let remapped = self
                    .remap_trakt_video_ids(&args, &series_id, &json!([item_id]), &addon_episodes)
                    .await;
                if let Some(id) = remapped.as_ref().and_then(|ids| ids.get(0)) {
                    args["itemId"] = id.clone();
                }
            }
            if provider == "mdblist"
                && str_field(payload, "metaType") != "movie"
                && let Some(ids) = self
                    .remap_mdblist_video_ids(&args, &json!([item_id]), &addon_episodes)
                    .await
            {
                args["itemId"] = ids[0].clone();
            }
            let intent = (provider == "simkl" && str_field(payload, "actionName") == "stop")
                .then(|| rewatch_intent(&self.storage, &profile_id, str_field(payload, "itemId")))
                .flatten();
            args["rewatch"] = json!(intent.is_some());
            args["minProgress"] = profile
                .get("scrobbleWatchedPercent")
                .and_then(|value| {
                    value
                        .as_i64()
                        .or_else(|| value.as_str()?.trim().parse().ok())
                })
                .map_or(Value::Null, |percent| json!(percent));
            if provider != "simkl" && str_field(payload, "actionName") == "stop" {
                let progress = payload.get("progress").and_then(Value::as_f64);
                let threshold = args["minProgress"]
                    .as_f64()
                    .unwrap_or(80.0)
                    .clamp(50.0, 100.0);
                match progress {
                    Some(progress) if progress < threshold => args["action"] = json!("pause"),
                    Some(progress) if progress < 80.0 => args["progress"] = json!(80.0),
                    _ => {}
                }
            }
            let Some(plan) = core_value("providerScrobbleRequest", args) else {
                continue;
            };
            match send(&client, &plan).await {
                Ok((status, body)) if (200..300).contains(&status) && intent.is_some() => {
                    self.finish_rewatch_scrobble(
                        &profile_id,
                        intent.as_deref().unwrap_or(""),
                        &body,
                    );
                }
                Ok((status, _)) if (200..300).contains(&status) || status == 409 => {}
                Ok((400, body)) if body.to_string().contains("RATE_LIMIT") => {}
                Ok((status, body)) => {
                    crate::report!("[fluxa-native] {provider} scrobble rejected ({status}): {body}")
                }
                Err(error) => crate::report!("[fluxa-native] {provider} scrobble failed: {error}"),
            }
        }
        Ok(json!({}))
    }
}
