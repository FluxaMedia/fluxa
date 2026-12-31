use crate::storage::{Storage, sanitize_key};
use fluxa_core::player::stream_policy::P2P_DISABLED;
use fluxa_core::preferences::transfers::WIFI_ONLY_BLOCKED;
use reqwest::{Client, ClientBuilder};
use serde_json::{Value, json};
use std::sync::OnceLock;
use std::sync::mpsc::Sender;
use std::time::Duration;

pub(crate) mod account;
mod addons;
mod catalog;
mod cw_tmdb;
#[cfg(not(target_arch = "wasm32"))]
mod downloads;
mod enrich;
mod fluxa_account;
mod home;
mod http;
mod http_cache;
mod kits;
mod library;
mod mediaserver;
mod notices;
mod nuvio_settings;
mod pipeline;
mod plugin_repos;
#[cfg(not(target_arch = "wasm32"))]
mod plugins;
mod providers;
mod skin_script;
pub use skin_script::{ScriptRequest, SkinHost, SkinOutcome, run_skin_script};
mod streams;
mod tmdb;
mod torrent;
mod trickplay;
mod watch_together;
mod welcome;

pub use account::follows_primary;
use account::*;
use addons::*;
use catalog::*;
#[cfg(not(target_arch = "wasm32"))]
pub use downloads::free_bytes;
pub use mediaserver::{media_servers, remove_media_server};
pub use nuvio_settings::NuvioSettingsPull;
#[cfg(not(target_arch = "wasm32"))]
pub use plugins::cached_stream_headers;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use plugins::stream_request_headers;
pub use providers::{set_simkl_rewatch_intent, simkl_plan_lacks_rewatch};
pub use tmdb::set_youtube_proxy;
use tmdb::*;
pub use torrent::set_network_metered;
use torrent::*;
pub(crate) use watch_together::{sleep, spawn};
pub use welcome::OFFLINE as NUVIO_OFFLINE;

trait NativeTimeout {
    fn native_timeout(self, timeout: Duration) -> Self;
}

impl NativeTimeout for ClientBuilder {
    #[cfg(not(target_arch = "wasm32"))]
    fn native_timeout(self, timeout: Duration) -> Self {
        self.timeout(timeout)
    }

    #[cfg(target_arch = "wasm32")]
    fn native_timeout(self, _timeout: Duration) -> Self {
        self
    }
}

pub(crate) trait BundledRoots {
    fn bundled_roots(self) -> Self;
}

impl BundledRoots for ClientBuilder {
    #[cfg(not(target_arch = "wasm32"))]
    fn bundled_roots(self) -> Self {
        let extra = std::env::var_os("SSL_CERT_FILE")
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|pem| reqwest::Certificate::from_pem_bundle(&pem).ok())
            .unwrap_or_default();
        self.tls_certs_only(
            webpki_root_certs::TLS_SERVER_ROOT_CERTS
                .iter()
                .filter_map(|der| reqwest::Certificate::from_der(der).ok())
                .chain(extra),
        )
    }

    #[cfg(target_arch = "wasm32")]
    fn bundled_roots(self) -> Self {
        self
    }
}

fn unix_seconds() -> i64 {
    jiff::Timestamp::now().as_second()
}

#[derive(Clone)]
pub struct EffectExecutor {
    storage: Storage,
    profile_id: Option<std::sync::Arc<str>>,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    feed: std::sync::Arc<std::sync::Mutex<streams::StreamFeed>>,
    prefetched: std::sync::Arc<std::sync::Mutex<streams::PrefetchCache>>,
    metas: std::sync::Arc<std::sync::Mutex<addons::MetaCache>>,
    tmdb_responses: std::sync::Arc<std::sync::Mutex<addons::MetaCache>>,
    watch: std::sync::Arc<watch_together::WatchTogether>,
    recent_library: std::sync::Arc<library::RecentLibrary>,
    unsaved_settings: std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>,
    #[cfg(not(target_arch = "wasm32"))]
    downloads: std::sync::Arc<downloads::Downloads>,
}

pub use streams::FeedSnapshot;
pub use watch_together::ActionSink;

pub struct EffectCompletion {
    pub effect_id: String,
    pub effect_type: String,
    pub status: &'static str,
    pub value: Value,
    pub error: Value,
}

impl EffectExecutor {
    pub fn new(storage: Storage) -> Self {
        let _ = TORRENT_CACHE_DIR.set(storage.dir().join("torrent-cache"));
        Self {
            storage,
            profile_id: None,
            cancelled: Default::default(),
            feed: Default::default(),
            prefetched: Default::default(),
            metas: Default::default(),
            tmdb_responses: Default::default(),
            watch: Default::default(),
            recent_library: Default::default(),
            unsaved_settings: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            downloads: Default::default(),
        }
    }

    pub fn bound_to(storage: Storage, profile_id: &str) -> Self {
        let mut executor = Self::new(storage);
        executor.profile_id = Some(profile_id.into());
        executor
    }

    pub fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn current_profile_id(&self) -> Result<Option<String>, String> {
        if let Some(id) = &self.profile_id {
            return Ok(Some(id.to_string()));
        }
        Ok(self
            .storage
            .read_json("active_profile_id")?
            .and_then(|value| value.as_str().map(ToOwned::to_owned))
            .filter(|value| !value.is_empty()))
    }

    pub(crate) fn profile_prefs(&self, profile_id: &str) -> Result<Option<Value>, String> {
        self.storage.read_json(&Storage::prefs_key(profile_id))
    }

    fn queue_setting(&self, payload: &Value) -> Result<(), String> {
        let key = payload
            .get("key")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "settings write is missing key".to_owned())?;
        let value = payload.get("value").cloned().unwrap_or(Value::Null);
        self.unsaved_settings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push((key.to_owned(), value));
        Ok(())
    }

    fn save_settings(&self, profile_id: &str) -> Result<Value, String> {
        let mut unsaved = self
            .unsaved_settings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut settings = self
            .profile_prefs(profile_id)?
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        if unsaved.is_empty() {
            return Ok(settings);
        }
        for (key, value) in unsaved.iter() {
            settings[key.as_str()] = value.clone();
        }
        self.storage
            .write_json(&Storage::prefs_key(profile_id), &settings)?;
        unsaved.clear();
        Ok(settings)
    }

    pub fn spawn(&self, mut effect: Value, sender: Sender<EffectCompletion>) {
        if effect["type"] == "writeSettings" && self.queue_setting(&effect["payload"]).is_ok() {
            effect["payload"]["queued"] = json!(true);
        }
        let executor = self.clone();
        let task = async move {
            let effect_id = effect
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let effect_type = effect
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if executor
                .cancelled
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                return;
            }
            crate::log!("[effect] {effect_type} {effect_id} started");
            let watch = crate::Stopwatch::start();
            let result = executor.execute(&effect).await;
            match &result {
                Ok(_) => crate::log!("[effect] {effect_type} {effect_id} ok in {}ms", watch.ms()),
                Err(message) => crate::log!(
                    "[effect] {effect_type} {effect_id} failed in {}ms: {message}",
                    watch.ms()
                ),
            }
            let completion = match result {
                Ok(value) => EffectCompletion {
                    effect_id,
                    effect_type,
                    status: "ok",
                    value,
                    error: Value::Null,
                },
                Err(message) => EffectCompletion {
                    effect_id,
                    effect_type,
                    status: "error",
                    value: Value::Null,
                    error: effect_error(message),
                },
            };
            let _ = sender.send(completion);
        };
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(task);
        #[cfg(not(target_arch = "wasm32"))]
        runtime().spawn(task);
    }

    async fn execute(&self, effect: &Value) -> Result<Value, String> {
        let effect_type = effect
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| "effect is missing type".to_owned())?;
        let payload = effect.get("payload").cloned().unwrap_or_else(|| json!({}));
        let effect_kind = fluxa_core::runtime::EffectKind::from_str(effect_type)
            .ok_or_else(|| "Something went wrong. Please try again.".to_owned())?;
        match effect_kind {
            fluxa_core::runtime::EffectKind::ReadHomeBootstrap => {
                self.read_home_bootstrap(&payload).await
            }
            fluxa_core::runtime::EffectKind::FetchHomeFeed => self.fetch_home_feed(&payload).await,
            fluxa_core::runtime::EffectKind::FetchHomeHeroRatings => {
                self.fetch_home_hero_ratings(&payload).await
            }
            fluxa_core::runtime::EffectKind::WriteHomeCache => {
                self.write_home_cache(&payload).await
            }
            fluxa_core::runtime::EffectKind::RefreshContinueWatching => {
                self.refresh_continue_watching(&payload).await
            }
            fluxa_core::runtime::EffectKind::ReadLibraryState => {
                self.read_library_state(&payload).await
            }
            fluxa_core::runtime::EffectKind::WriteLibraryCommand => {
                self.write_library_command(&payload).await
            }
            fluxa_core::runtime::EffectKind::RunAuthFlow => self.run_auth_flow(&payload).await,
            fluxa_core::runtime::EffectKind::ExchangeAuthCode => {
                self.exchange_auth_code(&payload).await
            }
            fluxa_core::runtime::EffectKind::RefreshAuthToken => {
                self.refresh_auth_token(&payload).await
            }
            fluxa_core::runtime::EffectKind::SyncWatchedState => {
                self.sync_watched_state(&payload).await
            }
            fluxa_core::runtime::EffectKind::EnqueueTraktScrobble => self.scrobble(&payload).await,
            fluxa_core::runtime::EffectKind::ReadPlaybackProgress => {
                self.read_playback_progress(&payload).await
            }
            fluxa_core::runtime::EffectKind::ReadDetailLocalState => {
                self.read_detail_local_state(&payload).await
            }
            fluxa_core::runtime::EffectKind::ReadDiscoverCatalogFilters => {
                self.read_discover_catalog_filters(&payload).await
            }
            fluxa_core::runtime::EffectKind::RunDiscover => self.run_discover(&payload).await,
            fluxa_core::runtime::EffectKind::RunSearch => self.run_search(&payload).await,
            fluxa_core::runtime::EffectKind::FetchCatalogPage => {
                self.fetch_catalog_page(&payload).await
            }
            fluxa_core::runtime::EffectKind::FetchDiscoverPage => {
                self.fetch_discover_page(&payload).await
            }
            fluxa_core::runtime::EffectKind::FetchAddonManifest => {
                self.fetch_addon_manifest(&payload).await
            }
            fluxa_core::runtime::EffectKind::FetchPluginManifest => {
                self.fetch_plugin_manifest(&payload).await
            }
            fluxa_core::runtime::EffectKind::FetchAddonResource => {
                self.fetch_addon_resource(&payload).await
            }
            fluxa_core::runtime::EffectKind::EmitAddonEvent => {
                self.emit_addon_event(&payload).await
            }
            fluxa_core::runtime::EffectKind::RefreshInstalledAddons => {
                self.read_installed_addons(&payload, true).await
            }
            fluxa_core::runtime::EffectKind::FetchSubtitles => {
                let stream = payload.get("stream").cloned().unwrap_or_else(|| json!({}));
                core_value("streamSubtitlesResult", stream)
                    .ok_or_else(|| "Something went wrong. Please try again.".to_owned())
            }
            fluxa_core::runtime::EffectKind::FetchMetaDetail => {
                Ok(json!({"meta": self.enriched_meta_detail(&payload).await?}))
            }
            fluxa_core::runtime::EffectKind::FetchDetailRatings => {
                let profile = payload.get("profile").cloned().unwrap_or(Value::Null);
                let content_type = payload["contentType"].as_str().unwrap_or_default();
                let id = payload["id"].as_str().unwrap_or_default();
                Ok(self.fetch_mdblist_ratings(&profile, content_type, id).await)
            }
            fluxa_core::runtime::EffectKind::FetchMetaTrailers => {
                self.fetch_meta_trailers(&payload).await
            }
            fluxa_core::runtime::EffectKind::FetchMetaDetailLookup => {
                self.fetch_meta_detail(&payload).await
            }
            fluxa_core::runtime::EffectKind::FetchCharacters => {
                self.fetch_characters(&payload).await
            }
            fluxa_core::runtime::EffectKind::FetchDetailSecondary => {
                self.fetch_detail_secondary(&payload).await
            }
            fluxa_core::runtime::EffectKind::FetchDetailStreams => {
                self.fetch_detail_streams(&payload).await
            }
            fluxa_core::runtime::EffectKind::PrepareDirectPlayback => {
                self.prepare_direct_playback(&payload).await
            }
            fluxa_core::runtime::EffectKind::LoadStreams => self.load_streams(&payload).await,
            fluxa_core::runtime::EffectKind::PrefetchNextEpisodeStreams => {
                self.prefetch_next_episode_streams(&payload).await
            }
            fluxa_core::runtime::EffectKind::StartTorrentStream => {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(nzb) = payload
                    .get("url")
                    .and_then(Value::as_str)
                    .and_then(|url| url.strip_prefix("nzb:"))
                {
                    return self.start_usenet_stream(nzb, &payload).await;
                }
                if let Some(link) = self.debrid_link(&payload).await {
                    let _ = self.stop_torrent();
                    return Ok(link);
                }
                crate::usenet::stop();
                match self.debrid_playback(&payload).await {
                    Some(result) => result,
                    None => self.start_torrent_stream(&payload),
                }
            }
            fluxa_core::runtime::EffectKind::StopTorrent => self.stop_torrent(),
            #[cfg(not(target_arch = "wasm32"))]
            fluxa_core::runtime::EffectKind::EnqueueOfflineDownload => {
                self.start_offline_download(&payload)
            }
            #[cfg(not(target_arch = "wasm32"))]
            fluxa_core::runtime::EffectKind::ControlOfflineDownload => {
                self.control_offline_download(&payload)
            }
            #[cfg(not(target_arch = "wasm32"))]
            fluxa_core::runtime::EffectKind::ReadDownloadStorage => {
                self.read_download_storage(&payload)
            }
            fluxa_core::runtime::EffectKind::ReadCalendarMonth => {
                self.read_calendar_month(&payload).await
            }
            fluxa_core::runtime::EffectKind::NotifyDownload => self.notify_download(&payload),
            fluxa_core::runtime::EffectKind::NotifyReleasedEpisodes => {
                self.refresh_release_notices().await;
                Ok(Value::Null)
            }
            fluxa_core::runtime::EffectKind::WriteSettings => self.write_settings(&payload).await,
            fluxa_core::runtime::EffectKind::ClearPlaybackProgress => {
                self.clear_playback_progress(&payload).await
            }
            fluxa_core::runtime::EffectKind::WritePlaybackProgress => {
                self.write_playback_progress(&payload).await
            }
            fluxa_core::runtime::EffectKind::FetchYoutubeTrailerWatchConfig
            | fluxa_core::runtime::EffectKind::FetchYoutubeTrailerPlayer
            | fluxa_core::runtime::EffectKind::FetchYoutubeTrailerPlayerScript => {
                youtube_request(&payload).await
            }
            fluxa_core::runtime::EffectKind::WatchTogetherRoom => self.watch_room(&payload).await,
            fluxa_core::runtime::EffectKind::WatchTogetherBroadcast => {
                self.watch_broadcast(&payload)
            }
            fluxa_core::runtime::EffectKind::WatchTogetherCommand => self.watch_command(&payload),
            _ => Err(format!(
                "effect {effect_type} has no native implementation yet"
            )),
        }
    }

    fn usenet_config(&self) -> crate::usenet::Config {
        let profile = self
            .storage
            .read_json("active_profile_id")
            .ok()
            .flatten()
            .and_then(|value| value.as_str().map(ToOwned::to_owned))
            .unwrap_or_else(|| "guest".to_owned());
        crate::usenet::load(&self.storage, &profile)
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn start_usenet_stream(&self, nzb: &str, payload: &Value) -> Result<Value, String> {
        let url = crate::usenet::start(self.usenet_config(), nzb).await?;
        Ok(json!({"url": url, "stream": payload.get("stream").cloned().unwrap_or(Value::Null)}))
    }

    async fn read_calendar_month(&self, payload: &Value) -> Result<Value, String> {
        let profile_id = payload
            .get("profileId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or("guest");
        let year = payload.get("year").and_then(Value::as_i64).unwrap_or(1970);
        let month = payload
            .get("month")
            .and_then(Value::as_i64)
            .unwrap_or(1)
            .clamp(1, 12);
        let month_prefix = format!("{year:04}-{month:02}");
        let library = self
            .storage
            .read_json(&Storage::library_key(profile_id))?
            .unwrap_or_else(|| json!({}));
        let mut planned_items = payload
            .get("plannedItems")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if let Some(items) = library
            .pointer(&format!("/calendarMonthItems/{month_prefix}"))
            .and_then(Value::as_array)
        {
            planned_items.extend(items.iter().cloned());
        }
        let library_items = [
            library.get("watchlist").and_then(Value::as_array),
            library.get("continueWatching").and_then(Value::as_array),
        ]
        .into_iter()
        .flatten()
        .flatten()
        .cloned()
        .collect::<Vec<_>>();
        let profile = payload.get("profile").cloned().unwrap_or(Value::Null);
        let external_items = if profile["integrationLibrarySource"] == "simkl" {
            self.simkl_calendar_items(profile_id, &profile, year, month)
                .await
        } else if profile["integrationLibrarySource"] == "nuvio" {
            self.nuvio_calendar_items(profile_id, &profile, year, month)
                .await
        } else if let Some(provider) = profile["integrationLibrarySource"]
            .as_str()
            .filter(|source| providers::has_capability(source, "calendar"))
        {
            self.provider_calendar_items(provider, &profile, year, month)
                .await
        } else {
            library
                .get("externalCalendarItems")
                .cloned()
                .unwrap_or_else(|| json!([]))
        };
        Ok(core_value(
            "desktopCalendarReadPlan",
            json!({
                "monthPrefix": month_prefix,
                "plannedItems": planned_items,
                "libraryItems": library_items,
                "externalItems": external_items,
            }),
        )
        .unwrap_or_else(|| json!({"items": [], "localItems": [], "externalItems": []})))
    }

    async fn write_settings(&self, payload: &Value) -> Result<Value, String> {
        let key = payload
            .get("key")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "settings write is missing key".to_owned())?;
        if payload["queued"] != true {
            self.queue_setting(payload)?;
        }
        let active_id = self
            .current_profile_id()?
            .unwrap_or_else(|| "guest".to_owned());
        let settings = self.save_settings(&active_id)?;
        if key == "libraryCollections" {
            self.push_nuvio_collections(&active_id, &settings["libraryCollections"])
                .await;
        }
        if key == "p2pEnabled" || key == "torrentWifiOnly" {
            self.apply_p2p_setting();
        }
        if key == "torrentSpeedPreset" || key == "torrentCachePreset" {
            self.apply_torrent_presets();
        }
        if key == "notificationsEnabled" {
            self.apply_notifications_setting()?;
        }
        Ok(settings)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn detached<T: Send + 'static>(
    task: impl std::future::Future<Output = T> + Send + 'static,
) -> std::sync::mpsc::Receiver<T> {
    let (sender, receiver) = std::sync::mpsc::channel();
    runtime().spawn(async move {
        let _ = sender.send(task.await);
    });
    receiver
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .thread_name("fluxa-effects")
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

#[cfg(target_arch = "wasm32")]
fn detached<T: 'static>(
    task: impl std::future::Future<Output = T> + 'static,
) -> std::sync::mpsc::Receiver<T> {
    let (sender, receiver) = std::sync::mpsc::channel();
    wasm_bindgen_futures::spawn_local(async move {
        let _ = sender.send(task.await);
    });
    receiver
}

async fn fetch_json(client: &Client, url: &str) -> Result<Value, String> {
    let parsed = reqwest::Url::parse(url).map_err(|error| error.to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!(
            "unsupported resource URL scheme: {}",
            parsed.scheme()
        ));
    }
    let response = client
        .get(parsed)
        .send()
        .await
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?;
    let body = response.text().await.map_err(|error| error.to_string())?;
    serde_json::from_str(&body).map_err(|error| error.to_string())
}

async fn fetch_text(
    storage: &Storage,
    client: &Client,
    url: &str,
) -> Result<(i32, Option<String>), String> {
    record_health(url, fetch_text_unrecorded(Some(storage), client, url).await)
}

async fn fetch_remote_text(client: &Client, url: &str) -> Result<(i32, Option<String>), String> {
    record_health(url, fetch_text_unrecorded(None, client, url).await)
}

fn record_health(
    url: &str,
    result: Result<(i32, Option<String>), String>,
) -> Result<(i32, Option<String>), String> {
    let failure = match &result {
        Err(error) => Some(error.clone()),
        Ok((status, _)) if *status >= 500 => Some(format!("HTTP {status}")),
        Ok(_) => None,
    };
    crate::addon_health::record(url, failure);
    result
}

async fn fetch_text_unrecorded(
    storage: Option<&Storage>,
    client: &Client,
    url: &str,
) -> Result<(i32, Option<String>), String> {
    let parsed = reqwest::Url::parse(url).map_err(|error| error.to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!(
            "unsupported resource URL scheme: {}",
            parsed.scheme()
        ));
    }
    if let Some(storage) = storage {
        if kits::is_kit_host(parsed.host_str()) {
            return Ok(kits::respond(storage, &parsed).await);
        }
        if parsed.host_str() == Some(mediaserver::HOST) {
            return Ok(mediaserver::respond(storage, &parsed).await);
        }
    }
    match http_cache::lookup(url) {
        http_cache::Lookup::Fresh(status, body) => return Ok((status, Some(body))),
        http_cache::Lookup::Stale(status, body) => {
            revalidate(client.clone(), url.to_owned());
            return Ok((status, Some(body)));
        }
        http_cache::Lookup::Miss => {}
    }
    match fetch_network(client, parsed, url).await {
        Ok((status, body)) if status < 500 => Ok((status, Some(body))),
        failed => match http_cache::stale_on_error(url) {
            Some((status, body)) => Ok((status, Some(body))),
            None => failed.map(|(status, body)| (status, Some(body))),
        },
    }
}

fn revalidate(client: Client, url: String) {
    let task = async move {
        if let Ok(parsed) = reqwest::Url::parse(&url) {
            let _ = fetch_network(&client, parsed, &url).await;
        }
        http_cache::refresh_done(&url);
    };
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(task);
    #[cfg(not(target_arch = "wasm32"))]
    runtime().spawn(task);
}

async fn fetch_network(
    client: &Client,
    parsed: reqwest::Url,
    url: &str,
) -> Result<(i32, String), String> {
    let label = crate::url_label(url);
    let watch = crate::Stopwatch::start();
    let response = client.get(parsed).send().await.map_err(|error| {
        let error = crate::addon_health::request_error(&error);
        crate::log!("[http] GET {label} failed in {}ms: {error}", watch.ms());
        error
    })?;
    let status = i32::from(response.status().as_u16());
    let directives = response
        .headers()
        .get(reqwest::header::CACHE_CONTROL)
        .and_then(|value| value.to_str().ok())
        .and_then(http_cache::parse);
    let body = response.text().await.map_err(|error| {
        crate::log!("[http] GET {label} body failed: {error}");
        error.to_string()
    })?;
    crate::log!(
        "[http] GET {label} -> {status}, {} bytes in {}ms",
        body.len(),
        watch.ms()
    );
    if let Some(directives) = directives {
        http_cache::store(url, directives, status, &body);
    }
    Ok((status, body))
}

fn url_without_query(url: &str) -> &str {
    url.split_once('?').map_or(url, |(base, _)| base)
}

pub fn core_value(method: &str, args: Value) -> Option<Value> {
    fluxa_core::ffi::call(method, &args)
        .map_err(|error| crate::report!("[fluxa-native] core method `{method}` failed: {error}"))
        .ok()
}

fn effect_error(message: String) -> Value {
    let usenet = message.starts_with("usenet_") && message != "usenet_superseded";
    let code = if usenet || message == P2P_DISABLED || message == WIFI_ONLY_BLOCKED {
        message.as_str()
    } else {
        "native_effect_error"
    };
    json!({"code": code, "message": message})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Storage;
    use std::path::PathBuf;

    fn temporary_directory() -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let counter = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "fluxa-native-effect-{}-{counter}",
            std::process::id()
        ))
    }

    #[test]
    fn cached_legacy_addons_are_normalized_before_discover_catalog_options() {
        let addons = normalize_addons(
            json!([{
                "transportUrl": "https://catalog.example/manifest.json",
                "id": "fixture.catalog",
                "name": "Fixture Catalog",
                "resources": ["catalog"],
                "types": ["movie"],
                "catalogs": [{"type": "movie", "id": "popular", "name": "Popular"}]
            }]),
            false,
        )
        .expect("normalize addons");

        let catalogs = core_value(
            "discoverCatalogOptions",
            json!({"addons": addons.to_string(), "selectedType": "movie"}),
        )
        .unwrap_or_else(|| panic!("Core should produce catalog options; normalized={addons:#}"));
        assert_eq!(catalogs.as_array().map_or(0, Vec::len), 1);
    }

    #[test]
    fn p2p_sources_are_refused_once_p2p_is_turned_off() {
        let directory = temporary_directory();
        let storage = Storage::open(directory.clone()).expect("open storage");
        storage
            .write_json(&Storage::prefs_key("guest"), &json!({"p2pEnabled": false}))
            .expect("write preferences");
        let executor = EffectExecutor::new(storage);
        let stream = json!({"infoHash": "0123456789abcdef0123456789abcdef01234567"});
        let effect = json!({
            "type": "startTorrentStream",
            "payload": {
                "stream": stream,
                "url": "stremio://torrent/0123456789abcdef0123456789abcdef01234567",
            }
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");
        assert_eq!(
            runtime.block_on(executor.execute(&effect)),
            Err(P2P_DISABLED.to_owned())
        );
        assert_eq!(
            executor.torrent_http_url(&stream, "Example"),
            Err(P2P_DISABLED.to_owned())
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn home_effect_reads_the_real_cached_bootstrap() {
        let directory = temporary_directory();
        let storage = Storage::open(directory.clone()).expect("open storage");
        let cache_key = format!("home_bootstrap_v1_{}_en", Storage::library_key("guest"));
        storage
            .write_json(
                &cache_key,
                &json!({
                    "categories": [{"id": "catalog", "items": [{"id": "tt1", "name": "Cached title"}]}],
                    "continueWatching": [],
                    "metadataFeeds": [],
                    "billboard": {"id": "tt1", "name": "Cached title"}
                }),
            )
            .expect("write cache");
        let executor = EffectExecutor::new(storage);
        let effect = json!({
            "type": "readHomeBootstrap",
            "payload": {"profileId": "guest", "language": "en", "force": false}
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");
        let value = runtime
            .block_on(executor.execute(&effect))
            .expect("execute cached effect");
        assert_eq!(value["stale"], true);
        assert_eq!(value["billboard"]["name"], "Cached title");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn home_bootstrap_drops_cached_shelves_when_no_addons_remain() {
        let directory = temporary_directory();
        let storage = Storage::open(directory.clone()).expect("open storage");
        let cache_key = format!("home_bootstrap_v1_{}_en", Storage::library_key("guest"));
        storage
            .write_json(
                &cache_key,
                &json!({
                    "categories": [{"id": "catalog", "items": [{"id": "tt1", "name": "Cached title"}]}],
                    "continueWatching": [],
                    "metadataFeeds": [],
                    "billboard": {"id": "tt1", "name": "Cached title"}
                }),
            )
            .expect("write cache");
        let executor = EffectExecutor::new(storage);
        let effect = json!({
            "type": "readHomeBootstrap",
            "payload": {"profileId": "guest", "language": "en", "force": true}
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");
        let value = runtime
            .block_on(executor.execute(&effect))
            .expect("execute forced effect");
        assert_eq!(value["categories"], json!([]));
        assert!(value["billboard"].is_null());
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn catalog_page_effect_uses_the_shared_catalog_executor_path() {
        let directory = temporary_directory();
        let executor = EffectExecutor::new(Storage::open(directory.clone()).expect("open storage"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");
        let error = runtime
            .block_on(executor.execute(&json!({
                "type": "fetchCatalogPage",
                "payload": {}
            })))
            .expect_err("missing Core request-plan fields must be rejected");
        assert_eq!(error, "catalog page is missing transportUrl");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn search_effect_plans_requests_and_short_circuits_blank_queries() {
        let directory = temporary_directory();
        let executor = EffectExecutor::new(Storage::open(directory.clone()).expect("open storage"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");
        let value = runtime
            .block_on(executor.execute(&json!({
                "type": "runSearch",
                "payload": {"query": "  matrix  "}
            })))
            .expect("empty addon inventory should produce an empty request plan");
        assert!(value["requests"].as_array().is_some_and(Vec::is_empty));
        let blank = runtime
            .block_on(executor.execute(&json!({
                "type": "runSearch",
                "payload": {"query": "   "}
            })))
            .expect("blank query returns the empty shape");
        assert_eq!(blank["results"], json!([]));
        assert_eq!(blank["grouping"]["totalCount"], 0);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn desktop_search_uses_the_same_core_resource_plan_as_other_hosts() {
        let addons = json!([{
            "transportUrl": "https://search.example",
            "manifest": {
                "id": "fixture.search",
                "name": "Fixture Search",
                "resources": ["catalog"],
                "types": ["movie"],
                "catalogs": [{
                    "type": "movie",
                    "id": "quick_search",
                    "name": "Quick Search",
                    "extra": [{"name": "search", "isRequired": true}]
                }]
            }
        }]);
        let plan = core_value(
            "resourceFetchPlan",
            json!({"kind": "search", "query": "matrix", "addons": addons}),
        )
        .expect("Core must produce a search request plan");
        let requests = plan["requests"]
            .as_array()
            .expect("Core search plan should contain request descriptors");
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["catalogType"], "movie");
        assert_eq!(requests[0]["catalogId"], "quick_search");
        assert!(
            requests[0]["url"]
                .as_str()
                .unwrap_or_default()
                .contains("search=matrix")
        );
    }

    #[test]
    fn refresh_installed_addons_returns_the_shared_addon_result_shape() {
        let directory = temporary_directory();
        let executor = EffectExecutor::new(Storage::open(directory.clone()).expect("open storage"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");
        let value = runtime
            .block_on(executor.execute(&json!({
                "type": "refreshInstalledAddons",
                "payload": {"profile": {"id": "guest"}, "forceRefresh": true}
            })))
            .expect("empty addon inventory should still return the shared shape");
        assert_eq!(value["addons"], json!([]));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn desktop_library_commands_use_the_core_plan_and_persist_the_result() {
        let directory = temporary_directory();
        let storage = Storage::open(directory.clone()).expect("open storage");
        let executor = EffectExecutor::new(storage.clone());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");
        let added = runtime
            .block_on(executor.execute(&json!({
                "type": "writeLibraryCommand",
                "payload": {
                    "profileId": "guest",
                    "source": "local",
                    "command": {
                        "type": "toggleWatchlist",
                        "item": {"id": "tt-local", "name": "Local title", "type": "movie"}
                    }
                }
            })))
            .expect("local watchlist command should complete");
        assert_eq!(added["isInWatchlist"], true);
        assert_eq!(added["watchlist"][0]["id"], "tt-local");

        let completed = runtime
            .block_on(executor.execute(&json!({
                "type": "writeLibraryCommand",
                "payload": {
                    "profileId": "guest",
                    "source": "local",
                    "command": {
                        "type": "toggleLibraryStatus",
                        "list": "completed",
                        "item": {"id": "tt-local", "name": "Local title", "type": "movie"}
                    }
                }
            })))
            .expect("local status command should complete");
        assert_eq!(completed["watchlist"], json!([]));
        assert_eq!(completed["completed"][0]["id"], "tt-local");
        let persisted = storage
            .read_json(&Storage::library_key("guest"))
            .expect("read persisted library")
            .expect("library should be stored");
        assert_eq!(persisted["completed"][0]["id"], "tt-local");
        assert!(
            persisted["completed"][0]["statusChangedAt"]
                .as_str()
                .is_some()
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn legacy_library_goes_to_the_active_profile_once() {
        let directory = temporary_directory();
        let storage = Storage::open(directory.clone()).expect("open storage");
        storage
            .write_json("profiles", &json!([{"id": "a"}, {"id": "b"}]))
            .unwrap();
        storage
            .write_json("active_profile_id", &json!("a"))
            .unwrap();
        storage
            .write_json("library", &json!({"completed": [{"id": "tt1"}]}))
            .unwrap();
        crate::persisted_runtime_state(&storage, json!({}));
        assert!(
            storage
                .read_json(&Storage::library_key("a"))
                .unwrap()
                .is_some()
        );
        storage
            .write_json("active_profile_id", &json!("b"))
            .unwrap();
        crate::persisted_runtime_state(&storage, json!({}));
        assert!(
            storage
                .read_json(&Storage::library_key("b"))
                .unwrap()
                .is_none()
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn settings_write_lands_in_the_bound_profile_only() {
        let directory = temporary_directory();
        let storage = Storage::open(directory.clone()).expect("open storage");
        storage
            .write_json("active_profile_id", &json!("other"))
            .expect("write active id");
        let executor = EffectExecutor::bound_to(storage.clone(), "mine");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");
        runtime
            .block_on(executor.execute(&json!({
                "type": "writeSettings",
                "payload": {"key": "tmdbApiKey", "value": "secret"}
            })))
            .expect("write settings");
        assert_eq!(
            storage
                .read_json(&Storage::prefs_key("mine"))
                .unwrap()
                .unwrap()["tmdbApiKey"],
            "secret"
        );
        assert!(
            storage
                .read_json(&Storage::prefs_key("other"))
                .unwrap()
                .is_none()
        );
        assert!(storage.read_json("prefs").unwrap().is_none());
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn settings_changed_together_are_all_saved_in_order() {
        let directory = temporary_directory();
        let storage = Storage::open(directory.clone()).expect("open storage");
        let executor = EffectExecutor::bound_to(storage.clone(), "mine");
        let (sender, done) = std::sync::mpsc::channel();
        let write = |key: String, value: usize| {
            executor.spawn(
                json!({"type": "writeSettings", "payload": {"key": key, "value": value}}),
                sender.clone(),
            );
        };
        for index in 0..20 {
            write(format!("key{index}"), index);
            write("size".to_owned(), index);
        }
        for _ in 0..40 {
            assert_eq!(done.recv().expect("completion").status, "ok");
        }
        let saved = storage
            .read_json(&Storage::prefs_key("mine"))
            .unwrap()
            .unwrap();
        assert_eq!(saved["size"], 19);
        assert!((0..20).all(|index| saved[format!("key{index}")] == index));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn unsupported_provider_write_is_not_stored_locally() {
        let directory = temporary_directory();
        let storage = Storage::open(directory.clone()).expect("open storage");
        let executor = EffectExecutor::new(storage.clone());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");
        let error = runtime
            .block_on(executor.execute(&json!({
                "type": "writeLibraryCommand",
                "payload": {
                    "profileId": "guest",
                    "source": "letterboxd",
                    "command": {
                        "type": "toggleWatchlist",
                        "item": {"id": "tt-remote", "name": "Remote title", "type": "movie"}
                    }
                }
            })))
            .expect_err("remote writes must not silently become local-only");
        assert!(error.contains("provider 'letterboxd'"));
        assert!(
            storage
                .read_json(&Storage::library_key("guest"))
                .expect("read library")
                .is_none()
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn desktop_subtitle_effect_uses_the_shared_core_result_contract() {
        let directory = temporary_directory();
        let executor = EffectExecutor::new(Storage::open(directory.clone()).expect("open storage"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");
        let value = runtime
            .block_on(executor.execute(&json!({
                "type": "fetchSubtitles",
                "payload": {"stream": {"subtitles": [{"lang": "en", "url": "https://sub.example/en.vtt"}]}}
            })))
            .expect("subtitle selection is a local Core operation");
        assert_eq!(value["subtitles"][0]["lang"], "en");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn detail_stream_effect_returns_the_shared_core_result_contract() {
        let directory = temporary_directory();
        let executor = EffectExecutor::new(Storage::open(directory.clone()).expect("open storage"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");
        let value = runtime
            .block_on(executor.execute(&json!({
                "type": "fetchDetailStreams",
                "payload": {
                    "contentType": "movie",
                    "requestIds": ["tt0133093"],
                    "detail": {"id": "tt0133093", "type": "movie"},
                    "seasonEpisodes": [],
                    "profile": {"id": "guest"}
                }
            })))
            .expect("empty addon inventory should yield an empty detail stream result");
        assert_eq!(value["streams"], json!([]));
        assert_eq!(value["availableAddons"], json!([]));
        assert_eq!(value["resolvedRequestId"], Value::Null);
        assert_eq!(value["hasStreamProviders"], false);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn desktop_detail_local_effects_match_the_android_result_contract() {
        let directory = temporary_directory();
        let executor = EffectExecutor::new(Storage::open(directory.clone()).expect("open storage"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");

        let progress = runtime
            .block_on(executor.execute(&json!({
                "type": "readPlaybackProgress",
                "payload": {"id": "tt-empty"}
            })))
            .expect("empty saved progress is valid");
        assert_eq!(progress, Value::Null);

        let detail = runtime
            .block_on(executor.execute(&json!({
                "type": "readDetailLocalState",
                "payload": {
                    "primaryId": "tt-empty",
                    "fallbackId": "tmdb:42",
                    "contentType": "series",
                    "profile": {"id": "guest"}
                }
            })))
            .expect("empty local detail state is valid");
        assert_eq!(detail["savedPlayback"], Value::Null);
        assert_eq!(detail["localWatchedVideoIds"], json!([]));
        assert_eq!(detail["isInWatchlist"], false);
        assert_eq!(detail["feedback"], Value::Null);
        assert_eq!(detail["hasStreamProviders"], false);
        assert_eq!(detail["userAddons"], json!([]));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn metadata_effects_return_the_core_lookup_and_detail_shapes() {
        let directory = temporary_directory();
        let executor = EffectExecutor::new(Storage::open(directory.clone()).expect("open storage"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create runtime");
        let payload = json!({"contentType": "movie", "id": "tt0133093"});
        let lookup = runtime
            .block_on(executor.execute(&json!({
                "type": "fetchMetaDetailLookup",
                "payload": payload
            })))
            .expect("lookup without configured providers should complete empty");
        assert_eq!(lookup, Value::Null);
        let detail = runtime
            .block_on(executor.execute(&json!({
                "type": "fetchMetaDetail",
                "payload": {"contentType": "movie", "id": "tt0133093"}
            })))
            .expect("detail without configured providers should complete empty");
        assert_eq!(detail["meta"], Value::Null);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn source_failures_the_player_explains_keep_their_code() {
        assert_eq!(effect_error(P2P_DISABLED.to_owned())["code"], P2P_DISABLED);
        assert_eq!(
            effect_error("usenet_missing".to_owned())["code"],
            "usenet_missing"
        );
        assert_eq!(
            effect_error("usenet_superseded".to_owned())["code"],
            "native_effect_error"
        );
    }
}
