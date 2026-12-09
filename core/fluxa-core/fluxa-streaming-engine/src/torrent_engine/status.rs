use super::*;

pub(super) fn pending_status_json(state: &EngineState, link: Option<&str>) -> Value {
    let resolving = link.is_some_and(|link| add_is_pending(state, link));
    let progress = link
        .filter(|_| resolving)
        .and_then(magnet_info_hash)
        .and_then(|hash| hash.parse::<Id20>().ok())
        .and_then(|hash| state.api.session().magnet_resolve_progress(&hash));
    empty_status_json(resolving, progress)
}

pub(super) fn empty_status_json(resolving: bool, progress: Option<MagnetResolveSnapshot>) -> Value {
    json!({
        "hash": "",
        "title": "",
        "download_speed": 0.0,
        "active_peers": 0,
        "total_peers": progress.map(|p| p.seen).unwrap_or(0),
        "connecting_peers": progress.map(|p| p.connecting).unwrap_or(0),
        "progress": 0.0,
        "stat": 0,
        "stat_string": if resolving { "resolving" } else { "initializing" },
        "resolving": resolving,
        "preload": 0,
        "loaded_size": 0,
        "streamed_size": 0,
        "preload_size": 0,
        "buffered_ahead_bytes": 0,
        "playback_offset": 0,
        "file_stats": []
    })
}

pub(super) async fn status_response(
    state: &EngineState,
    id: usize,
    details: Option<TorrentDetailsResponse>,
    focus_file: Option<usize>,
) -> Json<Value> {
    let details = details.or_else(|| state.api.api_torrent_details(TorrentIdOrHash::Id(id)).ok());
    let stats = state.api.api_stats_v1(TorrentIdOrHash::Id(id)).ok();
    let file_stats = details
        .as_ref()
        .and_then(|details| details.files.as_ref())
        .map(|files| {
            files
                .iter()
                .enumerate()
                .map(|(idx, file)| json!({ "id": idx, "path": file.name, "length": file.length }))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let progress = stats
        .as_ref()
        .map(|stats| {
            if stats.total_bytes == 0 {
                0.0
            } else {
                (stats.progress_bytes as f64 / stats.total_bytes as f64) * 100.0
            }
        })
        .unwrap_or(0.0);
    if let (Some(stats), Ok(mut runtime)) = (stats.as_ref(), state.runtime.lock())
        && let Some(entry) = runtime.lifecycle.get_mut(&id)
    {
        entry.estimated_cache_bytes = stats.progress_bytes;
    }
    let download_speed = stats
        .as_ref()
        .and_then(|stats| stats.live.as_ref())
        .map(|live| live.download_speed.mbps * 1024.0 * 1024.0)
        .unwrap_or(0.0);
    let active_peers = stats
        .as_ref()
        .and_then(|stats| stats.live.as_ref())
        .map(|live| live.snapshot.peer_stats.live)
        .unwrap_or(0);
    let total_peers = stats
        .as_ref()
        .and_then(|stats| stats.live.as_ref())
        .map(|live| live.snapshot.peer_stats.seen)
        .unwrap_or(0);
    let peer_quality = state.api.api_peer_quality(TorrentIdOrHash::Id(id)).ok();
    let preload_size = state.preload_size.lock().map(|value| *value).unwrap_or(0);
    let mut window = focus_file.and_then(|file_id| playback_window_for(state, id, file_id));
    let playback_offset = window.map(|window| window.playback_offset).unwrap_or(0);
    // Fork API: verified bytes contiguous from the active HTTP Range start.
    // This is the playback buffer signal; aggregate file_progress remains
    // intentionally excluded because it may describe unrelated pieces.
    let loaded_size = focus_file
        .and_then(|file_id| {
            state
                .api
                .api_contiguous_bytes_from_with_limit(
                    TorrentIdOrHash::Id(id),
                    file_id,
                    playback_offset,
                    window
                        .map(|window| window.warm_ahead_bytes)
                        .unwrap_or(preload_size),
                )
                .ok()
                .map(|response| response.contiguous_bytes)
        })
        .unwrap_or(0);
    if let Some(mut current) = window {
        current.contiguous_ready_bytes = loaded_size;
        current.smoothed_download_bps = if current.smoothed_download_bps == 0.0 {
            download_speed
        } else {
            current.smoothed_download_bps * 0.8 + download_speed * 0.2
        };
        current.updated_at = Instant::now();
        current.was_ready |= loaded_size >= current.urgent_ahead_bytes;
        store_playback_window(state, current);
        window = Some(current);
    }
    let target_buffer_bytes = window
        .map(|window| window.urgent_ahead_bytes)
        .unwrap_or(preload_size);
    let buffered_ahead_seconds = window
        .map(|window| loaded_size as f64 * 8.0 / window.estimated_bitrate_bps.max(1) as f64)
        .unwrap_or(0.0);
    let target_buffer_seconds = window
        .map(|window| {
            window.urgent_ahead_bytes as f64 * 8.0 / window.estimated_bitrate_bps.max(1) as f64
        })
        .unwrap_or(0.0);
    let speed_to_bitrate_ratio = window
        .map(|window| {
            window.smoothed_download_bps * 8.0 / window.estimated_bitrate_bps.max(1) as f64
        })
        .unwrap_or(0.0);
    let playback_telemetry = state
        .telemetry
        .lock()
        .ok()
        .and_then(|telemetry| {
            telemetry
                .active_sessions
                .get(&id)
                .and_then(|session| telemetry.records.get(&(id, session.id.clone())).copied())
        })
        .unwrap_or_default();
    let scheduler = window.map(|window| {
        json!({
            "torrentId": window.torrent_id,
            "fileId": window.file_id,
            "urgentAheadBytes": window.urgent_ahead_bytes,
            "warmAheadBytes": window.warm_ahead_bytes,
            "contiguousReadyBytes": window.contiguous_ready_bytes,
            "seekGeneration": window.seek_generation,
            "seekElapsedMs": window.seek_started_at.map(|started| started.elapsed().as_millis() as u64),
            "windowAgeMs": window.updated_at.elapsed().as_millis() as u64,
            "wasReady": window.was_ready,
        })
    });
    let stat = match stats.as_ref().map(|stats| stats.state) {
        Some(TorrentStatsState::Live)
            if loaded_size >= target_buffer_bytes && target_buffer_bytes > 0 =>
        {
            3
        }
        Some(TorrentStatsState::Live) => 2,
        Some(TorrentStatsState::Initializing { .. }) => 0,
        Some(TorrentStatsState::Paused) => 1,
        Some(TorrentStatsState::Error) => -1,
        None => 0,
    };
    Json(json!({
        "hash": details.as_ref().map(|details| details.info_hash.clone()).unwrap_or_default(),
        "title": details.as_ref().and_then(|details| details.name.clone()).unwrap_or_default(),
        "download_speed": download_speed,
        "active_peers": active_peers,
        "total_peers": total_peers,
        "peer_connection_attempts": peer_quality.as_ref().map(|value| value.connection_attempts).unwrap_or(0),
        "peer_connections": peer_quality.as_ref().map(|value| value.connections).unwrap_or(0),
        "peer_errors": peer_quality.as_ref().map(|value| value.errors).unwrap_or(0),
        "peer_fetched_bytes": peer_quality.as_ref().map(|value| value.fetched_bytes).unwrap_or(0),
        "peer_fetched_chunks": peer_quality.as_ref().map(|value| value.fetched_chunks).unwrap_or(0),
        "progress": progress,
        "stat": stat,
        "stat_string": stats.as_ref().map(|stats| stats.state.to_string()).unwrap_or_else(|| "initializing".to_string()),
        "error": stats.as_ref().and_then(|stats| stats.error.as_deref()),
        "preload": if target_buffer_bytes == 0 { 0 } else { ((loaded_size.min(target_buffer_bytes) as f64 / target_buffer_bytes as f64) * 100.0).round() as i64 },
        "loaded_size": loaded_size,
        "streamed_size": 0,
        "preload_size": preload_size,
        "buffered_ahead_bytes": loaded_size,
        "buffered_ahead_seconds": buffered_ahead_seconds,
        "target_buffer_seconds": target_buffer_seconds,
        "estimated_bitrate": window.map(|window| window.estimated_bitrate_bps).unwrap_or(0),
        "speed_to_bitrate_ratio": speed_to_bitrate_ratio,
        "seek_generation": window.map(|window| window.seek_generation).unwrap_or(0),
        "phase": playback_phase(stats.as_ref(), loaded_size, target_buffer_bytes, window),
        "playback_offset": playback_offset,
        "requested_end": window.map(|window| window.requested_end).unwrap_or(0),
        "telemetry": {
            "downloadSpeedBps": download_speed,
            "speedToBitrateRatio": speed_to_bitrate_ratio,
            "bufferedAheadBytes": loaded_size,
            "bufferedAheadSeconds": buffered_ahead_seconds,
            "phase": playback_phase(stats.as_ref(), loaded_size, target_buffer_bytes, window),
            "scheduler": scheduler,
            "firstFrameMs": playback_telemetry.first_frame_ms,
            "stallCount": playback_telemetry.stall_count,
            "stallDurationMs": playback_telemetry.stall_duration_ms
        },
        "file_stats": file_stats
    }))
}

pub(super) fn remember_playback_window(
    state: &EngineState,
    torrent_id: usize,
    file_id: usize,
    offset: u64,
    file_len: u64,
    duration_ms: Option<u64>,
) {
    let (bitrate, urgent, warm) = playback_buffer_targets(file_len, duration_ms);
    if let Ok(mut runtime) = state.runtime.lock() {
        let windows = &mut runtime.playback_windows;
        let key = (torrent_id, file_id);
        let previous = windows.get(&key).copied();
        let seek = previous
            .map(|window| offset.abs_diff(window.playback_offset) > window.warm_ahead_bytes / 4)
            .unwrap_or(false);
        windows.insert(
            key,
            PlaybackWindow {
                torrent_id,
                file_id,
                playback_offset: offset,
                requested_end: offset.saturating_add(warm).min(file_len),
                contiguous_ready_bytes: previous
                    .map(|window| window.contiguous_ready_bytes)
                    .unwrap_or(0),
                estimated_bitrate_bps: bitrate,
                urgent_ahead_bytes: urgent,
                warm_ahead_bytes: warm,
                smoothed_download_bps: previous
                    .map(|window| window.smoothed_download_bps)
                    .unwrap_or(0.0),
                seek_generation: previous
                    .map(|window| window.seek_generation + seek as u64)
                    .unwrap_or(0),
                was_ready: previous
                    .map(|window| window.was_ready && !seek)
                    .unwrap_or(false),
                seek_started_at: seek.then(Instant::now),
                updated_at: Instant::now(),
            },
        );
    }
}

pub(super) fn playback_buffer_targets(file_len: u64, duration_ms: Option<u64>) -> (u64, u64, u64) {
    let bitrate = duration_ms
        .filter(|duration| *duration > 0)
        .map(|duration| file_len.saturating_mul(8).saturating_mul(1000) / duration)
        .unwrap_or(8 * 1024 * 1024);
    let startup_seconds = if bitrate >= 30 * 1024 * 1024 { 12 } else { 6 };
    let urgent = bitrate.saturating_mul(startup_seconds) / 8;
    let warm = bitrate.saturating_mul(45) / 8;
    (bitrate, urgent, warm)
}
