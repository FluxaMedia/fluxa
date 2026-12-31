use crate::*;

const HERO_REST: Duration = Duration::from_millis(250);
/// With the video beside the window: how often to ask whether there is something to do, and
/// how often the shown controls look at the clock and the seek bar.
const BESIDE_POLL: Duration = Duration::from_millis(25);
const BESIDE_CONTROLS: Duration = Duration::from_millis(50);

pub(crate) fn next_redraw(state: &mut RendererState) -> Option<Instant> {
    let now = Instant::now();
    let (all, cause) = wake(state, true)?;
    if all > now {
        state.wake_cause = cause;
        return Some(all);
    }
    if wake(state, false).is_some_and(|(ui, _)| ui <= now) {
        state.wake_cause = cause;
        return Some(all);
    }
    state.last_artwork_poll = now;
    let arrived = match state.gpu.as_mut() {
        Some(gpu) => gpu.ingest_artwork(),
        None => false,
    };
    if arrived || state.projector.ready() {
        state.wake_cause = "artwork-arrived";
        return Some(now);
    }
    let (at, cause) = wake(state, true)?;
    state.wake_cause = cause;
    Some(at)
}

fn wake(state: &RendererState, artwork_polling: bool) -> Option<(Instant, &'static str)> {
    let now = Instant::now();
    if state.gpu.is_none() {
        return Some((now + Duration::from_millis(8), "no-gpu"));
    }
    let busy = [
        (video_closing(state), "video-closing"),
        (player_frame_due(state), "player"),
        (state.touch_start.is_some(), "touch"),
        (state.scroll_motion.is_active(), "scroll-motion"),
        (state.pack_job.is_some(), "pack-job"),
        (state.catalog_job.is_some(), "catalog-job"),
        (state.pin_job.is_some(), "pin-job"),
        (state.pin_change_job.is_some(), "pin-change-job"),
        (!state.pending_native_actions.is_empty(), "native-actions"),
        (state.pending_resize.is_some(), "resize"),
        (bench_enabled(), "bench"),
    ]
    .into_iter()
    .find_map(|(active, name)| active.then_some(name));
    if let Some(name) = busy {
        return Some((now, name));
    }
    let since = state.last_frame;
    let beside = beside_window(state);
    let revision = state.session.as_ref().map(SessionHandle::revision);
    if revision.is_some() && revision != state.session_revision {
        return Some((now, "session-revision"));
    }
    if artwork_polling
        && state
            .session
            .as_ref()
            .is_some_and(SessionHandle::has_queued_dispatches)
    {
        return Some((
            since.max(state.last_artwork_poll) + Duration::from_millis(4),
            "queued-dispatches",
        ));
    }
    let effects = state
        .session
        .as_ref()
        .is_some_and(|session| session.has_outstanding_effects())
        .then(|| since + Duration::from_millis(50));
    let artwork = state.gpu.as_ref().and_then(|gpu| {
        if !artwork_polling || !(gpu.artwork.fetcher.has_pending() || gpu.artwork.converting()) {
            return None;
        }
        let delay = if gpu.artwork.converting() || gpu.artwork.fetcher.has_foreground_pending() {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(50)
        };
        Some(since.max(state.last_artwork_poll) + delay)
    });
    let animation = state
        .gpu
        .as_ref()
        .and_then(|gpu| gpu.artwork.next_animation_frame());
    let updating = (crate::system::updates::busy(state)
        || crate::system::speedtest::busy(state)
        || crate::system::subtitle_fonts::busy(state)
        || crate::screens::usenet::busy(state))
    .then(|| since + Duration::from_millis(120));
    let notice = (state.notice.is_some())
        .then(|| since + Duration::from_millis(16))
        .or_else(crate::render::preview::next_check);
    let projecting = if state.projector.ready() {
        Some(now)
    } else {
        (artwork_polling && state.projector.pending())
            .then(|| since.max(state.last_artwork_poll) + Duration::from_millis(8))
    };
    let settling = (state.busy_until > now).then_some(state.busy_until);
    let home_refresh = (state.session.is_some()
        && state.window_focused
        && state.route == Route::Home
        && state.player.is_none())
    .then(|| state.home_refreshed_at + HOME_REFRESH_INTERVAL);
    let search = state.search_due;
    let trailer = crate::playback::trailer::next_redraw(state, now);
    let ambient = crate::screens::ambient::next_redraw(state);
    let ambient = [
        ambient,
        crate::menus::card_menu::next_redraw(state),
        crate::playback::player::speed_hold_redraw(state),
    ]
        .into_iter()
        .flatten()
        .min();
    let caret = state
        .ui
        .focused()
        .and_then(|node| state.ui.node(node))
        .is_some_and(|node| node.kind == UiNodeKind::Input)
        .then(|| since + fluxa_ui::caret_flip_after(since.elapsed()));
    [
        (artwork, "artwork-pending"),
        (projecting, "projector"),
        (animation, "artwork-animation"),
        (effects, "outstanding-effects"),
        (trailer, "trailer"),
        (search, "search"),
        (state.hero_due, "hero-rest"),
        (caret, "caret"),
        (home_refresh, "home-refresh"),
        (ambient, "ambient"),
        (skins::next_watch(), "skin-watch"),
        (skins::changed(), "skin-manager"),
        (updating, "updates"),
        (notice, "notice"),
        (settling, "settling"),
        (state.redraw_at, "ui"),
        (
            state
                .player
                .is_some()
                .then(|| now + if beside { BESIDE_POLL } else { Duration::from_millis(4) }),
            "player-poll",
        ),
        (
            (beside && player_controls_shown(state)).then(|| since + BESIDE_CONTROLS),
            "player",
        ),
    ]
    .into_iter()
    .filter_map(|(at, name)| Some((at?, name)))
    .min_by_key(|(at, _)| *at)
}

pub(crate) struct FrameTimer {
    started: Instant,
    last: Instant,
    phases: Vec<(&'static str, Duration)>,
    /// Processor time of this thread at `last`, and in each phase.
    clock: Duration,
    busy: Vec<Duration>,
}

impl FrameTimer {
    fn start() -> Self {
        let now = Instant::now();
        Self {
            started: now,
            last: now,
            phases: Vec::new(),
            clock: crate::thread_clock(),
            busy: Vec::new(),
        }
    }

    pub(crate) fn mark(&mut self, phase: &'static str) {
        let now = Instant::now();
        self.phases.push((phase, now - self.last));
        let clock = crate::thread_clock();
        self.busy.push(clock.saturating_sub(self.clock));
        self.clock = clock;
        self.last = now;
    }

    fn report(self, state: &RendererState, label: &str) {
        let total = self.started.elapsed();
        if stats_enabled() {
            static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if *TRACE.get_or_init(|| std::env::var("FLUXA_FRAME_TRACE").as_deref() == Ok("1")) {
                let focus = state.ui.focused().unwrap_or_default();
                let card = crate::skins::home_card_position(focus);
                let phases = self
                    .phases
                    .iter()
                    .map(|(name, duration)| format!("{name}={}", duration.as_micros()))
                    .collect::<Vec<_>>()
                    .join(" ");
                eprintln!(
                    "TV_FRAME {} {} {} {} {} {} {} {phases}",
                    total.as_micros(),
                    state.route.as_str(),
                    state.detail_modal,
                    focus,
                    card.map_or(-1, |p| p.row as i64),
                    card.map_or(-1, |p| p.column as i64),
                    state.wake_cause,
                );
            }
            record_stats(&self, total);
        }
        if total < SLOW_FRAME {
            return;
        }
        let phases = self
            .phases
            .iter()
            .zip(&self.busy)
            .filter(|((_, spent), _)| *spent >= Duration::from_millis(2))
            .map(|((phase, spent), busy)| {
                let line = format!("{phase}={}ms", spent.as_millis());
                // Waited or worked: only worth saying where it took long.
                if *spent >= Duration::from_millis(20) && crate::THREAD_CLOCK.get().is_some() {
                    format!("{line}({} busy)", busy.as_millis())
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        host_log(format!(
            "Slow {label}: {}ms {phases} | {}",
            total.as_millis(),
            super::gpu::drawn_last()
        ));
    }
}

const SETTLE_DELAY: Duration = Duration::from_millis(400);

pub(crate) const SLOW_FRAME: Duration = Duration::from_millis(24);

const STATS_WINDOW: Duration = Duration::from_secs(5);

struct FrameStats {
    since: Instant,
    totals: Vec<f32>,
    works: Vec<f32>,
    phases: Vec<(&'static str, Vec<f32>)>,
    presented: usize,
    hitches: Vec<(&'static str, u32)>,
}

thread_local! {
    static CAUSES: std::cell::RefCell<Vec<(&'static str, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
    static STATS: std::cell::RefCell<Option<FrameStats>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn bench_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<Option<Instant>> = std::sync::OnceLock::new();
    ENABLED
        .get_or_init(|| {
            std::env::var("FLUXA_FRAME_BENCH")
                .is_ok_and(|value| value != "0")
                .then(Instant::now)
        })
        .is_some_and(|started| started.elapsed() > Duration::from_secs(8))
}

pub static ALLOCS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static ALLOC_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn stats_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("FLUXA_FRAME_STATS").is_ok_and(|value| value != "0")
            || (cfg!(target_os = "android")
                && std::path::Path::new("/data/local/tmp/fluxa-frame-stats").exists())
    })
}

fn count_cause(cause: &'static str) {
    CAUSES.with(|causes| {
        let mut causes = causes.borrow_mut();
        match causes.iter_mut().find(|(name, _)| *name == cause) {
            Some((_, count)) => *count += 1,
            None => causes.push((cause, 1)),
        }
    });
}

/// How often the interface was gone through since the last call, and why.
pub(crate) fn passes() -> String {
    CAUSES.with(|causes| {
        let causes = causes.take();
        let total: u32 = causes.iter().map(|(_, count)| *count as u32).sum();
        let list: Vec<_> = causes.iter().map(|(name, count)| format!("{name} {count}")).collect();
        format!("{total} passes: {}", list.join(", "))
    })
}

fn percentile(sorted: &[f32], fraction: f32) -> f32 {
    sorted[((sorted.len() - 1) as f32 * fraction).round() as usize]
}

fn record_stats(timer: &FrameTimer, total: Duration) {
    STATS.with(|cell| {
        let mut cell = cell.borrow_mut();
        let stats = cell.get_or_insert_with(|| FrameStats {
            since: Instant::now(),
            totals: Vec::new(),
            works: Vec::new(),
            phases: Vec::new(),
            presented: 0,
            hitches: Vec::new(),
        });
        if total >= Duration::from_millis(20)
            && let Some((phase, _)) = timer.phases.iter().max_by_key(|(_, spent)| *spent)
        {
            match stats.hitches.iter_mut().find(|(name, _)| name == phase) {
                Some((_, count)) => *count += 1,
                None => stats.hitches.push((phase, 1)),
            }
        }
        stats.totals.push(total.as_secs_f32() * 1000.0);
        let waited = timer
            .phases
            .iter()
            .find(|(phase, _)| *phase == "present")
            .map_or(Duration::ZERO, |(_, spent)| *spent);
        stats
            .works
            .push(total.saturating_sub(waited).as_secs_f32() * 1000.0);
        for (phase, spent) in &timer.phases {
            if *phase == "present" {
                stats.presented += 1;
            }
            let samples = match stats.phases.iter().position(|(name, _)| name == phase) {
                Some(index) => &mut stats.phases[index].1,
                None => {
                    stats.phases.push((phase, Vec::new()));
                    &mut stats.phases.last_mut().unwrap().1
                }
            };
            samples.push(spent.as_secs_f32() * 1000.0);
        }
        if stats.since.elapsed() < STATS_WINDOW {
            return;
        }
        let mut stats = cell.take().unwrap();
        stats.totals.sort_by(f32::total_cmp);
        stats.works.sort_by(f32::total_cmp);
        let phases = stats
            .phases
            .iter_mut()
            .map(|(phase, samples)| {
                samples.sort_by(f32::total_cmp);
                (*phase, percentile(samples, 0.95), samples.len(), percentile(samples, 0.5))
            })
            .filter(|(_, p95, _, _)| *p95 >= 0.5)
            .map(|(phase, p95, count, p50)| format!("{phase}={p50:.1}/{p95:.1}ms({count})"))
            .collect::<Vec<_>>()
            .join(" ");
        let causes = CAUSES.with(|causes| {
            causes
                .take()
                .iter()
                .map(|(name, count)| format!("{name}={count}"))
                .collect::<Vec<_>>()
                .join(" ")
        });
        host_log(format!(
            "Frame wake causes: {causes}"
        ));
        {
            use std::sync::atomic::Ordering::Relaxed;
            let [build, layout, style, lookups, misses, solves, spans, outers] =
                fluxa_ui::stats::take();
            let frames = stats.totals.len().max(1) as f64;
            host_log(format!(
                "Skin per frame: build={:.2}ms layout={:.2}ms style={:.2}ms lookups={:.0} class-misses={:.1} solves={:.1} span-calls={:.0} outer-calls={:.0}",
                build as f64 / 1e6 / frames,
                layout as f64 / 1e6 / frames,
                style as f64 / 1e6 / frames,
                lookups as f64 / frames,
                misses as f64 / frames,
                solves as f64 / frames,
                spans as f64 / frames,
                outers as f64 / frames,
            ));
            host_log(format!(
                "Draw per frame: allocs={:.0} alloc-kb={:.0}",
                ALLOCS.swap(0, Relaxed) as f64 / frames,
                ALLOC_BYTES.swap(0, Relaxed) as f64 / frames / 1024.0,
            ));
        }
        if !stats.hitches.is_empty() {
            stats.hitches.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
            let culprits = stats
                .hitches
                .iter()
                .map(|(phase, count)| format!("{phase}={count}"))
                .collect::<Vec<_>>()
                .join(" ");
            host_log(format!("Hitch culprits (frames >20ms, dominant phase): {culprits}"));
        }
        host_log(format!(
            "Frame stats: {} frames, tree {:.1}ms/frame, {} presented, total p50={:.1}ms p95={:.1}ms max={:.1}ms | work p50={:.1}ms p95={:.1}ms | p95 {phases}",
            stats.totals.len(),
            crate::skins::TREE_NANOS.swap(0, std::sync::atomic::Ordering::Relaxed) as f64
                / 1e6
                / stats.totals.len() as f64,
            stats.presented,
            percentile(&stats.totals, 0.5),
            percentile(&stats.totals, 0.95),
            percentile(&stats.totals, 1.0),
            percentile(&stats.works, 0.5),
            percentile(&stats.works, 0.95),
        ));
    });
}

/// Whether the player needs a frame now: always, unless the window is drawn for
/// new pictures only, the controls and stats are hidden
/// and no new picture is waiting (then it checks again every 4 ms).
fn player_frame_due(state: &RendererState) -> bool {
    let Some(player) = state.player.as_ref() else {
        return false;
    };
    if player.mentions_due() || player_controls_shown(state) && !beside_window(state) {
        return true;
    }
    state
        .video
        .as_ref()
        .and_then(|video| video.picture_ready())
        .unwrap_or(true)
}

fn player_controls_shown(state: &RendererState) -> bool {
    state
        .player
        .as_ref()
        .is_some_and(|player| player.controls_visible() || player.stats_visible)
}

/// The pictures of the video go to the screen without the window, so the window has work
/// only when something in it changes. Keys and animations ask for a frame themselves.
fn beside_window(state: &RendererState) -> bool {
    state.player.as_ref().is_some_and(|player| player.status.has_frame)
        && state.video.as_ref().is_some_and(|video| video.beside_window())
}

fn video_closing(state: &RendererState) -> bool {
    state.video.as_ref().is_some_and(|video| video.closing())
}

fn reap_video(state: &mut RendererState) {
    if let Some(video) = state.video.as_mut() {
        video.reap();
    }
}

pub(crate) fn render_frame(state: &mut RendererState) {
    let retiring = video_closing(state);
    state.last_frame = Instant::now();
    count_cause(state.wake_cause);
    fluxa_effects::flow(|| format!("frame start (woke by {})", state.wake_cause));
    let mut timer = FrameTimer::start();
    crate::render::preview::reload_tokens();
    route_actions_to_session(state);
    timer.mark("actions");
    let revision_before = state.session_revision;
    pull_session_snapshot(state, &mut timer);
    timer.mark("snap-idle");
    crate::system::updates::poll(state);
    timer.mark("snap-updates");
    crate::system::crash::poll(state);
    crate::system::speedtest::poll(state);
    crate::system::subtitle_fonts::poll(state);
    crate::screens::usenet::poll(state);
    timer.mark("snap-crash");
    crate::screens::profiles::poll(state);
    crate::screens::accounts::poll(state);
    if state.route == Route::Settings {
        crate::screens::accounts::poll_mdblist_lists(state);
        crate::screens::accounts::poll_tracker_profiles(state);
    }
    crate::menus::stream_badges::poll(state);
    crate::screens::collections::poll(state);
    crate::playback::player::pump(state);
    timer.mark("p-pump");
    crate::screens::watch_together::tick(state);
    crate::system::downloads::tick(state);
    crate::menus::stream_menu::tick(state);
    timer.mark("p-ticks");
    crate::playback::player::upload_frame(state);
    timer.mark("player");
    if state.gpu.is_none() {
        let count = GPU_WAIT_LOGS.fetch_add(1, Ordering::Relaxed);
        if count % 120 == 0 {
            host_log(format!(
                "Waiting for GPU initialization ({}x{})",
                state.size[0], state.size[1]
            ));
        }
    }
    if let Some(gpu) = state.gpu.as_mut()
        && let Some(size) = state.pending_resize.take()
    {
        gpu.resize(size);
    }
    crate::screens::welcome::poll(state);
    sync_home_from_core_snapshot(state);
    crate::playback::player::restore_interrupted(state);
    #[cfg(not(target_arch = "wasm32"))]
    crate::playback::player::follow_continue_watching(state);
    apply_notice(state);
    crate::screens::guide::tick(state);
    if let Some(gpu) = state.gpu.as_ref()
        && fluxa_ui::take_hero_wrap(&gpu.ui)
    {
        state.hero_page += 1;
        state.last_snapshot_revision = None;
    }
    crate::controls::input::tick_discover_search(state);
    crate::screens::ambient::tick(state);
    crate::screens::ambient::sync_settings(state);
    crate::screens::hero_catalogs::sync_settings(state);
    crate::screens::hero_badges::tick(state);
    crate::images::prefetch::tick(state);
    crate::screens::detail_sections::sync_settings(state);
    crate::screens::poster_sashes::sync_settings(state);
    crate::state::actions::commit_typed_fields(state);
    timer.mark("screens");
    crate::playback::trailer::tick(state);
    timer.mark("trailer");
    fluxa_ui::set_immersive(state.player_full() || state.trailers.expanded_shown());
    crate::render::layout::sync_expanded(state);
    state.scroll_sync_models();
    crate::images::poster_data::tick(state);
    crate::screens::episode_details::tick(state);
    crate::screens::episode_stills::tick(state);
    crate::screens::neighbour_backdrops::tick(state);
    crate::playback::player::fetch_faces(state);
    crate::images::card_logos::tick(state);
    timer.mark("sync");
    if state.route == Route::Home || matches!(state.active_scroll, Some(_)) {
        advance_home_inertia(state);
    }
    state.scroll_push_strips();
    let direct = state.touch_scrolled || state.scroll_motion.is_active();
    if let Some(gpu) = state.gpu.as_ref() {
        fluxa_ui::set_scroll_direct(
            &gpu.ui,
            direct,
        );
    }
    crate::menus::card_menu::tick(state);
    crate::screens::detail_modal::tick(state);
    crate::screens::unified_search::tick(state);
    apply_nav_layout(state);
    rebuild_current_ui(state);
    timer.mark("rebuild");
    let route = active_route(state);
    let mode = crate::playback::player::upscaling(&state.settings).to_owned();
    let fit = crate::playback::player::video_fit(&state.settings);
    if let Some(player) = state.player.as_mut() {
        player.fit = fit;
        player.compact = state.home.form_factor == UiFormFactorJson::Mobile;
        player.anime4k = mode != "off";
        player.upscaling = mode;
    }
    let watch_side = state.watch_panel
        && (!state.window_fullscreen || state.home.form_factor == UiFormFactorJson::Tv);
    if state.player.is_some() {
        let [width, height] = logical_surface_size(state);
        let aspect = if watch_side {
            16.0 / 9.0
        } else {
            width as f32 / height as f32
        };
        if let Some(video) = state.video.as_mut() {
            video.display_aspect(aspect);
        }
    }
    let player_model = state.player.as_ref().map(|player| {
        let mut model = fluxa_ui::PlayerModel {
            watch_button: true,
            minimizable: state.home.form_factor == UiFormFactorJson::Desktop
                && player.can_minimize(),
            watch: watch_side.then(|| state.watch_view.clone()).flatten(),
            upscaling: crate::playback::player::upscaling(&state.settings).to_owned(),
            ..player.model()
        };
        model.can_watch |= state.watch.is_shared();
        model.party = state
            .watch_view
            .as_ref()
            .filter(|view| view.room_code.is_some())
            .map_or(0, |view| view.members.len());
        if state.watch_panel {
            model.open = Some("watch");
        }
        model.volume_max = crate::playback::player::volume_max(state);
        model.video_hole = state.gpu.as_ref().is_some_and(|gpu| gpu.hdr_active());
        model.pip = state.pip;
        model.external = state.external_display;
        crate::playback::player::apply_options(&mut model, &state.settings);
        crate::render::preview::decorate_player(&mut model);
        model
    });
    timer.mark("pmodel");
    let library_tab = state.library_tab;
    if state.home.form_factor == UiFormFactorJson::Tv {
        state.keyboard_focus_visible = true;
    }
    let focused = state
        .ui
        .focused()
        .filter(|node| state.keyboard_focus_visible || crate::skins::is_field(*node));
    fluxa_ui::set_edit_view(crate::controls::ime::view(state));
    fluxa_ui::set_nav_focus(focused);
    if state.route == Route::Home
        && let Some(id) = focused.and_then(crate::skins::item_for_node)
    {
        if state.home.focus_card.as_ref() != Some(&id) {
            state.home.focus_card = Some(id);
            state.hero_due = Some(Instant::now() + HERO_REST);
        }
    }
    if state.home.hero_card.is_none() || state.hero_due.is_some_and(|due| due <= Instant::now()) {
        if state.home.hero_card != state.home.focus_card {
            state.home.hero_card.clone_from(&state.home.focus_card);
            skins::touch();
        }
        state.hero_due = None;
    }
    crate::controls::home_focus::sync_hero(state);
    let safe_bottom = state.safe_bottom;
    let logical_size = logical_surface_size(state);
    if route != Route::Home && route != Route::Player {
        let max_offset = screen_scroll_max(state);
        let key = ScrollKey::Screen(route);
        let offset = state.scroll_get(key);
        if offset > max_offset {
            state.scroll_set(key, max_offset);
        }
    }
    let scroll_y = state.scroll_get(ScrollKey::Screen(route));
    let scale = state.scale();
    if let (Some(url), Some(gpu)) = (state.backdrop_prefetch.take(), state.gpu.as_mut()) {
        let width = (gpu.config.width as f32 / scale).round().max(1.0);
        gpu.artwork.texture_for_priority(
            Some(&url),
            fluxa_ui::backdrop_target_size(width, scale),
            ArtworkFetchPriority::Hero,
        );
    }
    timer.mark("scroll");
    let presence = current_presence(state);
    crate::state::script_bridge::sync(state);
    crate::state::script_bridge::apply(state);
    timer.mark("bridge");
    crate::system::presence::update(presence);
    timer.mark("prepare");
    let menu = crate::menus::card_menu::view(state);
    let search = crate::screens::unified_search::view(state);
    let ambient_view = crate::screens::ambient::view(state);
    let caret = state
        .ui
        .focused()
        .and_then(|node| state.ui.node(node))
        .filter(|node| node.kind == UiNodeKind::Input)
        .map(|node| {
            fluxa_geom::Rect::from_min_size(
                fluxa_geom::pos2(node.bounds.x, node.bounds.y),
                fluxa_geom::vec2(node.bounds.width, node.bounds.height),
            )
        });
    if let Some(gpu) = state.gpu.as_ref() {
        fluxa_ui::set_input_caret(
            &gpu.ui,
            caret,
        );
    }
    let focus_driven = state.keyboard_focus_visible;
    fluxa_ui::set_input(if focus_driven { "focus" } else { "" });
    if state.home.focus_driven != focus_driven {
        state.home.focus_driven = focus_driven;
        state.scroll_reset(ScrollKey::Screen(Route::Home));
    }
    let mirrored = state.mirrored();
    state.settings.unreachable_addon_hosts = fluxa_effects::unreachable_addon_hosts();
    let watch_modal_hidden = state.player.is_some();
    let loading = state.projector.pending()
        || state
            .session
            .as_ref()
            .is_some_and(SessionHandle::has_queued_dispatches)
        || state.gpu.as_ref().is_some_and(|gpu| {
            gpu.artwork.fetcher.has_foreground_pending() || gpu.artwork.converting()
        });
    if loading {
        state.busy_until = Instant::now() + SETTLE_DELAY;
    }
    let settled = state.busy_until <= Instant::now();
    if let Some(gpu) = state.gpu.as_ref() {
        fluxa_ui::set_ui_settled(
            &gpu.ui,
            settled,
        );
    }
    if let Some(gpu) = state.gpu.as_ref() {
        fluxa_ui::set_detail_modal_open(
            &gpu.ui,
            state.detail_modal,
        );
        fluxa_ui::set_screen_covered(
            &gpu.ui,
            input_layer(state) != InputLayer::Screen || state.search.is_some(),
        );
    }
    skins::poll_dev();
    crate::controls::home_focus::prepare(state);
    skins::begin_frame(
        matches!(
            state.wake_cause,
            "ui"
                | "artwork-pending"
                | "artwork-arrived"
                | "artwork-animation"
                | "skin-watch"
                | "scroll-motion"
                | "bench"
        ) && state.input_events.iter().all(fluxa_input::Event::is_pointer)
            && state.session_revision == revision_before
            && !fluxa_ui::take_nav_hot_changed(),
    );
    let render_result = {
        let RendererState {
            gpu,
            welcome,
            home,
            library,
            discover,
            folder,
            folder_tab,
            calendar,
            guide,
            detail,
            settings,
            profiles,
            watch_view,
            picker_background,
            input_events,
            field_text,
            modifiers,
            pre_present,
            window_fullscreen,
            keyboard_inset,
            font_scale,
            ..
        } = state;
        let events = std::mem::take(input_events);
        let modifiers = *modifiers;
        gpu.as_mut().map(|gpu| {
            gpu.density = scale;
            gpu.keyboard = *keyboard_inset;
            gpu.apply_font_scale(*font_scale);
            gpu.apply_reduced_motion();
            gpu.mirror = mirrored;
            gpu.window_fullscreen = *window_fullscreen;
            fluxa_ui::set_pending_field(
                &gpu.ui,
                field_text.take(),
            );
            gpu.render(
                route,
                state.route,
                home,
                library,
                library_tab,
                discover,
                folder,
                *folder_tab,
                calendar,
                guide,
                detail,
                settings,
                profiles.as_mut(),
                welcome.as_mut(),
                picker_background.as_deref(),
                player_model.as_ref(),
                focused,
                safe_bottom,
                scroll_y,
                events,
                modifiers,
                pre_present.as_ref(),
                menu.as_ref(),
                search.as_ref(),
                state.phone_entry.as_ref(),
                ambient_view.as_ref(),
                watch_view.as_mut().filter(|_| !watch_modal_hidden),
                &mut timer,
            )
        })
    };
    if let Some(render_result) = render_result {
        match render_result {
            Ok(frame) => {
                let watching = route == Route::Player
                    && search.is_none()
                    && !state.watch_panel
                    && player_model.as_ref().is_some_and(|player| {
                        player.error.is_none()
                            && !player.pip
                            && player.recommendations.is_empty()
                            && !player.controls_visible
                    });
                let over_video = frame.layout.hovered.is_none_or(|(node, _)| {
                    matches!(
                        crate::skins::canonical(node),
                        fluxa_ui::NODE_PLAYER_CONTROLS | fluxa_ui::NODE_PLAYER_HIDE_CONTROLS
                    )
                });
                state.cursor = if watching && over_video {
                    fluxa_ui::gfx::CursorIcon::None
                } else {
                    frame.cursor
                };
                if frame.copied.is_some() {
                    state.copied = frame.copied;
                }
                state.wants_keyboard = frame.wants_keyboard;
                state.access = AccessFrame {
                    runs: frame.text_runs,
                    clicks: frame.click_targets,
                    field: frame.field,
                    caret: frame.caret,
                };
                state.redraw_at = Instant::now().checked_add(frame.repaint_delay);
                crate::controls::ime::sync(state);
                crate::controls::events::notify_input_focus(state);
                let mut layout = frame.layout;
                if state.home.form_factor == UiFormFactorJson::Tv {
                    crate::menus::hover_tip::name_focused(state, &layout.focusable);
                } else {
                    crate::menus::hover_tip::update(state, layout.hovered);
                }
                crate::screens::detail_modal::apply(state);
                if let Some(request) = layout.profiles.take() {
                    crate::screens::profiles::handle(state, request);
                }
                if let Some(request) = layout.welcome.take() {
                    crate::screens::welcome::handle(state, request);
                }
                crate::screens::welcome::schedule(state);
                if let Some(position) = layout.seek_to {
                    crate::playback::player::command(state, VideoCommand::SeekTo(position));
                }
                if let Some(gesture) = layout.player_gesture {
                    crate::playback::player::gesture(state, gesture);
                }
                crate::playback::player::want_filmstrip(state, layout.filmstrip.take());
                crate::playback::player::hover_seek(state, layout.seek_hover);
                if let Some(crate::skins::Local::Window(op)) =
                    layout.activated.and_then(crate::skins::local_for_node)
                {
                    layout.activated = None;
                    crate::playback::trailer::window_op(state, &op);
                }
                apply_pointer_results(state, route, &layout);
                if matches!(route, Route::Discover | Route::Folder) {
                    for request in &layout.load_more {
                        state
                            .pending_native_actions
                            .push(NativeAction::CoreCommand {
                                command: request.clone(),
                            });
                    }
                }
                if route == Route::Home && state.home.form_factor == UiFormFactorJson::Desktop {
                    let viewport = logical_viewport(state);
                    let rows = state.home.content_rows_with_kind().count();
                    for row in 0..rows {
                        let offset = state.scroll_get(ScrollKey::Row(Route::Home, row));
                        request_home_row_load_more_at(state, row, viewport, offset);
                    }
                }
                if let Some((key, value)) = layout.filter_change.as_ref() {
                    apply_choice(state, route, key, value.clone());
                }
                if let Some(gpu) = state.gpu.as_ref() {
                    state.scroll_regions = (
                        route,
                        fluxa_ui::take_scroll_regions(&gpu.ui),
                    );
                }
                if state.scroll_clamp_panes() {
                    state.redraw_at = Some(Instant::now());
                }
                rebuild_ui_from_layout(state, &layout, logical_size);
                mark_scrolled(state, &layout);
                state.rendered_layout = Some((route, layout));
                crate::controls::home_focus::finish(state);
            }
            Err(error) => host_log(format!("Frame skipped: {error}")),
        }
    }
    timer.mark("layout");
    if state.flow_episodes != state.detail.episodes.len() {
        state.flow_episodes = state.detail.episodes.len();
        fluxa_effects::flow(|| {
            format!(
                "frame drawn with {} episodes (woke by {})",
                state.flow_episodes, state.wake_cause
            )
        });
    }
    timer.report(
        state,
        &format!(
            "frame on {} (woke by {})",
            state.route.as_str(),
            state.wake_cause
        ),
    );
    if retiring {
        reap_video(state);
    }
}

fn apply_nav_layout(state: &RendererState) {
    let setting = |key: &str, fallback: &'static str| {
        state
            .settings
            .value(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or(fallback)
            .to_owned()
    };
    let immersive = state.route == Route::Detail && state.home.form_factor == UiFormFactorJson::Tv;
    let hosts_nav =
        !immersive && !state.player_full() && state.profiles.is_none() && state.welcome.is_none();
    let mobile = state.home.form_factor == UiFormFactorJson::Mobile;
    let layout = if hosts_nav && !mobile && !state.mirrored() {
        match fluxa_ui::theme_value("navbar-position").as_str() {
            "top" => "topbar".to_owned(),
            "left" => "sidebar".to_owned(),
            _ => setting("navLayout", "sidebar"),
        }
    } else {
        "topbar".to_owned()
    };
    let transparent = state.home.form_factor == UiFormFactorJson::Tv
        && state.settings.bool_value("transparentSidebar");
    fluxa_ui::set_nav_sidebar(&layout, &setting("navSidebarMode", "hover"), transparent);
    fluxa_ui::set_nav_search(&state.discover.query);
}
