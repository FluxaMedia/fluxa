use super::*;

pub(crate) fn remember_actions(state: &mut RendererState, actions: Vec<UiAction>) {
    save_left_fields(state);
    crate::screens::recent_searches::save_left_query(state);
    if actions.is_empty() {
        return;
    }
    crate::skins::touch();
    for action in &actions {
        if let UiAction::TextInput { node, value } = action {
            edit_text(state, *node, |text| text.push_str(value));
            continue;
        }
        if let UiAction::Activated(node) | UiAction::PointerReleased(node) = action {
            for (target, value) in crate::skins::fill_for_node(*node) {
                edit_text(state, target, |text| *text = value);
            }
        }
        if let UiAction::PointerReleased(node) = action
            && crate::playback::trailer::hold_hero_open(state, *node)
        {
            continue;
        }
        let node = match action {
            UiAction::Activated(node) | UiAction::PointerReleased(node) => Some(*node),
            _ => None,
        }
        .map(|node| crate::skins::canonical(node));
        if let Some(node) = node {
            host_log(format!(
                "ui activate node={node} route={}{}",
                state.route.as_str(),
                if state.player.is_some() {
                    " player"
                } else {
                    ""
                }
            ));
        } else if matches!(action, UiAction::Back) {
            host_log(format!("ui back route={}", state.route.as_str()));
        }
        let minimized = state.player.as_ref().is_some_and(|player| player.minimized);
        if state.player.is_some()
            && (!minimized || node.is_some_and(crate::playback::player::is_mini_node))
        {
            if let Some(node) = node {
                if crate::skins::is_field(node) {
                    continue;
                }
                if let Some(crate::skins::Local::Watch(op, index)) =
                    crate::skins::local_for_node(node)
                {
                    crate::screens::watch_together::act(state, &op, index);
                    continue;
                }
                crate::playback::player::activate(state, node);
            } else if matches!(action, UiAction::Back) {
                crate::playback::player::close(state);
            }
            continue;
        }
        if let Some(node) = node {
            let episode = state.route == Route::Detail
                && (fluxa_ui::NODE_DETAIL_EPISODE_BASE..fluxa_ui::NODE_DETAIL_EPISODE_BASE + 1000)
                    .contains(&node);
            if (episode || matches!(node, fluxa_ui::NODE_PLAY | fluxa_ui::NODE_DETAIL_PLAY))
                && playback_blocked(state)
            {
                show_notice(state, "playback.no_sources");
                continue;
            }
            if activate_welcome(state, node)
                || crate::screens::profiles::activate_node(state, node)
                || crate::controls::shortcuts::activate_node(state, node)
                || crate::system::updates::activate_node(state, node)
                || crate::menus::stream_badges::activate_node(state, node)
                || crate::screens::collections::activate_node(state, node)
                || crate::screens::watch_together::activate_node(state, node)
                || crate::screens::ambient::activate_node(state, node)
                || crate::screens::hero_catalogs::activate_node(state, node)
                || crate::screens::detail_sections::activate_node(state, node)
                || crate::screens::poster_sashes::activate_node(state, node)
                || crate::system::downloads::activate_node(state, node)
                || crate::screens::guide::activate_node(state, node)
            {
                continue;
            }
            if let Some(local) = crate::skins::local_for_node(node) {
                use crate::skins::Local;
                match local {
                    Local::Choose(key, value) => {
                        let route = if state.detail_modal {
                            Route::Detail
                        } else {
                            state.route
                        };
                        crate::controls::input::apply_choice(state, route, &key, value)
                    }
                    Local::FilterMenu(key, selected, options) => {
                        crate::menus::card_menu::open_choice(
                            state,
                            fluxa_ui::ChoiceRequest {
                                key,
                                title: String::new(),
                                options,
                                selected,
                            },
                        );
                        crate::menus::card_menu::drop_under(state, node);
                    }
                    Local::CalendarDay(day) => {
                        state.calendar.selected_day = Some(day).filter(|day| *day > 0)
                    }
                    Local::CalendarMonth(delta) => {
                        let month = state.calendar.month - 1 + delta;
                        state
                            .pending_native_actions
                            .push(NativeAction::CalendarMonth {
                                year: state.calendar.year + month.div_euclid(12),
                                month: month.rem_euclid(12) + 1,
                            });
                    }
                    Local::Downloads(op, id) => crate::system::downloads::skin_op(state, &op, &id),
                    Local::Detail(..) => {}
                    Local::Profiles(op, index) if op == "delete" => {
                        if let Some(profiles) = state.profiles.as_mut() {
                            profiles.request_delete(index);
                        }
                    }
                    Local::Profiles(op, index) => {
                        crate::screens::profiles::skin_op(state, &op, index)
                    }
                    Local::Player(..)
                    | Local::PlayerRow(..)
                    | Local::Update(..)
                    | Local::Window(..)
                    | Local::Folder(..)
                    | Local::Guide(..)
                    | Local::Node(..) => {}
                    Local::Modal(op, index) => {
                        use fluxa_ui::DetailModalOutcome as Outcome;
                        let outcome = match op.as_str() {
                            "play" => Outcome::Play,
                            "watchlist" => Outcome::Watchlist,
                            "page" => Outcome::OpenPage,
                            "episode" => Outcome::Episode(index),
                            "similar" => Outcome::Similar(index),
                            _ => Outcome::Close,
                        };
                        if let Some(gpu) = state.gpu.as_ref() {
                            fluxa_ui::push_detail_modal_outcome(&gpu.ui, outcome);
                        }
                    }
                    Local::SearchPick(index) => {
                        crate::screens::unified_search::pick(state, index);
                        continue;
                    }
                    Local::SearchDismiss => {
                        crate::screens::unified_search::dismiss(state);
                        continue;
                    }
                    Local::TvKey(op, value) => {
                        let changed = match op.as_str() {
                            "char" => {
                                state.discover.query.push_str(&value);
                                true
                            }
                            "space" => {
                                if !state.discover.query.is_empty()
                                    && !state.discover.query.ends_with(' ')
                                {
                                    state.discover.query.push(' ');
                                    true
                                } else {
                                    false
                                }
                            }
                            "backspace" => state.discover.query.pop().is_some(),
                            "clear" => {
                                if state.discover.query.is_empty() {
                                    false
                                } else {
                                    state.discover.query.clear();
                                    true
                                }
                            }
                            _ => false,
                        };
                        if changed {
                            crate::skins::set_field("discoverSearch", state.discover.query.clone());
                            if op == "clear" {
                                state.search_due = None;
                                crate::controls::input::request_discover_search(state);
                            } else {
                                crate::controls::input::schedule_discover_search(state);
                            }
                        }
                    }
                    Local::MenuPick(index) => crate::menus::card_menu::pick(state, index),
                    Local::MenuDismiss => crate::menus::card_menu::dismiss(state),
                    Local::CardMenu => {
                        crate::menus::card_menu::open(state, node, Default::default(), false);
                        crate::menus::card_menu::drop_under(state, node);
                    }
                    Local::SettingMenu(key) => {
                        crate::menus::card_menu::open_setting_key(state, &key);
                        crate::menus::card_menu::drop_under(state, node);
                    }
                    Local::Page(name) => crate::skins::open_page(&name),
                    Local::Script(id, method, args) => crate::skins::script_act(&id, &method, args),
                    Local::Skins(op, id, value) => match op.as_str() {
                        "use" => crate::skins::use_skin(&id),
                        "try" => crate::skins::try_skin(&id),
                        "keep" => crate::skins::keep_skin(),
                        "back" => crate::skins::go_back(),
                        "resume" => crate::skins::leave_safe_mode(),
                        "ask_remove" => crate::skins::ask_removal(&id),
                        "remove" => crate::skins::uninstall(&id),
                        "inspect" => crate::skins::toggle_inspector(),
                        "clear_css" => crate::skins::clear_custom_css(),
                        "allow_scripts" => crate::skins::set_scripts(&id, true),
                        "revoke_scripts" => crate::skins::set_scripts(&id, false),
                        "install" => {
                            crate::skins::install_from(&crate::skins::take_field("skinSource"));
                        }
                        op => {
                            if let Some(code) = crate::skins::theme_op(op, &id, &value) {
                                state.copied = Some(code);
                            }
                        }
                    },
                    Local::Watch(op, index) => {
                        crate::screens::watch_together::act(state, &op, index)
                    }
                    Local::Welcome(op) => welcome(state, &op),
                }
                reset_ui(state);
                continue;
            }
            let request = state
                .rendered_layout
                .as_ref()
                .filter(|(route, _)| *route == state.route)
                .and_then(|(_, layout)| layout.choices.iter().find(|(id, _)| *id == node))
                .map(|(_, request)| request.clone());
            if let Some(request) = request {
                crate::menus::card_menu::open_choice(state, request);
                continue;
            }
            if state.route == Route::Home
                && let Some(category) = fluxa_ui::HomeCategory::from_node(node)
            {
                fluxa_ui::set_home_category(category);
                state.last_snapshot_revision = None;
                state.scroll_reset(ScrollKey::Screen(Route::Home));
                reset_ui(state);
                continue;
            }
            if state.route == Route::Home && node == fluxa_ui::NODE_HOME_ADD_ADDONS {
                state.settings.active_section = fluxa_ui::addons_page();
                state.settings.section_open = true;
                state.settings.page_open = true;
                state.settings.search.clear();
                state.scroll_reset(ScrollKey::Screen(Route::Settings));
                state.pending_native_actions.push(NativeAction::Navigate {
                    destination: Route::Settings,
                });
                reset_ui(state);
                continue;
            }
            if node == fluxa_ui::NODE_LIBRARY {
                state.library_downloads = false;
                state.library_download_group = None;
                refresh_library_view(state);
            }
            if node == fluxa_ui::NODE_SIDEBAR_DOWNLOADS {
                state.library_downloads = true;
                state.library_download_group = None;
                refresh_library_view(state);
            }
            if (fluxa_ui::NODE_LIBRARY_SECTION_BASE..fluxa_ui::NODE_LIBRARY_SECTION_BASE + 3)
                .contains(&node)
            {
                let section = node - fluxa_ui::NODE_LIBRARY_SECTION_BASE;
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
                reset_ui(state);
                continue;
            }
            if state.route == Route::Library && node == fluxa_ui::NODE_LIBRARY_VIEW {
                state.library_list = !state.library_list;
                refresh_library_view(state);
                state.scroll_reset(ScrollKey::Screen(Route::Library));
                reset_ui(state);
                continue;
            }
            if state.route == Route::Library && node == fluxa_ui::NODE_LIBRARY_SORT {
                state.library_sort = match state.library_sort.as_str() {
                    "recent" => "title",
                    "title" => "rating",
                    _ => "recent",
                }
                .to_owned();
                refresh_library_view(state);
                continue;
            }
            if state.route == Route::Folder
                && node >= fluxa_ui::NODE_FOLDER_TAB_BASE
                && let index = (node - fluxa_ui::NODE_FOLDER_TAB_BASE) as usize
                && index < state.folder.tabs.len()
            {
                state.folder_tab = index;
                state.scroll_reset(ScrollKey::Screen(Route::Folder));
                reset_ui(state);
                continue;
            }
            if state.route == Route::Calendar {
                if node == fluxa_ui::NODE_CALENDAR_CLOSE_DAY {
                    state.calendar.selected_day = None;
                    reset_ui(state);
                    continue;
                }
                if (fluxa_ui::NODE_CALENDAR_DAY_BASE..fluxa_ui::NODE_CALENDAR_DAY_BASE + 32)
                    .contains(&node)
                {
                    state.calendar.selected_day =
                        Some((node - fluxa_ui::NODE_CALENDAR_DAY_BASE) as u32);
                    reset_ui(state);
                    continue;
                }
            }
            if state.route == Route::Settings
                && let Some(row) = node
                    .checked_sub(fluxa_ui::NODE_SETTINGS_ROW_BASE)
                    .and_then(|index| fluxa_ui::settings_row_by_index(index as usize))
                && ([fluxa_ui::APP_ICON_KEY, fluxa_ui::SUBTITLE_FONT_KEY].contains(&row.key)
                    || logical_viewport(state).is_compact()
                    || logical_viewport(state).is_tv())
                && !row.choices().is_empty()
            {
                crate::menus::card_menu::open_setting(state, row);
                continue;
            }
            if state.route == Route::Settings
                && (logical_viewport(state).is_compact() || logical_viewport(state).is_tv())
                && let Some(index) = node.checked_sub(fluxa_ui::NODE_SETTINGS_ACCOUNT_SOURCE_BASE)
                && (index < 2 || (3..=5).contains(&index))
            {
                crate::menus::card_menu::open_source(state, index as usize);
                continue;
            }
            if state.route == Route::Settings
                && (fluxa_ui::NODE_SETTINGS_PLUGIN_CONFIG_BASE
                    ..fluxa_ui::NODE_SETTINGS_PLUGIN_CONFIG_BASE + 30)
                    .contains(&node)
            {
                let index = (node - fluxa_ui::NODE_SETTINGS_PLUGIN_CONFIG_BASE) as usize;
                open_plugin_config(state, index);
                reset_ui(state);
                continue;
            }
            if state.route == Route::Settings
                && let Some((index, 7)) = fluxa_ui::addon_action(node)
            {
                state.open_url = state
                    .settings
                    .addons
                    .get(index)
                    .and_then(fluxa_ui::addon_configure_url);
                continue;
            }
            if state.route == Route::Settings
                && let Some((index, 5)) = fluxa_ui::addon_action(node)
                && state.settings.addon_edit.is_none()
            {
                state.settings.addon_edit_name = state
                    .settings
                    .addons
                    .get(index)
                    .and_then(|addon| addon.get("displayName"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                state.settings.addon_edit = Some(index);
                reset_ui(state);
                continue;
            }
            if state.route == Route::Settings && state.settings.addon_edit.is_some() {
                match node {
                    fluxa_ui::NODE_ADDON_EDIT_SAVE => {
                        if let Some(index) = state.settings.addon_edit
                            && let Some(action) = settings_action_json(
                                fluxa_ui::addon_action_node(index, 5),
                                &state.settings,
                            )
                        {
                            if managed_by_primary(&action, &state.settings.profile) {
                                refuse_primary_edit(state);
                            } else {
                                state
                                    .pending_native_actions
                                    .push(NativeAction::CoreCommand { command: action });
                            }
                        }
                        state.settings.addon_edit = None;
                        state.settings.addon_edit_name.clear();
                    }
                    fluxa_ui::NODE_ADDON_EDIT_CANCEL => {
                        state.settings.addon_edit = None;
                        state.settings.addon_edit_name.clear();
                    }
                    _ => {}
                }
                reset_ui(state);
                continue;
            }
            if state.route == Route::Settings && state.settings.report_open {
                match node {
                    fluxa_ui::NODE_REPORT_SEND => crate::system::crash::submit_report(state),
                    fluxa_ui::NODE_REPORT_CANCEL => crate::system::crash::close_report(state),
                    _ => {}
                }
                continue;
            }
            if state.route == Route::Settings
                && crate::system::speedtest::activate_node(state, node)
            {
                continue;
            }
            if state.route == Route::Settings && node == fluxa_ui::NODE_SETTINGS_REPORT_PROBLEM {
                crate::system::crash::open_report(state);
                continue;
            }
            if state.route == Route::Settings
                && let Some(url) = fluxa_ui::settings_link_url(node)
            {
                state.open_url = Some(url.to_owned());
                continue;
            }
            if state.route == Route::Settings
                && node == fluxa_ui::NODE_SETTINGS_BACK
                && (state.settings.section_open || state.settings.page_open)
            {
                close_settings_section(state);
                continue;
            }
            if state.route == Route::Settings
                && let Some((index, 3)) = fluxa_ui::addon_action(node)
                && let Some(section) = state
                    .settings
                    .addons
                    .get(index)
                    .and_then(fluxa_ui::kit_section)
            {
                state.settings.active_section = section;
                state.settings.section_open = true;
                state.settings.page_open = true;
                state.settings.search.clear();
                state.scroll_reset(ScrollKey::Screen(Route::Settings));
                reset_ui(state);
                continue;
            }
            if state.route == Route::Settings
                && let Some(index) = fluxa_ui::settings_page_for_node(node)
            {
                state.settings.active_section = index;
                state.settings.section_open = true;
                state.settings.page_open = node < fluxa_ui::NODE_SETTINGS_SECTION_BASE;
                state.settings.search.clear();
                state.scroll_reset(ScrollKey::Screen(Route::Settings));
                reset_ui(state);
                continue;
            }
            if state.route == Route::Settings
                && let Some(action_json) = settings_action_json(node, &state.settings)
            {
                if managed_by_primary(&action_json, &state.settings.profile) {
                    refuse_primary_edit(state);
                    continue;
                }
                if node == fluxa_ui::NODE_SETTINGS_ADDON_INSTALL {
                    state.addon_install = Some(state.settings.addon_url.trim().to_owned());
                    state.settings.addon_url.clear();
                    crate::skins::set_field("addonUrl", String::new());
                } else if node == fluxa_ui::NODE_SETTINGS_PLUGIN_INSTALL {
                    state.settings.plugin_url.clear();
                } else if node == fluxa_ui::NODE_SETTINGS_STREAMKIT_ADDON_ADD {
                    state.settings.streamkit_addon_url.clear();
                }
                state
                    .pending_native_actions
                    .push(NativeAction::CoreCommand {
                        command: action_json,
                    });
                reset_ui(state);
                continue;
            }
            if state.route == Route::Detail
                && (fluxa_ui::NODE_DETAIL_SEASON_BASE..fluxa_ui::NODE_DETAIL_EPISODE_BASE)
                    .contains(&node)
            {
                state.detail.selected_season =
                    Some((node - fluxa_ui::NODE_DETAIL_SEASON_BASE) as i64);
                state.scroll_reset(ScrollKey::Row(Route::Detail, 1));
                reset_ui(state);
                continue;
            }
            if state.route == Route::Detail
                && (fluxa_ui::NODE_DETAIL_RATING_BASE..fluxa_ui::NODE_DETAIL_SEASON_BASE)
                    .contains(&node)
            {
                let index = (node - fluxa_ui::NODE_DETAIL_RATING_BASE) as usize;
                state.open_url = rating_page_url(&state.detail, index);
                continue;
            }
            if state.route == Route::Detail && node == fluxa_ui::NODE_DETAIL_SHUFFLE {
                if let Some(item) = crate::playback::player::start_shuffle(state) {
                    state
                        .pending_native_actions
                        .push(NativeAction::StartPlayback { item });
                }
                continue;
            }
            let hero = state
                .gpu
                .as_ref()
                .and_then(|gpu| fluxa_ui::active_home_hero(&gpu.ui, &state.home));
            if let Some(mut native_action) = native_action_for_node(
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
                hero,
            ) {
                if state.route == Route::Home
                    && crate::skins::skin_action(node)
                        .is_some_and(|action| crate::playback::trailer::opens_hero(&action))
                    && let NativeAction::Detail { id, preview, .. } = &mut native_action
                    && let Some(slide) = state
                        .home
                        .hero_slides
                        .iter()
                        .find(|slide| slide.item_id.as_ref() == Some(id))
                {
                    *preview = slide.preview();
                }
                if let NativeAction::Detail { preview, .. }
                | NativeAction::DetailModal { preview, .. } = &native_action
                {
                    state.backdrop_prefetch = ["background", "poster"]
                        .into_iter()
                        .find_map(|key| preview.get(key).and_then(Value::as_str))
                        .map(ToOwned::to_owned);
                }
                state.pending_native_actions.push(native_action);
            }
        }
        if matches!(action, UiAction::Back) {
            let subpage = state.route == Route::Settings && state.settings.page_open;
            if state.welcome.is_some() {
                crate::screens::welcome::back(state);
            } else if !subpage && state.ui.focus_pane().is_some() {
                ensure_focused_visible(state);
            } else if state.profiles.is_some() {
                crate::screens::profiles::back(state);
            } else if state.route == Route::Calendar && state.calendar.selected_day.is_some() {
                state.calendar.selected_day = None;
                reset_ui(state);
            } else if state.route == Route::Settings
                && (state.settings.page_open || state.settings.section_open && !state.ui.has_pane())
            {
                close_settings_section(state);
            } else if state.route == Route::Discover
                && let Some(back) = state.search_returns.pop()
            {
                state.pending_native_actions.push(NativeAction::Detail {
                    id: back.id.clone(),
                    item_type: back.content_type.clone(),
                    preview: Value::Null,
                });
                state.restore_search = Some(back);
            } else if state.route == Route::Detail && state.detail_origin != Route::Home {
                crate::skins::close_page();
                state
                    .pending_native_actions
                    .push(NativeAction::CoreCommand {
                        command: navigation(state.detail_origin),
                    });
            } else {
                state.pending_native_actions.push(NativeAction::Back);
            }
        }
    }
    state.last_actions.extend(actions);
    // Keep the bridge bounded while the real scene/action dispatcher is being
    // connected. The queue is diagnostic for now, not the source of truth.
    const MAX_RETAINED_ACTIONS: usize = 32;
    if state.last_actions.len() > MAX_RETAINED_ACTIONS {
        let drain_count = state.last_actions.len() - MAX_RETAINED_ACTIONS;
        state.last_actions.drain(..drain_count);
    }
    const MAX_PENDING_NATIVE_ACTIONS: usize = 16;
    if state.pending_native_actions.len() > MAX_PENDING_NATIVE_ACTIONS {
        let drain_count = state.pending_native_actions.len() - MAX_PENDING_NATIVE_ACTIONS;
        state.pending_native_actions.drain(..drain_count);
    }
}

fn welcome(state: &mut RendererState, op: &str) {
    let request = match op {
        "signin" => fluxa_ui::WelcomeRequest::SignIn,
        "pair" => fluxa_ui::WelcomeRequest::Pair,
        "cancel" => fluxa_ui::WelcomeRequest::CancelPair,
        _ => fluxa_ui::WelcomeRequest::Offline,
    };
    if request == fluxa_ui::WelcomeRequest::SignIn
        && let Some(model) = state.welcome.as_mut()
    {
        if model.busy {
            return;
        }
        model.email = crate::skins::field_value("welcomeEmail").unwrap_or_default();
        model.password = crate::skins::field_value("welcomePassword").unwrap_or_default();
    }
    crate::screens::welcome::handle(state, request);
}

pub(crate) fn submit_field(state: &mut RendererState, node: u64) -> bool {
    match crate::skins::submit_for_node(node) {
        Some(crate::skins::Local::Welcome(op)) => welcome(state, &op),
        Some(crate::skins::Local::Profiles(op, index)) => {
            crate::screens::profiles::skin_op(state, &op, index)
        }
        _ if crate::skins::field_name(node).is_some_and(|name| {
            fluxa_ui::POSTER_FIELDS
                .iter()
                .any(|field| field.key == name)
        }) =>
        {
            // With a remote OK first opens the keyboard; only a field being typed in is done.
            if logical_viewport(state).is_tv() && state.ime_engaged != Some(node) {
                return false;
            }
            state.access.field = None;
            state.focus_hint = None;
            let _ = state.ui.set_focus(None);
        }
        _ => return false,
    }
    reset_ui(state);
    true
}

fn activate_welcome(state: &mut RendererState, node: u64) -> bool {
    if node != fluxa_ui::NODE_WELCOME_OFFLINE || state.welcome.is_none() {
        return false;
    }
    crate::screens::welcome::handle(state, fluxa_ui::WelcomeRequest::Offline);
    true
}

fn activate_auto(state: &mut RendererState, node: u64) -> bool {
    if !fluxa_ui::is_auto_node(node) {
        return false;
    }
    let Some(bounds) = state.ui.node(node).map(|node| node.bounds) else {
        return true;
    };
    let pos = fluxa_geom::pos2(
        bounds.x + bounds.width * 0.5,
        bounds.y + bounds.height * 0.5,
    );
    let button = |pressed| fluxa_input::Event::PointerButton {
        pos,
        button: fluxa_input::PointerButton::Primary,
        pressed,
        modifiers: state.modifiers,
    };
    let events = [
        fluxa_input::Event::PointerMoved(pos),
        button(true),
        button(false),
        fluxa_input::Event::PointerGone,
    ];
    state.input_events.extend(events);
    state.redraw_at = Some(web_time::Instant::now());
    true
}

fn rating_page_url(detail: &fluxa_ui::DetailModel, index: usize) -> Option<String> {
    let (source, _) = detail.ratings.get(index)?;
    let imdb_id = ["imdb_id", "imdbId"]
        .iter()
        .find_map(|key| detail.item.get(*key).and_then(Value::as_str));
    crate::core_value(
        "ratingPageUrl",
        json!({
            "source": source,
            "id": detail.id,
            "imdbId": imdb_id,
            "contentType": detail.content_type,
            "title": detail.title,
        }),
    )?
    .as_str()
    .map(str::to_owned)
}

#[cfg(test)]
mod rating_link_tests {
    use super::*;

    #[test]
    fn imdb_badge_opens_the_imdb_page() {
        let detail = fluxa_ui::DetailModel {
            id: "tt0133093".into(),
            content_type: "movie".into(),
            ratings: vec![("IMDb".into(), "8.7".into())],
            ..Default::default()
        };
        assert_eq!(
            rating_page_url(&detail, 0).as_deref(),
            Some("https://www.imdb.com/title/tt0133093/")
        );
        assert!(rating_page_url(&detail, 3).is_none());
    }
}

fn refuse_primary_edit(state: &mut RendererState) {
    let text = fluxa_ui::localized("toast.managed_by_primary", state.settings.language());
    state.notice = Some((text, Instant::now()));
    reset_ui(state);
}
