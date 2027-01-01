use super::*;

pub(crate) fn route_actions_to_session(state: &mut RendererState) {
    crate::system::subtitle_fonts::run_choices(state);
    let Some(session) = state.session.as_ref() else {
        start_playback_without_session(state);
        return;
    };
    if home_refresh_due(state) {
        let profile = session.active_profile();
        let command = json!({
            "type": "refreshContinueWatchingRequested",
            "profile": profile,
            "language": profile_language(&profile),
            "source": "poll",
        });
        state.home_refreshed_at = Instant::now();
        if let Err(error) = session.dispatch(command) {
            host_log(format!("core dispatch failed: {error}"));
        }
    }
    if state.pending_native_actions.is_empty() {
        return;
    }
    let profile = session.active_profile();
    let saved = preferences(&session.snapshot());
    let mut unhandled = Vec::new();
    let mut detail_loads = Vec::new();
    let mut open_profiles = false;
    let mut log_out = false;
    let mut toggles = Vec::new();
    let mut servers = Vec::new();
    let mut usenet = Vec::new();
    let mut callbacks = Vec::new();
    let mut files = Vec::new();
    let mut media = Vec::new();
    let mut searched = false;
    let mut reshown = false;
    let mut notice = None;
    for action in std::mem::take(&mut state.pending_native_actions) {
        let action = match action {
            NativeAction::OpenLink { url } => {
                match core_value("deepLinkAction", json!({"url": url}))
                    .and_then(|action| serde_json::from_value(action).ok())
                {
                    Some(action) => action,
                    None => continue,
                }
            }
            NativeAction::Search { query } => {
                if state.route == Route::Detail {
                    state.search_returns.push(crate::SearchReturn {
                        id: state.detail.id.clone(),
                        content_type: state.detail.content_type.clone(),
                        origin: state.detail_origin,
                        query: query.clone(),
                    });
                }
                let command = json!({
                    "type": "searchRequested",
                    "query": query.trim(),
                    "language": state.discover.language,
                });
                state.discover.query = query;
                searched = true;
                state
                    .pending_native_actions
                    .push(NativeAction::CoreCommand { command });
                NativeAction::Navigate {
                    destination: Route::Discover,
                }
            }
            NativeAction::Browse { content_type } => {
                state.discover.query.clear();
                state
                    .pending_native_actions
                    .push(NativeAction::DiscoverType { content_type });
                NativeAction::Navigate {
                    destination: Route::Discover,
                }
            }
            action => action,
        };
        if let NativeAction::MediaCommand { command, value } = action {
            media.push((command, value));
            continue;
        }
        if let NativeAction::AccountToggle { provider } = action {
            toggles.push(provider);
            continue;
        }
        if matches!(action, NativeAction::LogOut) {
            log_out = true;
            continue;
        }
        if let NativeAction::MediaServer { node } = action {
            servers.push(node);
            continue;
        }
        if let NativeAction::Usenet { node } = action {
            usenet.push(node);
            continue;
        }
        if let NativeAction::OauthCallback { url } = action {
            callbacks.push(url);
            continue;
        }
        if let NativeAction::SettingsSection { index } = action {
            state.settings.active_section = index.min(fluxa_ui::SETTINGS_SECTIONS.len() - 1);
            state.settings.section_open = true;
            state.settings.page_open = true;
            state.settings.search.clear();
            crate::skins::set_field("settingsSearch", String::new());
            state.scroll.reset(ScrollKey::Screen(Route::Settings));
            crate::skins::close_page();
            if let Err(error) = session.dispatch(navigation(Route::Settings)) {
                host_log(format!("core dispatch failed: {error}"));
            }
            reshown = true;
            continue;
        }
        if state.route == Route::Settings
            && matches!(&action, NativeAction::Navigate { destination } if *destination == Route::Settings)
        {
            state.settings.section_open = false;
            state.settings.page_open = false;
            state.scroll.reset(ScrollKey::Screen(Route::Settings));
            reshown = true;
            continue;
        }
        if let NativeAction::ToggleWatchlist { item } = &action
            && let Some(id) = item.get("id").and_then(Value::as_str)
        {
            let listed = state
                .core_snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.pointer("/library/watchlist"))
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    items
                        .iter()
                        .any(|item| item.get("id").and_then(Value::as_str) == Some(id))
                });
            notice = Some(if listed {
                "toast.watchlist_removed"
            } else {
                "toast.watchlist_added"
            });
        }
        if matches!(&action, NativeAction::Navigate { destination } if *destination == Route::Profiles)
        {
            open_profiles = true;
            continue;
        }
        if let NativeAction::PlayTrailer { item, urls } = &action {
            let playable = state.trailers.playable(urls.clone());
            if playable.first() != urls.first() {
                state.open_url = urls.first().cloned();
                continue;
            }
            if let Some(video) = state.video.as_mut() {
                video.stop();
            }
            state.player = Some(crate::playback::player::PlayerSession::trailer(
                item.clone(),
                &playable,
            ));
            state.scroll.reset(ScrollKey::Screen(Route::Player));
            state.ui = UiTree::default();
            continue;
        }
        if let NativeAction::Folder { id } = &action {
            let commands = folder_commands(state.core_snapshot.as_ref(), id, &profile);
            state.folder_tab = 0;
            state.scroll.reset(ScrollKey::Screen(Route::Folder));
            for command in commands {
                if let Err(error) = session.dispatch(command) {
                    host_log(format!("core dispatch failed: {error}"));
                }
            }
            continue;
        }
        if let NativeAction::DetailModal {
            id,
            item_type,
            preview,
        } = &action
        {
            let load = NativeAction::Detail {
                id: id.clone(),
                item_type: item_type.clone(),
                preview: preview.clone(),
            };
            state.detail_modal = true;
            detail_loads.push((id.clone(), item_type.clone(), preview.clone()));
            for command in session_commands(&load, &profile, &saved)
                .unwrap_or_default()
                .into_iter()
                .skip(1)
            {
                if let Err(error) = session.dispatch(command) {
                    host_log(format!("core dispatch failed: {error}"));
                }
            }
            continue;
        }
        if let NativeAction::Detail {
            id,
            item_type,
            preview,
        } = &action
        {
            detail_loads.push((id.clone(), item_type.clone(), preview.clone()));
        }
        if let NativeAction::Play { id, item_type } = &action {
            detail_loads.push((id.clone(), item_type.clone(), Value::Null));
        }
        if matches!(action, NativeAction::OpenDetailPage) {
            state.detail_modal = false;
            if let Err(error) = session.dispatch(navigation(Route::Detail)) {
                host_log(format!("core dispatch failed: {error}"));
            }
            continue;
        }
        if let NativeAction::OpenFile { uri, title } = action {
            files.push((uri, title));
            continue;
        }
        if let NativeAction::StartPlayback { item } = &action
            && state
                .player
                .as_ref()
                .is_some_and(|player| player.minimized && player.is_playing(item))
        {
            if let Some(player) = state.player.as_mut() {
                player.minimized = false;
                player.touch();
            }
            state.ui = UiTree::default();
            continue;
        }
        if let NativeAction::StartPlayback { item } = &action {
            host_log(format!(
                "start playback id={} type={} video={}",
                item.get("id").and_then(Value::as_str).unwrap_or("?"),
                item.get("type").and_then(Value::as_str).unwrap_or("?"),
                item.get("lastVideoId")
                    .and_then(Value::as_str)
                    .unwrap_or("-")
            ));
            crate::playback::player::keep_shuffle_for(&mut state.shuffle, item);
            let mut player = crate::playback::player::PlayerSession::new(item.clone())
                .with_logo_hint(known_logo(state, item));
            player.pick_manually(state.core_snapshot.as_ref());
            if let Some(list) = state.picked_source.take() {
                player.take_pick(*list);
            }
            player.cast_target = state.cast_next.take();
            player.autoplayed = std::mem::take(&mut state.autoplayed);
            player.stale = session.snapshot().get("player").cloned();
            if let Some(video) = state.video.as_mut() {
                video.stop();
            }
            state.player = Some(player);
            state.scroll.reset(ScrollKey::Screen(Route::Player));
            state.ui = UiTree::default();
        }
        if matches!(&action, NativeAction::Navigate { destination } if *destination == Route::Discover)
            && !state.discover.catalogs.is_empty()
        {
            if let Err(error) = session.dispatch(navigation(Route::Discover)) {
                host_log(format!("core dispatch failed: {error}"));
            }
            continue;
        }
        match session_commands(&action, &profile, &saved) {
            Some(commands) => {
                for command in commands {
                    host_log(format!(
                        "core command {}",
                        command.get("type").and_then(Value::as_str).unwrap_or("?")
                    ));
                    if let Err(error) = session.dispatch(command) {
                        host_log(format!("core dispatch failed: {error}"));
                    }
                }
            }
            None => unhandled.push(action),
        }
    }
    unhandled.append(&mut state.pending_native_actions);
    state.pending_native_actions = unhandled;
    for (id, item_type, preview) in detail_loads {
        crate::screens::detail_modal::begin_load(state, &id, &item_type, &preview);
    }
    if reshown {
        reset_ui(state);
    }
    if let Some(key) = notice {
        crate::state::sync::show_notice(state, key);
    }
    if searched {
        crate::screens::recent_searches::refresh(state);
        reset_ui(state);
        state.focus_hint = None;
    }
    for (command, value) in media {
        crate::playback::player::media_command(state, &command, value);
    }
    for provider in toggles {
        crate::screens::accounts::toggle(state, &provider);
    }
    for node in servers {
        crate::screens::accounts::media_server(state, node);
    }
    for node in usenet {
        crate::screens::usenet::activate(state, node);
    }
    for url in callbacks {
        crate::screens::accounts::finish_redirect(state, &url);
    }
    for (uri, title) in files {
        let command = crate::playback::player::open_file(state, &uri, &title);
        let stale = state
            .session
            .as_ref()
            .and_then(|session| session.snapshot().get("player").cloned());
        if let Some(player) = state.player.as_mut() {
            player.stale = stale;
        }
        if let Some(session) = state.session.as_ref()
            && let Err(error) = session.dispatch(command)
        {
            host_log(format!("core dispatch failed: {error}"));
        }
    }
    if open_profiles {
        reset_ui(state);
        crate::screens::profiles::open(state);
        if let Some(model) = state.profiles.as_mut() {
            model.dismissable = true;
        }
    }
    if log_out {
        reset_ui(state);
        crate::screens::welcome::log_out(state);
    }
}

pub(crate) fn start_playback_without_session(state: &mut RendererState) {
    let profile = state
        .core_snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.pointer("/profile/active").cloned())
        .unwrap_or(Value::Null);
    let saved = state
        .core_snapshot
        .as_ref()
        .map_or(Value::Null, preferences);
    for index in 0..state.pending_native_actions.len() {
        let NativeAction::StartPlayback { item } = &state.pending_native_actions[index] else {
            continue;
        };
        crate::playback::player::keep_shuffle_for(&mut state.shuffle, item);
        let command = crate::playback::player::direct_playback_command(item, &profile, &saved);
        let mut player = crate::playback::player::PlayerSession::new(item.clone())
            .with_logo_hint(known_logo(state, item));
        player.pick_manually(state.core_snapshot.as_ref());
        player.cast_target = state.cast_next.take();
        player.autoplayed = std::mem::take(&mut state.autoplayed);
        player.stale = state
            .core_snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.get("player"))
            .cloned();
        state.player = Some(player);
        state.scroll.reset(ScrollKey::Screen(Route::Player));
        reset_ui(state);
        state.pending_native_actions[index] = NativeAction::CoreCommand { command };
    }
}

pub(super) fn close_settings_section(state: &mut RendererState) {
    if state.settings.page_open {
        state.settings.page_open = false;
        state.settings.active_section = fluxa_ui::category_pages(state.settings.active_section)
            .next()
            .unwrap_or_default();
    } else {
        state.settings.section_open = false;
    }
    state.scroll.reset(ScrollKey::Screen(Route::Settings));
    reset_ui(state);
}

pub(crate) fn home_refresh_due(state: &RendererState) -> bool {
    state.window_focused
        && state.route == Route::Home
        && state.player.is_none()
        && state.home_refreshed_at.elapsed() >= HOME_REFRESH_INTERVAL
}
