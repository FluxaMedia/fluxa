use crate::menus::card_menu::Confirm;
use crate::*;

const WHEEL_GAIN: f32 = 1.65;

fn page_locked(state: &RendererState) -> bool {
    state.card_menu.is_some() || input_layer(state) == InputLayer::DetailModal
}

fn blur_field_outside(state: &mut RendererState, position: Pos2) {
    let outside = state
        .ui
        .focused()
        .filter(|node| crate::skins::is_field(*node))
        .and_then(|node| state.ui.node(node))
        .is_some_and(|node| {
            let bounds = node.bounds;
            position.x < bounds.x
                || position.y < bounds.y
                || position.x > bounds.x + bounds.width
                || position.y > bounds.y + bounds.height
        });
    if outside {
        state.access.field = None;
        state.focus_hint = None;
        let actions = state.ui.set_focus(None).into_iter().collect();
        remember_actions(state, actions);
    }
}

impl FluxaHost {
    pub fn scroll(&self, delta_y: f32) {
        self.with_state(|state| {
            if crate::screens::ambient::input(state)
                || page_locked(state)
            {
                return;
            }
            let viewport = logical_viewport(state);
            if active_route(state) == Route::Home {
                let max = region_max(state, fluxa_ui::ScrollId::Screen);
                let offset =
                    (state.scroll_get(ScrollKey::Screen(Route::Home)) + delta_y).clamp(0.0, max);
                state.scroll_set(ScrollKey::Screen(Route::Home), offset);
            } else {
                update_screen_scroll(state, delta_y);
            }
        });
    }

    pub fn gamepad_scroll(&self, delta_y: f32) {
        self.wheel(0.0, delta_y);
        self.with_state(|state| {
            crate::controls::input::hide_pointer(state);
            if !page_locked(state) {
                crate::render::layout::follow_focus(state);
            }
        });
    }

    pub fn mouse_moved(&self, x: f32, y: f32) {
        self.with_state(|state| {
            if crate::screens::ambient::input(state) {
                return;
            }
            let position = state.mirror_position(Pos2::new(x, y) * (state.density / state.scale()));
            let moved = state.mouse_position.replace(position) != Some(position);
            crate::playback::player::drag(state, position);
            if mouse_pan(state, PointerPhase::Move, position) {
                return;
            }
            let regained = state
                .focus_gained_at
                .is_some_and(|at| at.elapsed() < Duration::from_millis(400));
            if !regained {
                state.keyboard_focus_visible = false;
            }
            let over_skip = state
                .ui
                .node(fluxa_ui::NODE_PLAYER_SKIP)
                .is_some_and(|node| {
                    let bounds = node.bounds;
                    position.x >= bounds.x
                        && position.x <= bounds.x + bounds.width
                        && position.y >= bounds.y
                        && position.y <= bounds.y + bounds.height
                });
            if moved && !over_skip && let Some(player) = state.player.as_mut() {
                player.touch();
                player.show_all();
            }
            state
                .input_events
                .push(fluxa_input::Event::PointerMoved(position));
        });
    }

    pub fn mouse_button(&self, button: MouseButton, pressed: bool, x: f32, y: f32) {
        self.with_state(|state| {
            if crate::screens::ambient::pointer(
                state,
                if pressed {
                    PointerPhase::Down
                } else {
                    PointerPhase::Up
                },
            ) {
                return;
            }
            let position = state.mirror_position(Pos2::new(x, y) * (state.density / state.scale()));
            state.mouse_position = Some(position);
            state.keyboard_focus_visible = false;
            if pressed
                && state.card_menu.is_some()
                && crate::menus::card_menu::outside(state, position)
            {
                crate::menus::card_menu::dismiss(state);
                state.menu_closed_by_press = true;
                return;
            }
            if std::mem::take(&mut state.menu_closed_by_press) && !pressed {
                crate::controls::input::drop_press(state);
                return;
            }
            if matches!(button, MouseButton::Primary) {
                crate::menus::card_menu::hold(state, pressed, position);
                if std::mem::take(&mut state.hold_opened) && !pressed {
                    crate::controls::input::drop_press(state);
                    return;
                }
                let sped_up = crate::playback::player::release(state);
                if pressed {
                    crate::playback::player::press(state, position);
                }
                if crate::playback::trailer::double_click(state, pressed, position) {
                    return;
                }
                let phase = if pressed {
                    PointerPhase::Down
                } else {
                    PointerPhase::Up
                };
                if mouse_pan(state, phase, position) {
                    return;
                }
                if sped_up {
                    crate::controls::input::drop_press(state);
                    return;
                }
            }
            if pressed
                && matches!(button, MouseButton::Secondary)
                && state.card_menu.is_none()
                && crate::menus::card_menu::open_at(state, position)
            {
                return;
            }
            if state.welcome.is_some() && matches!(button, MouseButton::Primary) {
                let position = [position.x, position.y];
                let event = if pressed {
                    UiEvent::PointerDown {
                        position,
                        button: PointerButton::Primary,
                    }
                } else {
                    UiEvent::PointerUp {
                        position,
                        button: PointerButton::Primary,
                    }
                };
                let actions = state.ui.dispatch(event);
                remember_actions(state, actions);
                return;
            }
            if pressed && matches!(button, MouseButton::Primary) {
                blur_field_outside(state, position);
            }
            state.input_events.push(fluxa_input::Event::PointerButton {
                pos: position,
                button: match button {
                    MouseButton::Primary => fluxa_input::PointerButton::Primary,
                    MouseButton::Secondary => fluxa_input::PointerButton::Secondary,
                    MouseButton::Middle => fluxa_input::PointerButton::Middle,
                },
                pressed,
                modifiers: state.modifiers,
            });
        });
    }

    pub fn mouse_left(&self) {
        self.with_state(|state| {
            state.mouse_position = None;
            state.input_events.push(fluxa_input::Event::PointerGone);
        });
    }

    pub fn wheel(&self, delta_x: f32, delta_y: f32) {
        self.with_state(|state| {
            if crate::screens::ambient::input(state) {
                return;
            }
            let delta_x = if state.mirrored() { -delta_x } else { delta_x };
            let (delta_x, delta_y) = if state.modifiers.shift && delta_x == 0.0 {
                (delta_y, 0.0)
            } else {
                (delta_x, delta_y)
            };
            let now = Instant::now();
            let since_last = now.duration_since(std::mem::replace(&mut state.wheel_at, now));
            let [delta_x, delta_y] = state.wheel_lock.lock([delta_x, delta_y], since_last);
            state.input_events.push(fluxa_input::Event::Wheel {
                delta: Vec2::ZERO,
                phase: fluxa_input::TouchPhase::Start,
                modifiers: state.modifiers,
            });
            state.input_events.push(fluxa_input::Event::Wheel {
                delta: Vec2::new(-delta_x, -delta_y),
                phase: fluxa_input::TouchPhase::Move,
                modifiers: state.modifiers,
            });
            if crate::screens::unified_search::is_open(state) {
                crate::screens::unified_search::wheel(state, delta_y);
                return;
            }
            if state.card_menu.is_some() {
                crate::menus::card_menu::wheel(state, delta_y * WHEEL_GAIN);
                return;
            }
            if page_locked(state) {
                return;
            }
            let gain = if state.home.form_factor == UiFormFactorJson::Desktop {
                WHEEL_GAIN
            } else {
                1.0
            };
            let (delta_x, delta_y) = (delta_x * gain, delta_y * gain);
            if delta_x != 0.0
                && let Some(target) = state
                    .mouse_position
                    .and_then(|position| row_target_at(state, [position.x, position.y]))
            {
                let max = region_max(state, target.id());
                let offset = (state.scroll_get(target) + delta_x).clamp(0.0, max);
                scroll_write(state, target, offset, logical_viewport(state));
            }
            if delta_y != 0.0 {
                let pane = state
                    .mouse_position
                    .and_then(|position| pane_target_at(state, [position.x, position.y]));
                match pane {
                    Some(target) => {
                        let max = region_max(state, target.id());
                        let offset = (state.scroll_get(target) + delta_y).clamp(0.0, max);
                        state.scroll_set(target, offset);
                    }
                    None => update_screen_scroll(state, delta_y),
                }
            }
        });
    }

    pub fn set_modifiers(&self, modifiers: fluxa_input::Modifiers) {
        self.with_state(|state| state.modifiers = modifiers);
    }

    pub fn input_key(&self, key: fluxa_input::Key, pressed: bool) {
        self.with_state(|state| {
            if crate::screens::ambient::input(state) {
                return;
            }
            state.input_events.push(fluxa_input::Event::Key {
                key,
                pressed,
                repeat: false,
                modifiers: state.modifiers,
            });
        });
    }

    pub fn input_text(&self, text: &str) {
        self.with_state(|state| {
            state
                .input_events
                .push(fluxa_input::Event::Text(text.to_owned()))
        });
    }

    pub fn input_paste(&self, text: &str) {
        self.with_state(|state| {
            state
                .input_events
                .push(fluxa_input::Event::Paste(text.to_owned()))
        });
    }

    pub fn take_copied(&self) -> Option<String> {
        self.peek(|state| state.copied.take()).flatten()
    }

    pub fn input_event(&self, event: fluxa_input::Event) {
        self.with_state(|state| {
            if crate::screens::ambient::input(state) {
                return;
            }
            if crate::screens::ambient::input(state) {
                return;
            }
            if crate::screens::ambient::input(state) {
                return;
            }
            let event = if state.mirrored() {
                event.mirrored(|pos| state.mirror_position(pos))
            } else {
                event
            };
            state.input_events.push(event)
        });
    }

    pub fn ui_navigates(&self) -> bool {
        false
    }

    pub fn wants_keyboard(&self) -> bool {
        self.peek(|state| state.wants_keyboard).unwrap_or(false)
    }

    pub fn cursor(&self) -> fluxa_ui::gfx::CursorIcon {
        self.peek(|state| state.cursor).unwrap_or_default()
    }

    pub fn pointer_at(&self, phase: PointerPhase, x: f32, y: f32, event_ms: u64) {
        self.with_state(|state| {
            state.pointer_event_ms = Some(event_ms);
            if phase == PointerPhase::Down {
                state.touch_anchor_ms = Some(event_ms);
            }
        });
        self.pointer(phase, x, y);
        self.with_state(|state| state.pointer_event_ms = None);
    }

    pub fn pointer(&self, phase: PointerPhase, x: f32, y: f32) {
        self.with_state(|state| {
            if phase == PointerPhase::Down {
                state.home_focus.clear();
            }
            if crate::screens::ambient::pointer(state, phase) {
                return;
            }
            let ratio = state.density / state.scale();
            pointer_event(state, phase, [state.mirror_x(x * ratio), y * ratio])
        });
    }

    pub fn pointer_cancelled(&self, x: f32, y: f32) {
        self.with_state(|state| {
            state.pointer_slid = true;
            state.nav_drag = None;
        });
        self.pointer(PointerPhase::Up, x, y);
    }

    pub fn key_down(&self, input: KeyInput) {
        self.with_state(|state| {
            if crate::screens::ambient::input(state) {
                return;
            }
            let input = if state.mirrored() {
                match input {
                    KeyInput::Key(Key::Left) => KeyInput::Key(Key::Right),
                    KeyInput::Key(Key::Right) => KeyInput::Key(Key::Left),
                    KeyInput::Gamepad(GamepadButton::DPadLeft) => {
                        KeyInput::Gamepad(GamepadButton::DPadRight)
                    }
                    KeyInput::Gamepad(GamepadButton::DPadRight) => {
                        KeyInput::Gamepad(GamepadButton::DPadLeft)
                    }
                    other => other,
                }
            } else {
                input
            };
            if crate::playback::trailer::key(state, input) {
                return;
            }
            key_down(state, input)
        });
    }

    pub fn hold_speed(&self, held: bool) -> bool {
        self.with_state(|state| {
            if held {
                crate::playback::player::hold_from_remote(state)
            } else {
                crate::playback::player::release(state)
            }
        })
        .unwrap_or(false)
    }

    pub fn cancel_confirm(&self) {
        self.with_state(|state| {
            state.confirm_hold = None;
            crate::playback::player::release(state);
        });
    }

    pub fn confirm_key(&self, pressed: bool) {
        let click = self
            .with_state(|state| {
                if !pressed {
                    crate::playback::player::release(state);
                    return matches!(
                        state.confirm_hold.take(),
                        Some(Confirm::Held(_) | Confirm::Click)
                    );
                }
                state
                    .confirm_hold
                    .get_or_insert(Confirm::Held(Instant::now()));
                false
            })
            .unwrap_or(false);
        if click {
            self.key_down(KeyInput::Key(Key::Enter));
        }
    }

    pub fn shortcut(&self, chord: &str, repeat: bool) -> bool {
        self.with_state(|state| {
            if crate::screens::ambient::input(state) {
                return true;
            }
            if crate::skins::close_page() {
                return true;
            }
            if crate::controls::shortcuts::recording(state) {
                crate::controls::shortcuts::record(state, chord);
                return true;
            }
            crate::screens::unified_search::chord(state, chord)
                || crate::controls::shortcuts::run(state, chord, repeat)
        })
        .unwrap_or(false)
    }

    pub fn shortcut_recording(&self) -> bool {
        self.peek(|state| crate::controls::shortcuts::recording(state))
            .unwrap_or(false)
    }

    pub fn can_go_back(&self) -> bool {
        self.peek(|state| {
            state.player_full()
                || crate::screens::unified_search::is_open(state)
                || state.profiles.is_some()
                || state.welcome.is_some()
                || state.route != Route::Home
                || crate::skins::page_open()
                || fluxa_ui::inspecting()
        })
        .unwrap_or(false)
    }

    pub fn back(&self) -> bool {
        self.with_state(|state| {
            if crate::screens::ambient::input(state) {
                return true;
            }
            if crate::skins::close_inspector() {
                return true;
            }
            if crate::screens::unified_search::is_open(state) {
                crate::screens::unified_search::dismiss(state);
                return true;
            }
            if state
                .ui
                .focused()
                .and_then(|node| state.ui.node(node))
                .is_some_and(|node| node.kind == UiNodeKind::Input)
            {
                state.focus_hint = None;
                let actions = state.ui.set_focus(None).into_iter().collect();
                remember_actions(state, actions);
                return true;
            }
            if !state.player_full()
                && state.profiles.is_none()
                && state.welcome.is_none()
                && state.card_menu.is_none()
                && state.settings.update.whats_new.is_null()
                && state.route == Route::Home
            {
                return false;
            }
            key_down(state, KeyInput::Key(Key::Back));
            true
        })
        .unwrap_or(false)
    }

    pub fn focused_node(&self) -> Option<u64> {
        self.peek(|state| state.ui.focused()).flatten()
    }

    pub fn text_toolbar(&self) -> Option<[f32; 6]> {
        self.peek(|state| {
            let field = state.access.field.as_ref()?;
            let anchor = field.toolbar?;
            Some([
                anchor.min.x,
                anchor.min.y,
                anchor.max.x,
                anchor.max.y,
                f32::from(u8::from(field.selection[0] != field.selection[1])),
                f32::from(u8::from(field.kind.secret())),
            ])
        })
        .flatten()
    }

    pub fn dismiss_text_toolbar(&self) {
        self.peek(|state| {
            if let Some(gpu) = state.gpu.as_ref() {
                fluxa_ui::dismiss_text_toolbar(&gpu.ui);
            }
        });
    }

    pub fn text_input_focused(&self) -> bool {
        self.peek(|state| {
            state.access.field.is_some()
                || state
                    .ui
                    .focused()
                    .and_then(|node| state.ui.node(node))
                    .is_some_and(|node| node.kind == UiNodeKind::Input)
        })
        .unwrap_or(false)
    }

    pub fn caret_bounds(&self) -> Option<[f32; 4]> {
        self.peek(|state| state.access.caret.map(|[x, y, w, h]| [x, y, w, h]))
            .flatten()
    }

    pub fn focused_bounds(&self) -> Option<[f32; 4]> {
        self.peek(|state| {
            if let Some(field) = &state.access.field {
                return Some([
                    field.rect.min.x,
                    field.rect.min.y,
                    field.rect.width(),
                    field.rect.height(),
                ]);
            }
            let node = state.ui.node(state.ui.focused()?)?;
            Some([
                node.bounds.x,
                node.bounds.y,
                node.bounds.width,
                node.bounds.height,
            ])
        })
        .flatten()
    }

    pub fn blur_text_input(&self) {
        self.with_state(|state| {
            state.focus_hint = None;
            if state
                .ui
                .focused()
                .and_then(|node| state.ui.node(node))
                .is_some_and(|node| node.kind == UiNodeKind::Input)
            {
                let actions = state.ui.set_focus(None).into_iter().collect();
                remember_actions(state, actions);
            }
        });
    }

    pub fn focus_node(&self, node: u64) {
        self.with_state(|state| {
            state.home_focus.clear();
            state.keyboard_focus_visible = true;
            rebuild_current_ui(state);
            state.auto_focus = None;
            let actions = state.ui.dispatch(UiEvent::FocusRequest(node));
            remember_actions(state, actions);
            ensure_focused_visible(state);
        });
    }

    pub fn activate_node(&self, node: u64) {
        self.with_state(|state| {
            if crate::controls::semantics::activate_click(state, node) {
                return;
            }
            rebuild_current_ui(state);
            remember_actions(state, vec![UiAction::Activated(node)]);
        });
    }

    pub fn focused_text(&self) -> Option<String> {
        self.peek(|state| match &state.access.field {
            Some(field) => Some(
                state
                    .field_text
                    .as_ref()
                    .filter(|pending| pending.id == field.id)
                    .map_or_else(|| field.text.clone(), |pending| pending.text.clone()),
            ),
            None => crate::state::actions::focused_text(state),
        })
        .flatten()
    }

    pub fn focused_field_id(&self) -> u64 {
        self.peek(|state| field_id(state)).unwrap_or(0)
    }

    pub fn set_focused_text(&self, text: &str) {
        let id = self.focused_field_id();
        self.set_field_text(id, text);
    }

    pub fn set_field_text(&self, id: u64, text: &str) {
        self.with_state(|state| {
            if let Some(field) = &state.access.field {
                if field.id == id && field.text != text {
                    let end = text.chars().count();
                    state.field_text = Some(fluxa_ui::PendingField {
                        id,
                        text: text.to_owned(),
                        selection: [end, end],
                        composing: None,
                    });
                }
            } else if id != 0 && state.ui.focused() == Some(id) {
                crate::state::actions::edit_text(state, id, |value| *value = text.to_owned());
            }
        });
    }

    pub fn text_input(&self, text: &str) {
        self.with_state(|state| {
            let actions = state.ui.dispatch(UiEvent::TextInput(text.to_owned()));
            remember_actions(state, actions);
        });
    }
}

pub(crate) fn field_id(state: &RendererState) -> u64 {
    if let Some(field) = &state.access.field {
        return field.id;
    }
    state
        .ui
        .focused()
        .filter(|node| {
            state
                .ui
                .node(*node)
                .is_some_and(|node| node.kind == UiNodeKind::Input)
        })
        .unwrap_or(0)
}

pub(crate) fn notify_input_focus(state: &mut RendererState) {
    let id = field_id(state);
    let edited = crate::controls::ime::changed(state);
    if id == state.notified_field && !edited {
        return;
    }
    state.notified_field = id;
    if let Some(listener) = crate::INPUT_FOCUS.get() {
        listener();
    }
}
