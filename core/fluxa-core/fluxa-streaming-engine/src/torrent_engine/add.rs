use super::*;

pub(super) async fn restart_torrent(state: &EngineState, id: usize) {
    if let Ok(mut runtime) = state.runtime.lock() {
        runtime.prioritized_files.remove(&id);
    }
    let _ = state
        .api
        .api_torrent_action_pause(TorrentIdOrHash::Id(id))
        .await;
    resume_if_paused(state, id).await;
}

pub(super) fn is_paused(state: &EngineState, id: usize) -> bool {
    matches!(
        state
            .api
            .api_stats_v1(TorrentIdOrHash::Id(id))
            .ok()
            .map(|stats| stats.state),
        Some(TorrentStatsState::Paused)
    )
}

pub(super) async fn resume_if_paused(state: &EngineState, id: usize) {
    if is_paused(state, id) {
        let _ = state
            .api
            .api_torrent_action_start(TorrentIdOrHash::Id(id))
            .await;
    }
}

pub(super) fn magnet_info_hash(link: &str) -> Option<String> {
    let marker = "xt=urn:btih:";
    let start = link.find(marker)? + marker.len();
    let hash: String = link[start..]
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    (hash.len() == 40).then(|| hash.to_ascii_lowercase())
}

pub(super) fn find_torrent_by_info_hash(state: &EngineState, hash: &str) -> Option<usize> {
    state
        .api
        .api_torrent_list_ext(ApiTorrentListOpts { with_stats: false })
        .torrents
        .into_iter()
        .find(|torrent| torrent.info_hash.eq_ignore_ascii_case(hash))
        .and_then(|torrent| torrent.id)
}

pub(super) async fn ensure_torrent(
    state: &EngineState,
    link: Option<&str>,
    title: Option<&str>,
    only_file: Option<usize>,
    metadata_timeout: Duration,
) -> Result<(usize, TorrentDetailsResponse), String> {
    let link = link
        .map(str::trim)
        .filter(|link| !link.is_empty())
        .ok_or_else(|| "missing torrent link".to_string())?;
    if let Some(id) = lookup_known_link(state, Some(link)) {
        let details = state
            .api
            .api_torrent_details(TorrentIdOrHash::Id(id))
            .map_err(|error| format!("{error:#}"))?;
        return Ok((id, details));
    }

    // The link map only knows what this process added. A torrent restored from
    // session persistence, or the same one behind a magnet with a different
    // tracker list, would otherwise be resolved from peers all over again.
    if let Some(id) =
        magnet_info_hash(link).and_then(|hash| find_torrent_by_info_hash(state, &hash))
    {
        remember_link(state, link, id);
        let details = state
            .api
            .api_torrent_details(TorrentIdOrHash::Id(id))
            .map_err(|error| format!("{error:#}"))?;
        return Ok((id, details));
    }

    // Metadata acquisition only serializes per link. Different magnets can
    // resolve in parallel while a duplicate request joins this operation.
    let link_lock = {
        let mut in_flight = state.in_flight_adds.lock().await;
        in_flight
            .entry(link.to_string())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    };
    let lock_timeout = metadata_timeout
        .checked_add(Duration::from_secs(5))
        .unwrap_or(metadata_timeout);
    let _add_guard = match tokio::time::timeout(lock_timeout, link_lock.lock()).await {
        Ok(guard) => guard,
        Err(_) => return Err("torrent add already in progress".to_string()),
    };
    if let Some(id) = lookup_known_link(state, Some(link)) {
        let details = state
            .api
            .api_torrent_details(TorrentIdOrHash::Id(id))
            .map_err(|error| format!("{error:#}"))?;
        return Ok((id, details));
    }

    let mut options = AddTorrentOptions {
        overwrite: true,
        output_folder: Some(state.output_dir.to_string_lossy().into_owned()),
        peer_opts: Some(PeerConnectionOptions {
            connect_timeout: Some(Duration::from_secs(4)),
            read_write_timeout: Some(Duration::from_secs(20)),
            ..Default::default()
        }),
        ..Default::default()
    };
    // Limit rqbit initialization to just the target file so the Initializing
    // hash-check covers one file instead of every file in the torrent.
    if let Some(file_id) = only_file {
        options.only_files = Some(vec![file_id]);
    }
    set_add_pending(state, link, true);
    let add_started = std::time::Instant::now();
    let response = tokio::time::timeout(
        metadata_timeout,
        state
            .api
            .api_add_torrent(AddTorrent::Url(link.to_string().into()), Some(options)),
    )
    .await;
    let response = match response {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => {
            set_add_pending(state, link, false);
            return Err(format!("{error:#}"));
        }
        Err(_) => {
            set_add_pending(state, link, false);
            debug_log(format!(
                "[TorrServer][timing] metadata timed out after {:?} link={}",
                add_started.elapsed(),
                &link[..link.len().min(80)]
            ));
            return Err("torrent metadata timed out".to_string());
        }
    };
    let Some(id) = response.id else {
        set_add_pending(state, link, false);
        return Err("torrent metadata is not ready".to_string());
    };
    debug_log(format!(
        "[TorrServer][timing] metadata ready in {:?} torrent={id}",
        add_started.elapsed()
    ));
    remember_link(state, link, id);
    if let Some(title) = title {
        remember_link(state, title, id);
    }
    set_add_pending(state, link, false);
    Ok((id, response.details))
}

pub(super) fn stable_peer_port(path: &std::path::Path) -> u16 {
    let bind = |port| std::net::TcpListener::bind((std::net::Ipv6Addr::UNSPECIFIED, port));
    let saved = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .filter(|&port| port != 0 && bind(port).is_ok());
    if let Some(port) = saved {
        return port;
    }
    let port = bind(0)
        .and_then(|listener| listener.local_addr())
        .map(|addr| addr.port())
        .unwrap_or(0);
    let _ = std::fs::write(path, port.to_string());
    port
}

pub(super) fn set_add_pending(state: &EngineState, link: &str, pending: bool) {
    if let Ok(mut pending_adds) = state.pending_adds.lock() {
        if pending {
            pending_adds.insert(link.to_string());
        } else {
            pending_adds.remove(link);
        }
    }
}

pub(super) fn add_is_pending(state: &EngineState, link: &str) -> bool {
    state
        .pending_adds
        .lock()
        .map(|pending| pending.contains(link.trim()))
        .unwrap_or(false)
}
