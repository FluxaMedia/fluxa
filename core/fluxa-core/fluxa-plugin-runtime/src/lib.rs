mod crypto_bridge;
mod dom_bridge;
mod host_functions;
mod pow_bridge;
mod provider_exec;
mod scraper_exec;
mod settings_layout;
mod transpile;
mod web_compat;

use fluxa_core::addons::plugin_network::is_public_plugin_host;
pub use fluxa_core::addons::plugin_network::{
    plugin_network_address_allowed, plugin_network_address_bytes_allowed, plugin_url_allowed,
};
use scraper_exec::run;
use serde::{Deserialize, Serialize};
use settings_layout::run_settings_layout;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};
use url::Url;

pub(crate) const PLUGIN_TIMEOUT_SECS: u64 = if cfg!(test) { 4 } else { 60 };
pub(crate) const PLUGIN_MEMORY_LIMIT: usize = if cfg!(target_os = "android") {
    96 * 1024 * 1024
} else {
    256 * 1024 * 1024
};
pub(crate) const PLUGIN_STACK_LIMIT: usize = 1024 * 1024;
pub const PLUGIN_MAX_REQUEST_BODY_BYTES: usize = 1_048_576;
pub const PLUGIN_MAX_RESPONSE_BODY_BYTES: usize = 8 * 1_048_576;

pub(crate) fn plugin_memory_limit() -> usize {
    static LIMIT: OnceLock<usize> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var("FLUXA_PLUGIN_MEMORY_LIMIT_MB")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .map(|mb| mb.clamp(32, 512) * 1024 * 1024)
            .unwrap_or(PLUGIN_MEMORY_LIMIT)
    })
}

fn plugin_runtime() -> Result<&'static tokio::runtime::Runtime, String> {
    static RUNTIME: OnceLock<Result<tokio::runtime::Runtime, String>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

struct ScraperJob {
    client: Arc<dyn PluginHttpClient>,
    code: String,
    repository_url: String,
    scraper_id: String,
    scraper_settings_json: String,
    tmdb_id: String,
    media_type: String,
    season: Option<i32>,
    episode: Option<i32>,
    result: Sender<Result<String, String>>,
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    provider_call: Option<(String, String)>,
}

struct ScraperWorker {
    jobs: tokio::sync::mpsc::Sender<ScraperJob>,
}

fn plugin_worker_count() -> usize {
    let default = if cfg!(target_os = "android") {
        6
    } else {
        std::thread::available_parallelism()
            .map(|cores| cores.get().clamp(1, 4))
            .unwrap_or(2)
    };
    std::env::var("FLUXA_PLUGIN_WORKERS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| (1..=8).contains(value))
        .unwrap_or(default)
}

fn scraper_workers() -> &'static [ScraperWorker] {
    static WORKERS: OnceLock<Vec<ScraperWorker>> = OnceLock::new();
    WORKERS.get_or_init(|| {
        (0..plugin_worker_count())
            .filter_map(|index| {
                let (jobs, mut receiver) = tokio::sync::mpsc::channel::<ScraperJob>(4);
                let name = format!("fluxa-plugin-worker-{index}");
                std::thread::Builder::new()
                    .name(name)
                    .spawn(move || {
                        let runtime = tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()
                            .ok()?;
                        let local = tokio::task::LocalSet::new();
                        local.block_on(&runtime, async move {
                            while let Some(job) = receiver.recv().await {
                                if job.cancelled.load(Ordering::Acquire)
                                    || Instant::now() >= job.deadline
                                {
                                    let _ = job.result.send(Err("plugin job expired".to_string()));
                                    continue;
                                }
                                let remaining =
                                    job.deadline.saturating_duration_since(Instant::now());
                                let cancelled = job.cancelled.clone();
                                let provider_call = job.provider_call;
                                let work = async move {
                                    if let Some((method, args)) = provider_call {
                                        return provider_exec::run(
                                            job.client,
                                            job.code,
                                            format!("{}\u{1f}{}", job.repository_url, job.scraper_id),
                                            job.scraper_settings_json,
                                            method,
                                            args,
                                        )
                                        .await;
                                    }
                                    run(
                                        job.client,
                                        job.code,
                                        format!("{}\u{1f}{}", job.repository_url, job.scraper_id),
                                        job.scraper_id,
                                        job.scraper_settings_json,
                                        job.tmdb_id,
                                        job.media_type,
                                        job.season,
                                        job.episode,
                                    )
                                    .await
                                };
                                let result = tokio::select! {
                                    result = tokio::time::timeout(remaining, work) => result.unwrap_or_else(|_| Err("plugin timed out".to_string())),
                                    _ = async {
                                        while !cancelled.load(Ordering::Acquire) {
                                            tokio::time::sleep(Duration::from_millis(50)).await;
                                        }
                                    } => Err("plugin job cancelled".to_string()),
                                };
                                let _ = job.result.send(result);
                            }
                        });
                        Some(())
                    })
                    .ok()?;
                Some(ScraperWorker { jobs })
            })
            .collect()
    })
}

pub fn plugin_authority(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let host = parsed
        .host_str()?
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    Some(format!("{host}:{}", parsed.port_or_known_default()?))
}

pub fn plugin_http_request_error(request: &PluginHttpRequest) -> Option<&'static str> {
    plugin_http_request_error_trusting(request, &[])
}

pub fn plugin_http_request_error_trusting(
    request: &PluginHttpRequest,
    trusted: &[String],
) -> Option<&'static str> {
    if !matches!(
        request.method.to_ascii_uppercase().as_str(),
        "GET" | "HEAD" | "POST"
    ) {
        return Some("plugin request method is not allowed");
    }
    let parsed = match Url::parse(&request.url) {
        Ok(parsed) => parsed,
        Err(_) => return Some("invalid plugin URL"),
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return Some("only http and https plugin URLs are allowed");
    }
    let Some(host) = parsed.host() else {
        return Some("plugin URL is missing a host");
    };
    let trusted_host =
        plugin_authority(&request.url).is_some_and(|authority| trusted.contains(&authority));
    if !trusted_host && !is_public_plugin_host(host) {
        return Some("private or loopback plugin URL is not allowed");
    }
    if let Some(body) = &request.body
        && body.len() > PLUGIN_MAX_REQUEST_BODY_BYTES
    {
        return Some("plugin request body exceeds limit");
    }
    // Nuvio-compatible scrapers commonly need Cookie, Authorization and X-* headers.
    // Keep SSRF protection at the URL/DNS layer and only reject transport headers
    // that plugins must not be allowed to forge.
    if request.headers.keys().any(|key| {
        matches!(
            key.trim().to_ascii_lowercase().as_str(),
            "host"
                | "content-length"
                | "connection"
                | "transfer-encoding"
                | "upgrade"
                | "proxy-authorization"
                | "proxy-authenticate"
                | "te"
                | "trailer"
        )
    }) {
        return Some("plugin request contains a protected transport header");
    }
    None
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginHttpRequest {
    pub method: String,
    pub url: String,
    pub headers: HashMap<String, String>,
    pub body: Option<String>,
    #[serde(default)]
    pub body_is_base64: bool,
    pub follow_redirects: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginHttpResponse {
    pub status: u16,
    pub url: String,
    pub headers: HashMap<String, String>,
    pub body: String,
    #[serde(default)]
    pub body_base64: Option<String>,
    pub ok: bool,
    pub error: Option<String>,
}

pub trait PluginHttpClient: Send + Sync {
    /// Before every connection, resolve the requested host and reject every
    /// loopback, private, link-local, or unspecified A/AAAA result. Apply the
    /// same check to every redirect target to prevent DNS rebinding and redirect
    /// based SSRF; this core-side policy can only inspect the original URL.
    fn fetch(&self, request: PluginHttpRequest) -> PluginHttpResponse;

    fn trusted_authorities(&self) -> Vec<String> {
        Vec::new()
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "public scraper bridge mirrors the established FFI wire contract"
)]
pub fn execute_scraper(
    client: Arc<dyn PluginHttpClient>,
    code: String,
    repository_url: String,
    scraper_id: String,
    scraper_settings_json: String,
    tmdb_id: String,
    media_type: String,
    season: Option<i32>,
    episode: Option<i32>,
) -> Result<String, String> {
    submit_job(ScraperJob {
        client,
        code,
        repository_url,
        scraper_id,
        scraper_settings_json,
        tmdb_id,
        media_type,
        season,
        episode,
        result: mpsc::channel().0,
        deadline: Instant::now(),
        cancelled: Arc::new(AtomicBool::new(false)),
        provider_call: None,
    })
}

pub fn transpile_typescript(source: &str) -> Result<String, String> {
    transpile::typescript_to_javascript(source)
}

pub fn execute_provider(
    client: Arc<dyn PluginHttpClient>,
    code: String,
    extension_id: String,
    settings_json: String,
    method: String,
    args_json: String,
) -> Result<String, String> {
    submit_job(ScraperJob {
        client,
        code,
        repository_url: "seanime".to_string(),
        scraper_id: extension_id,
        scraper_settings_json: settings_json,
        tmdb_id: String::new(),
        media_type: String::new(),
        season: None,
        episode: None,
        result: mpsc::channel().0,
        deadline: Instant::now(),
        cancelled: Arc::new(AtomicBool::new(false)),
        provider_call: Some((method, args_json)),
    })
}

fn submit_job(mut job: ScraperJob) -> Result<String, String> {
    static NEXT_WORKER: AtomicUsize = AtomicUsize::new(0);
    let workers = scraper_workers();
    if workers.is_empty() {
        return Err("plugin worker pool unavailable".to_string());
    }
    let worker = workers
        .get(NEXT_WORKER.fetch_add(1, Ordering::Relaxed) % workers.len())
        .ok_or_else(|| "plugin worker pool unavailable".to_string())?;
    let (result, receiver) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + Duration::from_secs(PLUGIN_TIMEOUT_SECS + 5);
    job.result = result;
    job.deadline = deadline;
    job.cancelled = cancelled.clone();
    let mut job = Some(job);
    loop {
        match worker.jobs.try_reserve() {
            Ok(permit) => {
                permit.send(job.take().expect("plugin job is present"));
                break;
            }
            Err(tokio::sync::mpsc::error::TrySendError::Full(())) => {
                if Instant::now() >= deadline {
                    cancelled.store(true, Ordering::Release);
                    return Err("plugin worker queue wait timed out".to_string());
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(tokio::sync::mpsc::error::TrySendError::Closed(())) => {
                return Err("plugin worker pool closed".to_string());
            }
        }
    }
    match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            cancelled.store(true, Ordering::Release);
            Err("plugin worker result timed out".to_string())
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("plugin worker pool closed".to_string()),
    }
}

pub fn get_settings_layout(code: String, scraper_id: String) -> String {
    let Ok(rt) = plugin_runtime() else {
        return "[]".to_string();
    };
    let local = tokio::task::LocalSet::new();
    local.block_on(rt, async move {
        tokio::time::timeout(
            Duration::from_secs(PLUGIN_TIMEOUT_SECS),
            run_settings_layout(code, scraper_id),
        )
        .await
        .unwrap_or_else(|_| "[]".to_string())
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    struct MockHttpClient;

    impl PluginHttpClient for MockHttpClient {
        fn fetch(&self, _request: PluginHttpRequest) -> PluginHttpResponse {
            PluginHttpResponse {
                status: 0,
                url: String::new(),
                headers: HashMap::new(),
                body: String::new(),
                body_base64: None,
                ok: false,
                error: Some("network disabled in unit tests".to_string()),
            }
        }
    }

    fn mock_client() -> Arc<dyn PluginHttpClient> {
        Arc::new(MockHttpClient)
    }

    #[test]
    fn plugin_request_policy_rejects_private_hosts_and_credentials() {
        let mut request = PluginHttpRequest {
            url: "http://127.0.0.1/admin".to_string(),
            ..PluginHttpRequest::default()
        };
        assert!(plugin_http_request_error(&request).is_some());
        request.url = "https://example.com/".to_string();
        request
            .headers
            .insert("Authorization".to_string(), "secret".to_string());
        assert!(plugin_http_request_error(&request).is_some());
    }

    #[test]
    fn plugin_request_policy_rejects_bracketed_private_ipv6() {
        for url in [
            "http://[::1]/",
            "http://[fc00::1]/",
            "http://[fe80::1]/",
            "http://localhost./",
            "http://127.0.0.1./",
        ] {
            let request = PluginHttpRequest {
                url: url.to_string(),
                ..PluginHttpRequest::default()
            };
            assert!(plugin_http_request_error(&request).is_some(), "{url}");
        }
    }

    #[test]
    fn plugin_network_address_policy_matches_ssrf_boundaries() {
        assert!(plugin_network_address_allowed("8.8.8.8"));
        assert!(plugin_network_address_allowed("2001:4860:4860::8888"));
        for address in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "100.64.0.1",
            "169.254.1.1",
            "::1",
            "fc00::1",
            "fe80::1",
            "not-an-ip",
        ] {
            assert!(!plugin_network_address_allowed(address), "{address}");
        }
        assert!(plugin_network_address_bytes_allowed(&[8, 8, 8, 8]));
        assert!(!plugin_network_address_bytes_allowed(&[127, 0, 0, 1]));
        assert!(!plugin_network_address_bytes_allowed(&[0; 3]));
    }

    #[test]
    fn plugin_url_policy_covers_redirect_scheme_and_host() {
        assert!(plugin_url_allowed("https://example.com/path"));
        assert!(!plugin_url_allowed("file:///tmp/plugin"));
        assert!(!plugin_url_allowed("http://127.0.0.1/redirect"));
    }

    fn run_scraper(code: &str, tmdb_id: &str, media_type: &str) -> String {
        execute_scraper(
            mock_client(),
            code.to_string(),
            "test-repository".to_string(),
            "test-scraper".to_string(),
            "{}".to_string(),
            tmdb_id.to_string(),
            media_type.to_string(),
            None,
            None,
        )
        .unwrap()
    }

    #[test]
    fn scraper_can_use_cheerio_and_module_exports_without_network() {
        let code = r#"
            module.exports.getStreams = async function(tmdbId, mediaType) {
                var $ = cheerio.load('<div class="row" data-q="1080p">Alpha</div>');
                var el = $('.row');
                return [{ title: el.attr('data-q'), url: 'https://example.com/' + tmdbId + '-' + mediaType }];
            };
        "#;

        let result = run_scraper(code, "123", "movie");
        let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed[0]["title"], "1080p");
        assert_eq!(parsed[0]["url"], "https://example.com/123-movie");
    }

    #[test]
    fn scraper_that_throws_returns_empty_array_instead_of_erroring() {
        let code = r#"
            module.exports.getStreams = async function() {
                throw new Error("boom");
            };
        "#;

        let result = run_scraper(code, "1", "movie");
        assert_eq!(result, "[]");
    }

    #[test]
    fn fetch_bridge_surfaces_host_rejection_as_not_ok() {
        let code = r#"
            module.exports.getStreams = async function() {
                var res = await fetch('https://example.com/secret');
                return [{ title: 'x', url: 'https://example.com/blocked', ok: res.ok }];
            };
        "#;

        let result = run_scraper(code, "1", "movie");
        let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed[0]["ok"], false);
    }

    #[test]
    fn cryptojs_sha256_matches_known_vector() {
        let code = r#"
            module.exports.getStreams = async function() {
                var hash = CryptoJS.SHA256('abc').toString(CryptoJS.enc.Hex);
                return [{ title: hash, url: 'https://example.com/x' }];
            };
        "#;
        let result = run_scraper(code, "1", "movie");
        let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(
            parsed[0]["title"],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn cryptojs_hmac_sha256_matches_known_vector() {
        let code = r#"
            module.exports.getStreams = async function() {
                var mac = CryptoJS.HmacSHA256('The quick brown fox jumps over the lazy dog', 'key').toString(CryptoJS.enc.Hex);
                return [{ title: mac, url: 'https://example.com/x' }];
            };
        "#;
        let result = run_scraper(code, "1", "movie");
        let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(
            parsed[0]["title"],
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
    }

    #[test]
    fn cryptojs_aes_cbc_roundtrips_with_explicit_key_and_iv() {
        let code = r#"
            module.exports.getStreams = async function() {
                var key = CryptoJS.enc.Utf8.parse('0123456789abcdef');
                var iv = CryptoJS.enc.Utf8.parse('abcdef9876543210');
                var plaintext = 'secret stream url payload';
                var encrypted = CryptoJS.AES.encrypt(plaintext, key, { iv: iv });
                var decrypted = CryptoJS.AES.decrypt(encrypted, key, { iv: iv }).toString(CryptoJS.enc.Utf8);
                return [{ title: decrypted, url: 'https://example.com/x' }];
            };
        "#;
        let result = run_scraper(code, "1", "movie");
        let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed[0]["title"], "secret stream url payload");
    }

    #[test]
    fn webcrypto_subtle_digest_matches_cryptojs() {
        let code = r#"
            module.exports.getStreams = async function() {
                var buf = await crypto.subtle.digest('SHA-256', new TextEncoder().encode('abc'));
                var hex = Array.from(new Uint8Array(buf)).map(function(b) {
                    return b.toString(16).padStart(2, '0');
                }).join('');
                return [{ title: hex, url: 'https://example.com/x' }];
            };
        "#;
        let result = run_scraper(code, "1", "movie");
        let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(
            parsed[0]["title"],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn webcrypto_ecdsa_verify_accepts_a_python_produced_signature() {
        let key_hex = "3059301306072a8648ce3d020106082a8648ce3d030107034200049e6a723242258b9d87c8362fd321140b80e16d1671b5cb9b2dba3da7ccc42b82380102e3fd415ed40dfc8c4b4b218218995327daedc7eb35493f4f5b419aeaf8";
        let sig_hex = "f982b6fd52964b591329f5b503627dc1dc5b7f74ff0cf9acc840ab160636a99a526a7f11ee179e77d176827ab0035ee92653e3e7408c6c8fea3f566ec79e8c8f";
        let code = format!(
            r#"
            module.exports.getStreams = async function() {{
                function hexToBytes(hex) {{
                    var bytes = new Uint8Array(hex.length / 2);
                    for (var i = 0; i < hex.length; i += 2) bytes[i / 2] = parseInt(hex.substr(i, 2), 16);
                    return bytes;
                }}
                var keyBytes = hexToBytes('{key_hex}');
                var sigBytes = hexToBytes('{sig_hex}');
                var key = await crypto.subtle.importKey('spki', keyBytes, {{ name: 'ECDSA', namedCurve: 'P-256' }}, false, ['verify']);
                var ok = await crypto.subtle.verify({{ name: 'ECDSA', hash: 'SHA-256' }}, key, sigBytes, new TextEncoder().encode('hello plugin signature test'));
                return [{{ title: String(ok), url: 'https://example.com/x' }}];
            }};
            "#,
            key_hex = key_hex,
            sig_hex = sig_hex,
        );
        let result = run_scraper(&code, "1", "movie");
        let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed[0]["title"], "true");
    }

    #[test]
    fn scraper_id_and_settings_are_visible_as_globals() {
        let code = r#"
            module.exports.getStreams = async function() {
                return [{ title: SCRAPER_ID + ':' + SCRAPER_SETTINGS.quality, url: 'https://example.com/x' }];
            };
        "#;
        let result = execute_scraper(
            mock_client(),
            code.to_string(),
            "test-repository".to_string(),
            "my-scraper".to_string(),
            r#"{"quality":"1080p"}"#.to_string(),
            "1".to_string(),
            "movie".to_string(),
            None,
            None,
        )
        .unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed[0]["title"], "my-scraper:1080p");
    }

    #[test]
    fn seanime_provider_runs_typescript_class_and_returns_json() {
        let code = transpile_typescript(
            r#"
            class Provider {
                getSettings(): { episodeServers: string[]; supportsDub: boolean } {
                    return { episodeServers: ["main"], supportsDub: false };
                }
                async search(opts: { query: string }): Promise<{ id: string; title: string }[]> {
                    const $ = LoadDoc("<p class='t'>" + opts.query + "</p>");
                    return [{ id: "1", title: $(".t").text() }];
                }
            }
            "#,
        )
        .unwrap();
        let run = |method: &str, args: &str| {
            execute_provider(
                mock_client(),
                code.clone(),
                "ext".to_string(),
                "{}".to_string(),
                method.to_string(),
                args.to_string(),
            )
            .unwrap()
        };
        let found: serde_json::Value =
            serde_json::from_str(&run("search", r#"[{"query":"Frieren"}]"#)).unwrap();
        assert_eq!(found[0]["title"], "Frieren");
        let again: serde_json::Value = serde_json::from_str(&run("getSettings", "[]")).unwrap();
        assert_eq!(again["episodeServers"][0], "main");
    }

    #[test]
    fn settings_layout_returns_declared_field_layout() {
        let code = r#"
            module.exports.onSettings = async function() {
                return [
                    { type: 'header', label: 'General' },
                    { key: 'apiKey', type: 'text', label: 'API Key', isPassword: true },
                    {
                        key: 'quality',
                        type: 'select',
                        label: 'Preferred Quality',
                        defaultValue: '1080p',
                        options: [
                            { label: '720p', value: '720p' },
                            { label: '1080p', value: '1080p' }
                        ]
                    },
                    { key: 'enabled', type: 'toggle', label: 'Enable Feature', defaultValue: true }
                ];
            };
        "#;

        let result = get_settings_layout(code.to_string(), "my-scraper".to_string());
        let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed.as_array().unwrap().len(), 4);
        assert_eq!(parsed[1]["key"], "apiKey");
        assert_eq!(parsed[2]["options"][1]["value"], "1080p");
        assert_eq!(parsed[3]["defaultValue"], true);
    }

    struct PanickingClient;

    impl PluginHttpClient for PanickingClient {
        #[allow(clippy::panic)]
        fn fetch(&self, _request: PluginHttpRequest) -> PluginHttpResponse {
            panic!("host exploded");
        }
    }

    const FETCHING_PLUGIN: &str = r#"
        module.exports.getStreams = async function() {
            var raw = __native_fetch('https://example.com/', 'GET', '{}', null, true, false);
            return [{ title: raw, url: 'https://example.com/x' }];
        };
    "#;

    #[test]
    fn host_panic_becomes_an_error_and_workers_keep_serving() {
        for _ in 0..(plugin_worker_count() * 2 + 1) {
            let result = execute_scraper(
                Arc::new(PanickingClient),
                FETCHING_PLUGIN.to_string(),
                "panic-repo".to_string(),
                "panic".to_string(),
                "{}".to_string(),
                "1".to_string(),
                "movie".to_string(),
                None,
                None,
            );
            assert!(
                result.is_err() || result.as_deref() == Ok("[]"),
                "{result:?}"
            );
        }
        assert!(run_scraper(
            "module.exports.getStreams = async function() { return [{title:'ok',url:'https://example.com/x'}]; };",
            "1",
            "movie"
        )
        .contains("ok"));
    }

    fn run_isolated(id: &str, code: &str) -> Result<String, String> {
        execute_scraper(
            mock_client(),
            code.to_string(),
            "limits-repo".to_string(),
            id.to_string(),
            "{}".to_string(),
            "1".to_string(),
            "movie".to_string(),
            None,
            None,
        )
    }

    fn assert_stopped(id: &str, body: &str) {
        let code = format!("module.exports.getStreams = async function() {{ {body} return []; }};");
        let started = Instant::now();
        let result = run_isolated(id, &code);
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(PLUGIN_TIMEOUT_SECS + 6),
            "{id} ran {elapsed:?}"
        );
        assert!(
            result.is_err() || result.as_deref() == Ok("[]"),
            "{id}: {result:?}"
        );
    }

    #[test]
    fn infinite_loop_is_interrupted() {
        assert_stopped("loop", "while (true) {}");
    }

    #[test]
    fn runaway_allocation_is_stopped() {
        assert_stopped(
            "alloc",
            "var a = []; while (true) { a.push(new Array(1e6).fill(1)); }",
        );
    }

    #[test]
    fn string_doubling_is_stopped() {
        assert_stopped("strings", "var s = 'x'; while (true) { s = s + s; }");
    }

    #[test]
    fn deep_recursion_is_a_catchable_error() {
        assert_stopped(
            "recursion",
            "function f(n) { return f(n + 1) + 1; } try { f(0); } catch (e) {}",
        );
    }

    #[test]
    fn microtask_flood_is_interrupted() {
        assert_stopped(
            "microtasks",
            "(function f() { Promise.resolve().then(f); })(); await new Promise(function() {});",
        );
    }

    #[test]
    fn timer_flood_is_interrupted() {
        assert_stopped(
            "timers",
            "for (var i = 0; i < 1e6; i++) setTimeout(function() {}, 1); await new Promise(function() {});",
        );
    }

    #[test]
    fn plugins_do_not_see_each_others_globals() {
        run_isolated(
            "alpha",
            "globalThis.secret = 'alpha-secret'; Object.prototype.polluted = 1; Array.prototype.poisoned = 1; module.exports.getStreams = async function() { return []; };",
        )
        .unwrap();
        let seen = run_isolated(
            "beta",
            "module.exports.getStreams = async function() { return [{ title: String(typeof globalThis.secret) + ({}).polluted + [].poisoned, url: 'https://example.com/x' }]; };",
        )
        .unwrap();
        assert!(seen.contains("undefinedundefinedundefined"), "{seen}");
    }

    #[test]
    fn no_filesystem_process_or_network_globals_are_exposed() {
        let seen = run_isolated(
            "surface",
            "module.exports.getStreams = async function() { var names = ['process','require_fs','fs','Deno','Bun','std','os','XMLHttpRequest','WebSocket','importScripts','__native_fs']; var found = names.filter(function(n) { return typeof globalThis[n] !== 'undefined'; }); return [{ title: found.join(','), url: 'https://example.com/x' }]; };",
        )
        .unwrap();
        assert!(seen.contains("\"title\":\"\""), "{seen}");
    }

    #[test]
    fn context_pool_stays_bounded_and_evicted_state_is_not_reused() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            for round in 0..2 {
                for index in 0..(crate::scraper_exec::MAX_QUICKJS_PLUGIN_CONTEXTS * 3) {
                    let key = format!("pool-{index}");
                    let (_, ctx, fresh) = crate::scraper_exec::quickjs_context(&key).await.unwrap();
                    if round == 1 || index < crate::scraper_exec::MAX_QUICKJS_PLUGIN_CONTEXTS {
                        let _ = fresh;
                    }
                    ctx.async_with(async |ctx| {
                        let marker: Option<String> = ctx.globals().get("marker").ok();
                        if fresh {
                            assert!(marker.is_none(), "{key} inherited state");
                        }
                        ctx.globals().set("marker", key.clone()).unwrap();
                        Ok::<_, rquickjs::Error>(())
                    })
                    .await
                    .unwrap()
                    .unwrap();
                    assert!(
                        crate::scraper_exec::pooled_contexts()
                            <= crate::scraper_exec::MAX_QUICKJS_PLUGIN_CONTEXTS
                    );
                }
            }
        });
    }

    #[test]
    fn settings_layout_defaults_to_empty_array_when_undefined() {
        let code = r#"
            module.exports.getStreams = async function() { return []; };
        "#;

        let result = get_settings_layout(code.to_string(), "my-scraper".to_string());
        assert_eq!(result, "[]");
    }
}
