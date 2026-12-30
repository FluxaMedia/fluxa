use std::time::Duration;
use web_time::Instant;

use crate::{RendererState, UiFormFactorJson, controls::semantics};

const DELAY: Duration = Duration::from_millis(450);

fn shortcut_id(node: u64) -> Option<&'static str> {
    Some(match node {
        fluxa_ui::NODE_PLAYER_TOGGLE => "player_play_pause",
        fluxa_ui::NODE_PLAYER_MUTE => "player_mute",
        fluxa_ui::NODE_PLAYER_FULLSCREEN => "player_fullscreen",
        fluxa_ui::NODE_PLAYER_REWIND => "player_seek_back",
        fluxa_ui::NODE_PLAYER_FORWARD => "player_seek_forward",
        fluxa_ui::NODE_PLAYER_NEXT => "player_next_episode",
        fluxa_ui::NODE_PLAYER_PREVIOUS => "player_previous_episode",
        fluxa_ui::NODE_PLAYER_SKIP => "player_skip_active",
        fluxa_ui::NODE_PLAYER_SUBMIT => "player_mark_segment",
        fluxa_ui::NODE_PLAYER_INFO => "player_toggle_stats",
        fluxa_ui::NODE_PLAYER_ANIME4K => "player_anime4k_toggle",
        fluxa_ui::NODE_PLAYER_BOOST => "player_boost_toggle",
        fluxa_ui::NODE_PLAYER_CLOSE | fluxa_ui::NODE_DETAIL_BACK | fluxa_ui::NODE_SETTINGS_BACK => {
            "go_back"
        }
        fluxa_ui::NODE_HOME => "nav_home",
        fluxa_ui::NODE_LIBRARY => "nav_library",
        fluxa_ui::NODE_DISCOVER => "nav_discover",
        fluxa_ui::NODE_CALENDAR => "nav_calendar",
        fluxa_ui::NODE_PROFILE => "nav_settings",
        fluxa_ui::NODE_WINDOW_FULLSCREEN => "toggle_window_fullscreen",
        _ => return None,
    })
}

fn is_bar(node: u64) -> bool {
    matches!(
        crate::skins::canonical(node),
        fluxa_ui::NODE_PLAYER_SEEK | fluxa_ui::NODE_PLAYER_VOLUME
    )
}

/// These buttons have their name written on them.
fn says_its_name(node: u64) -> bool {
    matches!(
        crate::skins::canonical(node),
        fluxa_ui::NODE_PLAYER_SKIP
            | fluxa_ui::NODE_PLAYER_NEXT_PLAY
            | fluxa_ui::NODE_PLAYER_NEXT_DISMISS
    )
}

fn text(state: &RendererState, node: u64) -> Option<String> {
    if is_bar(node) {
        return None;
    }
    let label = semantics::tooltip_label(state, node)?;
    let chord = shortcut_id(crate::skins::canonical(node)).and_then(|id| {
        state
            .settings
            .shortcuts
            .iter()
            .find(|row| row.id == id)
            .map(|row| row.label.as_str())
            .filter(|label| !label.is_empty())
    });
    Some(match chord {
        Some(chord) => format!("{label} ({chord})"),
        None => label,
    })
}

const PREFETCH_DELAY: Duration = Duration::from_millis(120);

fn prefetch_target(state: &RendererState, node: u64) -> Option<(String, String)> {
    let action = crate::state::actions::native_action_for_node(
        node,
        &state.home,
        &state.library,
        state.library_tab,
        &state.discover,
        &state.folder,
        state.folder_tab,
        &state.calendar,
        &state.detail,
        &state.settings,
        state.route,
        None,
    )?;
    match action {
        crate::NativeAction::Detail { id, item_type, .. }
        | crate::NativeAction::Play { id, item_type } => Some((item_type, id)),
        _ => None,
    }
}

fn prefetch_meta(state: &mut RendererState, node: u64, since: Instant) {
    if state.hover_prefetched == Some(node) {
        return;
    }
    let due = since + PREFETCH_DELAY;
    if Instant::now() < due {
        state.redraw_at = Some(state.redraw_at.map_or(due, |at| at.min(due)));
        return;
    }
    state.hover_prefetched = Some(node);
    let Some((item_type, id)) = prefetch_target(state, node) else {
        return;
    };
    if let Some(session) = state.session.as_ref() {
        session.executor().prefetch_meta(item_type, id);
    }
}

pub(crate) fn name_focused(state: &mut RendererState, focusable: &[(u64, fluxa_geom::Rect)]) {
    let named = state
        .player
        .as_ref()
        .filter(|player| player.controls_visible() && !player.panel_open() && !state.watch_panel)
        .and_then(|_| state.ui.focused())
        .filter(|node| !is_bar(*node) && !says_its_name(*node))
        .and_then(|node| {
            let rect = focusable.iter().find(|(id, _)| *id == node)?.1;
            let rect = rect.shrink(rect.height() * 0.25);
            let text = semantics::tooltip_label(state, node)?;
            Some(fluxa_ui::HoverTip { rect, text })
        });
    if state.home.hover_tip != named {
        state.home.hover_tip = named;
        state.redraw_at = Some(Instant::now());
    }
}

pub(crate) fn update(state: &mut RendererState, hovered: Option<(u64, fluxa_geom::Rect)>) {
    let node = hovered
        .map(|(node, _)| node)
        .filter(|_| state.home.form_factor == UiFormFactorJson::Desktop);
    if state.hover.map(|(held, _)| held) != node {
        state.hover = node.map(|node| (node, Instant::now()));
        state.hover_prefetched = None;
        state.home.hover_tip = None;
    }
    let (Some((node, rect)), Some((_, since))) = (hovered.filter(|_| node.is_some()), state.hover)
    else {
        return;
    };
    prefetch_meta(state, node, since);
    if state.home.hover_tip.is_some() {
        return;
    }
    let due = since + DELAY;
    if Instant::now() < due {
        state.redraw_at = Some(state.redraw_at.map_or(due, |at| at.min(due)));
        return;
    }
    state.home.hover_tip = text(state, node).map(|text| fluxa_ui::HoverTip { rect, text });
}
