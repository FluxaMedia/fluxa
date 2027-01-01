use super::streams::now_ms;
use super::*;
use fluxa_aggmeta::age::AgeGate;
use fluxa_aggmeta::art::ArtPolicy;
use fluxa_aggmeta::idtables::{AnimeIdTable, Resolver};
use fluxa_aggmeta::service::{
    FetchError, Fetcher, HttpRequest, HttpResponse, KvCache, MetaConfig, MetaService,
};
use fluxa_aggmeta::types::{ContentType, Meta, Provider};
use fluxa_core::stream_pipeline;
use fluxa_streamkit::types::RequestContext;
use std::io::Read;

pub(super) struct ClientFetcher(pub(super) Client);

const ANIDB_GAP: Duration = Duration::from_secs(2);
const DEBRID_POLLS: usize = 36;

static ANIDB_NEXT: std::sync::Mutex<Option<web_time::Instant>> = std::sync::Mutex::new(None);

async fn anidb_turn() {
    let wait = {
        let mut next = ANIDB_NEXT.lock().unwrap_or_else(|e| e.into_inner());
        let now = web_time::Instant::now();
        let slot = next.filter(|at| *at > now).unwrap_or(now);
        *next = Some(slot + ANIDB_GAP);
        slot - now
    };
    if !wait.is_zero() {
        sleep(wait).await;
    }
}

impl Fetcher for ClientFetcher {
    async fn fetch(&self, request: HttpRequest) -> Result<HttpResponse, FetchError> {
        if request.url.contains("api.anidb.net") {
            anidb_turn().await;
        }
        let builder = match request.post_body {
            Some(body) => self.0.post(&request.url).body(body),
            None => self.0.get(&request.url),
        };
        let builder = request
            .headers
            .iter()
            .fold(builder, |builder, (name, value)| {
                builder.header(name, value)
            });
        let response = builder
            .send()
            .await
            .map_err(|error| FetchError::Network(error.to_string()))?;
        let status = response.status().as_u16();
        let bytes = response
            .bytes()
            .await
            .map_err(|error| FetchError::Network(error.to_string()))?;
        let body = if bytes.starts_with(&[0x1f, 0x8b]) {
            let mut text = String::new();
            flate2::read::GzDecoder::new(&bytes[..])
                .read_to_string(&mut text)
                .map_err(|error| FetchError::Network(error.to_string()))?;
            text
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        Ok(HttpResponse { status, body })
    }
}

pub(super) struct StorageCache(Storage, String);

fn cache_key(epoch: &str, key: &str) -> String {
    if epoch.is_empty() || key.starts_with("anime") {
        format!("aggmeta_{key}")
    } else {
        format!("aggmeta_{epoch}_{key}")
    }
}

impl KvCache for StorageCache {
    async fn get(&self, key: &str) -> Option<String> {
        let stored = self.0.read_json(&cache_key(&self.1, key)).ok()??;
        let expires = stored.get("expires")?.as_u64()?;
        if u128::from(expires) < now_ms() {
            return None;
        }
        stored.get("value")?.as_str().map(ToOwned::to_owned)
    }

    async fn set(&self, key: &str, value: String, ttl: Duration) {
        let expires = now_ms() + ttl.as_millis();
        let _ = self.0.write_json(
            &cache_key(&self.1, key),
            &json!({"value": value, "expires": u64::try_from(expires).unwrap_or(u64::MAX)}),
        );
    }

    async fn delete(&self, key: &str) {
        let _ = self.0.write_json(&cache_key(&self.1, key), &Value::Null);
    }
}

const ANIME_LIST_URL: &str =
    "https://raw.githubusercontent.com/Fribb/anime-lists/master/anime-list-full.json";
const ANIME_LIST_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

const ANIME_XML_URL: &str =
    "https://raw.githubusercontent.com/Anime-Lists/anime-lists/master/anime-list.xml";

async fn episode_lists(
    client: &Client,
    cache: &StorageCache,
) -> Option<fluxa_aggmeta::anime_lists::AnimeLists> {
    let body = match cache.get("anime-xml").await {
        Some(body) => body,
        None => {
            let response = client.get(ANIME_XML_URL).send().await.ok()?;
            if !response.status().is_success() {
                return None;
            }
            let body = response.text().await.ok()?;
            cache.set("anime-xml", body.clone(), ANIME_LIST_TTL).await;
            body
        }
    };
    fluxa_aggmeta::anime_lists::AnimeLists::parse_xml(&body).ok()
}

async fn anime_resolver(client: &Client, cache: &StorageCache) -> Resolver {
    let body = match cache.get("anime-list").await {
        Some(body) => body,
        None => match client.get(ANIME_LIST_URL).send().await {
            Ok(response) if response.status().is_success() => {
                let Ok(body) = response.text().await else {
                    return Resolver::default();
                };
                cache.set("anime-list", body.clone(), ANIME_LIST_TTL).await;
                body
            }
            _ => return Resolver::default(),
        },
    };
    Resolver {
        anime: AnimeIdTable::from_fribb(&body).ok(),
        ..Resolver::default()
    }
}

impl EffectExecutor {
    pub(super) async fn anime_id_resolver(&self, client: &Client) -> Resolver {
        let epoch = self
            .stream_prefs()
            .get("metadatakitCacheEpoch")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let cache = StorageCache(self.storage.clone(), epoch);
        let mut resolver = anime_resolver(client, &cache).await;
        resolver.anime_lists = episode_lists(client, &cache).await;
        resolver
    }

    pub(super) fn stream_prefs(&self) -> Value {
        self.current_profile_id()
            .ok()
            .flatten()
            .and_then(|id| self.profile_prefs(&id).ok().flatten())
            .unwrap_or(Value::Null)
    }

    async fn meta_service(
        &self,
        prefs: &Value,
    ) -> Option<MetaService<ClientFetcher, StorageCache>> {
        let api_key = prefs.get("tmdbApiKey")?.as_str()?.trim();
        if api_key.is_empty() {
            return None;
        }
        let client = Client::builder()
            .bundled_roots()
            .user_agent("Fluxa/1.0")
            .native_timeout(Duration::from_secs(15))
            .build()
            .ok()?;
        let text = |key: &str| {
            prefs
                .get(key)
                .and_then(Value::as_str)
                .map(|value| value.trim().to_owned())
                .unwrap_or_default()
        };
        let cap = prefs
            .get("metadatakitAgeRating")
            .and_then(Value::as_str)
            .filter(|cap| !cap.is_empty() && *cap != "none")
            .map(str::to_owned);
        let language = prefs
            .get("metadatakitLanguage")
            .and_then(Value::as_str)
            .filter(|language| !language.is_empty())
            .unwrap_or("en-US")
            .to_owned();
        let config = MetaConfig {
            tmdb_api_key: api_key.to_owned(),
            language: language.clone(),
            age_gate: AgeGate {
                cap,
                allow_unrated: true,
            },
            tvdb_api_key: text("tvdbApiKey"),
            anidb_client: text("anidbClient"),
            gemini_api_key: text("geminiApiKey"),
            anilist_token: text("anilistToken"),
            trakt_client_id: super::providers::client_id("trakt").to_owned(),
            simkl_token: text("simklAccessToken"),
            simkl_client_id: super::providers::client_id("simkl").to_owned(),
            cache_hours: match text("metadatakitCacheLength").as_str() {
                "short" => Some(6),
                "long" => Some(7 * 24),
                _ => None,
            },
            tvdb_search: [
                (ContentType::Movie, "metadatakitMovieSearch"),
                (ContentType::Series, "metadatakitSeriesSearch"),
            ]
            .into_iter()
            .filter(|(_, key)| text(key) == "tvdb")
            .map(|(kind, _)| kind)
            .collect(),
            mdblist_api_key: text("mdblistApiKey"),
            ai_search: prefs
                .get("metadatakitAiSearch")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            people_search: prefs
                .get("metadatakitPeopleSearch")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            catalogs: fluxa_aggmeta::tmdb_catalog::from_prefs(prefs),
            hide_rules: fluxa_aggmeta::tmdb_catalog::hide_rules(&text("metadatakitCatalogRules")),
            fanart_api_key: text("fanartApiKey"),
            episode_order: Some(text("metadatakitEpisodeOrder"))
                .filter(|order| !order.is_empty())
                .unwrap_or_else(|| "official".to_owned()),
            season_numbering: fluxa_aggmeta::numbering::SeasonNumbering::parse(&text(
                "metadatakitSeasonNumbering",
            )),
            fanart_first: text("metadatakitArtSource") != "provider",
            anime_renumber: prefs
                .get("metadatakitAnimeRenumber")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            rpdb_api_key: text("rpdbApiKey"),
            art: ArtPolicy {
                user_language: language.clone(),
                english_art_only: prefs
                    .get("metadatakitEnglishArt")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                ..ArtPolicy::default()
            },
            jikan_url: Some(text("metadatakitJikanUrl"))
                .filter(|url| !url.is_empty())
                .unwrap_or_else(|| fluxa_aggmeta::providers::jikan::DEFAULT_BASE.to_owned()),
            providers: [
                (ContentType::Movie, "metadatakitMovieProvider"),
                (ContentType::Series, "metadatakitSeriesProvider"),
                (ContentType::Anime, "metadatakitAnimeProvider"),
            ]
            .into_iter()
            .filter_map(|(kind, key)| Some((kind, Provider::parse(&text(key))?)))
            .collect(),
            ..MetaConfig::default()
        };
        let epoch = prefs
            .get("metadatakitCacheEpoch")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let cache = StorageCache(self.storage.clone(), epoch);
        let renumber = prefs
            .get("metadatakitAnimeRenumber")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut resolver = if prefs
            .get("metadatakitAnimeMapping")
            .and_then(Value::as_bool)
            .unwrap_or(true)
        {
            anime_resolver(&client, &cache).await
        } else {
            Resolver::default()
        };
        if renumber {
            resolver.anime_lists = episode_lists(&client, &cache).await;
        }
        Some(MetaService::new(
            ClientFetcher(client),
            cache,
            config,
            resolver,
        ))
    }

    pub(super) async fn aggregated_meta(
        &self,
        prefs: &Value,
        kind: &str,
        id: &str,
    ) -> Option<Meta> {
        let service = self.meta_service(prefs).await?;
        let content = if matches!(kind, "series" | "tv" | "show" | "anime") {
            ContentType::Series
        } else {
            ContentType::Movie
        };
        let prefixed = ["tmdb", "tvdb", "kitsu", "mal", "anilist", "anidb"];
        let mut parts = id.split(':');
        let head = parts.next().unwrap_or(id);
        let base = match (prefixed.contains(&head), parts.next()) {
            (true, Some(number)) => format!("{head}:{number}"),
            _ => head.to_owned(),
        };
        service
            .meta(content, &base, jiff::Timestamp::now())
            .await
            .ok()
            .map(|outcome| outcome.meta)
    }

    pub(super) async fn aggregated_search(
        &self,
        prefs: &Value,
        kind: &str,
        id: &str,
        query: &str,
        skip: usize,
    ) -> Option<fluxa_aggmeta::types::CatalogPage> {
        let service = self.meta_service(prefs).await?;
        let content = if kind == "series" {
            ContentType::Series
        } else {
            ContentType::Movie
        };
        service
            .search(
                id == fluxa_aggmeta::tmdb_catalog::ANIME_SEARCH_ID,
                content,
                query,
                skip,
                fluxa_aggmeta::tmdb_catalog::PAGE_SIZE,
            )
            .await
            .ok()
    }

    pub(super) async fn aggregated_catalog(
        &self,
        prefs: &Value,
        kind: &str,
        id: &str,
        skip: usize,
    ) -> Option<fluxa_aggmeta::types::CatalogPage> {
        let service = self.meta_service(prefs).await?;
        let content = if kind == "series" {
            ContentType::Series
        } else {
            ContentType::Movie
        };
        service
            .catalog(content, id, skip, fluxa_aggmeta::tmdb_catalog::PAGE_SIZE)
            .await
            .ok()
    }

    pub(super) async fn stream_context(&self, prefs: &Value, request: &Value) -> RequestContext {
        let kind = request
            .get("contentType")
            .and_then(Value::as_str)
            .unwrap_or("movie");
        let id = request
            .get("requestIds")
            .and_then(Value::as_array)
            .and_then(|ids| ids.first())
            .and_then(Value::as_str)
            .unwrap_or_default();
        let detail = request
            .get("detail")
            .filter(|detail| detail.is_object())
            .and_then(|detail| serde_json::from_value::<Meta>(detail.clone()).ok())
            .filter(|meta| !meta.name.trim().is_empty());
        let lacks_origin = detail
            .as_ref()
            .is_none_or(|meta| meta.original_language.is_none());
        let kit = match lacks_origin && stream_pipeline::metadatakit_enabled(prefs) {
            true => self.aggregated_meta(prefs, kind, id).await,
            false => None,
        };
        let meta = match (detail, kit) {
            (Some(mut detail), Some(kit)) => {
                detail.original_language = kit.original_language;
                detail.original_name = kit.original_name;
                Some(detail)
            }
            (detail, kit) => detail.or(kit),
        };
        stream_pipeline::request_context(kind, id, meta.as_ref())
    }

    pub(super) async fn debrid_precache(&self, streams: &[Value]) {
        let prefs = self.stream_prefs();
        let text = |key: &str| prefs.get(key).and_then(Value::as_str).unwrap_or("").trim();
        let enabled = prefs
            .get("debridPrecacheNext")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let (provider, key) = (text("debridProvider"), text("debridApiKey"));
        if !enabled || key.is_empty() || !fluxa_core::debrid::PROVIDERS.contains(&provider) {
            return;
        }
        let Some(target) = streams.iter().find_map(|stream| {
            let url = stream.get("url").and_then(Value::as_str).unwrap_or("");
            fluxa_core::debrid::hash_of(stream)?;
            fluxa_core::debrid::target_from(url, stream)
        }) else {
            return;
        };
        let Ok(client) = Client::builder()
            .bundled_roots()
            .user_agent("Fluxa/1.0")
            .native_timeout(Duration::from_secs(30))
            .build()
        else {
            return;
        };
        let _ = fluxa_core::debrid::resolve(&ClientFetcher(client), provider, key, &target).await;
    }

    pub(super) async fn debrid_link(&self, payload: &Value) -> Option<Value> {
        let stream = payload.get("stream")?;
        let url = payload.get("url").and_then(Value::as_str)?;
        if stream.get("url").and_then(Value::as_str) != Some(url) {
            return None;
        }
        let target = fluxa_core::debrid::target_of_link(stream)?;
        let prefs = self.stream_prefs();
        let text = |key: &str| prefs.get(key).and_then(Value::as_str).unwrap_or("").trim();
        let mut played = url.to_owned();
        if fluxa_core::debrid::resolves_link(&prefs, stream)
            && let Ok(client) = Client::builder()
                .bundled_roots()
                .user_agent("Fluxa/1.0")
                .native_timeout(Duration::from_secs(6))
                .build()
        {
            let (provider, key) = (text("debridProvider"), text("debridApiKey"));
            let fetcher = ClientFetcher(client);
            match fluxa_core::debrid::resolve(&fetcher, provider, key, &target).await {
                Ok(link) => {
                    crate::log!("the debrid service gave the link itself");
                    played = fluxa_core::debrid::proxied(
                        text("streamProxyUrl"),
                        text("streamProxyPassword"),
                        &link,
                    );
                }
                Err(fluxa_core::debrid::DebridError::NotCached) => {
                    crate::log!("not at the debrid service, the add-on's link plays");
                }
                Err(_) => crate::log!("no link from the debrid service, the add-on's link plays"),
            }
        }
        Some(json!({"url": played, "stream": stream}))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn source_files(
        &self,
        stream: &Value,
    ) -> Option<(String, Vec<fluxa_core::source_files::SourceFile>)> {
        let prefs = self.stream_prefs();
        let key = prefs
            .get("debridApiKey")
            .and_then(Value::as_str)?
            .trim()
            .to_owned();
        let client = Client::builder()
            .bundled_roots()
            .user_agent("Fluxa/1.0")
            .native_timeout(Duration::from_secs(10))
            .build()
            .ok()?;
        let (hash, files) = super::runtime()
            .block_on(fluxa_core::debrid::files(
                &ClientFetcher(client),
                &key,
                stream,
            ))
            .ok()?;
        Some((hash, fluxa_core::source_files::arrange(files)))
    }

    pub(super) async fn debrid_playback(&self, payload: &Value) -> Option<Result<Value, String>> {
        let prefs = self.stream_prefs();
        let text = |key: &str| prefs.get(key).and_then(Value::as_str).unwrap_or("").trim();
        let (provider, key) = (text("debridProvider"), text("debridApiKey"));
        if key.is_empty() || !fluxa_core::debrid::PROVIDERS.contains(&provider) {
            return None;
        }
        let stream = payload.get("stream")?;
        let url = payload.get("url").and_then(Value::as_str).unwrap_or("");
        let target = fluxa_core::debrid::target_from(url, stream)?;
        let client = Client::builder()
            .bundled_roots()
            .user_agent("Fluxa/1.0")
            .native_timeout(Duration::from_secs(30))
            .build()
            .ok()?;
        let fetcher = ClientFetcher(client);
        let wait = provider == "torbox"
            && prefs
                .get("debridWaitForUncached")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let mut resolved = fluxa_core::debrid::resolve(&fetcher, provider, key, &target).await;
        for _ in 0..DEBRID_POLLS {
            if !wait || resolved != Err(fluxa_core::debrid::DebridError::NotCached) {
                break;
            }
            sleep(Duration::from_secs(5)).await;
            resolved = fluxa_core::debrid::resolve(&fetcher, provider, key, &target).await;
        }
        Some(match resolved {
            Ok(link) => {
                let link = fluxa_core::debrid::proxied(
                    text("streamProxyUrl"),
                    text("streamProxyPassword"),
                    &link,
                );
                Ok(json!({"url": link, "stream": stream}))
            }
            Err(fluxa_core::debrid::DebridError::NotCached) => Err("debrid_not_cached".to_owned()),
            Err(fluxa_core::debrid::DebridError::Provider(error)) => Err(error),
        })
    }

    pub(super) fn run_stream_kit(
        &self,
        context: &RequestContext,
        parts: Vec<Vec<Value>>,
    ) -> stream_pipeline::Outcome {
        let prefs = self.stream_prefs();
        let parsed = parts
            .into_iter()
            .flat_map(|streams| {
                let addon = streams
                    .first()
                    .and_then(|stream| stream.get("addonName")?.as_str())
                    .unwrap_or("Addon")
                    .to_owned();
                stream_pipeline::parse_values(streams, &addon)
            })
            .collect();
        stream_pipeline::run(&prefs, context, parsed)
    }
}
