mod routes;
use routes::*;
mod add;
use add::*;
mod status;
use status::*;

use axum::body::Body;
use axum::extract::{Query, State, connect_info::ConnectInfo};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use librqbit::api::{ApiTorrentListOpts, TorrentDetailsResponse, TorrentIdOrHash};
use librqbit::dht::{DhtPersistenceConfig, Id20};
use librqbit::{
    AddTorrent, AddTorrentOptions, Api, DhtSessionConfig, ListenerMode, ListenerOptions,
    MagnetResolveSnapshot, PeerConnectionOptions, Session, SessionOptions,
    SessionPersistenceConfig, TorrentStatsState,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::SeekFrom;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::oneshot;
use tokio_util::io::ReaderStream;
use tokio_util::sync::CancellationToken;

mod lifecycle;
mod protocol;
mod stream_reader;
mod telemetry;

use lifecycle::*;
use protocol::*;
use stream_reader::{CancellableReader, TrackedReader};

#[derive(Clone, Copy)]
struct PlaybackWindow {
    torrent_id: usize,
    file_id: usize,
    playback_offset: u64,
    requested_end: u64,
    contiguous_ready_bytes: u64,
    estimated_bitrate_bps: u64,
    urgent_ahead_bytes: u64,
    warm_ahead_bytes: u64,
    smoothed_download_bps: f64,
    seek_generation: u64,
    was_ready: bool,
    seek_started_at: Option<Instant>,
    updated_at: Instant,
}

#[derive(Clone)]
struct PlaybackSession {
    generation: u64,
    cancel: CancellationToken,
}

#[derive(Default, Clone, Copy)]
struct PlaybackTelemetry {
    first_frame_ms: Option<u64>,
    stall_count: u64,
    stall_duration_ms: u64,
}

#[derive(Clone)]
struct ActiveTelemetrySession {
    id: String,
    generation: u64,
}

#[derive(Default)]
struct TelemetryState {
    active_sessions: HashMap<usize, ActiveTelemetrySession>,
    records: HashMap<(usize, String), PlaybackTelemetry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TelemetryEvent {
    link: String,
    session_id: String,
    session_generation: u64,
    event: String,
    elapsed_ms: Option<u64>,
}

#[derive(Clone)]
struct EngineState {
    api: Api,
    output_dir: PathBuf,
    preload_size: Arc<Mutex<u64>>,
    stream_buffer_bytes: Arc<Mutex<usize>>,
    runtime: Arc<Mutex<TorrentRuntimeState>>,
    telemetry: Arc<Mutex<TelemetryState>>,
    cache_limit_bytes: Arc<Mutex<Option<u64>>>,
    in_flight_adds: Arc<AsyncMutex<HashMap<String, Arc<AsyncMutex<()>>>>>,
    pending_adds: Arc<Mutex<HashSet<String>>>,
    access_token: Arc<String>,
}

struct TorrentServerHandle {
    generation: u64,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

static TORRENT_SERVER: OnceLock<Mutex<Option<TorrentServerHandle>>> = OnceLock::new();
static TORRENT_GENERATION: AtomicU64 = AtomicU64::new(0);

fn torrent_server_handle() -> &'static Mutex<Option<TorrentServerHandle>> {
    TORRENT_SERVER.get_or_init(|| Mutex::new(None))
}

static LOG_SINK: OnceLock<fn(&str)> = OnceLock::new();

pub fn set_log_sink(sink: fn(&str)) {
    let _ = LOG_SINK.set(sink);
}

fn event_log(message: impl AsRef<str>) {
    match LOG_SINK.get() {
        Some(sink) => sink(message.as_ref()),
        None => debug_log(message),
    }
}

fn debug_log(message: impl AsRef<str>) {
    if std::env::var_os("FLUXA_TORRENT_DEBUG").is_some() {
        eprintln!("{}", message.as_ref());
    }
}

fn join_with_timeout(thread: thread::JoinHandle<()>, timeout: Duration) {
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    thread::spawn(move || {
        let _ = thread.join();
        let _ = done_tx.send(());
    });
    if done_rx.recv_timeout(timeout).is_err() {
        debug_log(format!(
            "[TorrServer] teardown did not finish within {timeout:?}, continuing without waiting"
        ));
    }
}

pub fn start_torrent_server(
    cache_dir: &str,
    preferred_port: i32,
    access_token: &str,
) -> Option<String> {
    let mut guard = torrent_server_handle().lock().ok()?;
    if let Some(mut handle) = guard.take() {
        let teardown_start = std::time::Instant::now();
        if let Some(stop) = handle.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = handle.thread.take() {
            join_with_timeout(thread, Duration::from_secs(5));
        }
        debug_log(format!(
            "[TorrServer] previous server torn down in {:?}",
            teardown_start.elapsed()
        ));
    }
    let bootstrap_start = std::time::Instant::now();

    let cache_dir = PathBuf::from(cache_dir);
    std::fs::create_dir_all(&cache_dir).ok()?;
    let dht_config = DhtPersistenceConfig {
        dump_interval: Some(Duration::from_secs(60)),
        config_filename: Some(cache_dir.parent()?.join("torrent-dht.json")),
    };
    let bind_port = preferred_port.clamp(0, u16::MAX as i32) as u16;
    let peer_port = stable_peer_port(&cache_dir.parent()?.join("torrent-peer-port"));
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<u16, String>>();
    let thread_cache_dir = cache_dir.clone();
    let thread_dht_config = dht_config;
    let thread_access_token = access_token.trim().to_string();

    let thread = thread::spawn(move || {
        let worker_threads = torrent_worker_threads();
        let concurrent_init_limit = if cfg!(target_os = "android") { 2 } else { 4 };
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(worker_threads)
            .build()
        {
            Ok(runtime) => runtime,
            Err(error) => {
                let _ = ready_tx.send(Err(error.to_string()));
                return;
            }
        };

        runtime.block_on(async move {
            let options = SessionOptions {
                dht: Some(DhtSessionConfig {
                    persistence: Some(thread_dht_config),
                    ..Default::default()
                }),
                fastresume: true,
                persistence: Some(SessionPersistenceConfig::Json {
                    folder: Some(thread_cache_dir.join("session")),
                }),
                listen: Some(ListenerOptions {
                    mode: ListenerMode::TcpAndUtp,
                    listen_addr: (std::net::Ipv6Addr::UNSPECIFIED, peer_port).into(),
                    enable_upnp_port_forwarding: true,
                    ..Default::default()
                }),
                peer_limit: Some(200),
                disable_upload: true,
                concurrent_init_limit: Some(concurrent_init_limit),
                trackers: [
                    "udp://tracker.opentrackr.org:1337/announce",
                    "udp://open.demonii.com:1337/announce",
                    "udp://exodus.desync.com:6969/announce",
                    "udp://open.stealth.si:80/announce",
                    "udp://tracker.torrent.eu.org:451/announce",
                ]
                .iter()
                .filter_map(|s| s.parse().ok())
                .collect(),
                ..Default::default()
            };

            let session = match tokio::time::timeout(
                Duration::from_secs(18),
                Session::new_with_opts(thread_cache_dir.clone(), options),
            )
            .await
            {
                Ok(Ok(session)) => session,
                Ok(Err(error)) => {
                    let _ = ready_tx.send(Err(format!("{error:#}")));
                    return;
                }
                Err(_) => {
                    let _ = ready_tx.send(Err("torrent session init timed out".to_string()));
                    return;
                }
            };

            let listener = match TcpListener::bind(("0.0.0.0", bind_port)).await {
                Ok(listener) => listener,
                Err(error) => {
                    let _ = ready_tx.send(Err(error.to_string()));
                    return;
                }
            };
            let port = match listener.local_addr() {
                Ok(addr) => addr.port(),
                Err(error) => {
                    let _ = ready_tx.send(Err(error.to_string()));
                    return;
                }
            };

            let state = EngineState {
                api: Api::new(session, None),
                output_dir: thread_cache_dir,
                preload_size: Arc::new(Mutex::new(10 * 1024 * 1024)),
                stream_buffer_bytes: Arc::new(Mutex::new(64 * 1024)),
                runtime: Arc::new(Mutex::new(TorrentRuntimeState::default())),
                telemetry: Arc::new(Mutex::new(TelemetryState::default())),
                cache_limit_bytes: Arc::new(Mutex::new(Some(default_cache_limit_bytes()))),
                in_flight_adds: Arc::new(AsyncMutex::new(HashMap::new())),
                pending_adds: Arc::new(Mutex::new(HashSet::new())),
                access_token: Arc::new(thread_access_token),
            };
            tokio::spawn(telemetry::peer_stats_logger(state.clone()));
            tokio::spawn(prewarm_reaper(state.clone()));
            tokio::spawn(peer_watchdog(state.clone()));
            let app = Router::new()
                .route("/", get(root))
                .route("/health", get(health))
                .route("/settings", post(update_settings))
                .route("/torrents", post(torrents))
                .route("/telemetry", post(telemetry::record_telemetry))
                .route("/stream/fname", get(stream_fname))
                .with_state(state);

            let server = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            );
            let _ = ready_tx.send(Ok(port));
            tokio::select! {
                _ = server => {}
                _ = stop_rx => {}
            }
        });
        runtime.shutdown_timeout(Duration::from_secs(2));
    });

    match ready_rx.recv_timeout(Duration::from_secs(20)) {
        Ok(Ok(port)) => {
            debug_log(format!(
                "[TorrServer] new server bootstrapped in {:?}",
                bootstrap_start.elapsed()
            ));
            let generation = TORRENT_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
            *guard = Some(TorrentServerHandle {
                generation,
                stop: Some(stop_tx),
                thread: Some(thread),
            });
            serde_json::to_string(&json!({
                "url": format!("http://127.0.0.1:{port}"),
                "port": port,
                "cacheDir": cache_dir.to_string_lossy(),
                "generation": generation
            }))
            .ok()
        }
        Ok(Err(error)) => {
            debug_log(format!("[TorrServer] startup failed: {error}"));
            let _ = stop_tx.send(());
            join_with_timeout(thread, Duration::from_secs(5));
            None
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            debug_log("[TorrServer] startup timed out");
            let _ = stop_tx.send(());
            None
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            join_with_timeout(thread, Duration::from_secs(5));
            None
        }
    }
}

/// Stops the running torrent server. If `expected_generation` is given, the
/// stop is a no-op when a newer server has already replaced the one the
/// caller meant to stop (e.g. a stale stop racing a fast replay's start) —
/// otherwise a stop issued for an old session could tear down the session
/// that superseded it.
pub fn stop_torrent_server(expected_generation: Option<u64>) -> bool {
    let mut guard = match torrent_server_handle().lock() {
        Ok(guard) => guard,
        Err(_) => return false,
    };
    if let Some(expected) = expected_generation
        && guard.as_ref().map(|h| h.generation) != Some(expected)
    {
        return false;
    }
    let Some(mut handle) = guard.take() else {
        return false;
    };
    if let Some(stop) = handle.stop.take() {
        let _ = stop.send(());
    }
    if let Some(thread) = handle.thread.take() {
        join_with_timeout(thread, Duration::from_secs(5));
    }
    true
}

mod http;

use http::*;

#[cfg(test)]
mod tests;
