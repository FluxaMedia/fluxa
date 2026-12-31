use super::*;
use futures::future::{Either, join, join_all, select};

const ENRICH_TIMEOUT: Duration = Duration::from_secs(5);

impl EffectExecutor {
    pub(super) async fn enriched_meta_detail(&self, payload: &Value) -> Result<Value, String> {
        let meta = self.fetch_meta_detail(payload).await?;
        let lookup = Box::pin(self.tmdb_enriched(payload, &meta));
        let limit = Box::pin(sleep(ENRICH_TIMEOUT));
        let enriched = match select(lookup, limit).await {
            Either::Left((enriched, _)) => enriched,
            Either::Right(_) => None,
        };
        Ok(enriched.unwrap_or(meta))
    }

    pub(super) async fn tmdb_enriched(&self, payload: &Value, meta: &Value) -> Option<Value> {
        let profile = payload.get("profile").cloned().unwrap_or(Value::Null);
        let prefs = self.tmdb_prefs(&profile);
        let api_key = self.provider_pref(&profile, "tmdbApiKey");
        let step = |step: &str, extra: Value| {
            let mut args = json!({
                "step": step,
                "meta": meta,
                "id": payload.get("id"),
                "contentType": payload.get("contentType"),
                "language": payload.get("language"),
                "prefs": prefs,
                "apiKey": api_key,
            });
            args.as_object_mut()?.extend(extra.as_object()?.clone());
            core_value("tmdbEnrichment", args).filter(|value| !value.is_null())
        };
        let client = home::home_client().ok()?;
        let mut plan = step("plan", json!({}))?;
        if let Some(url) = plan.get("findUrl").and_then(Value::as_str) {
            let find = self.tmdb_response(&client, url).await?;
            plan = step("plan", json!({"find": find}))?;
        }
        let language = plan.get("language")?;
        let urls = |key: &str| {
            plan.get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
        };
        let (detail, seasons) = join(
            self.tmdb_response(&client, plan.get("detailUrl")?.as_str()?),
            join_all(
                urls("seasonUrls")
                    .into_iter()
                    .map(|url| self.tmdb_response(&client, url)),
            ),
        )
        .await;
        let detail = detail?;
        let more = step("followUp", json!({"detail": detail, "language": language}))?;
        let season_videos = more
            .get("seasonVideos")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let (names, season_videos) = join(
            async {
                self.tmdb_response(&client, more.get("namesUrl")?.as_str()?)
                    .await
            },
            join_all(season_videos.iter().map(|season| async {
                let response = self
                    .tmdb_response(&client, season.get("url")?.as_str()?)
                    .await?;
                Some(json!({"season": season.get("season"), "response": response}))
            })),
        )
        .await;
        step(
            "apply",
            json!({
                "language": language,
                "detail": detail,
                "seasons": seasons.into_iter().flatten().collect::<Vec<_>>(),
                "names": names,
                "seasonVideos": season_videos.into_iter().flatten().collect::<Vec<_>>(),
            }),
        )
    }

    async fn tmdb_response(&self, client: &Client, url: &str) -> Option<Value> {
        let cached = self
            .tmdb_responses
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(url);
        if cached.is_some() {
            return cached;
        }
        let response = fetch_json(client, url).await.ok()?;
        self.tmdb_responses
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(url.to_owned(), response.clone());
        Some(response)
    }

    pub(super) fn tmdb_prefs(&self, profile: &Value) -> Value {
        let id = profile
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        self.profile_prefs(id)
            .ok()
            .flatten()
            .unwrap_or_else(|| json!({}))
    }

    pub(super) fn tmdb_groups(&self, profile: &Value, language: &str) -> Value {
        core_value(
            "tmdbEnrichment",
            json!({"step": "groups", "prefs": self.tmdb_prefs(profile), "language": language}),
        )
        .unwrap_or(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_imdb_show_gets_its_tmdb_cast_and_episodes() {
        let directory =
            std::env::temp_dir().join(format!("fluxa-tmdb-enrich-{}", std::process::id()));
        let storage = Storage::open(directory.clone()).expect("open storage");
        storage
            .write_json(
                &Storage::prefs_key("p1"),
                &json!({"tmdbApiKey": "KEY", "tmdbTrailersEnabled": false}),
            )
            .expect("write prefs");
        let executor = EffectExecutor::new(storage);
        let meta = json!({
            "id": "tt1", "type": "series", "name": "Addon Show",
            "videos": [{"id": "tt1:1:1", "season": 1, "episode": 1, "title": "Addon One"}]
        });
        let payload = json!({
            "id": "tt1", "contentType": "series", "language": "en",
            "profile": {"id": "p1", "tmdbApiKey": "KEY"}
        });
        let prefs = executor.tmdb_prefs(&payload["profile"]);
        let plan = |find: Option<Value>| {
            let mut args = json!({
                "step": "plan", "meta": meta, "id": "tt1", "contentType": "series",
                "language": "en", "prefs": prefs, "apiKey": "KEY"
            });
            if let Some(find) = find {
                args["find"] = find;
            }
            core_value("tmdbEnrichment", args).expect("plan")
        };
        let find = json!({"tv_results": [{"id": 7}]});
        let requests = plan(Some(find.clone()));
        let seed = |url: &Value, response: Value| {
            executor
                .tmdb_responses
                .lock()
                .unwrap()
                .insert(url.as_str().expect("url").to_owned(), response);
        };
        seed(&plan(None)["findUrl"], find);
        seed(
            &requests["detailUrl"],
            json!({
                "id": 7, "name": "TMDB Show",
                "aggregate_credits": {"cast": [{"id": 1, "name": "Ada Example"}]}
            }),
        );
        seed(
            &requests["seasonUrls"][0],
            json!({"season/1": {"episodes": [{"episode_number": 1, "name": "TMDB One"}]}}),
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");
        let enriched = runtime
            .block_on(executor.tmdb_enriched(&payload, &meta))
            .expect("enriched meta");
        assert_eq!(enriched["name"], "TMDB Show");
        assert_eq!(enriched["cast"][0]["name"], "Ada Example");
        assert_eq!(enriched["videos"][0]["title"], "TMDB One");
        let _ = std::fs::remove_dir_all(directory);
    }
}
