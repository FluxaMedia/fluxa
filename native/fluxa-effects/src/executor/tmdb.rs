use super::*;
use futures::stream::StreamExt;

const LOGO_LOOKUPS: usize = 4;
pub(super) const MORE_LIKE_THIS: [&str; 2] = ["recommendations", "similar"];

impl EffectExecutor {
    pub fn fetch_json(&self, url: String) -> std::sync::mpsc::Receiver<Option<Value>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        request_json(url, move |value| {
            let _ = sender.send(value);
        });
        receiver
    }

    pub fn json(&self, url: String) -> impl Future<Output = Option<Value>> + Send + 'static {
        let (sender, receiver) = futures::channel::oneshot::channel();
        request_json(url, move |value| {
            let _ = sender.send(value);
        });
        async move { receiver.await.ok().flatten() }
    }

    pub fn fetch_bytes(&self, url: String) -> std::sync::mpsc::Receiver<Option<Vec<u8>>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let task = async move {
            let response = async {
                let bytes = Client::builder()
                    .bundled_roots()
                    .native_timeout(Duration::from_secs(30))
                    .build()?
                    .get(&url)
                    .header("User-Agent", "Fluxa")
                    .send()
                    .await?
                    .error_for_status()?
                    .bytes()
                    .await?;
                Ok::<_, reqwest::Error>(bytes.to_vec())
            }
            .await;
            let _ = sender.send(response.ok());
        };
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(task);
        #[cfg(not(target_arch = "wasm32"))]
        super::runtime().spawn(task);
        receiver
    }

    pub fn fetch_trailers(
        &self,
        items: Vec<Value>,
        api_key: String,
        language: String,
    ) -> std::sync::mpsc::Receiver<Vec<(String, Value)>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let executor = self.clone();
        let task = async move {
            let mut found = Vec::new();
            if let Ok(client) = Client::builder()
                .bundled_roots()
                .native_timeout(Duration::from_secs(10))
                .build()
            {
                for item in items {
                    let Some(id) = item.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    let trailers = match executor.addon_trailers(&item).await {
                        Some(trailers) => Some(trailers),
                        None => tmdb_trailers(&client, &item, &api_key, &language).await,
                    };
                    found.push((id.to_owned(), trailers.unwrap_or_else(|| json!([]))));
                }
            }
            let _ = sender.send(found);
        };
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(task);
        #[cfg(not(target_arch = "wasm32"))]
        super::runtime().spawn(task);
        receiver
    }

    async fn addon_trailers(&self, item: &Value) -> Option<Value> {
        let content_type = item.get("type").and_then(Value::as_str)?;
        let id = item.get("id").and_then(Value::as_str)?;
        let base = if id.starts_with("tmdb:") {
            id
        } else {
            id.split(':').next().unwrap_or(id)
        };
        let meta = self
            .fetch_meta_detail(&json!({"contentType": content_type, "id": base}))
            .await
            .ok()
            .filter(|meta| !meta.is_null())?;
        core_value(
            "mergeMetaTrailers",
            json!({"meta": meta, "supplements": []}),
        )?
        .get("trailers")
        .filter(|trailers| trailers.as_array().is_some_and(|items| !items.is_empty()))
        .cloned()
    }

    pub fn fetch_logos(
        &self,
        items: Vec<Value>,
        api_key: String,
        language: String,
    ) -> std::sync::mpsc::Receiver<Vec<(String, String)>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let executor = self.clone();
        let task = async move {
            let titles = items
                .iter()
                .filter_map(|item| {
                    let id = item.get("id").and_then(Value::as_str)?;
                    let content_type = item.get("type").and_then(Value::as_str)?;
                    Some((id.to_owned(), content_type.to_owned()))
                })
                .collect::<Vec<_>>();
            let lookups = titles.into_iter().map(|(id, content_type)| {
                let (executor, api_key, language) =
                    (executor.clone(), api_key.clone(), language.clone());
                async move {
                    executor
                        .title_logo(&id, &content_type, &api_key, &language)
                        .await
                }
            });
            let found = futures::stream::iter(lookups)
                .buffered(LOGO_LOOKUPS)
                .collect::<Vec<_>>()
                .await;
            let _ = sender.send(found);
        };
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(task);
        #[cfg(not(target_arch = "wasm32"))]
        super::runtime().spawn(task);
        receiver
    }

    async fn title_logo(
        &self,
        id: &str,
        content_type: &str,
        api_key: &str,
        language: &str,
    ) -> (String, String) {
        let logo = if let Some(tmdb_id) = id.strip_prefix("tmdb:") {
            match super::home::home_client() {
                Ok(client) if !api_key.trim().is_empty() => {
                    tmdb_logo(&client, content_type, tmdb_id, api_key, language).await
                }
                _ => None,
            }
        } else {
            let base = id.split(':').next().unwrap_or(id);
            let payload = json!({"contentType": content_type, "id": base});
            self.fetch_meta_detail(&payload)
                .await
                .ok()
                .and_then(|meta| meta.get("logo").and_then(Value::as_str).map(str::to_owned))
        };
        (id.to_owned(), logo.unwrap_or_default())
    }

    pub fn fetch_similar(
        &self,
        item: Value,
        api_key: String,
        language: String,
    ) -> std::sync::mpsc::Receiver<Vec<Value>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let task = async move {
            let items = match Client::builder()
                .bundled_roots()
                .native_timeout(Duration::from_secs(10))
                .build()
            {
                Ok(client) => tmdb_similar(&client, &item, &api_key, &language, &MORE_LIKE_THIS)
                    .await
                    .unwrap_or_default(),
                Err(_) => Vec::new(),
            };
            let _ = sender.send(items);
        };
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(task);
        #[cfg(not(target_arch = "wasm32"))]
        super::runtime().spawn(task);
        receiver
    }

    pub fn fetch_trending(
        &self,
        api_key: String,
        source: String,
    ) -> std::sync::mpsc::Receiver<Vec<Value>> {
        detached(async move {
            let Ok(client) = Client::builder()
                .bundled_roots()
                .native_timeout(Duration::from_secs(10))
                .build()
            else {
                return Vec::new();
            };
            let paths: &[&str] = match source.as_str() {
                "day" => &["trending/all/day"],
                "popular" => &["movie/popular", "tv/popular"],
                _ => &["trending/all/week"],
            };
            let mut lists = Vec::new();
            for path in paths {
                let mut results = Vec::new();
                for page in 1..=2 {
                    let url = format!(
                        "https://api.themoviedb.org/3/{path}?api_key={api_key}&page={page}"
                    );
                    let Ok(body) = fetch_json(&client, &url).await else {
                        break;
                    };
                    results.extend(
                        body.get("results")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default(),
                    );
                }
                lists.push(results);
            }
            let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
            (0..longest)
                .flat_map(|index| {
                    lists
                        .iter()
                        .filter_map(move |list| list.get(index).cloned())
                })
                .collect()
        })
    }

    pub fn fetch_certifications(
        &self,
        api_key: String,
        country: String,
        titles: Vec<(String, bool, Option<u64>, Option<String>)>,
    ) -> std::sync::mpsc::Receiver<Vec<Value>> {
        detached(async move {
            let Ok(client) = Client::builder()
                .bundled_roots()
                .native_timeout(Duration::from_secs(10))
                .build()
            else {
                return Vec::new();
            };
            futures::future::join_all(titles.iter().map(|(key, series, tmdb, imdb)| {
                certification(
                    &client,
                    &api_key,
                    &country,
                    key,
                    *series,
                    *tmdb,
                    imdb.as_deref(),
                )
            }))
            .await
            .into_iter()
            .flatten()
            .collect()
        })
    }

    pub fn fetch_cinema_releases(
        &self,
        api_key: String,
        titles: Vec<(String, Option<u64>, Option<String>)>,
    ) -> std::sync::mpsc::Receiver<Vec<Value>> {
        detached(async move {
            let Ok(client) = Client::builder()
                .bundled_roots()
                .native_timeout(Duration::from_secs(10))
                .build()
            else {
                return Vec::new();
            };
            let today = web_time::SystemTime::now()
                .duration_since(web_time::UNIX_EPOCH)
                .map(|elapsed| (elapsed.as_secs() / 86_400) as i64)
                .unwrap_or(0);
            futures::future::join_all(titles.iter().map(|(key, tmdb, imdb)| {
                cinema_release(&client, &api_key, key, *tmdb, imdb.as_deref(), today)
            }))
            .await
            .into_iter()
            .flatten()
            .collect()
        })
    }

    pub fn fetch_textless_art(
        &self,
        api_key: String,
        language: String,
        titles: Vec<(String, bool, Option<u64>, Option<String>)>,
    ) -> std::sync::mpsc::Receiver<Vec<Value>> {
        detached(async move {
            let Ok(client) = Client::builder()
                .bundled_roots()
                .native_timeout(Duration::from_secs(10))
                .build()
            else {
                return Vec::new();
            };
            let language = language.split('-').next().unwrap_or(&language).to_owned();
            futures::future::join_all(titles.iter().map(|(key, series, tmdb, imdb)| {
                textless_art(
                    &client,
                    &api_key,
                    &language,
                    key,
                    *series,
                    *tmdb,
                    imdb.as_deref(),
                )
            }))
            .await
            .into_iter()
            .flatten()
            .collect()
        })
    }

    pub fn fetch_mdblist_media(
        &self,
        api_key: String,
        media_type: &'static str,
        ids: Vec<String>,
    ) -> std::sync::mpsc::Receiver<Vec<Value>> {
        detached(async move {
            let Some(plan) = core_value(
                "mdblistMediaInfoBatchPlan",
                json!({"provider": "imdb", "mediaType": media_type, "ids": ids}),
            ) else {
                return Vec::new();
            };
            let Some(url) = plan.get("url").and_then(Value::as_str) else {
                return Vec::new();
            };
            let Ok(client) = Client::builder()
                .bundled_roots()
                .native_timeout(Duration::from_secs(15))
                .build()
            else {
                return Vec::new();
            };
            let response = client
                .post(format!("{url}?apikey={api_key}"))
                .header("Content-Type", "application/json")
                .body(plan.get("body").cloned().unwrap_or_default().to_string())
                .send()
                .await;
            let Ok(response) = response.and_then(|response| response.error_for_status()) else {
                return Vec::new();
            };
            response
                .json::<Value>()
                .await
                .ok()
                .and_then(|body| body.as_array().cloned())
                .unwrap_or_default()
        })
    }
}

async fn tmdb_request_plan(
    client: &Client,
    item: &Value,
    api_key: &str,
    language: &str,
    endpoints: &[&str],
) -> Option<Value> {
    let content_type = item.get("type").and_then(Value::as_str).unwrap_or("movie");
    let request = |extra: Value| {
        let mut args = json!({
            "contentType": content_type,
            "contentId": item.get("id"),
            "language": language,
            "apiKey": api_key,
            "endpoints": endpoints,
        });
        if let (Some(args), Some(extra)) = (args.as_object_mut(), extra.as_object()) {
            args.extend(extra.clone());
        }
        args
    };
    let plan = core_value("tmdbDetailRequestPlan", request(json!({})))?;
    if plan.get("urls").is_some() {
        return Some(plan);
    }
    let find_url = plan.get("findUrl")?.as_str()?.to_owned();
    let find = fetch_json(client, &find_url).await.ok()?;
    core_value(
        "tmdbDetailRequestUrlsFromFind",
        request(json!({"find": find})),
    )
}

pub(super) async fn tmdb_similar(
    client: &Client,
    item: &Value,
    api_key: &str,
    language: &str,
    endpoints: &[&str],
) -> Option<Vec<Value>> {
    if api_key.trim().is_empty() || endpoints.is_empty() {
        return None;
    }
    let content_type = item.get("type").and_then(Value::as_str).unwrap_or("movie");
    let plan = tmdb_request_plan(client, item, api_key, language, endpoints).await?;
    for endpoint in endpoints {
        let Some(url) = plan
            .pointer(&format!("/urls/{endpoint}"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let Ok(response) = fetch_json(client, url).await else {
            continue;
        };
        let Some(results) = response
            .get("results")
            .filter(|value| value.as_array().is_some_and(|items| !items.is_empty()))
        else {
            continue;
        };
        let metas = core_value(
            "tmdbBulkMetas",
            json!({"itemsJson": results.to_string(), "requestedType": content_type, "language": language}),
        )
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
        if !metas.is_empty() {
            return Some(tmdb_with_logos(client, metas, api_key, language).await);
        }
    }
    None
}

pub(super) async fn tmdb_franchise(
    client: &Client,
    item: &Value,
    api_key: &str,
    language: &str,
) -> Option<Vec<Value>> {
    if api_key.trim().is_empty() {
        return None;
    }
    let plan = tmdb_request_plan(client, item, api_key, language, &["details"]).await?;
    let detail = fetch_json(client, plan.pointer("/urls/details")?.as_str()?)
        .await
        .ok()?;
    let step = |step: &str, extra: Value| {
        let mut args = json!({"step": step});
        args.as_object_mut()?.extend(extra.as_object()?.clone());
        core_value("detailFranchise", args)
    };
    let collection = step("tmdbCollectionId", json!({"detail": detail}))?
        .get("id")?
        .as_u64()?;
    let url = format!(
        "https://api.themoviedb.org/3/collection/{collection}?api_key={api_key}&language={language}"
    );
    let collection = fetch_json(client, &url).await.ok()?;
    let parts = step(
        "tmdbParts",
        json!({"collection": collection, "current": detail.get("id")}),
    )?
    .get("parts")?
    .clone();
    let metas = core_value(
        "tmdbBulkMetas",
        json!({"itemsJson": parts.to_string(), "requestedType": "movie", "language": language}),
    )
    .and_then(|value| value.as_array().cloned())
    .filter(|metas| !metas.is_empty())?;
    Some(tmdb_with_logos(client, metas, api_key, language).await)
}

async fn tmdb_logo(
    client: &Client,
    content_type: &str,
    id: &str,
    api_key: &str,
    language: &str,
) -> Option<String> {
    let language = language.split('-').next().unwrap_or(language);
    let kind = if content_type == "movie" {
        "movie"
    } else {
        "tv"
    };
    let url = format!(
        "https://api.themoviedb.org/3/{kind}/{id}/images?api_key={api_key}&include_image_language={language},en,null"
    );
    let images = fetch_json(client, &url).await.ok()?;
    let logos = images.get("logos")?.as_array()?;
    let pick = logos
        .iter()
        .find(|logo| logo.get("iso_639_1").and_then(Value::as_str) == Some(language))
        .or_else(|| {
            logos
                .iter()
                .find(|logo| logo.get("iso_639_1").and_then(Value::as_str) == Some("en"))
        })
        .or_else(|| logos.first())?;
    let path = pick.get("file_path")?.as_str()?;
    Some(format!("https://image.tmdb.org/t/p/w500{path}"))
}

async fn resolve_tmdb_id(
    client: &Client,
    api_key: &str,
    kind: &str,
    tmdb: Option<u64>,
    imdb: Option<&str>,
) -> Option<u64> {
    if tmdb.is_some() {
        return tmdb;
    }
    let url = format!(
        "https://api.themoviedb.org/3/find/{}?api_key={api_key}&external_source=imdb_id",
        imdb?
    );
    let found = fetch_json(client, &url).await.ok()?;
    found
        .get(format!("{kind}_results"))?
        .as_array()?
        .first()?
        .get("id")?
        .as_u64()
}

async fn certification(
    client: &Client,
    api_key: &str,
    country: &str,
    key: &str,
    series: bool,
    tmdb: Option<u64>,
    imdb: Option<&str>,
) -> Option<Value> {
    let kind = if series { "tv" } else { "movie" };
    let id = resolve_tmdb_id(client, api_key, kind, tmdb, imdb).await?;
    let endpoint = if series {
        "content_ratings"
    } else {
        "release_dates"
    };
    let url = format!("https://api.themoviedb.org/3/{kind}/{id}/{endpoint}?api_key={api_key}");
    let body = fetch_json(client, &url).await.ok()?;
    let entry = body
        .get("results")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("iso_3166_1").and_then(Value::as_str) == Some(country))?;
    let rating = if series {
        entry.get("rating")?.as_str()?
    } else {
        let releases = entry.get("release_dates")?.as_array()?;
        let rated = |release: &&Value| {
            release
                .get("certification")
                .and_then(Value::as_str)
                .is_some_and(|value| !value.is_empty())
        };
        releases
            .iter()
            .filter(rated)
            .find(|release| release.get("type").and_then(Value::as_i64) == Some(3))
            .or_else(|| releases.iter().find(rated))?
            .get("certification")?
            .as_str()?
    };
    (!rating.is_empty()).then(|| json!({"key": key, "certification": rating}))
}

async fn cinema_release(
    client: &Client,
    api_key: &str,
    key: &str,
    tmdb: Option<u64>,
    imdb: Option<&str>,
    today: i64,
) -> Option<Value> {
    let id = resolve_tmdb_id(client, api_key, "movie", tmdb, imdb).await?;
    let url = format!("https://api.themoviedb.org/3/movie/{id}/release_dates?api_key={api_key}");
    let body = fetch_json(client, &url).await.ok()?;
    fluxa_core::poster_release::in_cinemas(&body, today).then(|| json!({"key": key}))
}

async fn textless_art(
    client: &Client,
    api_key: &str,
    language: &str,
    key: &str,
    series: bool,
    tmdb: Option<u64>,
    imdb: Option<&str>,
) -> Option<Value> {
    let kind = if series { "tv" } else { "movie" };
    let id = resolve_tmdb_id(client, api_key, kind, tmdb, imdb).await?;
    let url = format!(
        "https://api.themoviedb.org/3/{kind}/{id}/images?api_key={api_key}&include_image_language={language},en,null"
    );
    let images = fetch_json(client, &url).await.ok()?;
    let rank = |image: &Value| {
        image
            .get("vote_average")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
    };
    let poster = images
        .get("posters")?
        .as_array()?
        .iter()
        .filter(|poster| poster.get("iso_639_1").is_none_or(Value::is_null))
        .max_by(|a, b| rank(a).total_cmp(&rank(b)))?
        .get("file_path")?
        .as_str()?;
    let logos = images.get("logos").and_then(Value::as_array);
    let logo = logos.and_then(|logos| {
        let by = |code: &str| {
            logos
                .iter()
                .filter(|logo| logo.get("iso_639_1").and_then(Value::as_str) == Some(code))
                .max_by(|a, b| rank(a).total_cmp(&rank(b)))
        };
        by(language).or_else(|| by("en")).or_else(|| logos.first())
    });
    Some(json!({
        "key": key,
        "poster": format!("https://image.tmdb.org/t/p/w500{poster}"),
        "logo": logo
            .and_then(|logo| logo.get("file_path")?.as_str())
            .map(|path| format!("https://image.tmdb.org/t/p/w500{path}")),
    }))
}

async fn tmdb_with_logos(
    client: &Client,
    mut metas: Vec<Value>,
    api_key: &str,
    language: &str,
) -> Vec<Value> {
    let logos = futures::future::join_all(metas.iter().map(|meta| async move {
        let id = meta.get("id")?.as_str()?.strip_prefix("tmdb:")?;
        tmdb_logo(client, meta.get("type")?.as_str()?, id, api_key, language).await
    }))
    .await;
    for (meta, logo) in metas.iter_mut().zip(logos) {
        if let (Some(meta), Some(logo)) = (meta.as_object_mut(), logo) {
            meta.insert("logo".to_owned(), Value::String(logo));
        }
    }
    metas
}

pub(super) async fn tmdb_trailers(
    client: &Client,
    item: &Value,
    api_key: &str,
    language: &str,
) -> Option<Value> {
    if api_key.trim().is_empty() {
        return None;
    }
    let request = |extra: Value| {
        let mut args = json!({
            "contentType": item.get("type"),
            "contentId": item.get("id"),
            "language": language,
            "apiKey": api_key,
            "endpoints": ["videos"],
        });
        if let (Some(args), Some(extra)) = (args.as_object_mut(), extra.as_object()) {
            args.extend(extra.clone());
        }
        args
    };
    let mut plan = core_value("tmdbDetailRequestPlan", request(json!({})))?;
    if plan.get("urls").is_none() {
        let find_url = plan.get("findUrl")?.as_str()?.to_owned();
        let find = fetch_json(client, &find_url).await.ok()?;
        plan = core_value(
            "tmdbDetailRequestUrlsFromFind",
            request(json!({"find": find})),
        )?;
    }
    let url = plan.pointer("/urls/videos")?.as_str()?.to_owned();
    let videos = fetch_json(client, &url).await.ok()?;
    let results = videos
        .get("results")
        .filter(|value| value.as_array().is_some_and(|items| !items.is_empty()))?;
    core_value("tmdbBulkVideosToTrailers", results.clone())
}

static YOUTUBE_PROXY: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn set_youtube_proxy(base_url: &str) {
    let _ = YOUTUBE_PROXY.set(base_url.trim_end_matches('/').to_owned());
}

pub(super) async fn youtube_request(payload: &Value) -> Result<Value, String> {
    let url = payload
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing trailer request URL".to_owned())?;
    let client = Client::builder()
        .bundled_roots()
        .native_timeout(Duration::from_secs(15))
        .build()
        .map_err(|error| error.to_string())?;
    let headers = payload.get("headers").and_then(Value::as_object);
    let proxy = if cfg!(target_arch = "wasm32") {
        YOUTUBE_PROXY.get()
    } else {
        None
    };
    let target = match proxy {
        Some(base) => reqwest::Url::parse_with_params(
            &format!("{base}/proxy"),
            [
                ("url", url),
                (
                    "h",
                    &headers
                        .map(|headers| Value::Object(headers.clone()).to_string())
                        .unwrap_or_default(),
                ),
            ],
        )
        .map_err(|error| error.to_string())?
        .to_string(),
        None if cfg!(target_arch = "wasm32") => {
            return Err("youtube requests need a proxy in the browser".to_owned());
        }
        None => url.to_owned(),
    };
    let mut request = match payload.get("method").and_then(Value::as_str) {
        Some("POST") => client.post(target),
        _ => client.get(target),
    };
    if proxy.is_none() {
        for (name, value) in headers.into_iter().flatten() {
            if let Some(value) = value.as_str() {
                request = request.header(name.as_str(), value);
            }
        }
    }
    if let Some(body) = payload.get("body").filter(|body| !body.is_null()) {
        request = request
            .header("Content-Type", "application/json")
            .body(body.to_string());
    }
    let response = request.send().await.map_err(|error| error.to_string())?;
    let status = response.status().as_u16();
    let body = response.text().await.map_err(|error| error.to_string())?;
    Ok(json!({"statusCode": status, "body": body}))
}

fn request_json(url: String, done: impl FnOnce(Option<Value>) + Send + 'static) {
    let task = async move {
        let response = async {
            Client::builder()
                .bundled_roots()
                .native_timeout(Duration::from_secs(10))
                .build()?
                .get(&url)
                .header("User-Agent", "Fluxa")
                .send()
                .await?
                .error_for_status()?
                .json::<Value>()
                .await
        }
        .await;
        done(response.ok());
    };
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(task);
    #[cfg(not(target_arch = "wasm32"))]
    super::runtime().spawn(task);
}
