use super::*;
use futures::StreamExt;

const SEASONS_TTL: i64 = 24 * 60 * 60;

impl EffectExecutor {
    pub(super) async fn anime_to_imdb(
        &self,
        show_id: &str,
        content_type: &str,
        ids: &Value,
    ) -> Result<(Value, Value), String> {
        let unmatched = || "This title has no IMDb match, so it cannot be synced".to_owned();
        let addons = self.account_addons().await?;
        let meta = self
            .fetch_meta_detail(
                &json!({"id": show_id, "contentType": content_type, "addons": addons}),
            )
            .await?;
        let mut converted =
            core_value("animeImdbIds", json!({"ids": ids, "meta": meta})).ok_or_else(unmatched)?;
        Ok((converted["ids"].take(), converted["videos"].take()))
    }

    pub(super) async fn use_imdb_ids(&self, command: &mut Value) -> Result<(), String> {
        let series_id = str_field(command, "seriesId").to_owned();
        if str_field(command, "type") == "markWatched" && is_anime_id(&series_id) {
            let mut ids = command["videoIds"].as_array().cloned().unwrap_or_default();
            ids.push(json!(series_id));
            let content_type = if ids.iter().all(|id| *id == json!(series_id)) {
                "movie"
            } else {
                "series"
            };
            let (ids, videos) = self
                .anime_to_imdb(&series_id, content_type, &json!(ids))
                .await?;
            let mut ids = ids.as_array().cloned().unwrap_or_default();
            command["seriesId"] = ids.pop().unwrap_or_default();
            command["videoIds"] = json!(ids);
            command["addonEpisodes"] = videos;
        }
        let item_id = command["item"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if is_anime_id(&item_id) {
            let content_type = command["item"]["type"]
                .as_str()
                .unwrap_or("series")
                .to_owned();
            let (ids, _) = self
                .anime_to_imdb(&item_id, &content_type, &json!([item_id]))
                .await?;
            command["item"]["id"] = ids[0].clone();
        }
        Ok(())
    }
}

pub(super) fn is_anime_id(id: &str) -> bool {
    ["kitsu:", "mal:", "anilist:", "anidb:"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
}

pub(super) fn anime_show_id(video_id: &str) -> String {
    video_id.split(':').take(2).collect::<Vec<_>>().join(":")
}

impl EffectExecutor {
    pub(super) async fn remap_mdblist_video_ids(
        &self,
        credentials: &Value,
        video_ids: &Value,
        videos: &Value,
    ) -> Option<Value> {
        let show_id = video_ids
            .as_array()?
            .first()?
            .as_str()?
            .rsplitn(3, ':')
            .nth(2)?;
        videos.as_array().filter(|videos| !videos.is_empty())?;
        let mut args = credentials.clone();
        args["videoIds"] = video_ids.clone();
        args["videos"] = videos.clone();
        args["seasons"] = self.mdblist_seasons(credentials, show_id).await?;
        core_value("mdblistRemapVideoIds", args)
    }

    async fn mdblist_seasons(&self, credentials: &Value, show_id: &str) -> Option<Value> {
        let key = format!("mdblist_seasons_{}", sanitize_key(show_id));
        let now = unix_seconds();
        let cached = self.storage.read_json(&key).ok().flatten();
        if let Some(cached) = cached
            .as_ref()
            .filter(|cached| cached["at"].as_i64().unwrap_or(0) + SEASONS_TTL > now)
        {
            return Some(cached["seasons"].clone());
        }
        let mut args = credentials.clone();
        args["showId"] = json!(show_id);
        let client = http_client().ok()?;
        let request = core_value("mdblistShowRequest", args.clone())?;
        args["show"] = Self::provider_get(&client, &request, "MDBList")
            .await
            .inspect_err(|error| crate::report!("[fluxa-native] {error}"))
            .ok()?;
        let requests = core_value("mdblistSeasonRequests", args)?;
        let fetched: Result<Vec<Value>, String> =
            futures::stream::iter(requests.as_array()?.clone())
                .map(|request| {
                    let client = client.clone();
                    async move { Self::provider_get(&client, &request, "MDBList").await }
                })
                .buffered(4)
                .collect::<Vec<_>>()
                .await
                .into_iter()
                .collect();
        let seasons = json!(
            fetched
                .inspect_err(|error| crate::report!("[fluxa-native] {error}"))
                .ok()?
        );
        let _ = self
            .storage
            .write_json(&key, &json!({"at": now, "seasons": seasons}));
        Some(seasons)
    }
}

pub(super) fn unknown_titles(response: &Value) -> bool {
    response
        .get("not_found")
        .and_then(Value::as_object)
        .is_some_and(|kinds| {
            kinds
                .values()
                .any(|entries| entries.as_array().is_some_and(|list| !list.is_empty()))
        })
}
