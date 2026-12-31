use crate::*;

pub(crate) fn logical_surface_size(state: &RendererState) -> [u32; 2] {
    [
        (state.size[0] as f32 / state.scale()).round().max(1.0) as u32,
        (state.size[1] as f32 / state.scale()).round().max(1.0) as u32,
    ]
}

pub(crate) fn rebuild_current_ui(state: &mut RendererState) {
    if state
        .ui
        .node(state.ui.root())
        .is_some_and(|root| !root.children.is_empty())
    {
        return;
    }
    let size = logical_surface_size(state);
    let cached_layout = state
        .rendered_layout
        .as_ref()
        .filter(|(route, _)| *route == active_route(state))
        .map(|(_, layout)| layout.clone());
    if let Some(layout) = cached_layout {
        // This path only runs when an input event has invalidated the
        // accessibility tree; the normal frame path borrows the layout.
        rebuild_ui_from_layout(state, &layout, size);
        mark_scrolled(state, &layout);
    }
}

pub(crate) fn label_for_node(state: &RendererState, node: u64) -> String {
    match node {
        fluxa_ui::NODE_HOME => "Home".to_owned(),
        fluxa_ui::NODE_LIBRARY => "Library".to_owned(),
        fluxa_ui::NODE_DISCOVER => "Search".to_owned(),
        fluxa_ui::NODE_CALENDAR => "Calendar".to_owned(),
        fluxa_ui::NODE_LIVE_TV => "Live TV".to_owned(),
        fluxa_ui::NODE_SIDEBAR_SEARCH => {
            fluxa_ui::localized("nav.search_placeholder", &state.home.language)
        }
        fluxa_ui::NODE_SIDEBAR_DOWNLOADS => {
            fluxa_ui::localized("library.downloads", &state.home.language)
        }
        fluxa_ui::NODE_PROFILE => "Profile and settings".to_owned(),
        fluxa_ui::NODE_LIBRARY_SEARCH => {
            fluxa_ui::localized("library.filter_placeholder", &state.library.language)
        }
        fluxa_ui::NODE_SETTINGS_ADDON_URL => fluxa_ui::localized("settings.addon_url", "en"),
        fluxa_ui::NODE_SETTINGS_SEARCH => fluxa_ui::localized("settings.search_placeholder", "en"),
        fluxa_ui::NODE_SETTINGS_PLUGIN_URL => fluxa_ui::localized("settings.plugin_url", "en"),
        fluxa_ui::NODE_SETTINGS_STREAMKIT_ADDON_URL => {
            fluxa_ui::localized("settings.streamkit_addon_url", "en")
        }
        fluxa_ui::NODE_SETTINGS_WATCH_CODE => fluxa_ui::localized("watch.ticket.code", "en"),
        fluxa_ui::NODE_ADDON_EDIT_NAME => fluxa_ui::localized("settings.addon_edit_name", "en"),
        fluxa_ui::NODE_REPORT_TITLE => fluxa_ui::localized("settings.report.title_hint", "en"),
        fluxa_ui::NODE_REPORT_BODY => fluxa_ui::localized("settings.report.body_hint", "en"),
        id if fluxa_ui::usenet_input(id).is_some() => fluxa_ui::usenet_input(id)
            .map(|index| fluxa_ui::localized(fluxa_ui::usenet_field_label(index), "en"))
            .unwrap_or_default(),
        fluxa_ui::NODE_SETTINGS_USENET_TLS => fluxa_ui::localized("settings.usenet.tls", "en"),
        fluxa_ui::NODE_SETTINGS_USENET_PLAIN => fluxa_ui::localized("settings.usenet.plain", "en"),
        fluxa_ui::NODE_SETTINGS_USENET_ADD => {
            fluxa_ui::localized("settings.usenet.add_provider", "en")
        }
        fluxa_ui::NODE_SETTINGS_USENET_INDEXER_ADD => {
            fluxa_ui::localized("settings.usenet.add_indexer", "en")
        }
        fluxa_ui::NODE_SETTINGS_SERVER_ADDRESS => {
            fluxa_ui::localized("settings.server_address", "en")
        }
        fluxa_ui::NODE_SETTINGS_SERVER_USERNAME => {
            fluxa_ui::localized("settings.server_username", "en")
        }
        fluxa_ui::NODE_SETTINGS_SERVER_PASSWORD => {
            fluxa_ui::localized("settings.server_password", "en")
        }
        fluxa_ui::NODE_SETTINGS_SERVER_JELLYFIN => "Jellyfin".to_owned(),
        fluxa_ui::NODE_SETTINGS_SERVER_EMBY => "Emby".to_owned(),
        fluxa_ui::NODE_SETTINGS_SERVER_PLEX => "Plex".to_owned(),
        fluxa_ui::NODE_SETTINGS_SERVER_CONNECT => {
            fluxa_ui::localized("settings.account_connect", "en")
        }
        id if fluxa_ui::collection_input(id).is_some() => fluxa_ui::collection_input(id)
            .map(|index| fluxa_ui::localized(fluxa_ui::collection_input_label(index), "en"))
            .unwrap_or_default(),
        id if fluxa_ui::badge_input(id).is_some() => fluxa_ui::badge_input(id)
            .map(|index| fluxa_ui::localized(fluxa_ui::badge_input_label(index), "en"))
            .unwrap_or_default(),
        id if fluxa_ui::plugin_config_input(id).is_some() => {
            fluxa_ui::localized("settings.plugin_preferences", "en")
        }
        fluxa_ui::NODE_SETTINGS_PLUGIN_CONFIG_SAVE => {
            fluxa_ui::localized("settings.plugin_preferences_save", "en")
        }
        id if (fluxa_ui::NODE_SETTINGS_PLUGIN_CONFIG_BASE
            ..fluxa_ui::NODE_SETTINGS_PLUGIN_CONFIG_BASE + 30)
            .contains(&id) =>
        {
            fluxa_ui::localized("settings.plugin_preferences", "en")
        }
        id if fluxa_ui::poster_field(id).is_some() => fluxa_ui::poster_field(id)
            .map(|index| fluxa_ui::localized(fluxa_ui::POSTER_FIELDS[index].label, "en"))
            .unwrap_or_default(),
        fluxa_ui::NODE_SETTINGS_ADDON_INSTALL => {
            fluxa_ui::localized("settings.addon_install", "en")
        }
        fluxa_ui::NODE_SETTINGS_ADDON_REFRESH => {
            fluxa_ui::localized("settings.addon_refresh", "en")
        }
        fluxa_ui::NODE_SETTINGS_PLUGIN_INSTALL => fluxa_ui::localized("settings.plugin_add", "en"),
        fluxa_ui::NODE_SETTINGS_STREAMKIT_ADDON_ADD => {
            fluxa_ui::localized("settings.streamkit_addon_add", "en")
        }
        id if fluxa_ui::addon_action(id).is_some() => {
            let key = match fluxa_ui::addon_action(id).map_or(0, |(_, action)| action) {
                0 => "settings.addon_move_up",
                1 => "settings.addon_move_down",
                2 => "settings.addon_refresh_one",
                5 => "settings.addon_edit",
                4 => "settings.addon_enabled",
                _ => "settings.addon_remove",
            };
            fluxa_ui::localized(key, "en")
        }
        id if (fluxa_ui::NODE_SETTINGS_PLUGIN_REPOSITORY_BASE
            ..fluxa_ui::NODE_SETTINGS_PLUGIN_REPOSITORY_BASE + 20)
            .contains(&id) =>
        {
            fluxa_ui::localized("settings.plugin_remove", "en")
        }
        id if (fluxa_ui::NODE_SETTINGS_PLUGIN_GROUP_BASE
            ..fluxa_ui::NODE_SETTINGS_PLUGIN_GROUP_BASE + 20)
            .contains(&id) =>
        {
            fluxa_ui::localized("settings.plugin_group_results", "en")
        }
        id if (fluxa_ui::NODE_SETTINGS_PLUGIN_REFRESH_BASE
            ..fluxa_ui::NODE_SETTINGS_PLUGIN_REFRESH_BASE + 20)
            .contains(&id) =>
        {
            fluxa_ui::localized("settings.plugin_refresh", "en")
        }
        id if (fluxa_ui::NODE_SETTINGS_PLUGIN_SCRAPER_BASE
            ..fluxa_ui::NODE_SETTINGS_PLUGIN_SCRAPER_BASE + 30)
            .contains(&id) =>
        {
            let index = (id - fluxa_ui::NODE_SETTINGS_PLUGIN_SCRAPER_BASE) as usize;
            let enabled = state
                .settings
                .plugins
                .get("scrapers")
                .and_then(Value::as_array)
                .and_then(|items| items.get(index))
                .and_then(|scraper| scraper.get("enabled"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            fluxa_ui::localized(
                if enabled {
                    "settings.plugin_enabled"
                } else {
                    "settings.plugin_disabled"
                },
                "en",
            )
        }
        fluxa_ui::NODE_LIBRARY_SORT => fluxa_ui::localized(
            match state.library_sort.as_str() {
                "title" => "library.sort_title",
                "rating" => "library.sort_rating",
                _ => "library.sort_recent",
            },
            &state.library.language,
        ),
        id if state.guide.node_label(id).is_some() => {
            state.guide.node_label(id).unwrap_or_default()
        }
        fluxa_ui::NODE_CALENDAR_PREV => "Previous month".to_owned(),
        fluxa_ui::NODE_CALENDAR_NEXT => "Next month".to_owned(),
        fluxa_ui::NODE_DETAIL_BACK | fluxa_ui::NODE_SETTINGS_BACK => "Back".to_owned(),
        fluxa_ui::NODE_SETTINGS_SWITCH_PROFILE => "Switch profiles".to_owned(),
        fluxa_ui::NODE_SETTINGS_LOG_OUT => "Log out".to_owned(),
        fluxa_ui::NODE_DETAIL_PLAY => "Play".to_owned(),
        fluxa_ui::NODE_DETAIL_WATCHLIST => {
            if state.detail.in_watchlist {
                "Remove from watchlist".to_owned()
            } else {
                "Add to watchlist".to_owned()
            }
        }
        fluxa_ui::NODE_LIBRARY_STATUS => state.library_tab.label().to_owned(),
        id if fluxa_ui::discover_recent(id).is_some() => fluxa_ui::discover_recent(id)
            .and_then(|index| state.discover.recent_searches.get(index))
            .cloned()
            .unwrap_or_default(),
        fluxa_ui::NODE_LIBRARY_TYPE => "Type".to_owned(),
        id if id == fluxa_ui::NODE_DISCOVER_TYPE_BASE => {
            if id == fluxa_ui::NODE_DISCOVER_TYPE_BASE {
                "Movies".to_owned()
            } else {
                "Series".to_owned()
            }
        }
        id if id == fluxa_ui::NODE_DISCOVER_CATALOG_BASE => state
            .discover
            .catalogs
            .iter()
            .filter(|catalog| catalog.content_type == state.discover.content_type)
            .nth((id - fluxa_ui::NODE_DISCOVER_CATALOG_BASE) as usize)
            .map(|catalog| catalog.label.clone())
            .unwrap_or_else(|| "Catalog".to_owned()),
        id if (fluxa_ui::NODE_CALENDAR_DAY_BASE..fluxa_ui::NODE_CALENDAR_DAY_BASE + 32)
            .contains(&id) =>
        {
            format!("Day {}", id - fluxa_ui::NODE_CALENDAR_DAY_BASE)
        }
        fluxa_ui::NODE_CALENDAR_CLOSE_DAY => "Close day".to_owned(),
        id if (fluxa_ui::NODE_CALENDAR_EVENT_BASE..fluxa_ui::NODE_CALENDAR_EVENT_BASE + 10)
            .contains(&id) =>
        {
            state
                .calendar
                .selected_day
                .and_then(|day| {
                    state
                        .calendar
                        .entries_for_day(day)
                        .nth((id - fluxa_ui::NODE_CALENDAR_EVENT_BASE) as usize)
                })
                .map(|entry| entry.card.title.clone())
                .unwrap_or_else(|| "Release".to_owned())
        }
        id if state.detail.linked_card(id).is_some() => state
            .detail
            .linked_card(id)
            .map(|card| card.title.clone())
            .unwrap_or_default(),
        id if (fluxa_ui::NODE_SETTINGS_ROW_BASE
            ..fluxa_ui::NODE_SETTINGS_ROW_BASE
                + fluxa_ui::SETTINGS_SECTIONS
                    .iter()
                    .map(|section| section.rows.len())
                    .sum::<usize>() as u64)
            .contains(&id) =>
        {
            fluxa_ui::settings_row_by_index((id - fluxa_ui::NODE_SETTINGS_ROW_BASE) as usize)
                .map(|row| row.label.to_owned())
                .unwrap_or_else(|| "Setting".to_owned())
        }
        id if fluxa_ui::settings_page_for_node(id).is_some() => {
            fluxa_ui::settings_page_for_node(id)
                .and_then(|index| fluxa_ui::SETTINGS_SECTIONS.get(index))
                .map(|section| section.title.to_owned())
                .unwrap_or_else(|| "Settings".to_owned())
        }
        id if id >= NODE_CARD_BASE => {
            let index = (id - NODE_CARD_BASE) as usize;
            let card = match state.route {
                Route::Library => state.library.cards(state.library_tab).get(index),
                Route::Discover => state.discover.results.get(index),
                Route::Folder => state.folder.card_at(state.folder_tab, index),
                _ => state.home.card_at(index),
            };
            card.map(|card| card.title.clone())
                .unwrap_or_else(|| "Media".to_owned())
        }
        _ => "Button".to_owned(),
    }
}

pub(crate) fn reset_ui(state: &mut RendererState) {
    crate::skins::touch();
    if let (Some((route, _)), Some(node)) = (state.rendered_layout.as_ref(), state.ui.focused()) {
        let input = state
            .ui
            .node(node)
            .is_some_and(|node| node.kind == UiNodeKind::Input);
        state.focus_hint = Some((*route, node, input));
    }
    if state.welcome.is_none() {
        let mut ui = UiTree::default();
        ui.carry_dock_return(&state.ui);
        state.ui = ui;
    }
}

pub(crate) fn mark_scrolled(state: &mut RendererState, layout: &HomeLayout) {
    for (id, _) in &layout.focusable {
        if let Some(node) = state.ui.node_mut(*id) {
            node.clip = None;
            node.scroller = None;
        }
    }
    for (id, scroller) in &layout.scrolled {
        if let Some(node) = state.ui.node_mut(*id) {
            node.scroller = Some(*scroller);
        }
    }
    for (id, shown) in &layout.clipped {
        if let Some(node) = state.ui.node_mut(*id) {
            node.clip = Some(fluxa_renderer::Rect {
                x: shown.left(),
                y: shown.top(),
                width: shown.width().max(0.0),
                height: shown.height().max(0.0),
            });
        }
    }
}

pub(crate) fn rebuild_ui_from_layout(
    state: &mut RendererState,
    layout: &HomeLayout,
    [width, height]: [u32; 2],
) {
    let dismissers = crate::skins::menu_dismissers();
    let reachable = |(id, bounds): &&(u64, fluxa_ui::gfx::Rect)| {
        !bounds.is_negative()
            && bounds.width() >= 1.0
            && bounds.height() >= 1.0
            && !dismissers.contains(id)
    };
    let target_count = layout.focusable.iter().filter(reachable).count();
    let root = state.ui.root();
    let same_targets = state
        .ui
        .node(root)
        .is_some_and(|root_node| root_node.children.len() == target_count)
        && layout
            .focusable
            .iter()
            .filter(reachable)
            .zip(
                state
                    .ui
                    .node(root)
                    .into_iter()
                    .flat_map(|root_node| root_node.children.iter()),
            )
            .all(|((id, _), child_id)| id == child_id && state.ui.node(*id).is_some());
    if same_targets {
        // Scrolling changes focus-target coordinates continuously, but not
        // the focus graph. Update those bounds in place instead of allocating
        // a Vec and rebuilding the whole UiTree on every scroll frame.
        for (id, bounds) in layout.focusable.iter().filter(reachable) {
            if let Some(node) = state.ui.node_mut(*id) {
                node.bounds = fluxa_renderer::Rect {
                    x: bounds.left(),
                    y: bounds.top(),
                    width: bounds.width(),
                    height: bounds.height(),
                };
            }
        }
        if let Some(root_node) = state.ui.node_mut(root) {
            root_node.bounds.width = width as f32;
            root_node.bounds.height = height as f32;
        }
        return;
    }

    let targets = layout
        .focusable
        .iter()
        .filter(reachable)
        .copied()
        .collect::<Vec<_>>();
    let route = active_route(state);
    let hint = state
        .focus_hint
        .take()
        .filter(|(built, ..)| *built == route);
    let was_input = |node: u64| {
        state
            .ui
            .node(node)
            .is_some_and(|node| node.kind == UiNodeKind::Input)
    };
    let returning = state.built_route.replace(route) != Some(route);
    let previous_focus = state
        .ui
        .focused()
        .filter(|_| !returning)
        .map(|node| (node, was_input(node)))
        .or(hint.map(|(_, node, input)| (node, input)))
        .filter(|(node, input)| *input || !crate::skins::is_field(*node))
        .map(|(node, _)| node);
    let menu_pick = state.card_menu.as_ref().and_then(|menu| menu.selected);
    let panel_open = state
        .player
        .as_ref()
        .is_some_and(|player| player.panel_open() || state.watch_panel);
    if (menu_pick.is_some() || panel_open) && state.menu_return.is_none() {
        state.menu_return = previous_focus;
    }
    if returning {
        state.menu_return = None;
    }
    let restored = state.menu_return.filter(|node| {
        state.card_menu.is_none() && !panel_open && targets.iter().any(|(id, _)| id == node)
    });
    if restored.is_some() {
        state.menu_return = None;
        state.redraw_at = Some(Instant::now());
    }
    let searched = state
        .restore_search
        .as_ref()
        .filter(|back| route == Route::Detail && state.detail.id == back.id)
        .and_then(|back| {
            let index = state
                .detail
                .cast
                .iter()
                .chain(&state.detail.crew)
                .position(|member| member.name == back.query)?;
            let member = fluxa_ui::NODE_DETAIL_CAST_BASE + index as u64;
            targets
                .iter()
                .map(|(id, _)| *id)
                .find(|id| crate::skins::canonical(*id) == member)
        });
    if searched.is_some() {
        state.restore_search = None;
    }
    let claimed =
        targets
            .iter()
            .map(|(id, _)| *id)
            .find(|id| match crate::skins::local_for_node(*id) {
                Some(crate::skins::Local::MenuPick(pick)) => menu_pick == Some(pick),
                Some(crate::skins::Local::Choose(key, value)) => {
                    state.pressed_tab.as_ref() == Some(&(key, value))
                }
                _ => false,
            });
    let left = state
        .left_focus
        .iter()
        .find(|(left, ..)| returning && *left == route)
        .filter(|_| {
            matches!(
                route,
                Route::Home | Route::Library | Route::Discover | Route::Folder
            )
        })
        .and_then(|(_, node, action)| {
            let same = |id: u64| action.is_some() && crate::skins::skin_action(id) == *action;
            targets
                .iter()
                .map(|(id, _)| *id)
                .find(|id| same(*id))
                .or(Some(*node))
        });
    let retained_focus = [restored, left, previous_focus]
        .into_iter()
        .flatten()
        .find(|node| targets.iter().any(|(id, _)| id == node));
    let screen = fluxa_ui::gfx::Rect::from_min_size(
        fluxa_ui::gfx::Pos2::ZERO,
        fluxa_ui::gfx::Vec2::new(width as f32, height as f32),
    );
    let candidate = |id: &u64| {
        !fluxa_ui::is_text_node(*id) && !crate::skins::is_field(*id) && !is_pointer_only(*id)
    };
    let first_target = targets
        .iter()
        .filter(|(_, bounds)| bounds.intersects(screen))
        .chain(targets.iter())
        .map(|(id, _)| *id)
        .find(candidate);
    let mut ui = UiTree::default();
    let root = ui.root();
    if let Some(node) = ui.node_mut(root) {
        node.bounds = fluxa_renderer::Rect {
            x: 0.0,
            y: 0.0,
            width: width as f32,
            height: height as f32,
        };
    }
    let mut raised = false;
    for (id, bounds) in targets {
        let mut node = UiNode::new(
            id,
            if id == fluxa_ui::NODE_SURFACE {
                UiNodeKind::Container
            } else if fluxa_ui::is_text_node(id) || crate::skins::is_field(id) {
                UiNodeKind::Input
            } else {
                UiNodeKind::Button
            },
            fluxa_renderer::Rect {
                x: bounds.left(),
                y: bounds.top(),
                width: bounds.width(),
                height: bounds.height(),
            },
        )
        .label(label_for_node(state, id));
        if !is_pointer_only(id) {
            node = node.focusable();
        }
        raised |= id == fluxa_ui::NODE_SURFACE;
        node.order = match (id == fluxa_ui::NODE_SURFACE, raised) {
            (true, _) => 1,
            (false, true) => 2,
            (false, false) => 0,
        };
        let Some(node_id) = ui.add(root, node) else {
            continue;
        };
        if fluxa_ui::is_navigation_node(node_id) {
            if let Some(node) = ui.node_mut(node_id) {
                node.order = 10_000;
            }
        }
        if state.card_menu.is_some()
            && fluxa_ui::is_menu_node(node_id)
            && let Some(node) = ui.node_mut(node_id)
        {
            node.order = 20_000;
        }
        if fluxa_ui::discover_recent(node_id).is_some()
            && let Some(node) = ui.node_mut(node_id)
        {
            node.order = 10_002;
        }
        if matches!(
            node_id,
            fluxa_ui::NODE_UPDATE_INSTALL
                | fluxa_ui::NODE_UPDATE_LATER
                | fluxa_ui::NODE_UPDATE_DOWNLOAD
                | fluxa_ui::NODE_WHATS_NEW_CLOSE
                | fluxa_ui::NODE_WHATS_NEW_LOG
        ) && let Some(node) = ui.node_mut(node_id)
        {
            node.order = 10_001;
        }
    }
    for &(from, dir, to) in &layout.neighbors {
        let direction = match dir {
            fluxa_ui::Dir::Up => fluxa_renderer::ui::NavigationDirection::Up,
            fluxa_ui::Dir::Down => fluxa_renderer::ui::NavigationDirection::Down,
            fluxa_ui::Dir::Left => fluxa_renderer::ui::NavigationDirection::Left,
            fluxa_ui::Dir::Right => fluxa_renderer::ui::NavigationDirection::Right,
        };
        ui.set_neighbor(from, direction, to);
    }
    if route == Route::Player && state.home.form_factor == UiFormFactorJson::Tv {
        let node = |wanted: u64| {
            layout
                .focusable
                .iter()
                .map(|(id, _)| *id)
                .find(|id| crate::skins::canonical(*id) == wanted)
        };
        if let Some((seek, toggle)) =
            node(fluxa_ui::NODE_PLAYER_SEEK).zip(node(fluxa_ui::NODE_PLAYER_TOGGLE))
        {
            ui.set_neighbor(
                seek,
                fluxa_renderer::ui::NavigationDirection::Down,
                toggle,
            );
        }
    }
    let docked = layout
        .rail
        .iter()
        .copied()
        .filter(|id| ui.node(*id).is_some())
        .collect::<Vec<_>>();
    ui.set_dock(docked.iter().copied());
    ui.set_pane(layout.pane.iter().copied());
    let choice = |id: u64| match crate::skins::local_for_node(id) {
        Some(crate::skins::Local::Choose(key, _)) => Some(key),
        _ => None,
    };
    let chosen = layout
        .chosen
        .iter()
        .filter_map(|&id| Some((choice(id)?, id)))
        .collect::<std::collections::HashMap<_, _>>();
    ui.set_entries(
        layout
            .focusable
            .iter()
            .filter_map(|&(id, _)| Some((id, *chosen.get(&choice(id)?)?))),
    );
    if !returning {
        ui.carry_dock_return(&state.ui);
    }
    let entry = docked
        .iter()
        .copied()
        .find(|id| layout.chosen.contains(id))
        .or_else(|| {
            docked.iter().copied().find(|id| {
                matches!(
                    crate::skins::action_for_node(*id),
                    Some(NativeAction::Navigate { destination }) if destination == state.route
                )
            })
        })
        .or_else(|| docked.first().copied());
    if let Some(entry) = entry {
        ui.set_dock_entry(entry);
    }
    let fallback = match state.route {
        Route::Library => state
            .library
            .cards(state.library_tab)
            .first()
            .map(|_| NODE_CARD_BASE)
            .unwrap_or(fluxa_ui::NODE_LIBRARY_STATUS),
        Route::Discover => state
            .discover
            .results
            .first()
            .map(|_| NODE_CARD_BASE)
            .unwrap_or(fluxa_ui::NODE_DISCOVER_TYPE_BASE),
        Route::Folder => fluxa_ui::NODE_FOLDER_BACK,
        Route::Calendar => {
            if state.calendar.selected_day.is_some() {
                fluxa_ui::NODE_CALENDAR_CLOSE_DAY
            } else {
                fluxa_ui::NODE_CALENDAR_PREV
            }
        }
        Route::Live => fluxa_ui::NODE_GUIDE_CHANNEL_BASE,
        Route::Detail => fluxa_ui::NODE_DETAIL_PLAY,
        Route::Settings => fluxa_ui::NODE_SETTINGS_BACK,
        _ if state.home.item_id.is_some() => fluxa_ui::NODE_PLAY,
        _ => fluxa_ui::NODE_HOME,
    };
    let find = |wanted: &dyn Fn(u64) -> bool| {
        layout
            .focusable
            .iter()
            .map(|(id, _)| *id)
            .find(|id| ui.node(*id).is_some() && wanted(crate::skins::canonical(*id)))
    };
    let preferred = if route == Route::Player {
        let sources = fluxa_ui::NODE_PLAYER_SOURCE_BASE..fluxa_ui::NODE_PLAYER_SOURCE_BASE + 1000;
        let card = crate::playback::player::pending_card(state);
        let failed = state.player.as_ref().is_some_and(|player| player.failed());
        find(&|node| sources.contains(&node))
            .or_else(|| {
                find(&|node| failed && node == fluxa_ui::NODE_PLAYER_CHANGE_SOURCE)
            })
            .or_else(|| find(&|node| Some(node) == card))
            .or_else(|| {
                layout
                    .chosen
                    .iter()
                    .copied()
                    .find(|id| panel_open && ui.node(*id).is_some())
            })
            .or_else(|| {
                find(&|node| {
                    state.home.form_factor == UiFormFactorJson::Tv
                        && !panel_open
                        && node == fluxa_ui::NODE_PLAYER_SEEK
                })
            })
    } else if route == Route::Discover && state.home.form_factor == UiFormFactorJson::Tv {
        layout
            .focusable
            .iter()
            .map(|(id, _)| *id)
            .find(|id| {
                matches!(
                    crate::skins::local_for_node(*id),
                    Some(crate::skins::Local::TvKey(..))
                )
            })
            .or_else(|| {
                layout.focusable.iter().map(|(id, _)| *id).find(|id| {
                    ui.node(*id)
                        .is_some_and(|node| node.kind == UiNodeKind::Input)
                })
            })
            .or_else(|| find(&|node| node == fallback))
    } else if route == Route::Profiles {
        layout.focusable.iter().map(|(id, _)| *id).find(|id| {
            ui.node(*id).is_some()
                && matches!(
                    crate::skins::local_for_node(*id),
                    Some(crate::skins::Local::Profiles(op, _)) if op == "select" || op == "add"
                )
        })
    } else {
        find(&|node| node == fallback)
    };
    let untouched = state.auto_focus.is_some() && state.auto_focus == previous_focus;
    let kept = searched
        .or(claimed)
        .or(restored)
        .or(retained_focus.filter(|_| !untouched || preferred.is_none()));
    let focus = kept.or(preferred).or(first_target).unwrap_or(fallback);
    if kept.is_none() {
        state.auto_focus = Some(focus);
    }
    ui.set_focus(Some(focus));
    if state.welcome.is_some() && !returning {
        state.ui.reconcile_layout(ui);
    } else {
        state.ui = ui;
    }
    if searched.is_some() || returning && kept.is_some() {
        ensure_focused_visible(state);
    }
}

pub(crate) fn sync_expanded(state: &mut RendererState) {
    let node = state
        .gpu
        .as_ref()
        .and_then(|gpu| fluxa_ui::expanded_poster(&gpu.ui))
        .map(|poster| poster.node);
    state.home.expanded_node = node;
    if node != state.expanded_seen {
        state.expanded_seen = node;
        if node.is_some() {
            ensure_focused_visible(state);
        }
    }
}

pub(crate) fn reveal_field(state: &mut RendererState) {
    let typing = state
        .ui
        .focused()
        .and_then(|node| state.ui.node(node))
        .is_some_and(|node| node.kind == UiNodeKind::Input);
    if typing {
        ensure_focused_visible(state);
    }
}

pub(crate) fn ensure_focused_visible(state: &mut RendererState) {
    let Some(focused) = state.ui.focused() else {
        return;
    };
    let Some(bounds) = state.ui.node(focused).map(|node| node.bounds) else {
        return;
    };
    let is_navigation = fluxa_ui::is_navigation_node(focused)
        && focused != fluxa_ui::NODE_UPDATE_OPEN
        || matches!(
            crate::skins::action_for_node(focused),
            Some(NativeAction::Navigate { .. })
        );
    if is_navigation {
        if state.route == Route::Home && state.home.form_factor == UiFormFactorJson::Tv {
            state.scroll_reset(ScrollKey::Screen(Route::Home));
            state.home.glide_scroll = true;
        }
        return;
    }
    if state.route == Route::Home
        && let Some(position) = crate::skins::home_card_position(focused)
        && let Some(row) = position.row.checked_sub(1)
    {
        crate::controls::input::load_home_row_near(state, row, position.column);
    }
    let viewport = Viewport::new(
        (state.size[0] as f32 / state.scale()).round().max(1.0) as u32,
        (state.size[1] as f32 / state.scale()).round().max(1.0) as u32,
        state.home.form_factor.into(),
    )
    .with_platform(state.home.platform)
    .with_safe_area(crate::controls::input::window_top(state), 0.0, 0.0)
    .with_safe_bottom(state.safe_bottom)
    .with_keyboard(state.keyboard_inset);
    if crate::skins::canonical(focused) == fluxa_ui::NODE_DETAIL_BACK
        && state.route == Route::Detail
    {
        state.scroll_reset(ScrollKey::Screen(active_route(state)));
        state.home.glide_scroll = true;
        return;
    }
    let chain = state
        .gpu
        .as_ref()
        .map_or_else(Vec::new, |gpu| gpu.reveal_chain(focused));
    let grow = |height: f32| {
        if viewport.is_tv() {
            height * (fluxa_ui::metric("focused-scale") - 1.0) * 0.5
                + fluxa_ui::metric("focus-ring-expand")
        } else {
            0.0
        }
    };
    let mut pane_shift = 0.0;
    for step in chain {
        if step.id == fluxa_ui::ScrollId::Screen {
            reveal_screen(
                state,
                step,
                pane_shift,
                grow(step.target.height()),
                viewport,
            );
            continue;
        }
        let key = scroll_key(state, step.id);
        let visible = step.view.intersect(fluxa_ui::gfx::Rect::from_min_size(
            fluxa_ui::gfx::Pos2::new(0.0, step.view.top()),
            fluxa_ui::gfx::Vec2::new(viewport.width, step.view.height()),
        ));
        let next = step.offset(state.scroll_get(key), visible, grow(step.target.height()));
        state.scroll_set(key, next);
        if step.axis == fluxa_ui::ScrollAxis::Vertical {
            pane_shift += next;
        }
    }
    state.home.glide_scroll = true;
}

fn is_pointer_only(id: u64) -> bool {
    id == fluxa_ui::NODE_SURFACE
        || crate::skins::canonical(id) == fluxa_ui::NODE_PLAYER_PANEL_DISMISS
}

fn reveal_screen(
    state: &mut RendererState,
    step: fluxa_ui::Reveal,
    pane_shift: f32,
    grow: f32,
    viewport: Viewport,
) {
    let route = active_route(state);
    let key = ScrollKey::Screen(route);
    let offset = state.scroll_get(key);
    let top_inset = if viewport.is_tv() {
        fluxa_ui::nav_band() + 12.0
    } else {
        12.0
    };
    let bottom_inset = 12.0 + viewport.safe_bottom;
    let visible_bottom = (viewport.height - bottom_inset).max(top_inset + 1.0);
    let top = step.target.top() - pane_shift;
    let bottom = step.target.bottom() - pane_shift;
    let pinned_card = state.route == Route::Home
        && state.home.hero_pinned()
        && state
            .ui
            .focused()
            .is_some_and(|focused| crate::skins::item_for_node(focused).is_some());
    let node_top = top - offset - grow;
    let node_bottom = bottom - offset + grow;
    let delta = if pinned_card {
        top - offset
            - viewport.height * fluxa_ui::metric("screen-hero-pinned-height-ratio")
            - fluxa_ui::metric("screen-hero-pinned-heading")
    } else if state.route != Route::Home && bottom + grow <= visible_bottom {
        -offset
    } else if node_top < top_inset {
        node_top - top_inset
    } else if node_bottom > visible_bottom {
        node_bottom - visible_bottom
    } else {
        0.0
    };
    if delta.abs() < 0.5 {
        return;
    }
    state.scroll_set(key, (offset + delta).clamp(0.0, step.max));
}

pub(crate) fn follow_focus(state: &mut RendererState) {
    let Some(node) = state.ui.focused().and_then(|id| state.ui.node(id)) else {
        return;
    };
    let height = logical_surface_size(state)[1] as f32;
    let (top, bottom) = (node.bounds.y, node.bounds.y + node.bounds.height);
    let edge = if bottom < 0.0 {
        0.0
    } else if top > height {
        height
    } else {
        return;
    };
    let action = state.ui.focus_nearest_to_edge(edge, 0.0, height, |id| {
        !(fluxa_ui::is_navigation_node(id) && id != fluxa_ui::NODE_UPDATE_OPEN)
    });
    remember_actions(state, action.into_iter().collect());
}
