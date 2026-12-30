use super::*;
use crate::Snapshot;
use fluxa_renderer::scene::LookTable;

pub(crate) fn upload_frame(state: &mut RendererState) {
    let RendererState {
        player,
        video,
        gpu,
        settings,
        ..
    } = state;
    let (Some(player), Some(video), Some(gpu)) = (player.as_mut(), video.as_mut(), gpu.as_mut())
    else {
        return;
    };
    let hdr = player
        .last_stats
        .as_ref()
        .and_then(|stats| stats.gamma.as_deref())
        .is_some_and(|gamma| matches!(gamma, "pq" | "hlg"));
    let began = std::time::Instant::now();
    use_look(
        gpu,
        settings.values.get("tvColors").and_then(Value::as_str),
        hdr,
    );
    video.set_queue(gpu.queue());
    if video.window_stale(!player.controls_visible() && !player.stats_visible) {
        gpu.forget_presented();
    }
    let took = began.elapsed().as_millis();
    if took >= 12 {
        crate::host_log(format!("UI thread: before the picture took {took} ms"));
    }
    if let Some(view) = video.render(&gpu.device) {
        gpu.set_hdr_video(Some(view.clone()));
        if let Some(old) = player.texture.take() {
            gpu.textures.lock().free(old);
        }
        let texture = gpu.textures.lock().register_native(&gpu.device, &view);
        gpu.draw_with_look(texture);
        player.texture = Some(texture);
    }
}

/// Draws mpv's pictures in the TV's own colours, or as they are.
fn use_look(gpu: &mut crate::render::gpu::Gpu, setting: Option<&str>, hdr: bool) {
    let (key, look) = crate::playback::tv_look::wanted(setting, hdr);
    if key == gpu.look {
        return;
    }
    gpu.look = key;
    let table = look.as_ref().map(|look| LookTable {
        size: look.size,
        scale: look.scale,
        texels: &look.texels,
    });
    // Also draws the window anew: a paused video would keep its look.
    gpu.set_look(table.as_ref());
    crate::host_log(format!(
        "TV colours: {}",
        if table.is_some() { setting.unwrap_or("on") } else { "off" }
    ));
}

const HEALTH_WINDOW: std::time::Duration = std::time::Duration::from_secs(5);

pub(super) fn refresh_stats(
    player: &mut PlayerSession,
    video: &mut dyn VideoBackend,
    snapshot: &Snapshot,
) {
    // Each look waits for mpv some 25 times over: up to 60 ms of the thread that shows
    // the pictures. Hidden, it is enough to know once what is playing.
    let known = player
        .last_stats
        .as_ref()
        .is_some_and(|stats| stats.video_codec.is_some() && stats.audio_codec.is_some());
    let interval = if player.stats_visible {
        stats::REFRESH
    } else if known {
        stats::SELDOM
    } else {
        stats::SAMPLE
    };
    if !player.stats_visible {
        player.stats.clear();
    }
    if player.stats_at.is_some_and(|at| at.elapsed() < interval) {
        return;
    }
    player.stats_at = Some(Instant::now());
    let stats = video.stats();
    let playing = stats
        .as_ref()
        .map(PlaybackStats::playing)
        .unwrap_or_default();
    let stream = overlay::current_stream(player, snapshot).unwrap_or(&Value::Null);
    let badges = crate::menus::stream_badges::playing_badges(stream, &playing);
    let session = summary_session(player, stream);
    player.playing_badges = badges;
    let Some(stats) = stats else {
        return;
    };
    if player.stats_visible {
        let drops = stats.drops();
        let (since, earlier) = match player.drops_mark {
            Some((at, count)) if at.elapsed() < HEALTH_WINDOW && count <= drops => (at, count),
            _ => (Instant::now(), drops),
        };
        player.drops_mark = Some((since, earlier));
        player.stats_health = core_value(
            "playbackHealth",
            json!({
                "paused": player.status.paused,
                "buffering": player.status.stalled || !player.status.has_frame,
                "droppedFrames": drops - earlier,
                "avsyncSeconds": stats.avsync,
            }),
        )
        .and_then(|health| Some(health.as_str()?.to_owned()))
        .unwrap_or_default();
        player.stats = stats.sections(&session);
    }
    player.summary_session = session;
    player.last_stats = Some(stats);
}

fn spaced(filename: &str) -> String {
    if filename.contains(' ') {
        return filename.to_owned();
    }
    let (name, _) = filename.rsplit_once('.').unwrap_or((filename, ""));
    name.replace(['.', '_'], " ")
}

fn summary_session(player: &PlayerSession, stream: &Value) -> stats::Session {
    let text = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .and_then(|text| text.lines().next())
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let t = |key: &str| fluxa_ui::localized(key, &player.language);
    let subtitles = player
        .tracks
        .iter()
        .find(|track| track.subtitle && track.selected)
        .and_then(|track| track.title.clone().or_else(|| track.language.clone()));
    stats::Session {
        language: player.language.clone(),
        source: text(stream.pointer("/behaviorHints/filename"))
            .map(|name| spaced(&name))
            .or_else(|| text(stream.get("name"))),
        addon: text(stream.get("addonName")),
        anime4k: player
            .anime4k
            .then(|| t(&format!("player.anime4k_mode_{}", player.upscaling))),
        subtitles,
    }
}

pub(super) fn remember_summary(state: &mut RendererState, player: &PlayerSession) {
    let live = state.video.as_mut().and_then(|video| video.stats());
    let Some(stats) = live
        .filter(|stats| stats.video_codec.is_some())
        .or_else(|| player.last_stats.clone())
    else {
        return;
    };
    let watched = (player.status.position > 0.0).then(|| {
        let position = fluxa_ui::format_time(player.status.position);
        match player.status.duration {
            duration if duration > 0.0 => {
                format!("{position} / {}", fluxa_ui::format_time(duration))
            }
            _ => position,
        }
    });
    let details = vec![
        ("settings.summary_title_label", Some(player.title())),
        ("settings.summary_watched", watched),
    ];
    state.settings.playback_summary = stats.summary(&player.summary_session, details);
}
