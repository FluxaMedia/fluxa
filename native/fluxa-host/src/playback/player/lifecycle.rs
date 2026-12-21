use super::*;
use crate::{NativeAction, Snapshot};
use fluxa_core::player::interrupted::Resume;

pub(super) fn log_status_change(old: &VideoStatus, new: &VideoStatus) {
    if new.has_frame && !old.has_frame {
        host_log(format!("player first frame, duration={:.1}s", new.duration));
    }
    if new.paused != old.paused {
        host_log(format!(
            "player {} at {:.1}s",
            if new.paused { "paused" } else { "resumed" },
            new.position
        ));
    }
    if new.stalled != old.stalled {
        host_log(format!(
            "player {} at {:.1}s, buffered to {:.1}s",
            if new.stalled { "stalled" } else { "recovered" },
            new.position,
            new.buffered
        ));
    }
    if new.error.is_some() && new.error != old.error {
        host_log(format!(
            "player error at {:.1}s: {}",
            new.position,
            new.error.as_deref().unwrap_or_default()
        ));
    }
}

fn remember_source(state: &mut RendererState, player: &PlayerSession) {
    let Some(snapshot) = state.session.as_ref().map(|session| session.snapshot()) else {
        return;
    };
    let Some(stream) = overlay::current_stream(player, &snapshot) else {
        return;
    };
    let bits = player.last_stats.as_ref().map_or(0.0, |stats| {
        stats.video_bitrate.unwrap_or_default() + stats.audio_bitrate.unwrap_or_default()
    });
    crate::system::speedtest::remember(state, player.title(), stream, bits);
}

pub(crate) const INTERRUPTED_KEY: &str = "interrupted_playback";

/// Writes the interrupted-playback marker away from the drawing thread. A write
/// opens the database, encrypts and waits for the storage (`synchronous = FULL`);
/// on a TV that froze the picture for 40 to 270 ms at every 30 s progress save.
/// One queue for saves and clears keeps their order, so a save can never land
/// after the clear of a closed video.
fn write_marker(session: &SessionHandle, value: Value) {
    let storage = session.storage().clone();
    #[cfg(not(target_arch = "wasm32"))]
    {
        type Write = (fluxa_effects::Storage, Value);
        static QUEUE: std::sync::OnceLock<Option<std::sync::mpsc::Sender<Write>>> =
            std::sync::OnceLock::new();
        let queue = QUEUE.get_or_init(|| {
            let (sender, receiver) = std::sync::mpsc::channel::<Write>();
            std::thread::Builder::new()
                .name("fluxa-marker".to_owned())
                .spawn(move || {
                    while let Ok((storage, value)) = receiver.recv() {
                        store_marker(&storage, &value);
                    }
                })
                .ok()
                .map(|_| sender)
        });
        if let Some(queue) = queue {
            if let Err(std::sync::mpsc::SendError((storage, value))) = queue.send((storage, value)) {
                store_marker(&storage, &value);
            }
            return;
        }
    }
    store_marker(&storage, &value);
}

fn store_marker(storage: &fluxa_effects::Storage, value: &Value) {
    if let Err(error) = storage.write_json(INTERRUPTED_KEY, value) {
        host_log(format!("interrupted playback write failed: {error}"));
    }
}

pub(crate) fn close(state: &mut RendererState) {
    let Some(player) = state.player.take() else {
        return;
    };
    host_log(format!(
        "player closed at {:.1}s of {:.1}s",
        player.status.position, player.status.duration
    ));
    if player.trailer.is_none() {
        remember_summary(state, &player);
        remember_source(state, &player);
    }
    if let Some(session) = state.session.as_ref() {
        let snapshot = session.snapshot();
        if player.overlay.scrobbling() {
            scrobble(session, &player, &snapshot, "stop", true);
        }
        let tracks = state
            .video
            .as_mut()
            .map(|video| video.tracks())
            .unwrap_or_default();
        if !player.local && player.trailer.is_none() {
            overlay::finish(&player, session, &snapshot, &tracks);
        }
        if let Some(link) = player.torrent_link.clone() {
            session.deactivate_torrent(link);
        }
        write_marker(session, Value::Null);
    }
    if let Some(video) = state.video.as_mut() {
        video.stop();
    }
    if let Some(gpu) = state.gpu.as_mut() {
        let mut renderer = gpu.egui_renderer.lock();
        for texture in player.texture.iter().chain(&player.retired_textures) {
            renderer.free_texture(texture);
        }
        drop(renderer);
        gpu.set_hdr_wanted(false);
    }
    crate::reset_ui(state);
}

pub(crate) fn restore_interrupted(state: &mut RendererState) {
    if state.interrupted_checked || state.profiles.is_some() {
        return;
    }
    let (Some(session), Some(snapshot)) = (state.session.as_ref(), state.core_snapshot.as_ref())
    else {
        return;
    };
    let refreshed = snapshot
        .pointer("/home/continueRefreshed")
        .and_then(Value::as_u64);
    if refreshed.unwrap_or(0) == 0 {
        return;
    }
    state.interrupted_checked = true;
    if state.player.is_some() {
        return;
    }
    let Ok(Some(marker)) = session.storage().read_json(INTERRUPTED_KEY) else {
        return;
    };
    if marker.is_null() {
        return;
    }
    let watching = snapshot
        .pointer("/home/continueWatching")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let profile = snapshot
        .pointer("/profile/active")
        .cloned()
        .unwrap_or_default();
    match fluxa_core::player::interrupted::resume(&marker, watching, &profile) {
        Resume::Restore(item) => {
            host_log("restoring interrupted playback into the mini player");
            state
                .pending_native_actions
                .push(NativeAction::StartPlayback { item });
        }
        Resume::Drop => {
            write_marker(session, Value::Null);
        }
        Resume::Keep => {}
    }
}

/// Metadata add-ons may number episodes under another service's id (a `tt` show
/// with `kitsu:` episodes), so the show's own episode list counts as well.
pub(crate) fn video_belongs_to(video: &str, meta: &Value) -> bool {
    let id = meta.get("id").and_then(Value::as_str).unwrap_or_default();
    id.is_empty()
        || video == id
        || video
            .strip_prefix(id)
            .is_some_and(|rest| rest.starts_with(':'))
        || meta
            .get("videos")
            .and_then(Value::as_array)
            .is_some_and(|videos| {
                videos
                    .iter()
                    .any(|entry| entry.get("id").and_then(Value::as_str) == Some(video))
            })
}

pub(super) fn save_progress(session: &SessionHandle, player: &PlayerSession, snapshot: &Snapshot) {
    if player.local || player.status.duration <= 0.0 || player.status.position < 5.0 {
        return;
    }
    let began = Instant::now();
    let last_video = snapshot
        .pointer("/player/currentVideoId")
        .filter(|video| video_belongs_to(video.as_str().unwrap_or_default(), &player.meta));
    let profile = session.active_profile();
    let stream = overlay::current_stream(player, snapshot);
    let marker = fluxa_core::player::interrupted::marker(
        profile
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        &player.meta,
        last_video.and_then(Value::as_str),
        stream,
    );
    if let Some(marker) = marker {
        write_marker(session, marker);
    }
    let command = json!({
        "type": "savePlaybackProgressRequested",
        "profile": profile,
        "meta": player.meta,
        "timeOffset": player.status.position as i64,
        "duration": player.status.duration as i64,
        "lastVideoId": last_video,
        "lastEpisodeName": player.episode_title,
        "lastEpisodeThumbnail": player.episode_image,
        "lastEpisodeOverview": player.synopsis,
        "lastStreamIndex": snapshot.pointer("/player/currentStreamIndex"),
        "lastStreamUrl": stream.and_then(|stream| stream.get("playableUrl").or_else(|| stream.get("url"))),
        "lastStreamTitle": stream.and_then(|stream| stream.get("title").or_else(|| stream.get("name"))),
    });
    if let Err(error) = session.dispatch(command) {
        host_log(format!("core dispatch failed: {error}"));
    }
    let took = began.elapsed().as_millis();
    if took >= 8 {
        host_log(format!("progress save held the drawing thread for {took} ms"));
    }
}

pub(super) fn scrobble(
    session: &SessionHandle,
    player: &PlayerSession,
    snapshot: &Snapshot,
    action: &str,
    closing: bool,
) {
    let item_id = snapshot
        .pointer("/player/currentVideoId")
        .or_else(|| player.meta.get("id"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if player.local || item_id.is_empty() || player.status.duration <= 0.0 {
        return;
    }
    let command = json!({
        "type": "scrobbleRequested",
        "token": "",
        "metaType": player.meta.get("type").and_then(Value::as_str).unwrap_or("movie"),
        "itemId": item_id,
        "progress": player.status.position / player.status.duration * 100.0,
        "actionName": action,
        "profile": session.active_profile(),
        "meta": player.meta,
        "positionMs": (player.status.position * 1000.0) as i64,
        "durationMs": (player.status.duration * 1000.0) as i64,
        "closing": closing,
    });
    if let Err(error) = session.dispatch(command) {
        host_log(format!("core dispatch failed: {error}"));
    }
}
