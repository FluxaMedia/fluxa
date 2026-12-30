use crate::Snapshot;
use crate::*;
use fluxa_ui::localized;

const NOTICE_SECONDS: f32 = 2.5;

fn apply_route(state: &mut RendererState, snapshot: &Snapshot) {
    let route = snapshot
        .pointer("/navigation/route")
        .and_then(Value::as_str)
        .map_or(Route::Home, Route::parse);
    if route == state.route {
        return;
    }
    host_log(format!(
        "route {} -> {}",
        state.route.as_str(),
        route.as_str()
    ));
    state.active_scroll = None;
    state.scroll_motion.stop();
    if route == Route::Detail {
        state.detail_origin = state
            .restore_search
            .as_ref()
            .map_or(state.route, |back| back.origin);
    } else {
        state.restore_search = None;
    }
    if !matches!(route, Route::Detail | Route::Discover) {
        state.search_returns.clear();
    }
    state.route = route;
}

pub(crate) fn request_projection(state: &mut RendererState) {
    let Some(snapshot) = state.core_snapshot.clone() else {
        return;
    };
    let revision = state.core_snapshot_revision;
    if state.last_snapshot_revision == Some(revision) {
        return;
    }
    state.last_snapshot_revision = Some(revision);
    apply_route(state, &snapshot);
    settle_addon_install(state, &snapshot);
    state.projector.submit(crate::state::projection::Request {
        revision,
        snapshot,
        form_factor: state.home.form_factor,
        library_tab: state.library_tab,
        library_query: state.library_query.clone(),
        library_sort: state.library_sort.clone(),
        library_type: state.library_type.clone(),
        library_list: state.library_list,
        library_downloads: state.library_downloads,
        library_download_group: state.library_download_group.clone(),
        hero_trailers: state.trailers.inputs(),
        hero_page: state.hero_page,
        personal: state.library.personal.clone(),
        landscape: state.settings.poster_landscape(),
        generations: state.core_generations.clone(),
    });
}

pub(crate) fn playback_blocked(state: &RendererState) -> bool {
    !state.stream_providers
        && state.settings.media_servers.is_empty()
        && !crate::screens::usenet::can_search(state)
}

pub(crate) fn show_notice(state: &mut RendererState, key: &str) {
    let language = state.settings.language().to_owned();
    state.notice = Some((localized(key, &language), Instant::now()));
}

fn settle_addon_install(state: &mut RendererState, snapshot: &Snapshot) {
    let Some(url) = state.addon_install.clone() else {
        return;
    };
    if !snapshot
        .pointer("/addons/installing")
        .is_none_or(Value::is_null)
    {
        return;
    }
    state.addon_install = None;
    let language = state.settings.language().to_owned();
    let text = match snapshot.pointer("/addons/error").filter(|e| !e.is_null()) {
        Some(error) => {
            let reason = error
                .get("message")
                .or_else(|| error.get("code"))
                .and_then(Value::as_str)
                .unwrap_or("generic");
            localized("toast.addon_install_failed", &language).replace("{reason}", reason)
        }
        None => {
            let name = snapshot
                .pointer("/addons/installed")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|addon| fluxa_ui::addon_transport_url(addon) == Some(url.as_str()))
                .and_then(|addon| {
                    addon
                        .pointer("/manifest/name")
                        .or_else(|| addon.get("name"))
                        .and_then(Value::as_str)
                })
                .unwrap_or(&url);
            localized("toast.addon_installed", &language).replace("{name}", name)
        }
    };
    state.notice = Some((text, Instant::now()));
}

pub(crate) fn apply_notice(state: &mut RendererState) {
    let language = state.settings.language().to_owned();
    state.home.playback_unavailable =
        playback_blocked(state).then(|| localized("playback.unavailable", &language));
    state.home.notice = None;
    let Some((text, shown)) = state.notice.as_ref() else {
        return;
    };
    let elapsed = shown.elapsed().as_secs_f32();
    if elapsed > NOTICE_SECONDS {
        state.notice = None;
        return;
    }
    let opacity = ((NOTICE_SECONDS - elapsed) / 0.4).clamp(0.0, 1.0);
    state.home.notice = Some((text.clone(), opacity));
}

pub(crate) fn retire<T: Send + 'static>(value: T) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::{OnceLock, mpsc};
        type Junk = Box<dyn Send>;
        static REAPER: OnceLock<mpsc::Sender<Junk>> = OnceLock::new();
        let tx = REAPER.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Junk>();
            let _ = std::thread::Builder::new()
                .name("fluxa-retire".into())
                .spawn(move || {
                    fluxa_artwork::lower_thread_priority();
                    for junk in rx {
                        drop(junk);
                    }
                });
            tx
        });
        let _ = tx.send(Box::new(value));
    }
    #[cfg(target_arch = "wasm32")]
    drop(value);
}

pub(crate) fn apply_projection(
    state: &mut RendererState,
    projected: crate::state::projection::Projected,
) {
    if let Some(home) = projected.home {
        apply_home(state, home);
    }
    if let Some(light) = projected.light {
        apply_light(state, light);
    }
}

fn apply_home(state: &mut RendererState, projection: crate::state::projection::HomeProjection) {
    fluxa_effects::flow(|| format!("home projection applied revision {}", projection.revision));
    let platform = state.home.platform;
    let focus_driven = state.home.focus_driven;
    let glide_scroll = state.home.glide_scroll;
    let focus_card = state.home.focus_card.take();
    let hero_card = state.home.hero_card.take();
    let top_inset = state.home.top_inset;
    retire(std::mem::replace(&mut state.home, projection.home));
    state.home.platform = platform;
    state.home.focus_driven = focus_driven;
    state.home.glide_scroll = glide_scroll;
    state.home.focus_card = focus_card;
    state.home.hero_card = hero_card;
    state.home.top_inset = top_inset;
    state.scroll_sync_models();
    apply_notice(state);
    state.detail.resume = state.home.resume_for(&state.detail.id).cloned();
    state.trailers.set_targets(projection.trailer_targets);
    if HOME_SYNC_LOGS.fetch_add(1, Ordering::Relaxed) % 120 == 0 {
        let titles = state
            .home
            .rows
            .iter()
            .take(5)
            .map(|row| row.title.as_str())
            .collect::<Vec<_>>();
        host_log(format!(
            "Home snapshot: hero={}, title={:?}, artwork={}, continue_cards={}, rows={:?}",
            state.home.show_hero_section,
            state.home.title,
            state.home.background_url.is_some(),
            state.home.cards.len(),
            titles,
        ));
    }
}

fn apply_light(state: &mut RendererState, projection: crate::state::projection::Projection) {
    fluxa_effects::flow(|| {
        format!(
            "projection applied revision {} detail={} episodes={}",
            projection.revision,
            projection.detail.id,
            projection.detail.episodes.len()
        )
    });
    state.stream_providers = projection.stream_providers;
    fluxa_ui::set_nav_live(projection.live_tv || state.route == Route::Live);
    let mut library = projection.library;
    if library.personal == state.library.personal {
        library.personal = state.library.personal.clone();
    }
    retire(std::mem::replace(&mut state.library, library.into()));
    let previous_folder = state.folder.id.clone();
    if state.folder.id != projection.folder.id {
        state.folder_tab = 0;
    }
    retire(std::mem::replace(&mut state.folder, projection.folder));
    if state.folder.id != previous_folder {
        state.scroll_reset_rows(Route::Folder);
    }
    let query = std::mem::take(&mut state.discover.query);
    retire(std::mem::replace(&mut state.discover, projection.discover));
    state.discover.query = query;
    let selected_day = state.calendar.selected_day;
    let previous_month = (state.calendar.year, state.calendar.month);
    retire(std::mem::replace(&mut state.calendar, projection.calendar));
    if previous_month == (state.calendar.year, state.calendar.month) {
        state.calendar.selected_day = selected_day;
    }
    if crate::screens::detail_modal::accept_projection(
        &mut state.detail_pending,
        &projection.detail.id,
    ) {
        let selected_season = state.detail.selected_season;
        let selected_trailer_kind = state.detail.selected_trailer_kind.take();
        let same_detail = state.detail.id == projection.detail.id;
        retire(std::mem::replace(&mut state.detail, projection.detail));
        if same_detail {
            state.detail.selected_season = selected_season;
            state.detail.selected_trailer_kind = selected_trailer_kind;
        } else {
            state.scroll_reset_rows(Route::Detail);
        }
        state.scroll_sync_models();
        state.detail.resume = state.home.resume_for(&state.detail.id).cloned();
    }
    let settings_section = state.settings.active_section;
    let section_open = state.settings.section_open;
    let page_open = state.settings.page_open;
    let addon_url = std::mem::take(&mut state.settings.addon_url);
    let plugin_url = std::mem::take(&mut state.settings.plugin_url);
    let streamkit_addon_url = std::mem::take(&mut state.settings.streamkit_addon_url);
    let plugin_config = state.settings.plugin_config.take();
    let plugin_config_fields = std::mem::take(&mut state.settings.plugin_config_fields);
    let search = std::mem::take(&mut state.settings.search);
    let poster_fields = std::mem::take(&mut state.settings.poster_fields);
    let server_fields = std::mem::take(&mut state.settings.server_fields);
    let server_kind = state.settings.server_kind;
    let usenet = std::mem::take(&mut state.settings.usenet);
    let badge_fields = std::mem::take(&mut state.settings.badge_fields);
    let collection_fields = std::mem::take(&mut state.settings.collection_fields);
    let collections = std::mem::take(&mut state.settings.collections);
    let collection_edit = state.settings.collection_edit.take();
    let collection_status = state.settings.collection_status.take();
    let badge_outline = state.settings.badge_outline;
    let badge_status = state.settings.badge_status.take();
    let formatter_status = state.settings.formatter_status.take();
    let playback_summary = std::mem::take(&mut state.settings.playback_summary);
    let watch_code = std::mem::take(&mut state.settings.watch_code);
    let report = (
        state.settings.report_open,
        std::mem::take(&mut state.settings.report_title),
        std::mem::take(&mut state.settings.report_body),
    );
    let watch_room = state.settings.watch_room.take();
    let watch_ticket = std::mem::take(&mut state.settings.watch_ticket);
    let tracker_names = std::mem::take(&mut state.settings.tracker_names);
    let mdblist_lists = std::mem::take(&mut state.settings.mdblist_lists);
    let account_auth = state.settings.account_auth.take();
    let shortcuts = std::mem::take(&mut state.settings.shortcuts);
    let shortcut_overrides = crate::controls::shortcuts::overrides(state);
    let update = std::mem::take(&mut state.settings.update);
    retire(std::mem::replace(&mut state.settings, projection.settings));
    state.settings.playback_summary = playback_summary;
    state.settings.watch_code = watch_code;
    (
        state.settings.report_open,
        state.settings.report_title,
        state.settings.report_body,
    ) = report;
    state.settings.watch_room = watch_room;
    state.settings.watch_ticket = watch_ticket;
    state.settings.tracker_names = tracker_names;
    state.settings.mdblist_lists = mdblist_lists;
    state.settings.account_auth = account_auth;
    state.settings.update = update;
    state.settings.active_section = settings_section.min(fluxa_ui::SETTINGS_SECTIONS.len() - 1);
    state.settings.section_open = section_open;
    state.settings.page_open = page_open;
    state.settings.addon_url = addon_url;
    state.settings.plugin_url = plugin_url;
    state.settings.streamkit_addon_url = streamkit_addon_url;
    state.settings.plugin_config = plugin_config;
    state.settings.plugin_config_fields = plugin_config_fields;
    state.settings.search = search;
    state.settings.server_fields = server_fields;
    state.settings.server_kind = server_kind;
    state.settings.usenet = usenet;
    state.settings.badge_fields = badge_fields;
    state.settings.collection_fields = collection_fields;
    state.settings.collections = collections;
    state.settings.collection_edit = collection_edit;
    state.settings.collection_status = collection_status;
    state.settings.badge_outline = badge_outline;
    state.settings.badge_status = badge_status;
    state.settings.formatter_status = formatter_status;
    crate::controls::shortcuts::carry(state, shortcuts, &shortcut_overrides);
    crate::screens::recent_searches::refresh(state);
    crate::screens::accounts::refresh_servers_if_stale(state);
    crate::screens::usenet::refresh_if_stale(state);
    for ((field, typed), meta) in state
        .settings
        .poster_fields
        .iter_mut()
        .zip(poster_fields)
        .zip(fluxa_ui::POSTER_FIELDS.iter())
    {
        if !typed.is_empty() && meta.kind == fluxa_ui::FieldKind::Text {
            *field = typed;
        }
    }
    reset_ui(state);
    request_discover_background_page(state);
}

pub(crate) const DISCOVER_BACKGROUND_LIMIT: usize = 400;

pub(crate) fn request_discover_background_page(state: &mut RendererState) {
    let discover = &state.discover;
    let home = &state.home;
    if state.route == Route::Discover
        || home.is_loading
        || home.pending_feeds > 0
        || home.continue_pending
        || discover.is_loading
        || !discover.query.is_empty()
        || discover.results.len() >= DISCOVER_BACKGROUND_LIMIT
    {
        return;
    }
    let Some(request) = discover.next_page.as_ref() else {
        return;
    };
    let skip = request.get("skip").and_then(Value::as_i64);
    if skip.is_none() || skip == state.discover_background_skip {
        return;
    }
    state.discover_background_skip = skip;
    state
        .pending_native_actions
        .push(NativeAction::CoreCommand {
            command: request.clone(),
        });
}

pub(crate) fn sync_home_from_core_snapshot(state: &mut RendererState) {
    request_projection(state);
    if let Some(projection) = state.projector.take() {
        apply_projection(state, projection);
    }
}
