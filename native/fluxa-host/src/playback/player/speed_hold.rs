use super::*;
use fluxa_ui::gfx::Pos2;

const HOLD_DELAY: Duration = Duration::from_millis(450);
const HOLD_SLOP: f32 = 10.0;

fn hold_rate(state: &RendererState) -> Option<f64> {
    let player = state.player.as_ref().filter(|player| {
        !player.minimized
            && !player.locked
            && player.trailer.is_none()
            && player.panel.is_none()
            && player.recommendations.is_empty()
            && player.status.has_frame
            && !player.status.paused
    })?;
    player.overlay.hold_speed()
}

fn on_video(node: u64) -> bool {
    matches!(
        crate::skins::canonical(node),
        fluxa_ui::NODE_PLAYER_CONTROLS | fluxa_ui::NODE_PLAYER_HIDE_CONTROLS
    )
}

fn set_held(state: &mut RendererState, rate: Option<f64>) {
    let Some(player) = state.player.as_mut() else {
        return;
    };
    if player.held_speed == rate {
        return;
    }
    let shown = player.controls_visible();
    player.held_speed = rate;
    let speed = player.rate();
    command(state, VideoCommand::SetSpeed(speed));
    if !shown && let Some(player) = state.player.as_mut() {
        player.hide();
    }
}

pub(crate) fn press(state: &mut RendererState, position: Pos2) {
    release(state);
    if hold_rate(state).is_none() {
        return;
    }
    crate::render::layout::rebuild_current_ui(state);
    let over_video = state
        .ui
        .hit_test([position.x, position.y])
        .is_some_and(on_video);
    if over_video && let Some(player) = state.player.as_mut() {
        player.speed_press = Some((Instant::now(), position));
    }
}

pub(crate) fn drag(state: &mut RendererState, position: Pos2) {
    if let Some(player) = state.player.as_mut() {
        player
            .speed_press
            .take_if(|(_, from)| (position - *from).length() > HOLD_SLOP);
    }
}

pub(crate) fn release(state: &mut RendererState) -> bool {
    let Some(player) = state.player.as_mut() else {
        return false;
    };
    player.speed_press = None;
    let held = player.held_speed.is_some();
    set_held(state, None);
    held
}

pub(crate) fn hold_from_remote(state: &mut RendererState) -> bool {
    let focused = state.ui.focused().map(crate::skins::canonical);
    let eligible = state.player.as_ref().is_some_and(|player| {
        if player.controls_visible() {
            focused.is_some_and(|node| node == fluxa_ui::NODE_PLAYER_SEEK || on_video(node))
        } else {
            player.overlay.card_node().is_none()
        }
    });
    let rate = hold_rate(state).filter(|_| eligible);
    if rate.is_some() {
        set_held(state, rate);
    }
    rate.is_some()
}

pub(crate) fn tick_speed_hold(state: &mut RendererState) {
    let due = state
        .player
        .as_mut()
        .and_then(|player| {
            player
                .speed_press
                .take_if(|(since, _)| since.elapsed() >= HOLD_DELAY)
        })
        .is_some();
    if !due {
        return;
    }
    let rate = hold_rate(state);
    if rate.is_some() {
        set_held(state, rate);
        fluxa_ui::buzz(fluxa_ui::Haptic::LongPress);
    }
}

pub(crate) fn speed_hold_redraw(state: &RendererState) -> Option<Instant> {
    let (since, _) = state.player.as_ref()?.speed_press?;
    Some(since + HOLD_DELAY)
}
