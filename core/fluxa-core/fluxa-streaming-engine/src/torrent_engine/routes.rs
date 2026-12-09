use super::*;

pub(super) async fn root() -> impl IntoResponse {
    "Fluxa Rust Torrent Engine"
}

pub(super) async fn health() -> impl IntoResponse {
    "ok"
}

pub(super) async fn update_settings(
    State(state): State<EngineState>,
    ConnectInfo(remote_addr): ConnectInfo<SocketAddr>,
    Json(settings): Json<TorrSettings>,
) -> impl IntoResponse {
    if !request_authorized(&state, remote_addr, None) {
        return error_response(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let preload_mb = settings
        .preload_size
        .or_else(|| settings.device_budget.as_ref()?.torrent_preload_mb);
    if let Some(preload_mb) = preload_mb
        && let Ok(mut preload_size) = state.preload_size.lock()
    {
        *preload_size = preload_mb.saturating_mul(1024 * 1024);
    }
    let cache_limit_mb = settings
        .cache_limit_mb
        .or_else(|| settings.device_budget.as_ref()?.torrent_cache_mb);
    if let Some(limit_mb) = cache_limit_mb
        && let Ok(mut cache_limit) = state.cache_limit_bytes.lock()
    {
        *cache_limit = (limit_mb > 0).then(|| limit_mb.saturating_mul(1024 * 1024));
    }
    enforce_cache_limit(&state).await;
    let buffer_bytes = settings
        .stream_buffer_bytes
        .or_else(|| settings.device_budget.as_ref()?.stream_reader_buffer_bytes);
    if let Some(buffer_bytes) = buffer_bytes
        && let Ok(mut buffer) = state.stream_buffer_bytes.lock()
    {
        *buffer = buffer_bytes.clamp(32 * 1024, 1024 * 1024) as usize;
    }
    (StatusCode::OK, Json(json!({}))).into_response()
}

pub(super) fn default_cache_limit_bytes() -> u64 {
    let megabytes = if cfg!(target_os = "android") {
        256
    } else {
        5 * 1024
    };
    megabytes * 1024 * 1024
}

pub(super) fn stream_buffer_size(state: &EngineState) -> usize {
    state
        .stream_buffer_bytes
        .lock()
        .map(|buffer| *buffer)
        .unwrap_or(64 * 1024)
}

pub(super) async fn torrents(
    State(state): State<EngineState>,
    ConnectInfo(remote_addr): ConnectInfo<SocketAddr>,
    Json(request): Json<TorrRequest>,
) -> Response {
    if !request_authorized(&state, remote_addr, None) {
        return error_response(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let _ = request.save_to_db;
    let action = request.action.to_ascii_lowercase();
    match action.as_str() {
        "add" => {
            match ensure_torrent(
                &state,
                request.link.as_deref(),
                request.title.as_deref(),
                request.file_id,
                Duration::from_secs(90),
            )
            .await
            {
                Ok((id, details)) => {
                    touch_torrent_lifecycle(&state, id, !request.prewarm);
                    let focus = request.file_id.or_else(|| largest_file_id(&details));
                    if !request.prewarm {
                        if let Some(file_id) = focus {
                            prioritize_stream_file(&state, id, file_id, request.role).await;
                        }
                        // A torrent restored from session persistence, or paused by
                        // an earlier deactivation, stays paused until something
                        // starts it. Adding it again is a play intent, so resume it
                        // here instead of waiting for the stream request that the
                        // player only issues once buffering has already progressed.
                        // Starting one that is already initializing restarts its
                        // storage check and leaves the torrent in Error.
                        if is_paused(&state, id) {
                            activate_torrent(&state, id).await;
                            resume_if_paused(&state, id).await;
                        }
                    } else {
                        let delayed_state = state.clone();
                        tokio::spawn(async move {
                            // Give DHT/trackers a short discovery interval, then stop
                            // transfer work. A later play request resumes this torrent.
                            tokio::time::sleep(Duration::from_secs(10)).await;
                            let should_deactivate = delayed_state
                                .runtime
                                .lock()
                                .map(|runtime| should_deactivate_prewarm(&runtime.lifecycle, id))
                                .unwrap_or(false);
                            if should_deactivate {
                                deactivate_torrent(&delayed_state, id).await;
                            }
                        });
                    }
                    status_response(&state, id, Some(details), focus)
                        .await
                        .into_response()
                }
                Err(error) => error_response(StatusCode::BAD_REQUEST, error),
            }
        }
        "get" => {
            let id = match request
                .hash
                .as_deref()
                .and_then(|hash| hash.parse::<usize>().ok())
                .or_else(|| lookup_known_link(&state, request.link.as_deref()))
            {
                Some(id) => id,
                None => {
                    return Json(pending_status_json(&state, request.link.as_deref()))
                        .into_response();
                }
            };
            if let Some(file_id) = request.file_id {
                prioritize_stream_file(&state, id, file_id, request.role).await;
            }
            touch_torrent_lifecycle(&state, id, false);
            status_response(&state, id, None, request.file_id)
                .await
                .into_response()
        }
        "rem" | "remove" | "delete" => {
            if let Some(id) = lookup_known_link(&state, request.link.as_deref()) {
                let _ = state
                    .api
                    .api_torrent_action_delete(TorrentIdOrHash::Id(id))
                    .await;
                if let Ok(mut runtime) = state.runtime.lock() {
                    runtime.known_links.retain(|_, known_id| *known_id != id);
                    runtime.prioritized_files.remove(&id);
                    runtime
                        .playback_windows
                        .retain(|(torrent_id, _), _| *torrent_id != id);
                    for session in runtime
                        .playback_sessions
                        .extract_if(|(torrent_id, _), _| *torrent_id == id)
                        .map(|(_, session)| session)
                    {
                        session.cancel.cancel();
                    }
                    runtime.lifecycle.remove(&id);
                    if runtime.active_torrent == Some(id) {
                        runtime.active_torrent = None;
                    }
                }
                cancel_torrent_root(&state, id);
                clear_playback_telemetry(&state, id);
            }
            Json(json!({})).into_response()
        }
        "deactivate" => {
            if let Some(id) = lookup_known_link(&state, request.link.as_deref()) {
                deactivate_torrent(&state, id).await;
            }
            Json(json!({})).into_response()
        }
        _ => error_response(StatusCode::BAD_REQUEST, "unsupported torrent action"),
    }
}

pub(super) async fn stream_fname(
    State(state): State<EngineState>,
    Query(query): Query<StreamQuery>,
    headers: HeaderMap,
    ConnectInfo(remote_addr): ConnectInfo<SocketAddr>,
) -> Response {
    if !request_authorized(&state, remote_addr, query.access_token.as_deref()) {
        return error_response(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let range_header = headers
        .get("Range")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("none");
    debug_log(format!(
        "[TorrServer] stream_fname link={} stat={} range={range_header}",
        &query.link[..query.link.len().min(60)],
        query.stat.is_some()
    ));

    // Stat requests return immediately. They must not start or block metadata
    // acquisition; otherwise UI polling can contend with the real stream GET.
    if query.stat.is_some() {
        if let Some(id) = lookup_known_link(&state, Some(&query.link)) {
            return status_response(&state, id, None, query.index)
                .await
                .into_response();
        }
        return Json(pending_status_json(&state, Some(&query.link))).into_response();
    }

    // Stream request: ensure_torrent does its own add+lookup. Calling it
    // once is enough — if metadata isn't ready yet, return 503 and let the
    // player retry the GET. No outer retry loop (the old 60s loop just hid
    // the latency from the user without saving any time).
    let (id, details) = match ensure_torrent(
        &state,
        Some(&query.link),
        query.title.as_deref(),
        query.index,
        Duration::from_secs(90),
    )
    .await
    {
        Ok(value) => value,
        Err(error) => {
            debug_log(format!("[TorrServer] ensure_torrent failed: {error}"));
            return error_response(StatusCode::SERVICE_UNAVAILABLE, error);
        }
    };
    let file_id = select_file_id(&details, query.index, query.filename.as_deref()).unwrap_or(0);
    debug_log(format!(
        "[TorrServer] streaming torrent={id} file={file_id} files={}",
        details.files.as_ref().map(|f| f.len()).unwrap_or(0)
    ));
    prioritize_stream_file(&state, id, file_id, query.role).await;
    activate_torrent(&state, id).await;
    resume_if_paused(&state, id).await;

    // Wait for rqbit to leave Initializing state before attempting to stream.
    // api_stream fails immediately with "invalid state: initializing" until this
    // transition happens, so polling was wasting 50ms slots per attempt.
    // wait_until_initialized uses a notify channel and fires as soon as it's ready.
    if let Ok(handle) = state.api.mgr_handle(TorrentIdOrHash::Id(id))
        && let Err(e) =
            tokio::time::timeout(Duration::from_secs(60), handle.wait_until_initialized()).await
    {
        debug_log(format!(
            "[TorrServer] wait_until_initialized timed out torrent={id}: {e}"
        ));
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "torrent init timed out");
    }

    if query.role == FileRole::Auxiliary
        && let Some(length) = details
            .files
            .as_ref()
            .and_then(|files| files.get(file_id))
            .map(|file| file.length)
        && let Ok(Some((start, end))) = parse_range(headers.get("Range"), length)
    {
        let cancellation = torrent_cancellation_token(&state, id).child_token();
        let wanted = end.saturating_sub(start).saturating_add(1);
        wait_until_cached(&state, id, file_id, start, wanted, &cancellation).await;
    }

    match state.api.api_stream(TorrentIdOrHash::Id(id), file_id).await {
        Ok(mut stream) => {
            let mut status = StatusCode::OK;
            let mut output_headers = HeaderMap::new();
            output_headers.insert("Accept-Ranges", HeaderValue::from_static("bytes"));
            if let Ok(mime) = state
                .api
                .torrent_file_mime_type(TorrentIdOrHash::Id(id), file_id)
                && let Ok(value) = HeaderValue::from_str(mime)
            {
                output_headers.insert("Content-Type", value);
            }
            let total_len = stream.len();
            match parse_range(headers.get("Range"), total_len) {
                Ok(Some((start, end))) => {
                    let length = end.saturating_sub(start).saturating_add(1);
                    let probe = is_probe_range(&state, id, file_id, start, length);
                    let auxiliary = query.role == FileRole::Auxiliary;
                    let cancellation = if probe || auxiliary {
                        torrent_cancellation_token(&state, id).child_token()
                    } else {
                        let cancellation = playback_session_for(&state, id, file_id, start);
                        remember_playback_window(
                            &state,
                            id,
                            file_id,
                            start,
                            total_len,
                            query.duration_ms,
                        );
                        set_streaming_window(&state, id, file_id, start);
                        cancellation
                    };
                    if let Err(error) = stream.seek(SeekFrom::Start(start)).await {
                        debug_log(format!(
                            "[TorrServer] seek failed torrent={id} file={file_id} start={start} len={total_len}: {error}"
                        ));
                        return error_response(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "failed to seek stream",
                        );
                    }
                    status = StatusCode::PARTIAL_CONTENT;
                    insert_header(&mut output_headers, "Content-Length", length.to_string());
                    insert_header(
                        &mut output_headers,
                        "Content-Range",
                        format!("bytes {start}-{end}/{total_len}"),
                    );
                    let body = Body::from_stream(ReaderStream::with_capacity(
                        TrackedReader::new(
                            CancellableReader::new(stream.take(length), cancellation),
                            length,
                            id,
                            file_id,
                            start,
                        ),
                        stream_buffer_size(&state),
                    ));
                    (status, output_headers, body).into_response()
                }
                Ok(None) => {
                    let cancellation = if query.role == FileRole::Auxiliary {
                        torrent_cancellation_token(&state, id).child_token()
                    } else {
                        let cancellation = playback_session_for(&state, id, file_id, 0);
                        remember_playback_window(
                            &state,
                            id,
                            file_id,
                            0,
                            total_len,
                            query.duration_ms,
                        );
                        set_streaming_window(&state, id, file_id, 0);
                        cancellation
                    };
                    insert_header(&mut output_headers, "Content-Length", total_len.to_string());
                    let body = Body::from_stream(ReaderStream::with_capacity(
                        TrackedReader::new(
                            CancellableReader::new(stream, cancellation),
                            total_len,
                            id,
                            file_id,
                            0,
                        ),
                        stream_buffer_size(&state),
                    ));
                    (status, output_headers, body).into_response()
                }
                Err(()) => range_not_satisfiable_response(total_len),
            }
        }
        Err(e) => {
            debug_log(format!(
                "[TorrServer] api_stream failed torrent={id} file={file_id}: {e:#}"
            ));
            error_response(StatusCode::NOT_FOUND, format!("{e:#}"))
        }
    }
}
