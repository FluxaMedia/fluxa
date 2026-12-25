use serde::{Deserialize, Serialize};

use crate::storage::Storage;

pub const DEFAULT_CONNECTIONS: usize = 10;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub username: String,
    pub password: String,
    pub connections: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub providers: Vec<Provider>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Unreachable,
    Tls,
    Login,
    Refused,
}

pub fn load(storage: &Storage, profile_id: &str) -> Config {
    storage
        .read_json(&Storage::usenet_key(profile_id))
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save(storage: &Storage, profile_id: &str, config: &Config) -> Result<(), String> {
    let value = serde_json::to_value(config).map_err(|error| error.to_string())?;
    storage.write_json(&Storage::usenet_key(profile_id), &value)
}

#[cfg(not(target_arch = "wasm32"))]
impl Provider {
    pub(crate) fn server(&self) -> fluxa_streaming_engine::usenet_engine::NntpServer {
        fluxa_streaming_engine::usenet_engine::NntpServer {
            host: self.host.clone(),
            port: self.port,
            tls: self.tls,
            username: self.username.clone(),
            password: self.password.clone(),
            connections: self.connections,
            trusted_fingerprint: None,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn test_provider(provider: Provider) -> std::sync::mpsc::Receiver<Result<(), Fault>> {
    use fluxa_streaming_engine::usenet_engine::{self, UsenetError};

    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let outcome = crate::executor::runtime()
            .block_on(usenet_engine::probe(&provider.server()))
            .map_err(|error| match error {
                UsenetError::Authentication => Fault::Login,
                UsenetError::TooManyConnections => Fault::Refused,
                other => {
                    let why = other.to_string().to_ascii_lowercase();
                    if why.contains("tls") || why.contains("certificate") {
                        Fault::Tls
                    } else {
                        Fault::Unreachable
                    }
                }
            });
        let _ = sender.send(outcome);
    });
    receiver
}

#[cfg(not(target_arch = "wasm32"))]
mod playback {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, MutexGuard};
    use std::time::Duration;

    use fluxa_streaming_engine::usenet_engine::{self, Settings, Stream, UsenetError};
    use reqwest::Client;

    use super::Config;
    use crate::executor::BundledRoots;

    const MAX_NZB_BYTES: usize = 64 << 20;

    static ACTIVE: Mutex<Option<Stream>> = Mutex::new(None);

    static TICKET: AtomicU64 = AtomicU64::new(0);

    fn active() -> MutexGuard<'static, Option<Stream>> {
        ACTIVE.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn code(error: &UsenetError) -> &'static str {
        match error {
            UsenetError::InvalidNzb(_) => "usenet_nzb",
            UsenetError::NoVideo
            | UsenetError::BadArchive(_)
            | UsenetError::UnsupportedArchive(_) => "usenet_archive",
            UsenetError::Connection(_)
            | UsenetError::Authentication
            | UsenetError::TooManyConnections => "usenet_provider",
            UsenetError::MissingArticle(_) | UsenetError::BadArticle(_) => "usenet_missing",
        }
    }

    async fn download(url: &str) -> Result<Vec<u8>, String> {
        let client = Client::builder()
            .bundled_roots()
            .user_agent("Fluxa/1.0")
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| error.to_string())?;
        let mut response = client
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| error.without_url().to_string())?;
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| error.without_url().to_string())?
        {
            if body.len() + chunk.len() > MAX_NZB_BYTES {
                return Err("the NZB is larger than 64 MiB".to_owned());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    pub(crate) async fn start(config: Config, nzb_url: &str) -> Result<String, String> {
        stop();
        let ticket = TICKET.load(Ordering::SeqCst);
        if config.providers.is_empty() {
            return Err("usenet_unconfigured".to_owned());
        }
        let nzb = download(nzb_url).await.map_err(|error| {
            crate::log!("[fluxa-native] NZB download failed: {error}");
            "usenet_nzb".to_owned()
        })?;
        let servers = config.providers.iter().map(super::Provider::server).collect();
        let stream = usenet_engine::open(&nzb, servers, Settings::default())
            .await
            .map_err(|error| {
                crate::log!("[fluxa-native] usenet stream failed: {error}");
                code(&error).to_owned()
            })?;
        let url = stream.url.clone();
        let mut active = active();
        if TICKET.load(Ordering::SeqCst) != ticket {
            return Err("usenet_superseded".to_owned());
        }
        *active = Some(stream);
        Ok(url)
    }

    pub fn stop() {
        let mut active = active();
        TICKET.fetch_add(1, Ordering::SeqCst);
        active.take();
    }

    pub fn failure(url: &str) -> Option<&'static str> {
        let active = active();
        let stream = active.as_ref().filter(|stream| stream.url == url)?;
        stream.failure().map(|error| code(&error))
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use playback::start;
#[cfg(not(target_arch = "wasm32"))]
pub use playback::{failure, stop};

#[cfg(target_arch = "wasm32")]
pub fn stop() {}

#[cfg(target_arch = "wasm32")]
pub fn failure(_url: &str) -> Option<&'static str> {
    None
}
