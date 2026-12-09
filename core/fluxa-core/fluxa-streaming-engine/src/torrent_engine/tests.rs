use super::http::update_file_focus;
use super::telemetry::apply_telemetry_event;
use super::{
    ActiveTelemetrySession, CancellableReader, FileRole, PlaybackTelemetry, PlaybackWindow,
    TelemetryEvent, TelemetryState, TorrentFileFocus, TorrentLifecycle,
    clear_telemetry_for_torrent, is_probe_for_window, magnet_info_hash, parse_range,
    playback_buffer_targets, should_deactivate_prewarm,
};
use axum::http::HeaderValue;
use std::collections::HashMap;
use std::time::Instant;
use tokio::io::AsyncReadExt;
use tokio::time::{Duration, timeout};
use tokio_util::sync::CancellationToken;

fn range(value: &str, length: u64) -> Result<Option<(u64, u64)>, ()> {
    parse_range(Some(&HeaderValue::from_str(value).unwrap()), length)
}

fn telemetry_event(session_id: &str, generation: u64, event: &str) -> TelemetryEvent {
    TelemetryEvent {
        link: String::new(),
        session_id: session_id.to_string(),
        session_generation: generation,
        event: event.to_string(),
        elapsed_ms: Some(42),
    }
}

#[test]
fn telemetry_rejects_stale_generation() {
    let mut telemetry = TelemetryState::default();
    apply_telemetry_event(
        &mut telemetry,
        7,
        &telemetry_event("current", 2, "firstFrame"),
    )
    .unwrap();

    assert_eq!(
        apply_telemetry_event(&mut telemetry, 7, &telemetry_event("old", 1, "firstFrame")),
        Err("stale telemetry session")
    );
    assert_eq!(telemetry.active_sessions.get(&7).unwrap().id, "current");
}

#[test]
fn telemetry_rejects_different_session_at_same_generation() {
    let mut telemetry = TelemetryState::default();
    apply_telemetry_event(
        &mut telemetry,
        7,
        &telemetry_event("first", 2, "firstFrame"),
    )
    .unwrap();

    assert_eq!(
        apply_telemetry_event(
            &mut telemetry,
            7,
            &telemetry_event("second", 2, "firstFrame")
        ),
        Err("telemetry session mismatch")
    );
    assert_eq!(telemetry.active_sessions.get(&7).unwrap().id, "first");
}

#[test]
fn telemetry_higher_generation_replaces_and_clears_old_records() {
    let mut telemetry = TelemetryState::default();
    apply_telemetry_event(
        &mut telemetry,
        7,
        &telemetry_event("first", 1, "firstFrame"),
    )
    .unwrap();
    apply_telemetry_event(
        &mut telemetry,
        7,
        &telemetry_event("second", 2, "stallStarted"),
    )
    .unwrap();

    assert_eq!(telemetry.active_sessions.get(&7).unwrap().id, "second");
    assert_eq!(telemetry.records.len(), 1);
    assert!(telemetry.records.contains_key(&(7, "second".to_string())));
}

#[test]
fn telemetry_invalid_event_does_not_change_active_session() {
    let mut telemetry = TelemetryState::default();
    telemetry.active_sessions.insert(
        7,
        ActiveTelemetrySession {
            id: "current".to_string(),
            generation: 2,
        },
    );

    assert_eq!(
        apply_telemetry_event(&mut telemetry, 7, &telemetry_event("invalid", 99, "nope")),
        Err("unsupported telemetry event")
    );
    let active = telemetry.active_sessions.get(&7).unwrap();
    assert_eq!(active.id, "current");
    assert_eq!(active.generation, 2);
}

#[test]
fn telemetry_teardown_removes_session_and_records() {
    let mut telemetry = TelemetryState::default();
    telemetry.active_sessions.insert(
        7,
        ActiveTelemetrySession {
            id: "session".to_string(),
            generation: 1,
        },
    );
    telemetry
        .records
        .insert((7, "session".to_string()), PlaybackTelemetry::default());
    telemetry
        .records
        .insert((8, "other".to_string()), PlaybackTelemetry::default());

    clear_telemetry_for_torrent(&mut telemetry, 7);

    assert!(!telemetry.active_sessions.contains_key(&7));
    assert!(!telemetry.records.contains_key(&(7, "session".to_string())));
    assert!(telemetry.records.contains_key(&(8, "other".to_string())));
}

#[test]
fn parses_open_ended_range() {
    assert_eq!(range("bytes=100-", 1000), Ok(Some((100, 999))));
}

#[test]
fn parses_bounded_range() {
    assert_eq!(range("bytes=100-199", 1000), Ok(Some((100, 199))));
}

#[test]
fn clamps_bounded_range_to_file_end() {
    assert_eq!(range("bytes=900-2000", 1000), Ok(Some((900, 999))));
}

#[test]
fn parses_suffix_range() {
    assert_eq!(range("bytes=-200", 1000), Ok(Some((800, 999))));
}

#[test]
fn rejects_unsatisfiable_and_malformed_ranges() {
    assert_eq!(range("bytes=1000-", 1000), Err(()));
    assert_eq!(range("bytes=200-100", 1000), Err(()));
    assert_eq!(range("items=0-1", 1000), Err(()));
    assert_eq!(range("bytes=0-1,2-3", 1000), Err(()));
    assert_eq!(range("bytes=-0", 1000), Err(()));
}

#[test]
fn magnet_hash_survives_a_different_tracker_list() {
    let with_trackers = "magnet:?xt=urn:btih:4B91C9289FD752522348D5A67A4E8157DD1B5DF2&dn=x&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337";
    let bare = "magnet:?xt=urn:btih:4b91c9289fd752522348d5a67a4e8157dd1b5df2";

    assert_eq!(magnet_info_hash(with_trackers), magnet_info_hash(bare));
    assert_eq!(
        magnet_info_hash(bare).as_deref(),
        Some("4b91c9289fd752522348d5a67a4e8157dd1b5df2")
    );
    assert!(magnet_info_hash("magnet:?xt=urn:btih:tooshort").is_none());
    assert!(magnet_info_hash("https://example.com/a.torrent").is_none());
}

#[test]
fn replaying_the_same_file_reselects_it_after_deactivation() {
    use crate::torrent_engine::http::update_file_focus;

    let mut focus = TorrentFileFocus::default();
    assert!(update_file_focus(&mut focus, 3, FileRole::Video).is_some());
    assert!(
        update_file_focus(&mut focus, 3, FileRole::Video).is_none(),
        "a repeat request is skipped while the focus is cached"
    );

    let mut after_deactivation = TorrentFileFocus::default();
    assert!(
        update_file_focus(&mut after_deactivation, 3, FileRole::Video).is_some(),
        "dropping the focus on deactivation is what lets the next play re-apply it"
    );
}

#[test]
fn playback_window_uses_duration_based_buffer_targets() {
    let (bitrate, urgent, warm) = playback_buffer_targets(1_000_000_000, Some(100_000));

    assert_eq!(bitrate, 80_000_000);
    assert_eq!(urgent, 120_000_000);
    assert_eq!(warm, 450_000_000);
}

#[test]
fn distant_small_range_is_a_probe_not_a_seek() {
    let window = PlaybackWindow {
        torrent_id: 1,
        file_id: 0,
        playback_offset: 32 * 1024 * 1024,
        requested_end: 0,
        contiguous_ready_bytes: 0,
        estimated_bitrate_bps: 0,
        urgent_ahead_bytes: 0,
        warm_ahead_bytes: 64 * 1024 * 1024,
        smoothed_download_bps: 0.0,
        seek_generation: 0,
        was_ready: false,
        seek_started_at: None,
        updated_at: std::time::Instant::now(),
    };
    assert!(is_probe_for_window(
        window,
        500 * 1024 * 1024,
        1024,
        2 * 1024 * 1024
    ));
    assert!(!is_probe_for_window(
        window,
        500 * 1024 * 1024,
        8 * 1024 * 1024,
        2 * 1024 * 1024
    ));
}

#[test]
fn delayed_prewarm_never_deactivates_active_playback() {
    let mut lifecycle = HashMap::new();
    lifecycle.insert(
        7,
        TorrentLifecycle {
            last_accessed: Instant::now(),
            prewarmed: true,
            active: false,
            estimated_cache_bytes: 0,
        },
    );
    assert!(should_deactivate_prewarm(&lifecycle, 7));

    lifecycle.get_mut(&7).unwrap().active = true;
    assert!(!should_deactivate_prewarm(&lifecycle, 7));
}

#[tokio::test]
async fn cancellation_wakes_a_pending_reader() {
    let (reader, _writer) = tokio::io::duplex(1);
    let cancellation = CancellationToken::new();
    let mut reader = CancellableReader::new(reader, cancellation.clone());
    let read = tokio::spawn(async move {
        let mut buffer = [0; 1];
        reader.read(&mut buffer).await
    });

    tokio::task::yield_now().await;
    cancellation.cancel();
    let error = timeout(Duration::from_secs(1), read)
        .await
        .expect("cancellation should wake the pending reader")
        .expect("reader task should not panic")
        .expect_err("cancelled reader should fail");
    assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
}

#[test]
fn no_range_header_means_full_response() {
    assert_eq!(parse_range(None, 1000), Ok(None));
}

#[test]
fn subtitle_keeps_current_primary_video_selected() {
    let mut focus = TorrentFileFocus::default();
    assert_eq!(
        update_file_focus(&mut focus, 1, FileRole::Video),
        Some([1].into_iter().collect())
    );
    assert_eq!(
        update_file_focus(&mut focus, 2, FileRole::Subtitle),
        Some([1, 2].into_iter().collect())
    );
    assert_eq!(focus.primary_video, Some(1));
}

#[test]
fn new_video_replaces_old_video_and_clears_old_auxiliaries() {
    let mut focus = TorrentFileFocus::default();
    update_file_focus(&mut focus, 1, FileRole::Video);
    update_file_focus(&mut focus, 2, FileRole::Subtitle);
    assert_eq!(
        update_file_focus(&mut focus, 3, FileRole::Video),
        Some([3].into_iter().collect())
    );
    assert_eq!(focus.primary_video, Some(3));
    assert!(focus.auxiliary_files.is_empty());
}
