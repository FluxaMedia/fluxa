use super::*;

pub(super) const TRAKT_SEASONS_TTL: i64 = 24 * 60 * 60;

impl EffectExecutor {
    pub(super) async fn read_trakt_library(
        &self,
        requests: &[Value],
    ) -> Result<Map<String, Value>, String> {
        let client = http_client()?;
        let mut responses = Map::new();
        for request in requests {
            let body = Self::provider_get_all(&client, request, "Trakt").await?;
            responses.insert(str_field(request, "key").to_owned(), body);
        }
        Ok(responses)
    }

    pub(in super::super) async fn trakt_seasons_for_detail(
        &self,
        profile: &Value,
        series_id: &str,
    ) -> Option<Value> {
        if str_field(profile, "integrationLibrarySource") != "trakt" {
            return None;
        }
        let credentials = self.provider_credentials("trakt", profile)?;
        self.trakt_seasons(&credentials, series_id).await
    }

    pub(super) async fn trakt_seasons(
        &self,
        credentials: &Value,
        series_id: &str,
    ) -> Option<Value> {
        let key = format!("trakt_seasons_{}", sanitize_key(series_id));
        let now = unix_seconds();
        let cached = self.storage.read_json(&key).ok().flatten();
        if let Some(cached) = cached
            .as_ref()
            .filter(|cached| cached["at"].as_i64().unwrap_or(0) + TRAKT_SEASONS_TTL > now)
        {
            return Some(cached["seasons"].clone());
        }
        let mut args = credentials.clone();
        args["command"] = json!({"type": "traktSeasons", "seriesId": series_id});
        let request = core_value("providerWriteRequests", args)?.get(0).cloned()?;
        let fetched = Self::provider_get(&http_client().ok()?, &request, "Trakt").await;
        match fetched {
            Ok(seasons) => {
                let _ = self
                    .storage
                    .write_json(&key, &json!({"at": now, "seasons": seasons}));
                Some(seasons)
            }
            Err(_) => cached.map(|cached| cached["seasons"].clone()),
        }
    }

    pub(super) async fn remap_trakt_video_ids(
        &self,
        credentials: &Value,
        series_id: &str,
        video_ids: &Value,
        addon_episodes: &Value,
    ) -> Option<Value> {
        if addon_episodes
            .as_array()
            .is_none_or(|episodes| episodes.is_empty())
        {
            return None;
        }
        let seasons = self.trakt_seasons(credentials, series_id).await?;
        core_value(
            "traktRemapVideoIds",
            json!({
                "videoIds": video_ids,
                "addonEpisodes": addon_episodes,
                "traktSeasons": seasons,
            }),
        )
    }

    pub(super) async fn remap_trakt_episodes(&self, credentials: &Value, command: &mut Value) {
        let addon = command["addonEpisodes"].take();
        if str_field(command, "type") != "markWatched" {
            return;
        }
        let series_id = str_field(command, "seriesId").to_owned();
        if let Some(video_ids) = self
            .remap_trakt_video_ids(credentials, &series_id, &command["videoIds"], &addon)
            .await
        {
            command["videoIds"] = video_ids;
        }
    }
}
