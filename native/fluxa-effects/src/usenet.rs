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
