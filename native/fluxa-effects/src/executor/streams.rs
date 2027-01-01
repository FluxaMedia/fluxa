use super::*;
use fluxa_core::player::theme_prints::ready_sources;
use fluxa_core::stream_pipeline;
use fluxa_streamkit::types::RequestContext;

impl EffectExecutor {
    async fn with_details(&self, content_type: &str, meta: &Value) -> Value {
        let mut meta = meta.clone();
        let listed = meta
            .get("videos")
            .and_then(Value::as_array)
            .is_some_and(|videos| !videos.is_empty());
        if listed || !matches!(content_type, "series" | "show") {
            return meta;
        }
        let Some(id) = meta.get("id").and_then(Value::as_str) else {
            return meta;
        };
        let wanted = json!({"contentType": content_type, "id": id});
        let Ok(Value::Object(details)) = self.fetch_meta_detail(&wanted).await else {
            return meta;
        };
        if let Some(fields) = meta.as_object_mut() {
            for (key, value) in details {
                let known = fields.get(&key).is_some_and(|value| !value.is_null());
                if !known {
                    fields.insert(key, value);
                }
            }
        }
        meta
    }

    async fn direct_streams_request(&self, meta: &Value) -> Result<Value, String> {
        let content_type = meta.get("type").and_then(Value::as_str).unwrap_or("movie");
        let id = meta
            .get("lastVideoId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .or_else(|| meta.get("id").and_then(Value::as_str))
            .or_else(|| meta.get("imdb_id").and_then(Value::as_str))
            .ok_or_else(|| "direct playback meta is missing id".to_owned())?;
        let meta = self.with_details(content_type, meta).await;
        let request_ids = stream_request_ids(content_type, id, Some(&meta))?;
        let mut request = json!({
            "kind": "streams",
            "resource": "stream",
            "contentType": content_type,
            "requestIds": request_ids,
            "addons": self.account_addons().await?,
        });
        request["detail"] = meta;
        Ok(request)
    }

    pub fn stream_feed_since(&self, opened_ms: u128, version: u64) -> Option<FeedSnapshot> {
        let (snapshot, context, kit, processed) = {
            let feed = self.feed.lock().ok()?;
            if feed.started_ms < opened_ms || feed.version == version {
                return None;
            }
            (
                FeedSnapshot {
                    version: feed.version,
                    parts: feed.parts.clone(),
                    done: feed.done,
                    hidden: Vec::new(),
                    failed: feed.failed.clone(),
                },
                feed.context.clone(),
                feed.kit.clone(),
                feed.processed,
            )
        };
        let Some(context) = context.filter(|_| !processed) else {
            return Some(snapshot);
        };
        let (kit_parts, plain): (Vec<_>, Vec<_>) = snapshot
            .parts
            .into_iter()
            .partition(|(index, _)| kit.contains(index));
        let mut streams: Vec<Value> = plain.into_iter().flat_map(|(_, part)| part).collect();
        let kit_parts = kit_parts.into_iter().map(|(_, part)| part).collect();
        let outcome = self.run_stream_kit(&context, kit_parts);
        streams.extend(outcome.streams);
        Some(FeedSnapshot {
            version: snapshot.version,
            parts: std::collections::BTreeMap::from([(0, streams)]),
            done: snapshot.done,
            hidden: outcome
                .removed
                .into_iter()
                .map(|(reason, stream)| (stream_pipeline::hidden_group(reason), stream))
                .collect(),
            failed: snapshot.failed,
        })
    }

    fn set_feed_context(&self, context: RequestContext, kit: std::ops::Range<usize>) {
        let mut feed = self.feed.lock().unwrap_or_else(|error| error.into_inner());
        feed.context = Some(context);
        feed.kit = kit;
    }

    fn mark_feed_processed(&self) {
        let mut feed = self.feed.lock().unwrap_or_else(|error| error.into_inner());
        feed.processed = true;
    }

    fn begin_stream_feed(&self) -> u64 {
        let mut feed = self.feed.lock().unwrap_or_else(|error| error.into_inner());
        feed.generation += 1;
        feed.version += 1;
        feed.parts.clear();
        feed.failed.clear();
        feed.context = None;
        feed.processed = false;
        feed.done = false;
        feed.started_ms = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis());
        feed.generation
    }

    fn feed_progress(&self, generation: u64) -> Progress {
        let feed = self.feed.clone();
        std::sync::Arc::new(move |index, streams| {
            let mut feed = feed.lock().unwrap_or_else(|error| error.into_inner());
            if feed.generation == generation {
                feed.parts.insert(index, streams);
                feed.version += 1;
            }
        })
    }

    fn finish_stream_feed(&self, generation: u64) {
        let mut feed = self.feed.lock().unwrap_or_else(|error| error.into_inner());
        if feed.generation == generation {
            feed.done = true;
            feed.version += 1;
        }
    }

    pub(super) async fn prepare_direct_playback(&self, payload: &Value) -> Result<Value, String> {
        let meta = payload
            .get("meta")
            .filter(|value| value.is_object())
            .ok_or_else(|| "direct playback is missing meta".to_owned())?;
        let request = self.direct_streams_request(meta).await?;
        let cached = self.take_prefetched(&request);
        let id = meta
            .get("lastVideoId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .or_else(|| meta.get("id").and_then(Value::as_str))
            .or_else(|| meta.get("imdb_id").and_then(Value::as_str))
            .unwrap_or_default();
        let manual = meta.get("pickSource").is_some()
            || payload
                .pointer("/profile/streamSourceSelectionMode")
                .and_then(Value::as_str)
                .unwrap_or("manual")
                == "manual";
        let listed = self
            .listed_sources(meta)
            .filter(|streams| !streams.is_empty());
        let streams = if let Some(streams) = listed {
            streams
        } else if let Some(streams) = cached {
            if manual {
                let generation = self.begin_stream_feed();
                self.feed_progress(generation)(0, streams.clone());
                self.mark_feed_processed();
                self.finish_stream_feed(generation);
            }
            streams
        } else if manual {
            let generation = self.begin_stream_feed();
            let result = self
                .fetch_streams_into(&request, Some(self.feed_progress(generation)))
                .await;
            self.finish_stream_feed(generation);
            result?
        } else {
            self.fetch_streams(&request).await?
        };
        let has_stream_providers = !streams.is_empty();
        let available_addons = core_value(
            "detailStreamResultPlan",
            json!({
                "attempts": [{"requestId": id, "streams": streams.clone()}],
                "hasStreamProviders": has_stream_providers
            }),
        )
        .and_then(|plan| plan.get("availableAddons").cloned())
        .unwrap_or_else(|| json!([]));
        Ok(json!({
            "streams": streams,
            "availableAddons": available_addons,
            "failedAddons": [],
            "hasStreamProviders": has_stream_providers,
        }))
    }

    /// Fills the stream feed without touching what plays.
    pub fn list_sources(&self, meta: Value) {
        let executor = self.clone();
        let task = async move {
            if let Err(error) = executor
                .prepare_direct_playback(&json!({"meta": meta}))
                .await
            {
                crate::write_log(format!("listing sources failed: {error}"));
            }
        };
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(task);
        #[cfg(not(target_arch = "wasm32"))]
        super::runtime().spawn(task);
    }

    /// The sources of the last list, for a viewer who just chose one of them.
    fn listed_sources(&self, meta: &Value) -> Option<Vec<Value>> {
        if meta.get("pickSource").and_then(Value::as_str) != Some("listed") {
            return None;
        }
        let feed = self.stream_feed_since(0, 0)?;
        Some(feed.parts.into_values().flatten().collect())
    }

    pub fn prefetch_direct_streams(&self, meta: Value) {
        let executor = self.clone();
        let task = async move {
            let Ok(request) = executor.direct_streams_request(&meta).await else {
                return;
            };
            let key = prefetch_key(&request);
            if !executor.claim_prefetch(&key) {
                return;
            }
            match executor.fetch_streams(&request).await {
                Ok(streams) if !streams.is_empty() => executor.store_prefetch(&key, streams),
                _ => executor.release_prefetch(&key),
            }
        };
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(task);
        #[cfg(not(target_arch = "wasm32"))]
        super::runtime().spawn(task);
    }

    pub fn nearby_sources(
        &self,
        meta: Value,
        duration: f64,
    ) -> std::sync::mpsc::Receiver<Vec<String>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let executor = self.clone();
        let task = async move {
            let Ok(request) = executor.direct_streams_request(&meta).await else {
                return;
            };
            let streams = match executor.take_prefetched(&request) {
                Some(streams) => streams,
                None => executor.fetch_streams(&request).await.unwrap_or_default(),
            };
            let video = meta["lastVideoId"].as_str().unwrap_or_default();
            let _ = sender.send(ready_sources(streams, video, duration));
        };
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(task);
        #[cfg(not(target_arch = "wasm32"))]
        super::runtime().spawn(task);
        receiver
    }

    fn claim_prefetch(&self, key: &str) -> bool {
        let mut cache = self
            .prefetched
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = now_ms();
        cache
            .entries
            .retain(|_, entry| now.saturating_sub(entry.at) < PREFETCH_TTL_MS);
        if cache.entries.contains_key(key) {
            return false;
        }
        cache.entries.insert(
            key.to_owned(),
            PrefetchEntry {
                at: now,
                streams: None,
            },
        );
        true
    }

    fn store_prefetch(&self, key: &str, streams: Vec<Value>) {
        let mut cache = self
            .prefetched
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(entry) = cache.entries.get_mut(key) {
            entry.streams = Some(streams);
        }
    }

    fn release_prefetch(&self, key: &str) {
        let mut cache = self
            .prefetched
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        cache.entries.remove(key);
    }

    fn take_prefetched(&self, request: &Value) -> Option<Vec<Value>> {
        let cache = self
            .prefetched
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let entry = cache.entries.get(&prefetch_key(request))?;
        (now_ms().saturating_sub(entry.at) < PREFETCH_TTL_MS)
            .then(|| entry.streams.clone())
            .flatten()
    }

    pub fn fetch_hero_stream(
        &self,
        id: String,
        content_type: String,
        source: String,
    ) -> std::sync::mpsc::Receiver<Option<Value>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let executor = self.clone();
        let task = async move {
            let series = matches!(content_type.as_str(), "series" | "tv" | "show");
            let id = if series && !id.contains(':') {
                format!("{id}:1:1")
            } else {
                id
            };
            let stream = executor
                .hero_source_streams(&content_type, &id, &source)
                .await
                .ok()
                .and_then(|streams| streams.into_iter().next());
            let _ = sender.send(stream);
        };
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(task);
        #[cfg(not(target_arch = "wasm32"))]
        super::runtime().spawn(task);
        receiver
    }

    async fn hero_source_streams(
        &self,
        content_type: &str,
        id: &str,
        source: &str,
    ) -> Result<Vec<Value>, String> {
        let request_ids = stream_request_ids(content_type, id, None)?;
        let (addons, scrapers) = match source.split_once(':') {
            Some(("addon", url)) => {
                let addons = self
                    .account_addons()
                    .await?
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|addon| {
                        addon
                            .get("transportUrl")
                            .or_else(|| addon.pointer("/manifest/transportUrl"))
                            .and_then(Value::as_str)
                            == Some(url)
                    })
                    .collect();
                (Value::Array(addons), Vec::new())
            }
            Some(("plugin", scraper)) => (Value::Array(Vec::new()), vec![json!(scraper)]),
            _ => return Ok(Vec::new()),
        };
        self.fetch_streams(&json!({
            "kind": "streams",
            "resource": "stream",
            "contentType": content_type,
            "requestIds": request_ids,
            "addons": addons,
            "onlyScrapers": scrapers,
        }))
        .await
    }

    pub(super) async fn load_streams(&self, payload: &Value) -> Result<Value, String> {
        if payload.get("useInitialStreams").and_then(Value::as_bool) == Some(true) {
            let streams = payload
                .get("initialStreams")
                .and_then(Value::as_array)
                .filter(|streams| !streams.is_empty())
                .ok_or_else(|| "No sources are available right now.".to_owned())?;
            return Ok(Value::Array(streams.clone()));
        }

        let content_type = payload
            .get("contentType")
            .and_then(Value::as_str)
            .unwrap_or("movie");
        let id = payload
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "loadStreams is missing id".to_owned())?;
        let request_ids = stream_request_ids(content_type, id, None)?;
        let streams = self
            .fetch_streams(&json!({
                "kind": "streams",
                "resource": "stream",
                "contentType": content_type,
                "requestIds": request_ids,
                "addons": self.account_addons().await?,
            }))
            .await?;
        Ok(Value::Array(streams))
    }

    pub(super) async fn prefetch_next_episode_streams(
        &self,
        payload: &Value,
    ) -> Result<Value, String> {
        let content_type = payload
            .get("contentType")
            .and_then(Value::as_str)
            .unwrap_or("series");
        let next_video_id = payload
            .get("nextVideoId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "prefetchNextEpisodeStreams is missing nextVideoId".to_owned())?;
        let request_ids = stream_request_ids(content_type, next_video_id, None)?;
        let streams = self
            .fetch_streams(&json!({
                "kind": "streams",
                "resource": "stream",
                "contentType": content_type,
                "requestIds": request_ids,
                "addons": self.account_addons().await?,
            }))
            .await?;
        self.debrid_precache(&streams).await;
        Ok(json!({ "streams": streams }))
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn indexer_query(&self, prefs: &Value, request: &Value) -> crate::usenet::search::Query {
        let content_type = request
            .get("contentType")
            .and_then(Value::as_str)
            .unwrap_or("movie");
        let ids = request
            .get("requestIds")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        let mut query = crate::usenet::search::Query::from_ids(content_type, ids);
        if query.imdb.is_none() {
            let context = self.stream_context(prefs, request).await;
            query.title = context.titles.first().map(|entry| entry.title.clone());
        }
        query
    }

    async fn with_imdb_id(&self, request: &Value) -> Value {
        let mut request = request.clone();
        let ids: Vec<String> = request["requestIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| id.as_str().map(ToOwned::to_owned))
            .collect();
        let Some((base, episode)) = tmdb_only(&ids) else {
            return request;
        };
        let content_type = request["contentType"]
            .as_str()
            .unwrap_or("movie")
            .to_owned();
        let imdb = match imdb_id_of(&request["detail"]) {
            Some(imdb) => Some(imdb),
            None => self.imdb_id_for_tmdb(&content_type, base).await,
        };
        match imdb {
            Some(imdb) => {
                let by_imdb = format!("{imdb}{episode}");
                if let Some(ids) = request["requestIds"].as_array_mut() {
                    ids.push(json!(by_imdb));
                }
            }
            None => crate::log!(
                "[fluxa-native] no IMDb number for {base}: add-ons that need one are not asked"
            ),
        }
        request
    }

    async fn imdb_id_for_tmdb(&self, content_type: &str, base: &str) -> Option<String> {
        let wanted = json!({"contentType": content_type, "id": base});
        if let Ok(meta) = self.fetch_meta_detail(&wanted).await
            && let Some(imdb) = imdb_id_of(&meta)
        {
            return Some(imdb);
        }
        let number: u64 = base.strip_prefix("tmdb:")?.parse().ok()?;
        let prefs = self.stream_prefs();
        let api_key = prefs.get("tmdbApiKey")?.as_str()?.trim();
        if api_key.is_empty() {
            return None;
        }
        let client = Client::builder()
            .bundled_roots()
            .user_agent("Fluxa/1.0")
            .native_timeout(Duration::from_secs(10))
            .build()
            .ok()?;
        let kind = if content_type == "movie" {
            "movie"
        } else {
            "tv"
        };
        let url =
            format!("https://api.themoviedb.org/3/{kind}/{number}/external_ids?api_key={api_key}");
        imdb_id_of(&fetch_json(&client, &url).await.ok()?)
    }

    pub(super) async fn fetch_streams(&self, request: &Value) -> Result<Vec<Value>, String> {
        self.fetch_streams_into(request, None).await
    }

    async fn fetch_streams_into(
        &self,
        request: &Value,
        progress: Option<Progress>,
    ) -> Result<Vec<Value>, String> {
        let request = &self.with_imdb_id(request).await;
        let policy = core_value("resourceFetchExecutionPolicy", request.clone())
            .ok_or_else(|| "Something went wrong. Please try again.".to_owned())?;
        if let Some(streams) = policy.get("embeddedStreams").and_then(Value::as_array) {
            if let Some(progress) = progress {
                progress(0, streams.clone());
            }
            return Ok(streams.clone());
        }
        let requests = policy
            .get("requests")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        #[cfg(not(target_arch = "wasm32"))]
        let scrapers = self.enabled_scrapers(request).await;
        #[cfg(target_arch = "wasm32")]
        let scrapers: Vec<Value> = Vec::new();
        let usenet_config = self.usenet_config();
        let usenet = !usenet_config.providers.is_empty();
        let indexers = match request.get("resource").and_then(Value::as_str) {
            Some("subtitles") => Vec::new(),
            _ if usenet => usenet_config.indexers,
            _ => Vec::new(),
        };
        let mut prefs = self.stream_prefs();
        if let Some(prefs) = prefs.as_object_mut() {
            prefs.insert("usenetReady".to_owned(), json!(usenet));
        }
        let kit_addons = if stream_pipeline::enabled(&prefs) {
            stream_pipeline::kit_addons(&prefs)
        } else {
            Vec::new()
        };
        let mut kit_request = request.clone();
        kit_request["addons"] = Value::Array(kit_addons);
        let kit_requests = core_value("resourceFetchExecutionPolicy", kit_request)
            .and_then(|policy| policy.get("requests").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        if requests.is_empty()
            && kit_requests.is_empty()
            && scrapers.is_empty()
            && indexers.is_empty()
        {
            return Ok(Vec::new());
        }
        let kit_range = requests.len()..requests.len() + kit_requests.len();
        let request_count = kit_range.end;
        let requests = requests.into_iter().chain(kit_requests).collect::<Vec<_>>();
        let context = match kit_range.is_empty() {
            true => None,
            false => Some(self.stream_context(&prefs, request).await),
        };
        if let (Some(context), Some(_)) = (&context, &progress) {
            self.set_feed_context(context.clone(), kit_range.clone());
        }
        let client = Client::builder()
            .bundled_roots()
            .user_agent("Fluxa/1.0")
            .native_timeout(Duration::from_secs(25))
            .build()
            .map_err(|error| error.to_string())?;
        let mut jobs: Vec<JobFuture> = Vec::new();
        for (index, item) in requests.into_iter().enumerate() {
            let client = client.clone();
            let storage = self.storage.clone();
            let request_resource = request.get("resource").cloned();
            let progress = progress.clone();
            let failures = progress.is_some().then(|| {
                let feed = self.feed.lock().unwrap_or_else(|error| error.into_inner());
                (self.feed.clone(), feed.generation)
            });
            let in_kit = kit_range.contains(&index);
            let debrid = in_kit.then(|| debrid_account(&prefs)).flatten();
            jobs.push(Box::pin(async move {
                let Some(url) = item.get("url").and_then(Value::as_str) else {
                    return (index, Vec::new());
                };
                let kind = item
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("streams");
                let resource = core_value(
                    "resourceKindToResource",
                    json!({
                        "kind": kind,
                        "requestResource": request_resource,
                        "itemResource": item.get("resource"),
                    }),
                )
                .and_then(|value| value.as_str().map(ToOwned::to_owned))
                .unwrap_or_else(|| "stream".to_owned());
                let (status_code, body) = match fetch_text(&storage, &client, url).await {
                    Ok(response) => response,
                    Err(error) => {
                        crate::log!(
                            "[fluxa-native] stream request failed for {}: {error}",
                            url_without_query(url)
                        );
                        (0, None)
                    }
                };
                if !(200..300).contains(&status_code)
                    && let Some((feed, generation)) = &failures
                    && let Some(name) = item.get("addonName").and_then(Value::as_str)
                {
                    let mut feed = feed.lock().unwrap_or_else(|error| error.into_inner());
                    if feed.generation == *generation && !feed.failed.iter().any(|f| f == name) {
                        feed.failed.push(name.to_owned());
                        feed.version += 1;
                    }
                }
                let streams = core_value(
                    "parseAndPlanAddonResource",
                    json!({
                        "resource": resource,
                        "url": url,
                        "statusCode": status_code,
                        "body": body,
                        "kind": kind,
                        "addonName": item.get("addonName"),
                        "season": Value::Null,
                        "usenet": usenet,
                    }),
                )
                .and_then(|parsed| {
                    (parsed.get("kind").and_then(Value::as_str) == Some("success")).then(|| {
                        parsed
                            .get("value")
                            .and_then(|value| value.get("streams"))
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default()
                    })
                })
                .unwrap_or_default();
                let mut streams = streams;
                if !in_kit {
                    for fields in streams.iter_mut().filter_map(Value::as_object_mut) {
                        fields.remove(fluxa_core::debrid::FROM_STREAMKIT);
                    }
                }
                if let Some((provider, key)) = &debrid {
                    let hashes: Vec<String> = streams
                        .iter()
                        .filter_map(fluxa_core::debrid::hash_of)
                        .collect();
                    let status = fluxa_core::debrid::cached(
                        &super::pipeline::ClientFetcher(client.clone()),
                        provider,
                        key,
                        &hashes,
                    )
                    .await;
                    fluxa_core::debrid::mark_cached(&mut streams, provider, &status);
                }
                if let Some(progress) = &progress {
                    progress(index, streams.clone());
                }
                (index, streams)
            }));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if !scrapers.is_empty() {
            use futures::FutureExt;
            let resolver = self.clone();
            let lookup = request.clone();
            let target = async move {
                let target = resolver.plugin_target(&lookup).await;
                if target.is_none() {
                    crate::log!(
                        "[fluxa-native] plugin target unresolved: no TMDB id for this title"
                    );
                }
                target.map(std::sync::Arc::new)
            }
            .boxed()
            .shared();
            for (offset, scraper) in scrapers.into_iter().enumerate() {
                let executor = self.clone();
                let target = target.clone();
                let progress = progress.clone();
                let index = request_count + offset;
                jobs.push(Box::pin(async move {
                    let streams = match target.await {
                        Some(target) => executor.run_plugin_scraper(scraper, target).await,
                        None => Vec::new(),
                    };
                    if let Some(progress) = &progress {
                        progress(index, streams.clone());
                    }
                    (index, streams)
                }));
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        if !indexers.is_empty() {
            let query = self.indexer_query(&prefs, request).await;
            let first = jobs.len();
            for (offset, indexer) in indexers.into_iter().enumerate() {
                let query = query.clone();
                let progress = progress.clone();
                let index = first + offset;
                jobs.push(Box::pin(async move {
                    let streams = crate::usenet::search::search(&indexer, &query).await;
                    if let Some(progress) = &progress {
                        progress(index, streams.clone());
                    }
                    (index, streams)
                }));
            }
        }

        let mut results = if progress.is_some() {
            futures::future::join_all(jobs).await
        } else {
            collect_with_grace(jobs).await
        };
        results.sort_by_key(|(index, _)| *index);
        let (kit_parts, plain): (Vec<_>, Vec<_>) = results
            .into_iter()
            .partition(|(index, _)| kit_range.contains(index));
        let mut streams: Vec<Value> = plain.into_iter().flat_map(|(_, streams)| streams).collect();
        if let Some(context) = context {
            let parts = kit_parts.into_iter().map(|(_, streams)| streams).collect();
            streams.extend(self.run_stream_kit(&context, parts).streams);
        }
        Ok(streams)
    }

    pub(super) async fn fetch_detail_streams(&self, payload: &Value) -> Result<Value, String> {
        let content_type = payload
            .get("contentType")
            .and_then(Value::as_str)
            .unwrap_or("movie");
        let request_ids = payload
            .get("requestIds")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .collect::<Vec<_>>();
        let addons = self.account_addons().await?;
        let provider_plan = core_value(
            "providerAvailabilityPlan",
            json!({"addons": addons.clone(), "pluginNames": []}),
        )
        .ok_or_else(|| "Something went wrong. Please try again.".to_owned())?;
        let mut attempts = Vec::new();
        for request_id in request_ids {
            let mut request = json!({
                "kind": "streams",
                "resource": "stream",
                "contentType": content_type,
                "requestIds": [request_id],
                "addons": addons.clone()
            });
            if let Some(detail) = payload.get("detail") {
                request["detail"] = detail.clone();
            }
            let streams = self.fetch_streams(&request).await?;
            let found_streams = !streams.is_empty();
            attempts.push(json!({"requestId": request_id, "streams": streams}));
            if found_streams {
                break;
            }
        }
        core_value(
            "detailStreamResultPlan",
            json!({
                "attempts": attempts,
                "hasStreamProviders": provider_plan
                    .get("hasStreamProviders")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            }),
        )
        .ok_or_else(|| "Something went wrong. Please try again.".to_owned())
    }
}

fn is_imdb_number(id: &str) -> bool {
    id.strip_prefix("tt")
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

fn imdb_id_of(meta: &Value) -> Option<String> {
    ["imdb_id", "imdbId", "id"]
        .iter()
        .filter_map(|key| meta.get(*key)?.as_str())
        .find(|id| is_imdb_number(id))
        .map(ToOwned::to_owned)
}

fn tmdb_only(ids: &[String]) -> Option<(&str, &str)> {
    let imdb = |id: &String| is_imdb_number(id.split(':').next().unwrap_or_default());
    if ids.iter().any(imdb) {
        return None;
    }
    let id = ids.iter().find(|id| id.starts_with("tmdb:"))?;
    let number = &id["tmdb:".len()..];
    let end = number.find(':').map_or(id.len(), |at| "tmdb:".len() + at);
    Some(id.split_at(end))
}

/// An episode numbered by another service (`kitsu:6165:3` in a `tt` show) goes out
/// as the add-on gave it. The show's own id with the listed season and episode is
/// for add-ons that only take that kind.
fn foreign_episode_ids(
    id: &str,
    detail_id: Option<&str>,
    detail: Option<&Value>,
) -> Option<Vec<String>> {
    let detail_id = detail_id.filter(|base| !base.is_empty() && !id.starts_with(base))?;
    let video = detail?
        .get("videos")?
        .as_array()?
        .iter()
        .find(|video| video.get("id").and_then(Value::as_str) == Some(id))?;
    let season = video.get("season").and_then(Value::as_i64)?;
    let episode = video
        .get("episode")
        .or_else(|| video.get("number"))
        .and_then(Value::as_i64)?;
    Some(vec![
        id.to_owned(),
        format!("{detail_id}:{season}:{episode}"),
    ])
}

pub(super) fn stream_request_ids(
    content_type: &str,
    id: &str,
    detail: Option<&Value>,
) -> Result<Vec<String>, String> {
    let detail_id = detail
        .and_then(|value| value.get("id"))
        .and_then(Value::as_str);
    if let Some(ids) = foreign_episode_ids(id, detail_id, detail) {
        return Ok(ids);
    }
    let current_series_lookup_id = detail_id.and_then(|detail_id| {
        (content_type == "series" || content_type == "tv" || content_type == "show")
            .then(|| detail_id.to_owned())
    });
    core_value(
        "streamRequestIds",
        json!({
            "contentType": content_type,
            "id": id,
            "detailId": detail_id,
            "currentSeriesLookupId": current_series_lookup_id,
        }),
    )
    .and_then(|value| value.as_array().cloned())
    .map(|values| {
        values
            .into_iter()
            .filter_map(|value| value.as_str().map(ToOwned::to_owned))
            .collect::<Vec<_>>()
    })
    .filter(|values| !values.is_empty())
    .ok_or_else(|| "Something went wrong. Please try again.".to_owned())
}

#[cfg(target_arch = "wasm32")]
async fn collect_with_grace<F>(jobs: Vec<F>) -> Vec<(usize, Vec<Value>)>
where
    F: std::future::Future<Output = (usize, Vec<Value>)>,
{
    futures::future::join_all(jobs).await
}

#[cfg(not(target_arch = "wasm32"))]
async fn collect_with_grace<F>(jobs: Vec<F>) -> Vec<(usize, Vec<Value>)>
where
    F: std::future::Future<Output = (usize, Vec<Value>)>,
{
    use futures::StreamExt;
    const GRACE: Duration = Duration::from_millis(2500);
    let mut pending = jobs
        .into_iter()
        .collect::<futures::stream::FuturesUnordered<_>>();
    let mut results = Vec::new();
    let mut deadline = None;
    loop {
        let next = match deadline {
            Some(deadline) => match tokio::time::timeout_at(deadline, pending.next()).await {
                Ok(next) => next,
                Err(_) => break,
            },
            None => pending.next().await,
        };
        let Some((index, streams)) = next else {
            break;
        };
        if deadline.is_none() && !streams.is_empty() {
            deadline = Some(tokio::time::Instant::now() + GRACE);
        }
        results.push((index, streams));
    }
    results
}

#[cfg(not(target_arch = "wasm32"))]
type JobFuture = futures::future::BoxFuture<'static, (usize, Vec<Value>)>;
#[cfg(target_arch = "wasm32")]
type JobFuture = futures::future::LocalBoxFuture<'static, (usize, Vec<Value>)>;

type Progress = std::sync::Arc<dyn Fn(usize, Vec<Value>) + Send + Sync>;

const PREFETCH_TTL_MS: u128 = 10 * 60 * 1000;

#[derive(Default)]
pub struct PrefetchCache {
    entries: std::collections::HashMap<String, PrefetchEntry>,
}

struct PrefetchEntry {
    at: u128,
    streams: Option<Vec<Value>>,
}

pub(super) fn now_ms() -> u128 {
    crate::now_ms() as u128
}

fn prefetch_key(request: &Value) -> String {
    let content_type = request
        .get("contentType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let ids = request
        .get("requestIds")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(",")
        })
        .unwrap_or_default();
    format!("{content_type}|{ids}")
}

#[derive(Default)]
pub struct StreamFeed {
    generation: u64,
    version: u64,
    started_ms: u128,
    parts: std::collections::BTreeMap<usize, Vec<Value>>,
    context: Option<RequestContext>,
    kit: std::ops::Range<usize>,
    processed: bool,
    done: bool,
    failed: Vec<String>,
}

pub struct FeedSnapshot {
    pub version: u64,
    pub hidden: Vec<(&'static str, Value)>,
    pub failed: Vec<String>,
    pub parts: std::collections::BTreeMap<usize, Vec<Value>>,
    pub done: bool,
}

fn debrid_account(prefs: &Value) -> Option<(String, String)> {
    let text = |key: &str| prefs.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let (provider, key) = (text("debridProvider"), text("debridApiKey"));
    (!key.is_empty() && fluxa_core::debrid::PROVIDERS.contains(&provider))
        .then(|| (provider.to_owned(), key.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_episode_numbered_by_another_service_is_requested_as_listed() {
        let show = json!({"id": "tt1655610", "videos": [
            {"id": "kitsu:6165:3", "season": 2, "episode": 3},
            {"id": "tt1655610:1:1", "season": 1, "episode": 1},
        ]});
        let ids = |id: &str| stream_request_ids("series", id, Some(&show)).unwrap();
        assert_eq!(ids("kitsu:6165:3"), ["kitsu:6165:3", "tt1655610:2:3"]);
        assert_eq!(ids("tt1655610:1:1"), ["tt1655610:1:1"]);
    }

    #[test]
    fn the_title_and_the_episode_of_a_tmdb_id_are_told_apart() {
        let of = |ids: &[&str]| {
            let ids: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
            tmdb_only(&ids).map(|(base, episode)| (base.to_owned(), episode.to_owned()))
        };
        assert_eq!(
            of(&["tmdb:969681"]),
            Some(("tmdb:969681".into(), "".into()))
        );
        assert_eq!(
            of(&["tmdb:1396:1:3"]),
            Some(("tmdb:1396".into(), ":1:3".into()))
        );
        assert_eq!(of(&["tmdb:969681", "tt22084616"]), None);
        assert_eq!(of(&["tt2703720:0:3"]), None);
        assert_eq!(of(&["kitsu:7469:2"]), None);
    }

    #[test]
    fn the_imdb_number_comes_from_any_field_that_holds_one() {
        assert_eq!(
            imdb_id_of(&json!({"imdb_id": "tt1"})).as_deref(),
            Some("tt1")
        );
        assert_eq!(
            imdb_id_of(&json!({"id": "tmdb:5", "imdb_id": "", "imdbId": "tt2"})).as_deref(),
            Some("tt2")
        );
        assert_eq!(imdb_id_of(&json!({"id": "tmdb:5", "imdb_id": null})), None);
        assert_eq!(imdb_id_of(&json!({"id": "ttx"})), None);
    }

    #[test]
    fn an_addon_for_imdb_numbers_is_asked_about_a_tmdb_movie() {
        let addon = |host: &str, prefix: &str| {
            json!({"transportUrl": format!("https://{host}/manifest.json"), "manifest": {
                "id": host, "name": host, "types": ["movie"],
                "resources": [{"name": "stream", "types": ["movie"], "idPrefixes": [prefix]}],
            }})
        };
        let urls = |ids: Value| {
            let plan = core_value(
                "resourceFetchPlan",
                json!({"kind": "streams", "contentType": "movie", "requestIds": ids,
                    "addons": [addon("imdb.test", "tt"), addon("tmdb.test", "tmdb:")]}),
            )
            .unwrap();
            let requests = plan["requests"].as_array().unwrap().clone();
            requests
                .iter()
                .map(|request| request["url"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(urls(json!(["tmdb:969681"])).len(), 1);
        let both = urls(json!(["tmdb:969681", "tt22084616"]));
        assert_eq!(both.len(), 2);
        assert!(both[0].contains("imdb.test") && both[0].contains("tt22084616"));
        assert!(both[1].contains("tmdb.test") && both[1].contains("969681"));
    }
}
