use super::*;
use crate::ScrollKey;

pub(crate) fn activate(state: &mut RendererState, node: u64) {
    match node {
        fluxa_ui::NODE_PLAYER_CLOSE if picking(state) => dismiss_panel(state),
        fluxa_ui::NODE_PLAYER_SOURCES_RETRY if picking(state) => picker::open(state),
        fluxa_ui::NODE_PLAYER_CLOSE => {
            close(state);
        }
        fluxa_ui::NODE_PLAYER_MINIMIZE => minimize(state),
        fluxa_ui::NODE_PLAYER_EXPAND => expand(state),
        fluxa_ui::NODE_PLAYER_TOGGLE => command(state, VideoCommand::TogglePause),
        fluxa_ui::NODE_PLAYER_REWIND => seek(state, -1.0),
        fluxa_ui::NODE_PLAYER_FORWARD => seek(state, 1.0),
        fluxa_ui::NODE_PLAYER_MUTE => command(state, VideoCommand::ToggleMute),
        fluxa_ui::NODE_PLAYER_SUBTITLES => command(
            state,
            VideoCommand::Mpv(vec!["cycle".to_owned(), "sub-visibility".to_owned()]),
        ),
        fluxa_ui::NODE_PLAYER_BOOST => toggle_boost(state),
        fluxa_ui::NODE_PLAYER_LOCK => {
            if let Some(player) = state.player.as_mut() {
                player.locked = !player.locked;
                if player.locked {
                    player.hide();
                } else {
                    player.touch();
                }
            }
        }
        fluxa_ui::NODE_PLAYER_FULLSCREEN => state.fullscreen_toggle = true,
        fluxa_ui::NODE_PLAYER_WATCH => crate::screens::watch_together::toggle_panel(state),
        fluxa_ui::NODE_PLAYER_CONTROLS | fluxa_ui::NODE_PLAYER_HIDE_CONTROLS
            if state.home.form_factor == fluxa_ui::UiFormFactorJson::Desktop =>
        {
            if let Some(player) = state.player.as_mut() {
                player.touch();
            }
            command(state, VideoCommand::TogglePause);
        }
        fluxa_ui::NODE_PLAYER_CONTROLS | fluxa_ui::NODE_PLAYER_HIDE_CONTROLS => {
            let shown = node == fluxa_ui::NODE_PLAYER_HIDE_CONTROLS;
            let locked = state.player.as_ref().is_some_and(|player| player.locked);
            if !locked && double_tap_seek(state, shown) {
                return;
            }
            if let Some(player) = state.player.as_mut() {
                if shown {
                    player.hide();
                } else {
                    player.touch();
                }
            }
        }
        fluxa_ui::NODE_PLAYER_SKIP => {
            let target = state.player.as_mut().and_then(|player| {
                let target = player.overlay.skip_target();
                player.toast_skip();
                player.overlay.dismiss_skip();
                target
            });
            if let Some(target) = target {
                command(state, VideoCommand::SeekTo(target));
                if let Some(player) = state.player.as_mut() {
                    player.hide();
                }
            }
        }
        fluxa_ui::NODE_PLAYER_SUBMIT => {
            if let Some(player) = state.player.as_mut() {
                submit::open(player);
            }
        }
        fluxa_ui::NODE_PLAYER_CAST => {
            if let Some(player) = state.player.as_mut() {
                casting::open(player);
            }
        }
        fluxa_ui::NODE_PLAYER_INFO => toggle_stats(state),
        fluxa_ui::NODE_PLAYER_CHANGE_SOURCE => picker::open(state),
        fluxa_ui::NODE_PLAYER_EXTERNAL => handoff::start(state),
        fluxa_ui::NODE_PLAYER_TRACKS => open_menu(state, menu::Menu::Tracks),
        fluxa_ui::NODE_PLAYER_SPEED => open_menu(state, menu::Menu::Speed),
        fluxa_ui::NODE_PLAYER_EPISODES => open_menu(state, menu::Menu::Episodes),
        fluxa_ui::NODE_PLAYER_SETTINGS => open_menu(state, menu::Menu::Settings),
        fluxa_ui::NODE_PLAYER_CHAPTERS => open_menu(state, menu::Menu::Chapters),
        fluxa_ui::NODE_PLAYER_ANIME4K => toggle_upscaling(state),
        fluxa_ui::NODE_PLAYER_NEXT => start_next(state, true),
        fluxa_ui::NODE_PLAYER_PREVIOUS => menu::previous(state),
        fluxa_ui::NODE_PLAYER_PANEL_CLOSE | fluxa_ui::NODE_PLAYER_PANEL_DISMISS => {
            dismiss_panel(state);
        }
        node if (fluxa_ui::NODE_PLAYER_PANEL_ROW_BASE
            ..fluxa_ui::NODE_PLAYER_PANEL_ROW_BASE + fluxa_ui::PLAYER_PANEL_ROW_LIMIT as u64)
            .contains(&node) =>
        {
            let row = (node - fluxa_ui::NODE_PLAYER_PANEL_ROW_BASE) as usize;
            match state
                .player
                .as_ref()
                .and_then(|player| player.panel.as_ref())
            {
                Some(Panel::Cast) => casting::activate_row(state, row),
                Some(Panel::External) => handoff::activate_row(state, row),
                Some(Panel::Menu(kind)) => {
                    let kind = *kind;
                    let before = menu::page(state);
                    menu::activate_row(state, kind, row);
                    if menu::page(state) != before {
                        state.scroll_reset_panes(Route::Player);
                    }
                }
                _ => submit::activate_row(state, row),
            }
        }
        fluxa_ui::NODE_PLAYER_NEXT_PLAY => play_next(state),
        fluxa_ui::NODE_PLAYER_NEXT_DISMISS => {
            if let Some(player) = state.player.as_mut() {
                player.overlay.dismiss_next();
            }
        }
        fluxa_ui::NODE_PLAYER_RECOMMENDATIONS_CLOSE => dismiss_recommendations(state),
        fluxa_ui::NODE_PLAYER_RECOMMENDATION_PLAY => open_recommendation(state, true),
        fluxa_ui::NODE_PLAYER_RECOMMENDATION_DETAILS => open_recommendation(state, false),
        fluxa_ui::NODE_PLAYER_SOURCES_RETRY => {
            if let Some(item) = state.player.as_ref().map(|player| player.meta.clone()) {
                close(state);
                state
                    .pending_native_actions
                    .push(crate::NativeAction::StartPlayback { item });
            }
        }
        fluxa_ui::NODE_PLAYER_SOURCES_HIDDEN => {
            if let Some(player) = state.player.as_mut() {
                player.source_list_mut().toggle_hidden();
            }
        }
        node if node >= fluxa_ui::NODE_PLAYER_SOURCE_BASE => {
            if let Some(player) = state.player.as_mut() {
                let player = player.source_list_mut();
                player.chosen = Some((node - fluxa_ui::NODE_PLAYER_SOURCE_BASE) as usize);
                player.sources = None;
            }
        }
        node if node >= fluxa_ui::NODE_PLAYER_SOURCE_FILTER_BASE => {
            if let Some(player) = state.player.as_mut() {
                let player = player.source_list_mut();
                let index = (node - fluxa_ui::NODE_PLAYER_SOURCE_FILTER_BASE) as usize;
                let filter = index.checked_sub(1).and_then(|index| {
                    player
                        .model()
                        .addons()
                        .get(index)
                        .map(|addon| addon.to_string())
                });
                player.source_filter = filter;
            }
            state.scroll_reset(ScrollKey::Screen(Route::Player));
        }
        node if (fluxa_ui::NODE_PLAYER_RECOMMENDATION_BASE
            ..fluxa_ui::NODE_PLAYER_RECOMMENDATION_BASE
                + fluxa_ui::PLAYER_RECOMMENDATION_LIMIT as u64)
            .contains(&node) =>
        {
            if let Some(player) = state.player.as_mut() {
                player.recommendation_index =
                    (node - fluxa_ui::NODE_PLAYER_RECOMMENDATION_BASE) as usize;
            }
        }
        _ => {}
    }
}

const DOUBLE_TAP: Duration = Duration::from_millis(300);

fn double_tap_seek(state: &mut RendererState, was_shown: bool) -> bool {
    let right = state.pointer_down_at[0] > state.size[0] as f32 / state.scale() / 2.0;
    let Some((at, side, before)) = state.player_tap.replace((Instant::now(), right, was_shown))
    else {
        return false;
    };
    if side != right
        || at.elapsed() > DOUBLE_TAP
        || !state.settings.bool_value("playerDoubleTapSeek")
    {
        return false;
    }
    state.player_tap = None;
    seek(state, if right { 1.0 } else { -1.0 });
    if let Some(player) = state.player.as_mut() {
        if before {
            player.touch();
        } else {
            player.hide();
        }
    }
    true
}

pub(crate) fn gesture(state: &mut RendererState, gesture: fluxa_ui::PlayerGesture) {
    let Some(player) = state.player.as_mut().filter(|player| !player.locked) else {
        return;
    };
    match gesture {
        fluxa_ui::PlayerGesture::Volume(delta) => {
            let volume = player.status.volume + f64::from(delta) * 100.0;
            set_volume(state, volume);
        }
        fluxa_ui::PlayerGesture::VolumeSet(percent) => set_volume(state, f64::from(percent)),
        fluxa_ui::PlayerGesture::VolumeSlide(percent) => slide_volume(state, f64::from(percent)),
        fluxa_ui::PlayerGesture::Brightness(delta) => {
            player.brightness = (player.brightness + delta).clamp(MIN_BRIGHTNESS, 1.0);
            let level = f64::from(player.brightness);
            player.toast("brightness", level);
        }
    }
}

pub(crate) fn step_speed(state: &mut RendererState, delta: f64) {
    let Some(player) = state.player.as_mut() else {
        return;
    };
    player.speed = (player.speed + delta).clamp(0.25, 4.0);
    let rate = player.speed;
    command(state, VideoCommand::SetSpeed(rate));
}

pub(super) fn dismiss_recommendations(state: &mut RendererState) {
    if let Some(player) = state.player.as_mut() {
        player.recommendations.clear();
        player.touch();
    }
}

pub(super) fn open_recommendation(state: &mut RendererState, play: bool) {
    let Some(item) = state
        .player
        .as_ref()
        .and_then(|player| player.recommendations.get(player.recommendation_index))
    else {
        return;
    };
    let (Some(id), Some(item_type)) = (
        item.get("id").and_then(Value::as_str),
        item.get("type").and_then(Value::as_str),
    ) else {
        return;
    };
    let action = if play {
        crate::NativeAction::StartPlayback { item: item.clone() }
    } else {
        crate::NativeAction::Detail {
            id: id.to_owned(),
            item_type: item_type.to_owned(),
            preview: item.clone(),
        }
    };
    close(state);
    state.pending_native_actions.push(action);
}

pub(crate) enum KeyOutcome {
    Handled,
    Focus,
}

pub(crate) fn key(state: &mut RendererState, input: crate::KeyInput) -> KeyOutcome {
    use crate::KeyInput;
    use fluxa_renderer::ui::{GamepadButton, Key};
    if state.player.as_ref().is_some_and(|player| player.locked) {
        return locked_key(state, input);
    }
    let closes = matches!(
        input,
        KeyInput::Key(Key::Back | Key::Escape) | KeyInput::Gamepad(GamepadButton::East)
    );
    let tv = state.home.form_factor == fluxa_ui::UiFormFactorJson::Tv;
    let recommending = state
        .player
        .as_ref()
        .is_some_and(|player| !player.recommendations.is_empty());
    if closes {
        let tv_hides = tv
            && state
                .player
                .as_ref()
                .is_some_and(|player| player.status.has_frame && player.controls_visible());
        let paneled = state
            .player
            .as_ref()
            .is_some_and(|player| player.panel.is_some());
        if handed_off(state) {
            close(state);
        } else if paneled {
            if let Some(player) = state.player.as_mut() {
                if !menu::back(player) {
                    player.panel = None;
                }
                player.touch();
            }
            state.scroll_reset_panes(Route::Player);
        } else if state.watch_panel {
            crate::screens::watch_together::handle(state, fluxa_ui::WatchTogetherRequest::Close);
            if let Some(player) = state.player.as_mut() {
                player.touch();
            }
        } else if recommending {
            dismiss_recommendations(state);
        } else if tv_hides {
            if let Some(player) = state.player.as_mut() {
                player.hide();
            }
        } else {
            close(state);
        }
        return KeyOutcome::Handled;
    }
    if recommending || state.watch_panel {
        return KeyOutcome::Focus;
    }
    if tv {
        return tv_key(state, input);
    }
    let Some(player) = state.player.as_mut() else {
        return KeyOutcome::Focus;
    };
    if player.controls_visible() {
        player.touch();
        return KeyOutcome::Focus;
    }
    player.touch();
    match input {
        KeyInput::Key(Key::Left) | KeyInput::Gamepad(GamepadButton::DPadLeft) => seek(state, -1.0),
        KeyInput::Key(Key::Right) | KeyInput::Gamepad(GamepadButton::DPadRight) => seek(state, 1.0),
        KeyInput::Key(Key::Enter) | KeyInput::Gamepad(GamepadButton::South) => {
            command(state, VideoCommand::TogglePause)
        }
        _ => {}
    }
    KeyOutcome::Handled
}

fn locked_key(state: &mut RendererState, input: crate::KeyInput) -> KeyOutcome {
    use crate::KeyInput;
    use fluxa_renderer::ui::{GamepadButton, Key};
    let Some(player) = state.player.as_mut() else {
        return KeyOutcome::Focus;
    };
    let was_visible = player.controls_visible();
    player.touch();
    let navigates = matches!(
        input,
        KeyInput::Key(Key::Enter | Key::Left | Key::Right | Key::Up | Key::Down)
            | KeyInput::Gamepad(
                GamepadButton::South
                    | GamepadButton::DPadLeft
                    | GamepadButton::DPadRight
                    | GamepadButton::DPadUp
                    | GamepadButton::DPadDown
            )
    );
    if was_visible && navigates {
        return KeyOutcome::Focus;
    }
    focus_node(state, fluxa_ui::NODE_PLAYER_LOCK);
    KeyOutcome::Handled
}

pub(crate) fn pending_card(state: &RendererState) -> Option<u64> {
    state.player.as_ref()?.overlay.card_node()
}

fn focus_node(state: &mut RendererState, node: u64) {
    let slot = state
        .ui
        .find_focusable(|id| id == node || crate::skins::canonical(id) == node);
    if slot.is_some() {
        state.ui.set_focus(slot);
    }
}

pub(super) fn tv_key(state: &mut RendererState, input: crate::KeyInput) -> KeyOutcome {
    use crate::KeyInput;
    use fluxa_renderer::ui::{GamepadButton, Key};
    let focused = state.ui.focused().map(crate::skins::canonical);
    let mut on_seek = focused == Some(fluxa_ui::NODE_PLAYER_SEEK);
    let on_layer = matches!(
        focused,
        Some(fluxa_ui::NODE_PLAYER_CONTROLS | fluxa_ui::NODE_PLAYER_HIDE_CONTROLS)
    );
    let Some(player) = state.player.as_mut() else {
        return KeyOutcome::Focus;
    };
    let direction = match input {
        KeyInput::Key(Key::Left) | KeyInput::Gamepad(GamepadButton::DPadLeft) => -1.0,
        KeyInput::Key(Key::Right) | KeyInput::Gamepad(GamepadButton::DPadRight) => 1.0,
        _ => 0.0,
    };
    let ok = matches!(
        input,
        KeyInput::Key(Key::Enter) | KeyInput::Gamepad(GamepadButton::South)
    );
    let visible = player.controls_visible();
    if !visible {
        player.bar_only = direction != 0.0;
    } else if player.bar_only && direction == 0.0 && !ok {
        player.bar_only = false;
        player.touch();
        return KeyOutcome::Handled;
    }
    let down = matches!(
        input,
        KeyInput::Key(Key::Down) | KeyInput::Gamepad(GamepadButton::DPadDown)
    );
    if down
        && visible
        && player.status.has_frame
        && player.panel.is_none()
        && state.ui.focus_is_lowest()
    {
        player.hide();
        return KeyOutcome::Handled;
    }
    player.left_seek_bar &= visible;
    if direction == 0.0 && !ok && visible {
        player.on_seek_bar = false;
        player.left_seek_bar = true;
    }
    on_seek |= visible && player.on_seek_bar;
    let on_card = matches!(
        focused,
        Some(fluxa_ui::NODE_PLAYER_NEXT_PLAY | fluxa_ui::NODE_PLAYER_NEXT_DISMISS)
    );
    on_seek |= visible
        && direction != 0.0
        && player.status.has_frame
        && player.panel.is_none()
        && !player.left_seek_bar
        && !on_card;
    if ok && !visible {
        if let Some(node) = player.overlay.card_node() {
            activate(state, node);
        } else {
            command(state, VideoCommand::TogglePause);
        }
        return KeyOutcome::Handled;
    }
    if visible && !on_seek && !on_layer {
        player.touch();
        return KeyOutcome::Focus;
    }
    if direction != 0.0 {
        player.scrub(direction);
    } else if ok && visible {
        match player.scrub.take() {
            Some((time, _)) => send_scrub(state, time),
            None => command(state, VideoCommand::TogglePause),
        }
    } else if visible && !on_layer {
        player.touch();
        return KeyOutcome::Focus;
    } else {
        player.touch();
    }
    if let Some(player) = state.player.as_mut() {
        player.on_seek_bar = true;
    }
    focus_node(state, fluxa_ui::NODE_PLAYER_SEEK);
    KeyOutcome::Handled
}

pub(super) fn send_scrub(state: &mut RendererState, to: f64) {
    if let Some(player) = state.player.as_ref() {
        let from = player.status.position;
        crate::host_log(format!("seek bar: from {from:.1} to {to:.1} s"));
    }
    command(state, VideoCommand::SeekTo(to));
}

pub(super) fn keep_seek_focus(state: &mut RendererState) {
    let Some(player) = state.player.as_mut() else {
        return;
    };
    player.left_seek_bar &= player.controls_visible();
    if !player.on_seek_bar {
        return;
    }
    if !player.controls_visible() || player.panel.is_some() {
        player.on_seek_bar = false;
        return;
    }
    if state.ui.focused().map(crate::skins::canonical) != Some(fluxa_ui::NODE_PLAYER_SEEK) {
        focus_node(state, fluxa_ui::NODE_PLAYER_SEEK);
    }
}

fn open_menu(state: &mut RendererState, kind: menu::Menu) {
    menu::open(state, kind);
}

pub(crate) fn volume_max(state: &RendererState) -> f64 {
    if state.settings.bool_value("playerAudioBoost") {
        200.0
    } else {
        100.0
    }
}

pub(crate) fn set_volume(state: &mut RendererState, volume: f64) {
    let max = volume_max(state);
    let volume = volume.clamp(0.0, max);
    let Some(player) = state.player.as_mut() else {
        return;
    };
    player.toast("volume", volume);
    send_volume(state, volume);
}

fn slide_volume(state: &mut RendererState, volume: f64) {
    let volume = volume.round();
    let Some(player) = state.player.as_mut() else {
        return;
    };
    player.touch();
    let muted = std::mem::take(&mut player.status.muted);
    if muted && let Some(video) = state.video.as_mut() {
        video.command(VideoCommand::ToggleMute);
    }
    if muted || volume != player.status.volume {
        send_volume(state, volume);
    }
}

fn send_volume(state: &mut RendererState, volume: f64) {
    let max = volume_max(state);
    let Some(player) = state.player.as_mut() else {
        return;
    };
    player.status.volume = volume;
    player.set_volume_pin(volume);
    if let Some(video) = state.video.as_mut() {
        video.command(VideoCommand::Mpv(vec![
            "set".to_owned(),
            "volume-max".to_owned(),
            max.to_string(),
        ]));
        video.command(VideoCommand::SetVolume(volume));
    }
}

pub(crate) fn toggle_boost(state: &mut RendererState) {
    let on = !state.settings.bool_value("playerAudioBoost");
    let value = json!(on);
    if let Some(values) = state.settings.values.as_object_mut() {
        values.insert("playerAudioBoost".to_owned(), value.clone());
    }
    state
        .pending_native_actions
        .push(crate::NativeAction::SettingsChange {
            key: "playerAudioBoost".to_owned(),
            value,
        });
    let current = state
        .player
        .as_ref()
        .map_or(100.0, |player| player.status.volume);
    set_volume(state, if on { 200.0 } else { current });
}

pub(crate) fn toggle_stats(state: &mut RendererState) {
    if let Some(player) = state.player.as_mut() {
        player.stats_visible = !player.stats_visible;
        player.stats_at = None;
    }
}

pub(super) fn download_source(state: &mut RendererState, index: usize) {
    let Some(player) = state.player.as_ref().map(PlayerSession::source_list) else {
        return;
    };
    let Some(stream) = player.listed_streams().get(index).cloned() else {
        return;
    };
    let meta = player.meta.clone();
    let video_id = meta
        .get("lastVideoId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .or_else(|| meta.get("id").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned();
    let video = meta
        .get("videos")
        .and_then(Value::as_array)
        .and_then(|videos| {
            videos
                .iter()
                .find(|video| video.get("id").and_then(Value::as_str) == Some(video_id.as_str()))
        })
        .cloned();
    crate::system::downloads::request(state, meta, stream, video);
    crate::state::sync::show_notice(state, "downloads.queued");
}

fn handed_off(state: &RendererState) -> bool {
    state.player.as_ref().is_some_and(|player| {
        player
            .external
            .as_ref()
            .is_some_and(handoff::Handoff::takes_over)
    })
}

fn picking(state: &RendererState) -> bool {
    state
        .player
        .as_ref()
        .is_some_and(|player| player.picking().is_some())
}

fn dismiss_panel(state: &mut RendererState) {
    if handed_off(state) {
        close(state);
    } else if let Some(player) = state.player.as_mut() {
        player.panel = None;
        player.touch();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FluxaHost, KeyInput};
    use fluxa_renderer::ui::Key;

    fn playing() -> FluxaHost {
        let host = FluxaHost::new(1.0, None);
        host.with_state(|state| {
            let mut player = PlayerSession::new(json!({}));
            player.status.has_frame = true;
            player.status.duration = 1448.0;
            player.status.position = 20.0;
            player.hide();
            state.player = Some(player);
            state.home.form_factor = fluxa_ui::UiFormFactorJson::Tv;
        });
        host
    }

    fn target(host: &FluxaHost) -> Option<f64> {
        host.with_state(|state| state.player.as_ref()?.scrub.map(|(to, _)| to))
            .flatten()
    }

    fn change_track(host: &FluxaHost) {
        host.with_state(|state| {
            let args = ["set", "sid", "1"].map(str::to_owned).to_vec();
            command(state, VideoCommand::Mpv(args));
        });
    }

    #[test]
    fn a_held_key_seeks_with_the_controls_hidden() {
        let host = playing();
        host.key_down(KeyInput::Key(Key::Right));
        host.key_down(KeyInput::Key(Key::Right));
        assert_eq!(target(&host), Some(40.0));
    }

    #[test]
    fn a_held_key_seeks_right_after_a_change_of_track() {
        let host = playing();
        change_track(&host);
        host.key_down(KeyInput::Key(Key::Right));
        host.key_down(KeyInput::Key(Key::Right));
        assert_eq!(target(&host), Some(40.0));
    }

    #[test]
    fn a_key_held_while_loading_seeks_once_the_picture_is_there() {
        let host = playing();
        let picture = |there| {
            host.with_state(|state| state.player.as_mut().unwrap().status.has_frame = there);
        };
        picture(false);
        host.key_down(KeyInput::Key(Key::Right));
        assert_eq!(target(&host), None);
        picture(true);
        host.key_down(KeyInput::Key(Key::Right));
        assert_eq!(target(&host), Some(30.0));
    }

    #[test]
    fn up_and_down_lead_to_the_buttons() {
        let host = playing();
        change_track(&host);
        host.key_down(KeyInput::Key(Key::Down));
        host.key_down(KeyInput::Key(Key::Right));
        assert_eq!(target(&host), None);
        host.with_state(|state| state.player.as_mut().unwrap().hide());
        host.key_down(KeyInput::Key(Key::Right));
        assert_eq!(target(&host), Some(30.0));
    }

    #[test]
    fn left_and_right_stay_in_an_open_menu() {
        let host = playing();
        host.with_state(|state| {
            state.player.as_mut().unwrap().panel = Some(Panel::Menu(menu::Menu::Tracks));
        });
        host.key_down(KeyInput::Key(Key::Right));
        assert_eq!(target(&host), None);
    }
}
