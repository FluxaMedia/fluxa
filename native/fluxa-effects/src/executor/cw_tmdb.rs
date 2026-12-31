use super::*;
use futures::StreamExt;

const TTL: i64 = 24 * 60 * 60;
const MISS_TTL: i64 = 60 * 60;
const BLOCKING: usize = 12;
const CONCURRENCY: usize = 6;

fn signature(prefs: &Value) -> String {
    prefs
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| key.starts_with("tmdb") || *key == "language")
        .map(|(key, value)| format!("{key}={value};"))
        .collect()
}

fn slim(meta: &Value) -> Value {
    let pick = |source: &Value, keys: &[&str]| -> Value {
        Value::Object(
            keys.iter()
                .filter_map(|key| Some(((*key).to_owned(), source.get(*key)?.clone())))
                .collect(),
        )
    };
    let mut slim = pick(
        meta,
        &[
            "name",
            "poster",
            "background",
            "logo",
            "description",
            "releaseInfo",
            "genres",
            "imdbRating",
            "runtime",
        ],
    );
    slim["videos"] = meta
        .get("videos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|video| {
            pick(
                video,
                &[
                    "id",
                    "season",
                    "episode",
                    "number",
                    "name",
                    "title",
                    "thumbnail",
                    "overview",
                    "description",
                ],
            )
        })
        .collect();
    slim
}

impl EffectExecutor {
    pub(super) async fn with_tmdb_cards(
        &self,
        profile_id: &str,
        profile: &Value,
        mut items: Value,
    ) -> Value {
        let mut profile = if profile.is_object() {
            profile.clone()
        } else {
            json!({})
        };
        profile["id"] = json!(profile_id);
        let prefs = self.tmdb_prefs(&profile);
        if prefs.get("tmdbEnrichmentEnabled") == Some(&Value::Bool(false))
            || self.provider_pref(&profile, "tmdbApiKey").is_empty()
        {
            return items;
        }
        let Some(list) = items.as_array() else {
            return items;
        };
        let signature = signature(&prefs);
        let cache = self.tmdb_cards(profile_id);
        let now = unix_seconds();
        let mut stale: Vec<(String, String)> = Vec::new();
        for item in list {
            let (Some(id), Some(content_type)) = (
                item.get("id").and_then(Value::as_str),
                item.get("type").and_then(Value::as_str),
            ) else {
                continue;
            };
            let fresh = cache.get(id).is_some_and(|entry| {
                let ttl = if entry["meta"].is_null() {
                    MISS_TTL
                } else {
                    TTL
                };
                entry["prefs"] == signature.as_str()
                    && now - entry["at"].as_i64().unwrap_or_default() < ttl
            });
            if !fresh && !stale.iter().any(|(known, _)| known == id) {
                stale.push((id.to_owned(), content_type.to_owned()));
            }
        }
        let deferred = stale.split_off(stale.len().min(BLOCKING));
        let cache = if stale.is_empty() {
            cache
        } else {
            self.refresh_tmdb_cards(profile_id, &profile, &signature, stale)
                .await
        };
        if !deferred.is_empty() {
            let executor = self.clone();
            let profile_id = profile_id.to_owned();
            let task = async move {
                executor
                    .refresh_tmdb_cards(&profile_id, &profile, &signature, deferred)
                    .await;
            };
            #[cfg(target_arch = "wasm32")]
            wasm_bindgen_futures::spawn_local(task);
            #[cfg(not(target_arch = "wasm32"))]
            super::runtime().spawn(task);
        }
        for item in items.as_array_mut().into_iter().flatten() {
            let Some(meta) = item
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| cache.get(id))
                .map(|entry| &entry["meta"])
                .filter(|meta| meta.is_object())
            else {
                continue;
            };
            if let Some(card) = core_value(
                "tmdbEnrichment",
                json!({"step": "continueCard", "item": item, "meta": meta}),
            ) {
                *item = card;
            }
        }
        items
    }

    fn tmdb_cards(&self, profile_id: &str) -> Value {
        self.storage
            .read_json(&format!("cw_tmdb_{profile_id}"))
            .ok()
            .flatten()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}))
    }

    async fn refresh_tmdb_cards(
        &self,
        profile_id: &str,
        profile: &Value,
        signature: &str,
        wanted: Vec<(String, String)>,
    ) -> Value {
        let addons = self.account_addons().await.unwrap_or_else(|_| json!([]));
        let language = self.tmdb_prefs(profile)["language"].clone();
        let fetched: Vec<(String, Value)> =
            futures::stream::iter(wanted.into_iter().map(|(id, content_type)| {
                let payload = json!({
                    "id": id,
                    "contentType": content_type,
                    "addons": addons,
                    "language": language,
                    "profile": profile,
                });
                async move {
                    let meta = match self.fetch_meta_detail(&payload).await {
                        Ok(meta) => self.tmdb_enriched(&payload, &meta).await,
                        Err(_) => None,
                    };
                    (id, meta.map_or(Value::Null, |meta| slim(&meta)))
                }
            }))
            .buffer_unordered(CONCURRENCY)
            .collect()
            .await;
        let mut cache = self.tmdb_cards(profile_id);
        for (id, meta) in fetched {
            cache[id] = json!({"at": unix_seconds(), "prefs": signature, "meta": meta});
        }
        let _ = self
            .storage
            .write_json(&format!("cw_tmdb_{profile_id}"), &cache);
        cache
    }
}
