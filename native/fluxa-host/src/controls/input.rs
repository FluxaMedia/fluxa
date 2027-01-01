use crate::*;

pub(crate) fn advance_home_inertia(state: &mut RendererState) {
    let now = Instant::now();
    let elapsed = now
        .duration_since(state.scroll_animation_at)
        .min(Duration::from_millis(50));
    state.scroll_animation_at = now;
    if state.touch_start.is_some() || elapsed.is_zero() {
        return;
    }
    let Some(target) = state.active_scroll else {
        state.scroll_motion.stop();
        return;
    };
    if let Some(value) = state.scroll_motion.step(elapsed) {
        let viewport = logical_viewport(state);
        scroll_write(state, target, value, viewport);
    }
    if !state.scroll_motion.is_active() {
        state.active_scroll = None;
    }
}

fn scroll_extent(key: ScrollKey, viewport: Viewport) -> f32 {
    if key.axis() == 1 {
        viewport.height
    } else {
        viewport.width
    }
}

pub(crate) fn scroll_key(state: &RendererState, id: fluxa_ui::ScrollId) -> ScrollKey {
    match id {
        fluxa_ui::ScrollId::Screen => ScrollKey::Screen(active_route(state)),
        fluxa_ui::ScrollId::Row(row) => ScrollKey::Row(active_route(state), row),
        fluxa_ui::ScrollId::Pane(pane) => ScrollKey::Pane(active_route(state), pane),
        fluxa_ui::ScrollId::Chips => ScrollKey::Chips,
        fluxa_ui::ScrollId::Strip(name) => ScrollKey::Strip(name),
    }
}

pub(crate) fn region_max(state: &RendererState, id: fluxa_ui::ScrollId) -> f32 {
    let (route, regions) = &state.scroll_regions;
    if *route != active_route(state) && *route != state.route {
        return 0.0;
    }
    regions
        .iter()
        .find(|region| region.id == id)
        .map_or(0.0, |region| region.max)
}

fn scroll_read(state: &RendererState, key: ScrollKey) -> (f32, f32) {
    (state.scroll_get(key), region_max(state, key.id()))
}

pub(crate) fn scroll_write(
    state: &mut RendererState,
    key: ScrollKey,
    value: f32,
    viewport: Viewport,
) {
    state.scroll_set(key, value);
    if let ScrollKey::Row(Route::Home, row) = key {
        request_home_row_load_more(state, row, viewport);
    }
}

fn track_touch(state: &mut RendererState, now: Instant, position: [f32; 2]) {
    let seconds = match (state.pointer_event_ms, state.touch_anchor_ms) {
        (Some(at), Some(anchor)) => at.saturating_sub(anchor) as f32 / 1000.0,
        _ => now.duration_since(state.touch_epoch).as_secs_f32(),
    };
    state.touch_tracker.add(seconds, position);
}

fn scroll_feel(state: &RendererState) -> fluxa_ui::ScrollFeel {
    fluxa_ui::ScrollFeel::for_platform(state.home.platform)
}

fn scroll_drag(state: &mut RendererState, target: ScrollKey, delta: f32) {
    let viewport = logical_viewport(state);
    let (offset, max) = scroll_read(state, target);
    let next = fluxa_ui::scroll_drag(
        scroll_feel(state),
        offset,
        delta,
        max,
        scroll_extent(target, viewport),
    );
    scroll_write(state, target, next, viewport);
}

fn scroll_release(state: &mut RendererState, position: [f32; 2]) {
    let now = Instant::now();
    track_touch(state, now, position);
    let Some(target) = state.active_scroll else {
        return;
    };
    let (offset, max) = scroll_read(state, target);
    let velocity = -state.touch_tracker.fling_velocity(target.axis());
    let feel = scroll_feel(state);
    let density = state.density;
    state
        .scroll_motion
        .release(feel, offset, velocity, max, density);
    state.scroll_animation_at = now;
    if !state.scroll_motion.is_active() {
        state.active_scroll = None;
    }
}

pub(crate) fn request_home_row_load_more(
    state: &mut RendererState,
    content_row_index: usize,
    viewport: Viewport,
) {
    let offset = state
        .home
        .row_scroll_offsets
        .get(content_row_index)
        .copied()
        .unwrap_or(0.0);
    request_home_row_load_more_at(state, content_row_index, viewport, offset);
}

pub(crate) fn request_home_row_load_more_at(
    state: &mut RendererState,
    content_row_index: usize,
    viewport: Viewport,
    offset: f32,
) {
    if state.route != Route::Home {
        return;
    }
    let has_continue_row = state.home.has_continue_row();
    let Some(row_index) = content_row_index.checked_sub(usize::from(has_continue_row)) else {
        return;
    };
    let Some(card_count) = state.home.rows.get(row_index).map(|row| row.cards.len()) else {
        return;
    };
    let scroll_index = row_index + usize::from(has_continue_row);
    let max_offset = region_max(state, fluxa_ui::ScrollId::Row(scroll_index));
    if max_offset <= 0.0 {
        return;
    }
    let visible_width = (viewport.width * 0.9).max(1.0);
    let card_pitch = (max_offset + visible_width) / card_count as f32;
    let threshold = (visible_width * 2.0).max(card_pitch * 6.0).min(max_offset);
    if offset < (max_offset - threshold).max(0.0) {
        return;
    }
    load_home_row(state, row_index);
}

pub(crate) fn load_home_row_near(state: &mut RendererState, row_index: usize, column: usize) {
    const AHEAD: usize = 8;
    if state
        .home
        .rows
        .get(row_index)
        .is_some_and(|row| column + AHEAD >= row.cards.len())
    {
        load_home_row(state, row_index);
    }
}

fn load_home_row(state: &mut RendererState, row_index: usize) {
    let Some(row) = state.home.rows.get(row_index) else {
        return;
    };
    let Some(row_id) = row.id.as_deref().map(str::trim).filter(|id| !id.is_empty()) else {
        return;
    };
    let card_count = row.cards.len();
    if !row.can_load_more
        || card_count == 0
        || state.load_more_requested_counts.get(row_id) == Some(&card_count)
    {
        return;
    }
    state
        .load_more_requested_counts
        .insert(row_id.to_owned(), card_count);
    if let Some(category) = row.catalog_page.as_ref() {
        let content_type = category
            .get("contentType")
            .or_else(|| category.get("type"))
            .and_then(Value::as_str)
            .filter(|value| matches!(*value, "movie" | "series"))
            .unwrap_or("movie");
        let transport_url = category
            .get("addonTransportUrl")
            .or_else(|| category.get("transportUrl"))
            .cloned()
            .unwrap_or(Value::Null);
        let catalog_id = category
            .get("catalogId")
            .or_else(|| category.get("id"))
            .cloned()
            .unwrap_or(Value::Null);
        let skip =
            json!(category.get("skip").and_then(Value::as_i64).unwrap_or(0) + card_count as i64);
        let remote_sources = category
            .get("remoteSources")
            .or_else(|| category.get("remoteSource"))
            .cloned()
            .unwrap_or(Value::Null);
        let command = json!({
            "type": "catalogPageRequested",
            "categoryId": row_id,
            "transportUrl": transport_url,
            "contentType": content_type,
            "catalogId": catalog_id,
            "skip": skip,
            "genre": category.get("addonGenre").or_else(|| category.get("genre")),
            "remoteSource": remote_sources,
            "profile": Value::Null,
        });
        state
            .pending_native_actions
            .push(NativeAction::CoreCommand { command });
    } else {
        state.pending_native_actions.push(NativeAction::LoadMore {
            row_id: row_id.to_owned(),
        });
    }
}

pub(crate) fn screen_scroll_max(state: &RendererState) -> f32 {
    region_max(state, fluxa_ui::ScrollId::Screen)
}

pub(crate) fn update_screen_scroll(state: &mut RendererState, delta: f32) {
    let max_offset = screen_scroll_max(state);
    let key = ScrollKey::Screen(active_route(state));
    let offset = (state.scroll_get(key) + delta).clamp(0.0, max_offset);
    state.scroll_set(key, offset);
}

pub(crate) fn row_target_at(state: &RendererState, position: [f32; 2]) -> Option<ScrollKey> {
    let (route, regions) = &state.scroll_regions;
    if *route != active_route(state) && *route != state.route {
        return None;
    }
    let point = Pos2::new(position[0], position[1]);
    regions
        .iter()
        .filter(|region| region.axis == fluxa_ui::ScrollAxis::Horizontal)
        .find(|region| region.rect.contains(point))
        .map(|region| scroll_key(state, region.id))
}

pub(crate) fn pane_target_at(state: &RendererState, position: [f32; 2]) -> Option<ScrollKey> {
    let (route, regions) = &state.scroll_regions;
    if *route != active_route(state) && *route != state.route {
        return None;
    }
    let point = Pos2::new(position[0], position[1]);
    regions
        .iter()
        .filter(|region| {
            matches!(region.id, fluxa_ui::ScrollId::Pane(_)) && region.max > 0.0
        })
        .find(|region| region.rect.contains(point))
        .map(|region| scroll_key(state, region.id))
}

fn pan_target(state: &RendererState, start: [f32; 2], total_x: f32, total_y: f32) -> ScrollKey {
    if total_x.abs() > total_y.abs() * 1.15
        && let Some(target) = row_target_at(state, start)
        && scroll_read(state, target).1 > 0.0
    {
        return target;
    }
    pane_target_at(state, start).unwrap_or_else(|| ScrollKey::Screen(active_route(state)))
}

fn strip_at(state: &RendererState, at: [f32; 2]) -> bool {
    row_target_at(state, at).is_some_and(|key| scroll_read(state, key).1 > 0.0)
}

fn pan_enabled(state: &RendererState, at: [f32; 2]) -> bool {
    match input_layer(state) {
        InputLayer::Screen => {
            state.nav_drag.is_none() && state.card_menu.is_none() && state.search.is_none()
        }
        InputLayer::Player => {
            screen_scroll_max(state) > 0.0
                || strip_at(state, at)
                || pane_target_at(state, at).is_some()
        }
        _ => false,
    }
}

const PAGE_TURN: f32 = 60.0;

fn grabs_pager(state: &RendererState, start: [f32; 2], total_x: f32, total_y: f32) -> bool {
    total_x.abs() > total_y.abs() * 1.15
        && matches!(state.active_scroll, Some(ScrollKey::Screen(Route::Home)))
        && state
            .gpu
            .as_ref()
            .is_some_and(|gpu| fluxa_ui::pager_at(&gpu.ui, Pos2::new(start[0], start[1])))
}

pub(crate) fn pan(state: &mut RendererState, phase: PointerPhase, position: [f32; 2]) -> bool {
    let origin = state.touch_start.unwrap_or(position);
    if phase != PointerPhase::Up && !pan_enabled(state, origin) {
        return false;
    }
    let now = Instant::now();
    match phase {
        PointerPhase::Down => {
            let caught = state.scroll_motion.is_active() && state.active_scroll.is_some();
            state.touch_start = Some(position);
            state.touch_last = Some(position);
            state.touch_last_at = Some(now);
            state.touch_epoch = now;
            state.touch_tracker.clear();
            track_touch(state, now, position);
            state.touch_scrolled = caught;
            state.scroll_motion.stop();
            state.scroll_animation_at = now;
            if !caught {
                state.active_scroll = None;
            }
            caught
        }
        PointerPhase::Move => {
            let (Some(start), Some(last)) = (state.touch_start, state.touch_last) else {
                return false;
            };
            if !state.touch_scrolled {
                let total_x = start[0] - position[0];
                let total_y = start[1] - position[1];
                if total_x.hypot(total_y) <= scroll_feel(state).touch_slop() {
                    return false;
                }
                state.touch_scrolled = true;
                state.active_scroll = Some(pan_target(state, start, total_x, total_y));
                state.pager_grabbed = grabs_pager(state, start, total_x, total_y);
            }
            if state.pager_grabbed {
                if let Some(gpu) = state.gpu.as_ref() {
                    fluxa_ui::drag_pager(&gpu.ui, position[0] - start[0]);
                }
                state.touch_last = Some(position);
                state.touch_last_at = Some(now);
                return true;
            }
            if let Some(target) = state.active_scroll {
                let axis = target.axis();
                let delta = last[axis] - position[axis];
                if delta != 0.0 {
                    scroll_drag(state, target, delta);
                }
            }
            track_touch(state, now, position);
            state.touch_last = Some(position);
            state.touch_last_at = Some(now);
            true
        }
        PointerPhase::Up => {
            let was_scroll = state.touch_scrolled;
            if std::mem::take(&mut state.pager_grabbed) {
                let dx = position[0] - origin[0];
                if let Some(gpu) = state.gpu.as_ref() {
                    fluxa_ui::release_pager(&gpu.ui, (dx.abs() >= PAGE_TURN).then_some(dx < 0.0));
                }
                state.active_scroll = None;
            } else if was_scroll {
                scroll_release(state, position);
            }
            state.touch_start = None;
            state.touch_last = None;
            state.touch_last_at = None;
            state.touch_scrolled = false;
            state.touch_tracker.clear();
            was_scroll
        }
    }
}

pub(crate) fn mouse_pan(state: &mut RendererState, phase: PointerPhase, position: Pos2) -> bool {
    let at = [position.x, position.y];
    match phase {
        PointerPhase::Down => {
            let on_strip = input_layer(state) == InputLayer::Player && strip_at(state, at);
            let blocked = !on_strip
                && state.gpu.as_ref().is_some_and(|gpu| {
                    fluxa_ui::scroll_blocked(&gpu.ui) || fluxa_ui::pointer_over_mini_player(
                        &gpu.ui,
                        position,
                    )
                });
            let on_slider = state
                .rendered_layout
                .as_ref()
                .is_some_and(|(_, layout)| layout.sliders.iter().any(|bar| bar.contains(position)));
            if blocked || on_slider || !pan_enabled(state, at) {
                return false;
            }
            state.mouse_pan = true;
            pan(state, phase, at);
            false
        }
        PointerPhase::Move => {
            if !state.mouse_pan {
                return false;
            }
            let was_scrolling = state.touch_scrolled;
            let scrolling = pan(state, phase, at);
            if scrolling && !was_scrolling {
                state.input_events.push(fluxa_input::Event::PointerGone);
            }
            scrolling
        }
        PointerPhase::Up => {
            if !std::mem::take(&mut state.mouse_pan) {
                return false;
            }
            pan(state, phase, at)
        }
    }
}

pub(crate) fn logical_viewport(state: &RendererState) -> Viewport {
    Viewport::new(
        (state.size[0] as f32 / state.scale()).round().max(1.0) as u32,
        (state.size[1] as f32 / state.scale()).round().max(1.0) as u32,
        state.home.form_factor.into(),
    )
    .with_platform(state.home.platform)
    .with_safe_area(window_top(state), 0.0, 0.0)
    .with_safe_bottom(state.safe_bottom)
}

/// The room a desktop window needs for its own buttons. Phones and TVs lay out their pages without
/// the top inset.
pub(crate) fn window_top(state: &RendererState) -> f32 {
    if state.home.form_factor == UiFormFactorJson::Desktop {
        state.safe_top
    } else {
        0.0
    }
}

fn forward_pointer(state: &mut RendererState, phase: PointerPhase, pos: Pos2) {
    let button = |pressed| fluxa_input::Event::PointerButton {
        pos,
        button: fluxa_input::PointerButton::Primary,
        pressed,
        modifiers: state.modifiers,
    };
    match phase {
        PointerPhase::Move => state.input_events.push(fluxa_input::Event::PointerMoved(pos)),
        PointerPhase::Down => {
            state.input_events.push(fluxa_input::Event::PointerMoved(pos));
            state.input_events.push(button(true));
        }
        PointerPhase::Up => {
            state.input_events.push(button(false));
            state.input_events.push(fluxa_input::Event::PointerGone);
        }
    }
}

pub(crate) fn drop_press(state: &mut RendererState) {
    state.input_events.push(fluxa_input::Event::PointerButton {
        pos: Pos2::new(-1.0, -1.0),
        button: fluxa_input::PointerButton::Primary,
        pressed: false,
        modifiers: state.modifiers,
    });
    state.input_events.push(fluxa_input::Event::PointerGone);
}

fn input_node_at(state: &RendererState, position: [f32; 2]) -> bool {
    state
        .ui
        .hit_test(position)
        .and_then(|id| state.ui.node(id))
        .is_some_and(|node| node.kind == UiNodeKind::Input)
}

fn grip_pointer(state: &mut RendererState, phase: PointerPhase, position: [f32; 2]) -> bool {
    let pos = Pos2::new(position[0], position[1]);
    if phase == PointerPhase::Down {
        let over = state.gpu.as_ref().is_some_and(|gpu| {
            fluxa_ui::text_grip_hit(&gpu.ui, pos)
        });
        if !over {
            return false;
        }
        state.grip_drag = true;
    }
    if !state.grip_drag {
        return false;
    }
    forward_pointer(state, phase, pos);
    if phase == PointerPhase::Up {
        state.grip_drag = false;
    }
    true
}

pub(crate) fn pointer_event(state: &mut RendererState, phase: PointerPhase, position: [f32; 2]) {
    if phase == PointerPhase::Down {
        state.pointer_down_at = position;
        state.pointer_slid = false;
    }
    let [from_x, from_y] = state.pointer_down_at;
    state.pointer_slid |= (position[0] - from_x).hypot(position[1] - from_y) > scroll_feel(state).touch_slop();
    if grip_pointer(state, phase, position) {
        return;
    }
    if input_layer(state) != InputLayer::Screen {
        let at = Pos2::new(position[0], position[1]);
        let sped_up = match phase {
            PointerPhase::Down => {
                crate::playback::player::press(state, at);
                false
            }
            PointerPhase::Move => {
                crate::playback::player::drag(state, at);
                false
            }
            PointerPhase::Up => crate::playback::player::release(state),
        };
        let was_scrolling = state.touch_scrolled;
        let scrolling = pan(state, phase, position);
        match phase {
            PointerPhase::Up if sped_up || scrolling || state.pointer_slid => drop_press(state),
            PointerPhase::Move if scrolling && !was_scrolling => {
                state.input_events.push(fluxa_input::Event::PointerGone);
            }
            _ if scrolling => {}
            _ => forward_pointer(state, phase, at),
        }
        return;
    }
    if nav_drag(state, phase, position) {
        return;
    }
    match phase {
        PointerPhase::Down => {
            state.keyboard_focus_visible = false;
            state.auto_focus = None;
            if state.route == Route::Detail {
                state.restore_search = None;
            }
            state.touch_down_at = Some(Instant::now());
            state.field_touch = input_node_at(state, position) || state.access.field.is_some();
            if state.field_touch {
                forward_pointer(state, phase, Pos2::new(position[0], position[1]));
            }
            if pan(state, phase, position) {
                return;
            }
        }
        PointerPhase::Move => {
            let at = Pos2::new(position[0], position[1]);
            if state.field_touch {
                forward_pointer(state, phase, at);
            }
            let was_scrolling = state.touch_scrolled;
            pan(state, phase, position);
            if state.field_touch && state.touch_scrolled && !was_scrolling {
                state.input_events.push(fluxa_input::Event::PointerGone);
                state.field_touch = false;
            }
        }
        PointerPhase::Up => {
            state.touch_down_at = None;
            if std::mem::take(&mut state.field_touch) {
                forward_pointer(state, phase, Pos2::new(position[0], position[1]));
            }
            if pan(state, phase, position) || state.pointer_slid {
                return;
            }
        }
    }
    let event = match phase {
        PointerPhase::Move => UiEvent::PointerMove { position },
        PointerPhase::Down => UiEvent::PointerDown {
            position,
            button: PointerButton::Primary,
        },
        PointerPhase::Up => UiEvent::PointerUp {
            position,
            button: PointerButton::Primary,
        },
    };
    let actions = state.ui.dispatch(event);
    remember_actions(state, actions);
}

pub(crate) struct NavDrag {
    over: Option<fluxa_renderer::Rect>,
    slid: bool,
}

fn nav_drag(state: &mut RendererState, phase: PointerPhase, position: [f32; 2]) -> bool {
    if phase == PointerPhase::Down {
        let on_bar = !state.player_full()
            && state
                .ui
                .node(fluxa_ui::NODE_SURFACE)
                .is_some_and(|bar| holds(bar.bounds, position));
        if !on_bar {
            return false;
        }
        state.keyboard_focus_visible = false;
        state.auto_focus = None;
        state.nav_drag = Some(NavDrag {
            over: nav_tab(state, position).map(|(_, bounds)| bounds),
            slid: false,
        });
        return true;
    }
    let Some(drag) = &state.nav_drag else {
        return false;
    };
    let (over, slid) = (drag.over, drag.slid);
    let tab = nav_tab(state, position);
    let target = match phase {
        PointerPhase::Move => tab.filter(|_| over.is_none_or(|bounds| !holds(bounds, position))),
        _ => {
            state.nav_drag = None;
            tab.filter(|_| !slid)
        }
    };
    if let Some((node, bounds)) = target {
        if let Some(drag) = &mut state.nav_drag {
            *drag = NavDrag { over: Some(bounds), slid: true };
        }
        remember_actions(state, vec![UiAction::Activated(node)]);
    }
    true
}

fn holds(bounds: fluxa_renderer::Rect, [x, y]: [f32; 2]) -> bool {
    x >= bounds.x && x < bounds.x + bounds.width && y >= bounds.y && y < bounds.y + bounds.height
}

fn nav_tab(state: &RendererState, position: [f32; 2]) -> Option<(u64, fluxa_renderer::Rect)> {
    let bar = state.ui.node(fluxa_ui::NODE_SURFACE)?.bounds;
    if !holds(bar, position) {
        return None;
    }
    let node = state.ui.node(state.ui.hit_test(position)?)?;
    (node.kind == UiNodeKind::Button).then_some((node.id, node.bounds))
}

pub(crate) fn hide_pointer(state: &mut RendererState) {
    if !state.keyboard_focus_visible {
        state.input_events.push(fluxa_input::Event::PointerGone);
    }
    state.keyboard_focus_visible = true;
}

pub(crate) fn key_down(state: &mut RendererState, input: KeyInput) {
    state.settings.gamepad_active = matches!(input, KeyInput::Gamepad(_));
    if let KeyInput::Gamepad(button) = input
        && crate::controls::shortcuts::pad_input(state, button)
    {
        return;
    }
    if matches!(
        input,
        KeyInput::Key(Key::Back | Key::Escape) | KeyInput::Gamepad(GamepadButton::East)
    ) && crate::skins::close_inspector()
    {
        return;
    }
    if matches!(input, KeyInput::Key(Key::Back | Key::Escape))
        && !state.settings.update.whats_new.is_null()
    {
        crate::system::updates::activate_node(state, fluxa_ui::NODE_WHATS_NEW_CLOSE);
        return;
    }
    if state.card_menu.is_some() && crate::menus::card_menu::key(state, input) {
        return;
    }
    if state.player_full()
        && matches!(
            crate::playback::player::key(state, input),
            crate::playback::player::KeyOutcome::Handled
        )
    {
        return;
    }
    if crate::screens::unified_search::key(state, input)
        || crate::menus::card_menu::key(state, input)
        || crate::screens::detail_modal::key(state, input)
    {
        return;
    }
    if matches!(input, KeyInput::Key(Key::Back | Key::Escape))
        && crate::system::downloads::close_group(state)
    {
        return;
    }
    if matches!(input, KeyInput::Gamepad(GamepadButton::West)) {
        hide_pointer(state);
        crate::menus::card_menu::open_from_focus(state);
        return;
    }
    if !matches!(input, KeyInput::Key(Key::Back | Key::Escape)) {
        hide_pointer(state);
    }
    if matches!(
        input,
        KeyInput::Key(Key::Up | Key::Down | Key::Left | Key::Right | Key::Back | Key::Escape)
    ) {
        state.ime_engaged = None;
    }
    if matches!(input, KeyInput::Key(Key::Enter))
        && let Some(node) = state
            .access
            .field
            .as_ref()
            .and_then(|field| field.mounted_node)
            .or_else(|| state.ui.focused())
        && crate::state::actions::submit_field(state, node)
    {
        return;
    }
    if matches!(input, KeyInput::Key(Key::Enter))
        && let Some(node) = state.ui.focused()
        && state
            .ui
            .node(node)
            .is_some_and(|node| node.kind == UiNodeKind::Input)
    {
        state.ime_engaged = Some(node);
    }
    if matches!(input, KeyInput::Key(Key::Enter))
        && (open_search_input(state) || submit_addon_url(state))
    {
        return;
    }
    let confirm = matches!(
        input,
        KeyInput::Key(Key::Enter) | KeyInput::Gamepad(GamepadButton::South)
    );
    let input = if confirm && on_current_page(state) {
        KeyInput::Key(Key::Right)
    } else {
        input
    };
    rebuild_current_ui(state);
    state.auto_focus = None;
    state.pressed_tab = state
        .ui
        .focused()
        .filter(|_| {
            matches!(
                input,
                KeyInput::Key(Key::Enter) | KeyInput::Gamepad(GamepadButton::South)
            )
        })
        .and_then(|node| match crate::skins::local_for_node(node)? {
            crate::skins::Local::Choose(key, value) if key == "section" => Some((key, value)),
            _ => None,
        });
    if let Some(node) = state.ui.focused()
        && !state.ui.is_docked(node)
    {
        let route = active_route(state);
        state.left_focus.retain(|(left, ..)| *left != route);
        state
            .left_focus
            .push((route, node, crate::skins::skin_action(node)));
    }
    if matches!(input, KeyInput::Backspace)
        && let Some(node) = state.ui.focused()
        && edit_text(state, node, |text| {
            text.pop();
        })
    {
        return;
    }
    if matches!(input, KeyInput::Backspace)
        && state.route == Route::Discover
        && state.home.form_factor == UiFormFactorJson::Tv
        && state.search.is_none()
        && state.card_menu.is_none()
        && state.discover.query.pop().is_some()
    {
        crate::skins::set_field("discoverSearch", state.discover.query.clone());
        schedule_discover_search(state);
        reset_ui(state);
        return;
    }
    let vertical = matches!(
        input,
        KeyInput::Key(Key::Up | Key::Down)
            | KeyInput::Gamepad(GamepadButton::DPadUp | GamepadButton::DPadDown)
    );
    let previous = state.ui.focused();
    let up = matches!(
        input,
        KeyInput::Key(Key::Up) | KeyInput::Gamepad(GamepadButton::DPadUp)
    );
    if crate::controls::home_focus::key(state, input) {
        return;
    }
    if up
        && state.route == Route::Home
        && previous.is_some_and(legacy_home_card)
        && let Some(action) = state.ui.move_up_where(legacy_home_card)
    {
        remember_actions(state, vec![action]);
        focus_row_start(state, previous);
        ensure_focused_visible(state);
        return;
    }
    if up
        && state.route == Route::Detail
        && previous.is_some_and(detail_content)
        && let Some(action) = state.ui.move_up_where(detail_content)
    {
        remember_actions(state, vec![action]);
        focus_current_season(state, previous);
        ensure_focused_visible(state);
        return;
    }
    let actions = match input {
        KeyInput::Gamepad(button) => state.ui.dispatch(UiEvent::GamepadButton {
            button,
            pressed: true,
        }),
        KeyInput::Key(key) => state.ui.dispatch(UiEvent::KeyDown(key)),
        KeyInput::Backspace => return,
    };
    remember_actions(state, actions);
    if vertical {
        focus_row_start(state, previous);
        focus_current_season(state, previous);
    }
    ensure_focused_visible(state);
}

fn on_current_page(state: &RendererState) -> bool {
    let Some(node) = state.ui.focused().filter(|node| state.ui.is_docked(*node)) else {
        return false;
    };
    matches!(
        crate::skins::action_for_node(node),
        Some(NativeAction::Navigate { destination }) if destination == active_route(state)
    )
}

fn legacy_home_card(id: u64) -> bool {
    (NODE_CARD_BASE..fluxa_ui::NODE_SKIN_BASE).contains(&id)
}

fn detail_content(node: u64) -> bool {
    let node = crate::skins::canonical(node);
    node != fluxa_ui::NODE_DETAIL_BACK && !fluxa_ui::is_navigation_node(node)
}

fn focus_current_season(state: &mut RendererState, previous: Option<u64>) {
    if state.route != Route::Detail {
        return;
    }
    let season = |node: u64| match crate::skins::local_for_node(node)? {
        crate::skins::Local::Choose(key, value) if key == "detail:season" => {
            value.parse::<i64>().ok()
        }
        _ => None,
    };
    if previous.and_then(season).is_some() || state.ui.focused().and_then(season).is_none() {
        return;
    }
    let current = state.detail.current_season();
    let root = state.ui.root();
    let chip = state.ui.node(root).and_then(|root| {
        root.children
            .iter()
            .copied()
            .find(|node| season(*node) == Some(current))
    });
    if let Some(action) = chip.and_then(|chip| state.ui.set_focus(Some(chip))) {
        remember_actions(state, vec![action]);
    }
}

fn focus_row_start(state: &mut RendererState, previous: Option<u64>) {
    if state.route != Route::Home {
        return;
    }
    let Some(focused) = state.ui.focused().filter(|id| legacy_home_card(*id)) else {
        return;
    };
    let card = (focused - NODE_CARD_BASE) as usize;
    let Some(row) = fluxa_ui::home_row_of_card(&state.home, card) else {
        return;
    };
    let same_row = previous
        .filter(|id| legacy_home_card(*id))
        .and_then(|id| fluxa_ui::home_row_of_card(&state.home, (id - NODE_CARD_BASE) as usize))
        == Some(row);
    if same_row {
        return;
    }
    let mut first = card;
    while first > 0 && fluxa_ui::home_row_of_card(&state.home, first - 1) == Some(row) {
        first -= 1;
    }
    if first != card
        && let Some(action) = state.ui.set_focus(Some(NODE_CARD_BASE + first as u64))
    {
        remember_actions(state, vec![action]);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputLayer {
    DetailModal,
    Profiles,
    Player,
    Screen,
}

pub(crate) fn input_layer(state: &RendererState) -> InputLayer {
    if state.detail_modal {
        InputLayer::DetailModal
    } else if state.profiles.is_some() || state.welcome.is_some() {
        InputLayer::Profiles
    } else if state.player_full() {
        InputLayer::Player
    } else {
        InputLayer::Screen
    }
}

pub(crate) fn active_route(state: &RendererState) -> Route {
    if state.profiles.is_some() || state.welcome.is_some() {
        Route::Profiles
    } else if state.player_full() {
        Route::Player
    } else {
        state.route
    }
}

pub(crate) fn apply_pointer_results(state: &mut RendererState, route: Route, layout: &HomeLayout) {
    if let (Some(node), Some(value)) = (layout.text_input_node, layout.text_input.as_ref()) {
        set_text_value(state, node, value);
    }
    if let Some(value) = fluxa_ui::take_nav_search() {
        set_text_value(state, fluxa_ui::NODE_SIDEBAR_SEARCH, &value);
    }
    if let Some((key, value)) = layout.filter_change.as_ref()
        && key.starts_with("library")
        && route == Route::Library
    {
        apply_choice(state, route, key, value.clone());
    }
    if let Some((key, value)) = layout.setting_change.as_ref() {
        state
            .pending_native_actions
            .push(NativeAction::SettingsChange {
                key: key.clone(),
                value: value.clone(),
            });
    }
    if let Some(node) = layout.activated
        && (state.card_menu.is_none() || fluxa_ui::is_menu_node(node))
    {
        rebuild_current_ui(state);
        if let Some(action) = state.ui.set_focus(Some(node)) {
            state.auto_focus = None;
            remember_actions(state, vec![action]);
        }
        remember_actions(state, vec![UiAction::Activated(node)]);
    }
}

pub(crate) fn apply_choice(state: &mut RendererState, route: Route, key: &str, value: String) {
    match key {
        "reveal" => {
            let shown = crate::skins::field_value(&value).is_some_and(|flag| flag == "true");
            crate::skins::set_field(&value, if shown { String::new() } else { "true".to_owned() });
        }
        "clearField" => {
            crate::skins::set_field(&value, String::new());
            sync_skin_search(state);
            reset_ui(state);
        }
        fluxa_ui::SUBTITLE_FONT_REMOVE => {
            crate::system::subtitle_fonts::remove(state, &value);
        }
        "downloadDir" => {
            state.storage_polled = None;
            state
                .pending_native_actions
                .push(NativeAction::SettingsChange {
                    key: key.to_owned(),
                    value: Value::String(value),
                });
        }
        "libraryStatus" if route == Route::Library => {
            if let Some(tab) = LibraryTab::ALL
                .into_iter()
                .find(|tab| tab.core_tab_key() == value)
            {
                state.library_tab = tab;
                state.scroll_reset(ScrollKey::Screen(Route::Library));
                refresh_library_view(state);
            }
        }
        "section" => {
            let section = match value.as_str() {
                "calendar" => 1,
                "downloads" => 2,
                _ => 0,
            };
            state.library_downloads = section == 2;
            state.library_download_group = None;
            refresh_library_view(state);
            let destination = if section == 1 {
                Route::Calendar
            } else {
                Route::Library
            };
            if destination != state.route {
                state
                    .pending_native_actions
                    .push(NativeAction::Navigate { destination });
            }
            state.scroll_reset(ScrollKey::Screen(Route::Library));
        }
        "libraryType" if route == Route::Library => {
            state.library_type = value;
            refresh_library_view(state);
        }
        "librarySort" if route == Route::Library => {
            state.library_sort = value;
            refresh_library_view(state);
        }
        "settingsSection" | "settingsCategory" if route == Route::Settings => {
            if let Ok(index) = value.parse() {
                state.settings.active_section = index;
                state.settings.section_open = true;
                state.settings.page_open = key == "settingsSection";
                state.settings.search.clear();
                state.scroll_reset(ScrollKey::Screen(Route::Settings));
                reset_ui(state);
            }
        }
        "discover:contentType" if route == Route::Discover => {
            state.discover.content_type = value.clone();
            state
                .pending_native_actions
                .push(NativeAction::DiscoverType {
                    content_type: value,
                });
        }
        "detail:season" if route == Route::Detail => {
            state.detail.selected_season = value.parse().ok();
            state.scroll_reset(ScrollKey::Row(Route::Detail, 1));
            reset_ui(state);
        }
        "detail:trailerKind" if route == Route::Detail => {
            state.detail.selected_trailer_kind = Some(value);
            reset_ui(state);
        }
        "discover:catalog" | "discover:extra" if route == Route::Discover => {
            if key == "discover:catalog" {
                state.discover.selected_catalog_key = value;
            } else {
                state.discover.selected_extra_value = value;
            }
            let action = NativeAction::DiscoverFilters {
                content_type: state.discover.content_type.clone(),
                catalog_key: state.discover.selected_catalog_key.clone(),
                extra_name: state.discover.selected_extra_name.clone(),
                extra_value: state.discover.selected_extra_value.clone(),
                query: state.discover.query.clone(),
            };
            state.pending_native_actions.push(action);
        }
        _ => {}
    }
}

pub(crate) fn set_text_value(state: &mut RendererState, node: u64, value: &str) {
    if crate::skins::edit_field(node, |field| *field = value.to_owned()) {
        sync_skin_search(state);
        return;
    }
    match node {
        fluxa_ui::NODE_LIBRARY_SEARCH if state.library_query != value => {
            state.library_query = value.to_owned();
            refresh_library_view(state);
        }
        fluxa_ui::NODE_DISCOVER_SEARCH if state.discover.query != value => {
            state.discover.query = value.to_owned();
            schedule_discover_search(state);
        }
        fluxa_ui::NODE_SIDEBAR_SEARCH if state.discover.query != value => {
            state.discover.query = value.to_owned();
            search_from_sidebar(state);
        }
        fluxa_ui::NODE_SETTINGS_ADDON_URL => state.settings.addon_url = value.to_owned(),
        fluxa_ui::NODE_SETTINGS_SEARCH => state.settings.search = value.to_owned(),
        fluxa_ui::NODE_ADDON_EDIT_NAME => {
            state.settings.addon_edit_name =
                value.chars().take(fluxa_ui::ADDON_NAME_LIMIT).collect();
        }
        fluxa_ui::NODE_REPORT_TITLE => {
            state.settings.report_title =
                value.chars().take(fluxa_ui::REPORT_TITLE_LIMIT).collect();
        }
        fluxa_ui::NODE_REPORT_BODY => {
            state.settings.report_body = value.chars().take(fluxa_ui::REPORT_BODY_LIMIT).collect();
        }
        fluxa_ui::NODE_SETTINGS_PLUGIN_URL => state.settings.plugin_url = value.to_owned(),
        fluxa_ui::NODE_SETTINGS_STREAMKIT_ADDON_URL => {
            state.settings.streamkit_addon_url = value.to_owned()
        }
        fluxa_ui::NODE_SETTINGS_WATCH_CODE => {
            state.settings.watch_code = value
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .take(6)
                .collect::<String>()
                .to_uppercase();
        }
        node => {
            if let Some(index) = fluxa_ui::poster_field(node) {
                state.settings.poster_fields[index] = value.to_owned();
            }
            if let Some(index) = fluxa_ui::usenet_input(node) {
                state.settings.usenet.fields[index] = value.to_owned();
            }
            if let Some(index) = fluxa_ui::server_input(node) {
                state.settings.server_fields[index] = value.to_owned();
            }
            if let Some(index) = fluxa_ui::collection_input(node) {
                state.settings.collection_fields[index] = value.to_owned();
            }
            if let Some(index) = fluxa_ui::plugin_config_input(node) {
                state.settings.plugin_config_fields[index] = value.to_owned();
            }
            if let Some(index) = fluxa_ui::badge_input(node) {
                state.settings.badge_fields[index] = value.to_owned();
            }
        }
    }
}

pub(crate) fn sync_skin_search(state: &mut RendererState) {
    if let Some(query) = crate::skins::field_value("librarySearch")
        && state.route == Route::Library
        && query != state.library_query
    {
        set_text_value(state, fluxa_ui::NODE_LIBRARY_SEARCH, &query);
    }
    if let Some(query) = crate::skins::field_value("settingsSearch")
        && state.route == Route::Settings
        && query != state.settings.search
    {
        set_text_value(state, fluxa_ui::NODE_SETTINGS_SEARCH, &query);
    }
    if let Some(query) = crate::skins::field_value("discoverSearch")
        && state.route == Route::Discover
        && query != state.discover.query
    {
        set_text_value(state, fluxa_ui::NODE_DISCOVER_SEARCH, &query);
    }
}

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(700);

pub(crate) fn schedule_discover_search(state: &mut RendererState) {
    state.search_due = Some(Instant::now() + SEARCH_DEBOUNCE);
}

pub(crate) fn tick_discover_search(state: &mut RendererState) {
    if state.search_due.is_some_and(|due| due <= Instant::now()) {
        state.search_due = None;
        request_discover_search(state);
    }
}

pub(crate) fn search_from_sidebar(state: &mut RendererState) {
    schedule_discover_search(state);
    if state.route != Route::Discover {
        state.pending_native_actions.push(NativeAction::Navigate {
            destination: Route::Discover,
        });
    }
}

fn submit_addon_url(state: &mut RendererState) -> bool {
    if state.route != Route::Settings
        || crate::state::actions::edited_field(state).as_deref() != Some("addonUrl")
    {
        return false;
    }
    state.settings.addon_url = crate::skins::field_value("addonUrl").unwrap_or_default();
    remember_actions(
        state,
        vec![UiAction::Activated(fluxa_ui::NODE_SETTINGS_ADDON_INSTALL)],
    );
    true
}

fn open_search_input(state: &mut RendererState) -> bool {
    let searching = state.route == Route::Discover
        && crate::state::actions::edited_field(state).as_deref() == Some("discoverSearch");
    if !searching {
        return false;
    }
    state.search_due = None;
    let Some(action) = core_value("searchInputAction", json!({"query": state.discover.query}))
        .and_then(|action| serde_json::from_value::<NativeAction>(action).ok())
    else {
        submit_discover_search(state);
        return true;
    };
    state.pending_native_actions.push(action);
    true
}

pub(crate) fn request_discover_search(state: &mut RendererState) {
    crate::screens::recent_searches::refresh(state);
    let has_submit = state.home.form_factor != UiFormFactorJson::Tv;
    if fluxa_core::searches_while_typing(&state.discover.query, has_submit) {
        submit_discover_search(state);
    }
}

fn submit_discover_search(state: &mut RendererState) {
    let query = state.discover.query.trim();
    let command = json!({
        "type": "searchRequested",
        "query": query,
        "language": state.discover.language,
    });
    state
        .pending_native_actions
        .push(NativeAction::CoreCommand { command });
}
