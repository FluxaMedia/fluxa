use super::*;
use crate::challenge;
use fluxa_core::addons::plugin_challenge::is_cloudflare_challenge;
use fluxa_plugin_runtime::{
    PLUGIN_MAX_RESPONSE_BODY_BYTES, PluginHttpClient, PluginHttpRequest, PluginHttpResponse,
    execute_scraper, plugin_authority, plugin_http_request_error_trusting,
    plugin_network_address_allowed,
};
use std::collections::HashMap;
use std::net::ToSocketAddrs;
use std::sync::{Arc, Mutex};

const SCRAPER_TIMEOUT: Duration = Duration::from_secs(25);
const MAX_REDIRECTS: usize = 5;

fn split_episode_id(id: &str) -> (&str, Option<i32>, Option<i32>) {
    let mut parts = id.rsplitn(3, ':');
    let episode = parts.next().and_then(|part| part.parse().ok());
    let season = parts.next().and_then(|part| part.parse().ok());
    match (season, episode, parts.next()) {
        (Some(season), Some(episode), Some(base)) => (base, Some(season), Some(episode)),
        _ => (id, None, None),
    }
}

fn tmdb_id_of(meta: &Value) -> Option<String> {
    ["moviedb_id", "_tmdbId", "tmdbId", "tmdb_id"]
        .iter()
        .find_map(|key| match meta.get(*key)? {
            Value::Number(number) => number.as_i64().map(|id| id.to_string()),
            Value::String(text) => text.parse::<i64>().ok().map(|id| id.to_string()),
            _ => None,
        })
}

pub(super) struct PluginTarget {
    tmdb_id: String,
    pub(super) media_type: String,
    season: Option<i32>,
    pub(super) episode: Option<i32>,
    pub(super) title: Option<String>,
    pub(super) original_title: Option<String>,
    pub(super) year: Option<i32>,
}

impl EffectExecutor {
    pub(super) async fn enabled_scrapers(&self, request: &Value) -> Vec<Value> {
        let media_type = request
            .get("contentType")
            .and_then(Value::as_str)
            .unwrap_or("movie");
        let Ok(Some(profile_id)) = self.current_profile_id() else {
            return Vec::new();
        };
        let state = self
            .storage
            .read_json(&Storage::plugins_key(&profile_id))
            .ok()
            .flatten();
        let grouped: HashMap<String, String> = state
            .as_ref()
            .and_then(|state| state.get("repositories").and_then(Value::as_array))
            .into_iter()
            .flatten()
            .filter(|repo| repo.get("groupResults").and_then(Value::as_bool) == Some(true))
            .filter_map(|repo| {
                let url = repo.get("manifestUrl")?.as_str()?;
                let name = repo.get("name").and_then(Value::as_str).unwrap_or(url);
                Some((url.to_owned(), name.to_owned()))
            })
            .collect();
        let scrapers = state
            .and_then(|state| state.get("scrapers").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .into_iter()
            .map(|mut scraper| {
                let group = scraper
                    .get("repositoryUrl")
                    .and_then(Value::as_str)
                    .and_then(|url| grouped.get(url))
                    .cloned();
                if let (Some(group), Some(fields)) = (group, scraper.as_object_mut()) {
                    fields.insert("groupName".to_owned(), Value::String(group));
                }
                scraper
            })
            .collect::<Vec<_>>();
        let only = request.get("onlyScrapers").and_then(Value::as_array);
        scrapers
            .into_iter()
            .filter(|scraper| {
                fluxa_core::addons::plugin_streams::plugin_scraper_enabled_for(scraper, media_type)
            })
            .filter(|scraper| {
                only.is_none_or(|only| {
                    scraper
                        .get("id")
                        .is_some_and(|id| only.iter().any(|wanted| wanted == id))
                })
            })
            .collect()
    }

    pub(super) async fn plugin_target(&self, request: &Value) -> Option<PluginTarget> {
        let content_type = request.get("contentType").and_then(Value::as_str)?;
        let id = request
            .get("requestIds")
            .and_then(Value::as_array)?
            .first()?
            .as_str()?;
        let series = matches!(content_type, "series" | "tv" | "show");
        let (imdb, season, episode) = split_episode_id(id);
        let imdb = imdb.to_owned();
        let detail = request.get("detail");
        let tmdb_id = detail
            .and_then(tmdb_id_of)
            .or_else(|| imdb.strip_prefix("tmdb:").map(str::to_owned));
        let tmdb_id = match tmdb_id {
            Some(id) => id,
            None => match self.tmdb_id_from_meta(content_type, &imdb).await {
                Some(id) => id,
                None => self
                    .tmdb_id_for_imdb(&imdb, series)
                    .await
                    .unwrap_or_else(|| imdb.clone()),
            },
        };
        let text = |keys: &[&str]| {
            keys.iter()
                .find_map(|key| detail?.get(*key)?.as_str())
                .map(str::to_owned)
        };
        let year = text(&["year", "releaseInfo", "released"])
            .and_then(|value| value.get(..4).and_then(|year| year.parse::<i32>().ok()));
        Some(PluginTarget {
            title: text(&["name", "title"]),
            original_title: text(&["originalTitle", "original_title", "originalName"]),
            year,
            tmdb_id,
            media_type: if series { "tv" } else { "movie" }.to_owned(),
            season: season.filter(|_| series),
            episode: episode.filter(|_| series),
        })
    }

    async fn tmdb_id_from_meta(&self, content_type: &str, imdb: &str) -> Option<String> {
        static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        if let Some(id) = cache.lock().ok().and_then(|cache| cache.get(imdb).cloned()) {
            return Some(id);
        }
        let meta = self
            .fetch_meta_detail(&json!({"contentType": content_type, "id": imdb}))
            .await
            .ok()?;
        let id = tmdb_id_of(&meta)?;
        if let Ok(mut cache) = cache.lock() {
            cache.insert(imdb.to_owned(), id.clone());
        }
        Some(id)
    }

    async fn tmdb_id_for_imdb(&self, imdb: &str, series: bool) -> Option<String> {
        if !imdb.starts_with("tt") {
            return None;
        }
        let profile_id = self.current_profile_id().ok().flatten()?;
        let prefs = self.profile_prefs(&profile_id).ok().flatten()?;
        let api_key = prefs.get("tmdbApiKey").and_then(Value::as_str)?.trim();
        if api_key.is_empty() {
            return None;
        }
        let client = Client::builder()
            .bundled_roots()
            .user_agent("Fluxa/1.0")
            .native_timeout(Duration::from_secs(10))
            .build()
            .ok()?;
        let url = format!(
            "https://api.themoviedb.org/3/find/{imdb}?external_source=imdb_id&api_key={api_key}"
        );
        let found = fetch_json(&client, &url).await.ok()?;
        let list = if series {
            "tv_results"
        } else {
            "movie_results"
        };
        found
            .get(list)?
            .as_array()?
            .first()?
            .get("id")?
            .as_i64()
            .map(|id| id.to_string())
    }

    pub(super) async fn run_plugin_scraper(
        &self,
        scraper: Value,
        target: Arc<PluginTarget>,
    ) -> Vec<Value> {
        let name = scraper
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Plugin")
            .to_owned();
        let result =
            tokio::time::timeout(SCRAPER_TIMEOUT, self.execute_plugin(&scraper, &target)).await;
        match result {
            Ok(Ok(raw)) => {
                let mut streams =
                    fluxa_core::addons::plugin_streams::plugin_scraper_streams(&raw, &name);
                if let Some(group) = scraper.get("groupName") {
                    for stream in &mut streams {
                        stream["addonName"] = group.clone();
                    }
                }
                crate::log!(
                    "[fluxa-native] plugin scraper {name} (tmdb {} {}): raw {} -> {} streams",
                    target.tmdb_id,
                    target.media_type,
                    raw.as_array().map_or(0, Vec::len),
                    streams.len()
                );
                streams
            }
            Ok(Err(error)) => {
                crate::log!("[fluxa-native] plugin scraper {name} failed: {error}");
                Vec::new()
            }
            Err(_) => {
                crate::log!("[fluxa-native] plugin scraper {name} timed out");
                Vec::new()
            }
        }
    }

    async fn execute_plugin(
        &self,
        scraper: &Value,
        target: &PluginTarget,
    ) -> Result<Value, String> {
        if super::seanime::is_seanime(scraper) {
            return super::seanime::run(scraper, target).await;
        }
        let repository_url = scraper
            .get("repositoryUrl")
            .and_then(Value::as_str)
            .ok_or_else(|| "scraper has no repository".to_owned())?
            .to_owned();
        let filename = scraper
            .get("filename")
            .and_then(Value::as_str)
            .ok_or_else(|| "scraper has no filename".to_owned())?;
        let scraper_id = scraper
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "scraper has no id".to_owned())?
            .to_owned();
        let code = scraper_code(&repository_url, filename).await?;
        let settings = scraper
            .get("settings")
            .map(Value::to_string)
            .unwrap_or_else(|| "{}".to_owned());
        let tmdb_id = target.tmdb_id.clone();
        let media_type = target.media_type.clone();
        let (season, episode) = (target.season, target.episode);
        let output = tokio::task::spawn_blocking(move || {
            execute_scraper(
                Arc::new(PluginClient::default()),
                code,
                repository_url,
                scraper_id,
                settings,
                tmdb_id,
                media_type,
                season,
                episode,
            )
        })
        .await
        .map_err(|error| error.to_string())??;
        serde_json::from_str(&output).map_err(|error| error.to_string())
    }
}

async fn scraper_code(repository_url: &str, filename: &str) -> Result<String, String> {
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let base = repository_url
        .rsplit_once('/')
        .map_or(repository_url, |(base, _)| base);
    let url = format!("{base}/{filename}");
    let cache = CACHE.get_or_init(Default::default);
    if let Some(code) = cache.lock().ok().and_then(|cache| cache.get(&url).cloned()) {
        return Ok(code);
    }
    let client = Client::builder()
        .bundled_roots()
        .user_agent("Fluxa/1.0")
        .native_timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| error.to_string())?;
    let (status, body) = fetch_remote_text(&client, &url).await?;
    let code = body
        .filter(|_| (200..300).contains(&status))
        .ok_or_else(|| format!("scraper code returned HTTP {status}"))?;
    if let Ok(mut cache) = cache.lock() {
        cache.insert(url, code.clone());
    }
    Ok(code)
}

const MAX_PLUGIN_REQUESTS: usize = 80;
const MAX_PLUGIN_BYTES: usize = 32 * 1024 * 1024;

#[derive(Default)]
pub(super) struct PluginClient {
    trusted: Vec<String>,
    requests: std::sync::atomic::AtomicUsize,
    bytes: std::sync::atomic::AtomicUsize,
}

impl PluginClient {
    pub(super) fn trusting(trusted: Vec<String>) -> Self {
        Self {
            trusted,
            ..Default::default()
        }
    }
}

impl PluginHttpClient for PluginClient {
    fn trusted_authorities(&self) -> Vec<String> {
        self.trusted.clone()
    }

    fn fetch(&self, request: PluginHttpRequest) -> PluginHttpResponse {
        use std::sync::atomic::Ordering::Relaxed;
        let over_budget = self.requests.fetch_add(1, Relaxed) >= MAX_PLUGIN_REQUESTS
            || self.bytes.load(Relaxed) >= MAX_PLUGIN_BYTES;
        if over_budget {
            return PluginHttpResponse {
                error: Some("plugin request budget exceeded".to_owned()),
                ..Default::default()
            };
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let trusted = self.trusted.clone();
        let spawned = std::thread::Builder::new()
            .name("fluxa-plugin-http".to_owned())
            .spawn(move || {
                let response = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|error| error.to_string())
                    .and_then(|runtime| runtime.block_on(guarded_fetch(request, &trusted)));
                let _ = sender.send(response);
            });
        let failed = |error: String| PluginHttpResponse {
            error: Some(error),
            ..Default::default()
        };
        if spawned.is_err() {
            return failed("plugin network thread unavailable".to_owned());
        }
        match receiver.recv_timeout(Duration::from_secs(40)) {
            Ok(Ok(response)) => {
                self.bytes.fetch_add(response.body.len(), Relaxed);
                response
            }
            Ok(Err(error)) => failed(error),
            Err(_) => failed("plugin request timed out".to_owned()),
        }
    }
}

fn request_body(request: &PluginHttpRequest) -> Result<Option<Vec<u8>>, String> {
    use base64::Engine;
    match &request.body {
        Some(body) if request.body_is_base64 => base64::engine::general_purpose::STANDARD
            .decode(body)
            .map(Some)
            .map_err(|error| error.to_string()),
        Some(body) => Ok(Some(body.clone().into_bytes())),
        None => Ok(None),
    }
}

fn response_body(bytes: Vec<u8>) -> (String, Option<String>) {
    use base64::Engine;
    match String::from_utf8(bytes) {
        Ok(text) => (text, None),
        Err(error) => {
            let bytes = error.into_bytes();
            let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
            (String::from_utf8_lossy(&bytes).into_owned(), Some(encoded))
        }
    }
}

struct Sent {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
    truncated: bool,
}

#[cfg(not(any(
    target_os = "ios",
    target_os = "tvos",
    all(target_os = "linux", target_arch = "arm")
)))]
const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/137.0.0.0 Safari/537.36";

#[cfg(not(any(
    target_os = "ios",
    target_os = "tvos",
    all(target_os = "linux", target_arch = "arm")
)))]
fn missing_default_headers(request: &PluginHttpRequest) -> Vec<(&'static str, &'static str)> {
    [
        ("User-Agent", DEFAULT_USER_AGENT),
        ("Accept", "*/*"),
        ("Accept-Language", "en-US,en;q=0.9"),
    ]
    .into_iter()
    .filter(|(name, _)| {
        !request
            .headers
            .keys()
            .any(|supplied| supplied.eq_ignore_ascii_case(name))
    })
    .collect()
}

#[cfg(not(any(
    target_os = "ios",
    target_os = "tvos",
    all(target_os = "linux", target_arch = "arm")
)))]
async fn send_once(
    request: &PluginHttpRequest,
    host: &str,
    addresses: Vec<std::net::SocketAddr>,
) -> Result<Sent, String> {
    let client = wreq::Client::builder()
        .emulation(
            wreq_util::Emulation::builder()
                .profile(wreq_util::Profile::Chrome137)
                .headers(false)
                .build(),
        )
        .redirect(wreq::redirect::Policy::none())
        .resolve_to_addrs(host.to_owned(), addresses)
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| error.to_string())?;
    let method = wreq::Method::from_bytes(request.method.to_ascii_uppercase().as_bytes())
        .map_err(|error| error.to_string())?;
    let mut builder = client.request(method, request.url.as_str());
    for (name, value) in missing_default_headers(request) {
        builder = builder.header(name, value);
    }
    for (name, value) in &request.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    if let Some(body) = request_body(request)? {
        builder = builder.body(body);
    }
    let response = builder.send().await.map_err(|error| error.to_string())?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .filter_map(|(name, value)| {
            Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
        })
        .collect::<HashMap<String, String>>();
    let oversized = headers
        .get("content-length")
        .and_then(|length: &String| length.parse::<usize>().ok())
        .is_some_and(|length| length > PLUGIN_MAX_RESPONSE_BODY_BYTES);
    let mut body = Vec::new();
    let mut stream = Box::pin(response.bytes_stream());
    while !oversized && body.len() <= PLUGIN_MAX_RESPONSE_BODY_BYTES {
        match futures::StreamExt::next(&mut stream).await {
            Some(chunk) => body.extend_from_slice(&chunk.map_err(|error| error.to_string())?),
            None => break,
        }
    }
    let truncated = oversized || body.len() > PLUGIN_MAX_RESPONSE_BODY_BYTES;
    body.truncate(PLUGIN_MAX_RESPONSE_BODY_BYTES);
    Ok(Sent {
        status,
        headers,
        body,
        truncated,
    })
}

#[cfg(any(
    target_os = "ios",
    target_os = "tvos",
    all(target_os = "linux", target_arch = "arm")
))]
async fn send_once(
    request: &PluginHttpRequest,
    host: &str,
    addresses: Vec<std::net::SocketAddr>,
) -> Result<Sent, String> {
    let client = Client::builder()
        .bundled_roots()
        .user_agent("Fluxa/1.0")
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(host, &addresses)
        .native_timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| error.to_string())?;
    let method = reqwest::Method::from_bytes(request.method.to_ascii_uppercase().as_bytes())
        .map_err(|error| error.to_string())?;
    let mut builder = client.request(method, request.url.as_str());
    for (name, value) in &request.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    if let Some(body) = request_body(request)? {
        builder = builder.body(body);
    }
    let mut response = builder.send().await.map_err(|error| error.to_string())?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .filter_map(|(name, value)| {
            Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
        })
        .collect::<HashMap<String, String>>();
    let oversized = headers
        .get("content-length")
        .and_then(|length: &String| length.parse::<usize>().ok())
        .is_some_and(|length| length > PLUGIN_MAX_RESPONSE_BODY_BYTES);
    let mut body = Vec::new();
    while !oversized && body.len() <= PLUGIN_MAX_RESPONSE_BODY_BYTES {
        match response.chunk().await.map_err(|error| error.to_string())? {
            Some(chunk) => body.extend_from_slice(&chunk),
            None => break,
        }
    }
    let truncated = oversized || body.len() > PLUGIN_MAX_RESPONSE_BODY_BYTES;
    body.truncate(PLUGIN_MAX_RESPONSE_BODY_BYTES);
    Ok(Sent {
        status,
        headers,
        body,
        truncated,
    })
}

trait Transport {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<std::net::SocketAddr>, String>;
    async fn send(
        &self,
        request: &PluginHttpRequest,
        host: &str,
        addresses: Vec<std::net::SocketAddr>,
    ) -> Result<Sent, String>;
}

struct Network;

impl Transport for Network {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<std::net::SocketAddr>, String> {
        (host, port)
            .to_socket_addrs()
            .map(Iterator::collect)
            .map_err(|error| error.to_string())
    }

    async fn send(
        &self,
        request: &PluginHttpRequest,
        host: &str,
        addresses: Vec<std::net::SocketAddr>,
    ) -> Result<Sent, String> {
        send_once(request, host, addresses).await
    }
}

fn same_origin(a: &reqwest::Url, b: &reqwest::Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

fn strip_credentials(headers: &mut HashMap<String, String>) {
    headers.retain(|name, _| {
        !matches!(
            name.trim().to_ascii_lowercase().as_str(),
            "cookie" | "authorization" | "proxy-authorization"
        )
    });
}

async fn guarded_fetch(
    request: PluginHttpRequest,
    trusted: &[String],
) -> Result<PluginHttpResponse, String> {
    guarded_fetch_via(&Network, request, trusted).await
}

async fn guarded_fetch_via(
    transport: &impl Transport,
    mut request: PluginHttpRequest,
    trusted: &[String],
) -> Result<PluginHttpResponse, String> {
    for _ in 0..=MAX_REDIRECTS {
        if let Some(error) = plugin_http_request_error_trusting(&request, trusted) {
            return Err(error.to_owned());
        }
        let url = reqwest::Url::parse(&request.url).map_err(|error| error.to_string())?;
        let host = url
            .host_str()
            .ok_or("plugin URL is missing a host")?
            .to_owned();
        let port = url.port_or_known_default().unwrap_or(443);
        let mut addresses = transport.resolve(&host, port)?;
        addresses.sort_by_key(|address| address.is_ipv6());
        let trusted_host =
            plugin_authority(&request.url).is_some_and(|authority| trusted.contains(&authority));
        if addresses.is_empty()
            || (!trusted_host
                && addresses
                    .iter()
                    .any(|address| !plugin_network_address_allowed(&address.ip().to_string())))
        {
            return Err("private or loopback plugin address is not allowed".to_owned());
        }
        let mut hop = request.clone();
        if let Some(clearance) = challenge::cached(&host) {
            challenge::apply(&mut hop.headers, &clearance);
        }
        let mut sent = transport.send(&hop, &host, addresses.clone()).await?;
        if is_cloudflare_challenge(
            sent.status,
            &sent.headers,
            &String::from_utf8_lossy(&sent.body),
        ) {
            challenge::forget(&host);
            let (page, solve_host) = (request.url.clone(), host.clone());
            let solved = tokio::task::spawn_blocking(move || challenge::solve(&page, &solve_host))
                .await
                .ok()
                .flatten();
            if let Some(clearance) = solved {
                challenge::apply(&mut hop.headers, &clearance);
                sent = transport.send(&hop, &host, addresses).await?;
            }
        }
        if (300..400).contains(&sent.status)
            && request.follow_redirects
            && let Some(location) = sent.headers.get("location")
        {
            let next = url.join(location).map_err(|error| error.to_string())?;
            if !same_origin(&url, &next) {
                strip_credentials(&mut request.headers);
            }
            request.url = next.to_string();
            if sent.status != 307 && sent.status != 308 {
                request.method = "GET".to_owned();
                request.body = None;
                request.body_is_base64 = false;
            }
            continue;
        }
        if sent.truncated {
            return Err("plugin response body exceeds limit".to_owned());
        }
        let (body, body_base64) = response_body(sent.body);
        return Ok(PluginHttpResponse {
            status: sent.status,
            url: request.url,
            headers: sent.headers,
            body,
            body_base64,
            ok: (200..300).contains(&sent.status),
            error: None,
        });
    }
    Err("too many plugin redirects".to_owned())
}

pub(crate) fn stream_request_headers(url: &str) -> Vec<(String, String)> {
    let base = challenge::stored_stream_headers(url);
    let Some(host) = reqwest::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_owned))
    else {
        return base;
    };
    if challenge::solver_available()
        && !challenge::recently_clean(&host)
        && challenge::cached(&host).is_none()
    {
        let mut headers: HashMap<String, String> = base.iter().cloned().collect();
        headers.insert("Range".to_owned(), "bytes=0-0".to_owned());
        let probe = PluginHttpRequest {
            method: "GET".to_owned(),
            url: url.to_owned(),
            headers,
            follow_redirects: true,
            ..Default::default()
        };
        let probed = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()
            .map(|runtime| runtime.block_on(guarded_fetch(probe, &[])));
        if matches!(probed, Some(Ok(_))) && challenge::cached(&host).is_none() {
            challenge::mark_clean(&host);
        }
    }
    cached_stream_headers(url)
}

pub fn cached_stream_headers(url: &str) -> Vec<(String, String)> {
    let base = challenge::stored_stream_headers(url);
    let host = reqwest::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_owned));
    match host.and_then(|host| challenge::cached(&host)) {
        Some(clearance) => challenge::merged_headers(&base, &clearance),
        None => base,
    }
}

#[cfg(test)]
mod tests {
    use super::{Sent, Transport, guarded_fetch_via, missing_default_headers, split_episode_id};
    use fluxa_plugin_runtime::PluginHttpRequest;
    use std::collections::HashMap;
    use std::net::{IpAddr, SocketAddr};
    use std::sync::Mutex;

    struct Fake {
        dns: HashMap<&'static str, IpAddr>,
        pages: HashMap<&'static str, (u16, Option<&'static str>, bool)>,
        seen: Mutex<Vec<(String, HashMap<String, String>)>>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                dns: HashMap::new(),
                pages: HashMap::new(),
                seen: Mutex::new(Vec::new()),
            }
        }
    }

    impl Transport for Fake {
        fn resolve(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
            let ip = self
                .dns
                .get(host)
                .copied()
                .or_else(|| host.trim_matches(['[', ']']).parse().ok())
                .ok_or("no such host")?;
            Ok(vec![SocketAddr::new(ip, port)])
        }

        async fn send(
            &self,
            request: &PluginHttpRequest,
            _host: &str,
            _addresses: Vec<SocketAddr>,
        ) -> Result<Sent, String> {
            self.seen
                .lock()
                .unwrap()
                .push((request.url.clone(), request.headers.clone()));
            let (status, location, truncated) =
                self.pages.get(request.url.as_str()).copied().ok_or("404")?;
            let mut headers = HashMap::new();
            if let Some(location) = location {
                headers.insert("location".to_owned(), location.to_owned());
            }
            Ok(Sent {
                status,
                headers,
                body: Vec::new(),
                truncated,
            })
        }
    }

    fn run(
        fake: &Fake,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<fluxa_plugin_runtime::PluginHttpResponse, String> {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(guarded_fetch_via(fake, request(url, headers), &[]))
    }

    fn request(url: &str, headers: &[(&str, &str)]) -> PluginHttpRequest {
        PluginHttpRequest {
            method: "GET".to_owned(),
            url: url.to_owned(),
            headers: headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect::<HashMap<_, _>>(),
            follow_redirects: true,
            ..Default::default()
        }
    }

    #[test]
    fn defaults_fill_only_the_headers_a_plugin_left_out() {
        let none = missing_default_headers(&request("https://www.example.com/v/1", &[]));
        assert_eq!(none.len(), 3);

        let partial = missing_default_headers(&request(
            "https://www.example.com/v/1",
            &[
                ("user-agent", "plugin"),
                ("Referer", "https://example.net/"),
            ],
        ));
        assert!(partial.iter().all(|(name, _)| *name != "User-Agent"));
        assert_eq!(partial.len(), 2);
    }

    #[test]
    fn prefixed_episode_ids_keep_their_prefix() {
        assert_eq!(
            split_episode_id("kitsu:777:1:2"),
            ("kitsu:777", Some(1), Some(2))
        );
        assert_eq!(
            split_episode_id("tt9999999:3:4"),
            ("tt9999999", Some(3), Some(4))
        );
    }

    #[test]
    fn movie_ids_are_not_split() {
        assert_eq!(split_episode_id("tmdb:12345"), ("tmdb:12345", None, None));
        assert_eq!(split_episode_id("tt9999999"), ("tt9999999", None, None));
    }

    #[test]
    fn redirect_to_internal_address_is_refused() {
        for target in [
            "http://169.254.169.254/latest/meta-data/",
            "http://127.0.0.1:8080/",
            "http://[::1]/",
            "http://[::ffff:10.0.0.1]/",
            "http://2130706433/",
        ] {
            let mut fake = Fake::new();
            fake.dns
                .insert("example.com", "93.184.216.34".parse().unwrap());
            fake.pages
                .insert("https://example.com/a", (302, Some(target), false));
            let result = run(&fake, "https://example.com/a", &[]);
            assert!(result.is_err(), "{target}");
            assert_eq!(fake.seen.lock().unwrap().len(), 1, "{target}");
        }
    }

    #[test]
    fn hostname_that_resolves_to_a_private_address_is_refused() {
        let mut fake = Fake::new();
        fake.dns
            .insert("rebind.example.com", "10.0.0.5".parse().unwrap());
        assert!(run(&fake, "https://rebind.example.com/", &[]).is_err());
        assert!(fake.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn redirect_hostname_resolving_privately_is_refused() {
        let mut fake = Fake::new();
        fake.dns
            .insert("example.com", "93.184.216.34".parse().unwrap());
        fake.dns
            .insert("inner.example.net", "192.168.0.10".parse().unwrap());
        fake.pages.insert(
            "https://example.com/a",
            (301, Some("https://inner.example.net/x"), false),
        );
        assert!(run(&fake, "https://example.com/a", &[]).is_err());
        assert_eq!(fake.seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn credentials_do_not_follow_a_cross_origin_redirect() {
        let mut fake = Fake::new();
        fake.dns
            .insert("example.com", "93.184.216.34".parse().unwrap());
        fake.dns
            .insert("example.net", "93.184.216.35".parse().unwrap());
        fake.pages.insert(
            "https://example.com/a",
            (307, Some("https://example.net/b"), false),
        );
        fake.pages
            .insert("https://example.net/b", (200, None, false));
        run(
            &fake,
            "https://example.com/a",
            &[
                ("Cookie", "s=1"),
                ("authorization", "Bearer t"),
                ("X-Token", "k"),
            ],
        )
        .unwrap();
        let seen = fake.seen.lock().unwrap();
        assert_eq!(seen[0].1.len(), 3);
        assert_eq!(seen[1].0, "https://example.net/b");
        assert_eq!(seen[1].1.keys().collect::<Vec<_>>(), ["X-Token"]);
    }

    #[test]
    fn credentials_survive_a_same_origin_redirect() {
        let mut fake = Fake::new();
        fake.dns
            .insert("example.com", "93.184.216.34".parse().unwrap());
        fake.pages
            .insert("https://example.com/a", (302, Some("/b"), false));
        fake.pages
            .insert("https://example.com/b", (200, None, false));
        run(&fake, "https://example.com/a", &[("Cookie", "s=1")]).unwrap();
        assert!(fake.seen.lock().unwrap()[1].1.contains_key("Cookie"));
    }

    #[test]
    fn oversized_response_is_an_error_not_a_short_success() {
        let mut fake = Fake::new();
        fake.dns
            .insert("example.com", "93.184.216.34".parse().unwrap());
        fake.pages
            .insert("https://example.com/big", (200, None, true));
        assert!(run(&fake, "https://example.com/big", &[]).is_err());
    }
}
