use super::*;
use fluxa_core::player::stream_policy::{P2P_DISABLED, p2p_allowed};
use fluxa_core::preferences::transfers::{
    WIFI_ONLY_BLOCKED, torrent_engine_settings, torrents_allowed_on_network,
};
use std::sync::atomic::{AtomicBool, Ordering};

static NETWORK_METERED: AtomicBool = AtomicBool::new(false);
static WIFI_ONLY: AtomicBool = AtomicBool::new(false);

pub fn set_network_metered(metered: bool) {
    NETWORK_METERED.store(metered, Ordering::Relaxed);
    #[cfg(not(target_arch = "wasm32"))]
    if metered && WIFI_ONLY.load(Ordering::Relaxed) {
        std::thread::spawn(stop_torrent_engine);
    }
}

impl EffectExecutor {
    fn torrent_prefs(&self) -> Result<Value, String> {
        let profile_id = self
            .current_profile_id()?
            .unwrap_or_else(|| "guest".to_owned());
        let prefs = self.profile_prefs(&profile_id)?.unwrap_or(Value::Null);
        WIFI_ONLY.store(
            !torrents_allowed_on_network(&prefs, true),
            Ordering::Relaxed,
        );
        Ok(prefs)
    }

    fn torrent_gate(&self) -> Result<Value, String> {
        let prefs = self.torrent_prefs()?;
        if !p2p_allowed(Some(&prefs)) {
            return Err(P2P_DISABLED.to_owned());
        }
        if !torrents_allowed_on_network(&prefs, NETWORK_METERED.load(Ordering::Relaxed)) {
            return Err(WIFI_ONLY_BLOCKED.to_owned());
        }
        Ok(prefs)
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn apply_torrent_presets(&self) {}

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn apply_torrent_presets(&self) {
        match self.torrent_prefs() {
            Ok(prefs) => retune_torrent_engine(prefs),
            Err(error) => crate::log!("[fluxa-native] torrent presets could not be read: {error}"),
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn apply_p2p_setting(&self) {}

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn apply_p2p_setting(&self) {
        match self.torrent_gate() {
            Ok(_) => self.warm_torrent_engine(),
            Err(error) => {
                crate::log!("[fluxa-native] torrent engine stopped: {error}");
                std::thread::spawn(stop_torrent_engine);
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn warm_torrent_engine(&self) {}

    #[cfg(not(target_arch = "wasm32"))]
    pub fn warm_torrent_engine(&self) {
        let Ok(prefs) = self.torrent_gate() else {
            return;
        };
        std::thread::spawn(move || match ensure_torrent_server() {
            Ok(server) => {
                configure_torrent_engine(&server, &prefs);
                crate::log!("[fluxa-native] torrent engine warmed up");
            }
            Err(error) => crate::log!("[fluxa-native] torrent engine warm-up failed: {error}"),
        });
    }

    #[cfg(target_arch = "wasm32")]
    pub fn poll_torrent_status(
        &self,
        _link: String,
        _file_id: Option<usize>,
    ) -> std::sync::mpsc::Receiver<Value> {
        std::sync::mpsc::channel().1
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn poll_torrent_status(
        &self,
        link: String,
        file_id: Option<usize>,
    ) -> std::sync::mpsc::Receiver<Value> {
        let (sender, receiver) = std::sync::mpsc::channel();
        if self.torrent_gate().is_err() {
            return receiver;
        }
        std::thread::spawn(move || {
            let Ok(server) = ensure_torrent_server() else {
                return;
            };
            let Some(base_url) = server.get("url").and_then(Value::as_str) else {
                return;
            };
            let url = format!("{}/torrents", base_url.trim_end_matches('/'));
            let runtime = super::runtime();
            let client = Client::builder()
                .bundled_roots()
                .build()
                .unwrap_or_default();
            loop {
                let response: Result<Value, String> = runtime
                    .block_on(async {
                        client
                            .post(&url)
                            .json(&json!({ "action": "get", "link": link, "file_id": file_id }))
                            .timeout(Duration::from_secs(3))
                            .send()
                            .await?
                            .error_for_status()?
                            .json::<Value>()
                            .await
                    })
                    .map_err(|error: reqwest::Error| error.to_string());
                let status = response
                    .unwrap_or_else(|error| json!({"phase": "status_unavailable", "error": error}));
                if sender.send(status).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(700));
            }
        });
        receiver
    }

    #[cfg(target_arch = "wasm32")]
    pub fn deactivate_torrent(&self, _link: String) {}

    #[cfg(not(target_arch = "wasm32"))]
    pub fn deactivate_torrent(&self, link: String) {
        std::thread::spawn(move || {
            let Some(server) = running_torrent_server() else {
                return;
            };
            let Some(base_url) = server.get("url").and_then(Value::as_str) else {
                return;
            };
            let url = format!("{}/torrents", base_url.trim_end_matches('/'));
            let result = super::runtime().block_on(async {
                Client::builder()
                    .bundled_roots()
                    .build()
                    .unwrap_or_default()
                    .post(&url)
                    .json(&json!({ "action": "deactivate", "link": link }))
                    .timeout(Duration::from_secs(5))
                    .send()
                    .await
            });
            if let Err(error) = result {
                crate::log!("[fluxa-native] torrent deactivate failed: {error}");
            }
        });
    }

    pub(crate) fn stop_torrent(&self) -> Result<Value, String> {
        #[cfg(not(target_arch = "wasm32"))]
        crate::usenet::stop();
        if let Some(link) = ACTIVE_TORRENT_LINK
            .get_or_init(Default::default)
            .lock()
            .map_err(|_| "torrent link state is poisoned".to_owned())?
            .take()
        {
            self.deactivate_torrent(link);
        }
        Ok(json!({}))
    }

    pub(super) fn start_torrent_stream(&self, payload: &Value) -> Result<Value, String> {
        let prefs = self.torrent_gate()?;
        let stream = payload
            .get("stream")
            .filter(|value| value.is_object())
            .cloned()
            .ok_or_else(|| "torrent stream payload is missing stream".to_owned())?;
        let link = payload
            .get("url")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "torrent stream payload is missing url".to_owned())?;
        let title = payload
            .get("title")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("Fluxa stream");
        let server = ensure_torrent_server()?;
        let base_url = server
            .get("url")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "torrent server did not return url".to_owned())?;
        let runtime_request = json!({
            "link": link,
            "title": title,
            "requestedFileIdx": payload.get("fileIdx").cloned().unwrap_or(Value::Null),
            "preferredFilename": payload.get("preferredFilename").cloned().unwrap_or(Value::Null),
            "sources": payload.get("sources").cloned().unwrap_or_else(|| json!([])),
            "fileStats": [],
            "rejectedIndex": null,
            "baseUrl": base_url,
            "play": true,
            "stat": false,
            "durationMs": null,
        });
        let runtime = core_value("torrentRuntimeInfo", runtime_request)
            .ok_or_else(|| "torrent runtime info could not be resolved".to_owned())?;
        let stream_url = runtime
            .get("streamUrl")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "torrent runtime did not return streamUrl".to_owned())?;
        let normalized_link = runtime
            .get("normalizedLink")
            .and_then(Value::as_str)
            .unwrap_or(link)
            .to_owned();
        let file_id = runtime.get("selectedFileIdx").and_then(Value::as_i64);
        crate::log!(
            "[fluxa-native] torrent stream ready base={} url={}",
            base_url,
            stream_url
        );
        if let Ok(mut active) = ACTIVE_TORRENT_LINK.get_or_init(Default::default).lock() {
            *active = Some(normalized_link.clone());
        }
        let tuned = server.clone();
        std::thread::spawn(move || configure_torrent_engine(&tuned, &prefs));
        start_torrent_add(base_url.to_owned(), normalized_link, file_id);
        Ok(json!({
            "url": stream_url,
            "baseUrl": base_url,
            "generation": server.get("generation").cloned().unwrap_or(Value::Null),
            "stream": stream,
        }))
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) static TORRENT_SERVER: OnceLock<std::sync::Mutex<Option<Value>>> = OnceLock::new();

#[cfg(not(target_arch = "wasm32"))]
fn running_torrent_server() -> Option<Value> {
    TORRENT_SERVER.get()?.lock().ok()?.clone()
}

#[cfg(target_arch = "wasm32")]
fn configure_torrent_engine(_server: &Value, _prefs: &Value) {}

#[cfg(not(target_arch = "wasm32"))]
fn configure_torrent_engine(server: &Value, prefs: &Value) {
    let Some(base_url) = server.get("url").and_then(Value::as_str) else {
        return;
    };
    let url = format!("{}/settings", base_url.trim_end_matches('/'));
    let settings = torrent_engine_settings(prefs, cfg!(target_os = "android"));
    let result = super::runtime().block_on(async {
        Client::builder()
            .bundled_roots()
            .build()
            .unwrap_or_default()
            .post(&url)
            .json(&settings)
            .timeout(Duration::from_secs(5))
            .send()
            .await?
            .error_for_status()
    });
    if let Err(error) = result {
        crate::log!("[fluxa-native] torrent engine settings failed: {error}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn retune_torrent_engine(prefs: Value) {
    if let Some(server) = running_torrent_server() {
        std::thread::spawn(move || configure_torrent_engine(&server, &prefs));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn stop_torrent_engine() {
    let Some(mut server) = TORRENT_SERVER.get().and_then(|slot| slot.lock().ok()) else {
        return;
    };
    if server.take().is_some() {
        fluxa_streaming_engine::stop_torrent_server(None);
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn ensure_torrent_server() -> Result<Value, String> {
    Err("torrent streaming is not available on this platform".to_owned())
}

#[cfg(target_arch = "wasm32")]
pub(super) fn start_torrent_add(_base_url: String, _link: String, _file_id: Option<i64>) {}

static ACTIVE_TORRENT_LINK: OnceLock<std::sync::Mutex<Option<String>>> = OnceLock::new();

pub(super) static TORRENT_CACHE_DIR: OnceLock<std::path::PathBuf> = OnceLock::new();

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn ensure_torrent_server() -> Result<Value, String> {
    let slot = TORRENT_SERVER.get_or_init(|| std::sync::Mutex::new(None));
    let mut guard = slot
        .lock()
        .map_err(|_| "torrent server state is poisoned".to_owned())?;
    if let Some(server) = guard.as_ref() {
        return Ok(server.clone());
    }
    let cache_dir = TORRENT_CACHE_DIR
        .get()
        .cloned()
        .ok_or_else(|| "torrent cache directory is not configured".to_owned())?;
    fluxa_streaming_engine::set_log_sink(|message| crate::log!("{message}"));
    let server_raw =
        fluxa_streaming_engine::start_torrent_server(&cache_dir.to_string_lossy(), 0, "")
            .ok_or_else(|| "failed to start torrent server".to_owned())?;
    let server: Value = serde_json::from_str(&server_raw)
        .map_err(|error| format!("invalid torrent server response: {error}"))?;
    *guard = Some(server.clone());
    Ok(server)
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn start_torrent_add(base_url: String, link: String, file_id: Option<i64>) {
    std::thread::spawn(move || {
        let info_hash = link
            .split("xt=urn:btih:")
            .nth(1)
            .map(|tail| {
                tail.chars()
                    .take_while(char::is_ascii_alphanumeric)
                    .collect::<String>()
            })
            .unwrap_or_default();
        crate::log!(
            "[fluxa-native] torrent metadata add started hash={info_hash} file={file_id:?}"
        );
        let runtime = super::runtime();
        let result: Result<Value, String> = runtime.block_on(async {
            let response = Client::builder()
                .bundled_roots()
                .build()
                .unwrap_or_default()
                .post(format!("{}/torrents", base_url.trim_end_matches('/')))
                .json(&json!({ "action": "add", "link": link, "file_id": file_id }))
                .timeout(Duration::from_secs(95))
                .send()
                .await
                .map_err(|error| error.to_string())?;
            let status = response.status();
            let body = response.text().await.map_err(|error| error.to_string())?;
            if !status.is_success() {
                return Err(format!("HTTP {status}: {body}"));
            }
            serde_json::from_str(&body).map_err(|error| error.to_string())
        });
        match result {
            Ok(status) => crate::log!(
                "[fluxa-native] torrent metadata ready hash={} peers={}",
                status.get("hash").and_then(Value::as_str).unwrap_or(""),
                status
                    .get("active_peers")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
            ),
            Err(error) => crate::log!("[fluxa-native] torrent add failed: {error}"),
        }
    });
}
