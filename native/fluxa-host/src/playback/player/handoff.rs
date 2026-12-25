use super::*;
use crate::Snapshot;
use crate::playback::external::{self, Launch};
use fluxa_ui::{PanelRow, PlayerPanel, localized};

pub(crate) struct Handoff {
    launch: Launch,
    pending: bool,
    here: bool,
    report: external::Report,
}

pub(super) fn queue(player: &mut PlayerSession, snapshot: &Snapshot, url: &str) {
    let stream = overlay::current_stream(player, snapshot)
        .cloned()
        .unwrap_or_default();
    let headers =
        fluxa_core::player::stream_policy::selected_stream_headers(&snapshot.view(&["player"]));
    player.external = Some(Handoff {
        launch: Launch {
            url: url.to_owned(),
            title: player.title(),
            headers: headers.into_iter().collect(),
            subtitles: external::subtitles(&stream),
            position: player.resume_at.unwrap_or(0.0),
        },
        pending: true,
        here: false,
        report: None,
    });
    player.loaded_url = Some(url.to_owned());
    player.panel = Some(Panel::External);
}

pub(super) fn start(state: &mut RendererState) {
    let snapshot = state.core_snapshot.clone();
    let Some(player) = state.player.as_mut() else {
        return;
    };
    let Some(url) = player.external_url().map(ToOwned::to_owned) else {
        return;
    };
    let Some(snapshot) = snapshot else {
        return;
    };
    queue(player, &snapshot, &url);
    player.error = None;
}

pub(super) fn tick(state: &mut RendererState) {
    let Some(handoff) = state
        .player
        .as_mut()
        .and_then(|player| player.external.as_mut())
        .filter(|handoff| handoff.takes_over())
    else {
        return;
    };
    if let Some((position, duration)) = handoff
        .report
        .as_ref()
        .and_then(|report| report.try_recv().ok())
    {
        external_finished(state, position, duration);
        return;
    }
    if !handoff.pending {
        return;
    }
    handoff.pending = false;
    let launch = Launch {
        url: handoff.launch.url.clone(),
        title: handoff.launch.title.clone(),
        headers: handoff.launch.headers.clone(),
        subtitles: handoff.launch.subtitles.clone(),
        position: handoff.launch.position,
    };
    let report = external::open(state, &launch);
    if let Some(handoff) = state
        .player
        .as_mut()
        .and_then(|player| player.external.as_mut())
    {
        handoff.report = report;
    }
}

pub(super) fn model(language: &str) -> PlayerPanel {
    let row = |key: &str, primary: bool| PanelRow {
        label: localized(key, language),
        primary,
        ..Default::default()
    };
    PlayerPanel {
        title: localized("common.external_player", language),
        message: Some(localized("player.external_playing", language)),
        rows: vec![
            row("player.external_reopen", true),
            row("player.external_play_here", false),
            row("common.close", false),
        ],
        ..Default::default()
    }
}

pub(super) fn activate_row(state: &mut RendererState, row: usize) {
    let Some(player) = state.player.as_mut() else {
        return;
    };
    let Some(handoff) = player.external.as_mut() else {
        return;
    };
    match row {
        0 => handoff.pending = true,
        1 => {
            handoff.here = true;
            player.panel = None;
            player.loaded_url = None;
        }
        _ => lifecycle::close(state),
    }
}

impl Handoff {
    pub(super) fn takes_over(&self) -> bool {
        !self.here
    }
}

pub(crate) fn external_finished(state: &mut RendererState, position: f64, duration: f64) {
    let duration = if duration > 0.0 {
        duration
    } else {
        runtime(state).unwrap_or(0.0)
    };
    let Some(player) = state.player.as_mut() else {
        return;
    };
    if !player.external.as_ref().is_some_and(Handoff::takes_over) {
        return;
    }
    if duration > 0.0 {
        player.status.has_frame = true;
        player.status.position = position;
        player.status.duration = duration;
    }
    lifecycle::close(state);
}

fn runtime(state: &RendererState) -> Option<f64> {
    let player = state.player.as_ref()?;
    state
        .core_snapshot
        .as_ref()
        .and_then(|snapshot| overlay::current_video(&player.meta, snapshot))
        .and_then(|video| video.get("runtime"))
        .or_else(|| player.meta.get("runtime"))
        .and_then(Value::as_str)
        .and_then(external::runtime_seconds)
}
