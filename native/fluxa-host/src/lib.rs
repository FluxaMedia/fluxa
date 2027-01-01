use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use web_time::Instant;

pub use fluxa_ui::gfx::CursorIcon;
use fluxa_geom::{Pos2, Rect as EguiRect, Vec2};
use fluxa_artwork::{ArtworkFetcher, Priority as ArtworkFetchPriority};
use fluxa_effects::{SessionHandle, Snapshot, Storage, core_value};
use fluxa_renderer::textures::Textures;
use fluxa_renderer::platform::{GraphicsBackend, backends_for};
use fluxa_renderer::svg_icons::{ICON_SIZE, ICONS, LOGO_SIZE, LOGOS, WORDMARK_SIZE, rasterize_svg};
pub use fluxa_renderer::ui::{GamepadButton, Key};
use fluxa_renderer::ui::{PointerButton, UiAction, UiEvent, UiNode, UiNodeKind, UiTree};
use fluxa_ui::{
    AnimatedTexture, ArtworkPriority, CalendarModel, DetailModel, DiscoverModel, FolderModel,
    HomeAssets, HomeCard, HomeHero, HomeLayout, HomeModel, LibraryModel, LibraryTab, PlayerModel,
    SettingsModel, UiFormFactorJson, Viewport,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

type SharedRenderer = Arc<Mutex<RendererState>>;

static LOGGER: OnceLock<fn(&str)> = OnceLock::new();
pub(crate) static EMOJI_RASTERIZER: OnceLock<EmojiRasterizer> = OnceLock::new();

pub type EmojiRasterizer = fn(&str, u32) -> Option<(u32, u32, Vec<u8>)>;

pub fn set_emoji_rasterizer(rasterizer: EmojiRasterizer) {
    let _ = EMOJI_RASTERIZER.set(rasterizer);
    #[cfg(target_os = "android")]
    fluxa_text::set_system_emoji(rasterizer);
}

pub fn set_artwork_decoder(decoder: fluxa_artwork::PlatformDecoder) {
    fluxa_artwork::set_platform_decoder(decoder);
}

const HOME_REFRESH_INTERVAL: Duration = Duration::from_secs(60);
const HOME_REFRESH_FOCUS_MIN: Duration = Duration::from_secs(10);

static INPUT_FOCUS: OnceLock<fn()> = OnceLock::new();

pub fn set_input_focus_listener(listener: fn()) {
    let _ = INPUT_FOCUS.set(listener);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn flush_log(limit: Duration) {
    fluxa_crash::flush_log(limit);
}

#[cfg(not(target_arch = "wasm32"))]
pub mod session_log {
    pub use fluxa_crash::{open_session_log as open, session_log_is_open as is_open, stamped, write};
}

pub fn set_notifier(shell: fn(&Value), schedules_releases: bool) {
    system::notices::connect(shell, schedules_releases);
}

pub fn set_logger(logger: fn(&str)) {
    if LOGGER.set(logger).is_ok() {
        log_panics();
    }
    fluxa_effects::set_logger(effects_log);
    #[cfg(not(target_arch = "wasm32"))]
    fluxa_effects::set_reporter(fluxa_crash::report_failure);
}

fn log_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        host_log(format!("panic: {info}"));
        previous(info);
    }));
}

fn effects_log(message: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    fluxa_crash::log(message);
    match LOGGER.get() {
        Some(logger) => logger(message),
        None => eprintln!("[fluxa-effects] {message}"),
    }
}

pub fn set_youtube_proxy(base_url: &str) {
    fluxa_effects::set_youtube_proxy(base_url);
}

fn load_user_theme(data_dir: &std::path::Path) {
    let path = data_dir.join("theme.json");
    if path.exists() {
        match fluxa_theme::user::set_user_theme_from_path(&path) {
            Ok(report) => report
                .rejected
                .iter()
                .for_each(|entry| host_log(format!("theme.json: {entry}"))),
            Err(error) => host_log(format!("theme.json: {error}")),
        }
    }
    for problem in fluxa_theme::user::load_theme_packs(data_dir.join("themes")) {
        host_log(format!("themes/{problem}"));
    }
}

fn host_log(message: impl AsRef<str>) {
    #[cfg(not(target_arch = "wasm32"))]
    fluxa_crash::log(message.as_ref());
    match LOGGER.get() {
        Some(logger) => logger(message.as_ref()),
        None => eprintln!("[fluxa-host] {}", message.as_ref()),
    }
}

#[derive(Clone)]
pub struct NativeSurface {
    target: Arc<dyn Fn() -> Result<wgpu::SurfaceTargetUnsafe, String> + Send + Sync>,
    backends: &'static [GraphicsBackend],
}

impl NativeSurface {
    pub unsafe fn new(
        backends: &'static [GraphicsBackend],
        target: impl Fn() -> Result<wgpu::SurfaceTargetUnsafe, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            target: Arc::new(target),
            backends,
        }
    }
}

pub fn count_alloc(bytes: usize) {
    use std::sync::atomic::Ordering::Relaxed;
    render::frame::ALLOCS.fetch_add(1, Relaxed);
    render::frame::ALLOC_BYTES.fetch_add(bytes as u64, Relaxed);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn prewarm_gpu() {
    std::thread::spawn(|| {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::PRIMARY;
        let instance = wgpu::Instance::new(descriptor);
        drop(pollster::block_on(
            instance.enumerate_adapters(wgpu::Backends::PRIMARY),
        ));
    });
}
pub use render::preview::size as preview_size;

pub fn prime_ui() {
    fluxa_ui::prime();
}
mod controls;
mod images;
mod menus;
mod playback;
mod render;
mod screens;
mod state;
mod system;
pub use images::dom_images;
#[cfg(feature = "gl-video")]
pub use playback::gl_video;
#[cfg(feature = "gl-video")]
pub use playback::video_path;
#[cfg(not(target_arch = "wasm32"))]
pub use playback::threaded::{ThreadedVideo, Wake};
pub use playback::hdr;
#[cfg(not(target_arch = "wasm32"))]
pub use playback::mpv;
pub mod skins;

#[derive(Default)]
struct AccessFrame {
    runs: Vec<render::gpu::TextRun>,
    clicks: Vec<render::gpu::ClickTarget>,
    field: Option<fluxa_ui::FocusedField>,
    caret: Option<[f32; 4]>,
}

use controls::input::*;
use controls::scroll::*;
use images::artwork::*;
pub use playback::audio::{mpv_options, video_plan};
pub use playback::bridge_video::{BridgeVideo, VideoBridge};
#[cfg(target_os = "android")]
pub use playback::native_video::set_java_vm;
#[cfg(not(target_arch = "wasm32"))]
pub use playback::native_video::{MediaListener, NativeStage, NativeVideo};
use render::frame::*;
use render::gpu::*;
use render::layout::*;
pub use screens::profiles::{ImagePicker, import_legacy};
pub use system::subtitle_fonts::{FontPicker, PickedFont};
use state::actions::*;
use state::route::*;
use state::sync::*;

pub type PrePresent = Arc<dyn Fn() + Send + Sync>;

pub use controls::semantics::{AccessNode, AccessTree, Role};
pub use playback::player::{
    DeviceOpener, PlaybackStats, SpeechEnergy, Thumbnail, ThumbnailPlan, ThumbnailProgress, VoiceActivity,
    ExtractedSubtitle, TrackSelection, VideoBackend, VideoCommand, VideoStatus, VideoTrack,
};

static GPU_WAIT_LOGS: AtomicU32 = AtomicU32::new(0);
static HOME_SYNC_LOGS: AtomicU32 = AtomicU32::new(0);

#[derive(Clone)]
struct SearchReturn {
    id: String,
    content_type: String,
    origin: Route,
    query: String,
}

struct RendererState {
    generation: u64,
    size: [u32; 2],
    density: f32,
    artwork_cache_dir: Option<PathBuf>,
    safe_bottom: f32,
    keyboard_inset: f32,
    font_scale: f32,
    safe_top: f32,
    pending_resize: Option<[u32; 2]>,
    gpu: Option<Gpu>,
    ui: UiTree,
    rendered_layout: Option<(Route, HomeLayout)>,
    last_actions: Vec<UiAction>,
    pending_native_actions: Vec<NativeAction>,
    interrupted_checked: bool,
    thumbnails_pruned: u64,
    backdrop_prefetch: Option<String>,
    keyboard_focus_visible: bool,
    ime_engaged: Option<u64>,
    expanded_seen: Option<u64>,
    load_more_requested_counts: HashMap<String, usize>,
    discover_background_skip: Option<i64>,
    search_due: Option<Instant>,
    hero_due: Option<Instant>,
    hero_page: u64,
    heroes: screens::hero_badges::HeroBadges,
    prefetched: Option<String>,
    touch_start: Option<[f32; 2]>,
    pointer_down_at: [f32; 2],
    pointer_slid: bool,
    player_tap: Option<(Instant, bool, bool)>,
    touch_last: Option<[f32; 2]>,
    touch_last_at: Option<Instant>,
    touch_tracker: fluxa_ui::VelocityTracker,
    touch_epoch: Instant,
    touch_anchor_ms: Option<u64>,
    pointer_event_ms: Option<u64>,
    touch_scrolled: bool,
    pager_grabbed: bool,
    mouse_pan: bool,
    nav_drag: Option<controls::input::NavDrag>,
    touch_down_at: Option<Instant>,
    hold: Option<(Instant, fluxa_ui::gfx::Pos2)>,
    confirm_hold: Option<menus::card_menu::Confirm>,
    grip_drag: bool,
    field_touch: bool,
    hold_opened: bool,
    menu_closed_by_press: bool,
    card_menu: Option<menus::card_menu::CardMenu>,
    search: Option<screens::unified_search::UnifiedSearch>,
    detail_modal: bool,
    detail_pending: Option<String>,
    hover_prefetched: Option<u64>,
    flow_episodes: usize,
    active_scroll: Option<ScrollKey>,
    scroll_motion: fluxa_ui::ScrollMotion,
    wheel_lock: fluxa_ui::WheelLock,
    wheel_at: Instant,
    scroll_animation_at: Instant,
    window_focused: bool,
    focus_before_blur: bool,
    focus_gained_at: Option<Instant>,
    home_refreshed_at: Instant,
    route: Route,
    scroll: ScrollStore,
    scroll_regions: (Route, Vec<fluxa_ui::ScrollRegion>),
    home: HomeModel,
    home_focus: controls::home_focus::HomeFocus,
    library: fluxa_ui::Memo<LibraryModel>,
    library_tab: LibraryTab,
    library_query: String,
    library_sort: String,
    library_type: String,
    library_list: bool,
    library_downloads: bool,
    library_download_group: Option<String>,
    discover: DiscoverModel,
    folder: FolderModel,
    folder_tab: usize,
    calendar: CalendarModel,
    detail: DetailModel,
    episode_stills: Option<(String, usize, [u32; 2])>,
    neighbour_backdrops: screens::neighbour_backdrops::Neighbours,
    settings: SettingsModel,
    core_snapshot: Option<Snapshot>,
    core_generations: Option<Arc<fluxa_effects::SliceGenerations>>,
    projector: state::projection::Projector,
    core_snapshot_revision: u64,
    last_snapshot_revision: Option<u64>,
    stream_providers: bool,
    media_servers_profile: Option<String>,
    notice: Option<(String, Instant)>,
    hover: Option<(u64, Instant)>,
    addon_install: Option<String>,
    session: Option<SessionHandle>,
    session_revision: Option<u64>,
    input_events: Vec<fluxa_input::Event>,
    field_text: Option<fluxa_ui::PendingField>,
    ime: controls::ime::ImeSession,
    notified_field: u64,
    modifiers: fluxa_input::Modifiers,
    mouse_position: Option<Pos2>,
    cursor: fluxa_ui::gfx::CursorIcon,
    copied: Option<String>,
    wants_keyboard: bool,
    access: AccessFrame,
    redraw_at: Option<Instant>,
    wake_cause: &'static str,
    last_frame: Instant,
    last_artwork_poll: Instant,
    busy_until: Instant,
    focus_hint: Option<(Route, u64, bool)>,
    auto_focus: Option<u64>,
    built_route: Option<Route>,
    left_focus: Vec<(Route, u64, Option<fluxa_skin::ResolvedAction>)>,
    pressed_tab: Option<(String, String)>,
    detail_origin: Route,
    search_returns: Vec<SearchReturn>,
    restore_search: Option<SearchReturn>,
    menu_return: Option<u64>,
    player: Option<playback::player::PlayerSession>,
    shuffle: Option<playback::player::Shuffle>,
    autoplayed: u32,
    video: Option<Box<dyn VideoBackend>>,
    fullscreen_toggle: bool,
    quit_requested: bool,
    gpu_failure: Option<String>,
    minimize_requested: bool,
    quit_when_idle: bool,
    storage_polled: Option<Instant>,
    shortcut_recording: Option<String>,
    pad_prefix: Option<web_time::Instant>,
    collections: screens::collections::State,
    ambient: screens::ambient::State,
    watch: screens::watch_together::State,
    watch_view: Option<fluxa_ui::WatchTogetherModel>,
    watch_panel: bool,
    window_fullscreen: bool,
    fullscreen_unavailable: bool,
    pip: bool,
    external_display: bool,
    stream_badges: menus::stream_badges::State,
    applied_app_icon: Option<String>,
    updates: system::updates::State,
    crash: system::crash::State,
    speedtest: system::speedtest::State,
    subtitle_fonts: system::subtitle_fonts::State,
    sent_style: playback::player::SentStyle,
    usenet: screens::usenet::State,
    open_url: Option<String>,
    external_play: Option<String>,
    cast_scan: playback::cast::Cast,
    cast_next: Option<playback::cast::Device>,
    picked_source: Option<Box<playback::player::PlayerSession>>,
    source_files: Option<menus::stream_menu::FilesPending>,
    cast_pending: Option<(
        std::sync::mpsc::Receiver<Result<String, String>>,
        playback::cast::Device,
        String,
    )>,
    profiles: Option<fluxa_ui::ProfilesModel>,
    welcome: Option<fluxa_ui::WelcomeModel>,
    welcome_flow: Option<screens::welcome::Flow>,
    account_auth: Option<screens::accounts::AccountAuth>,
    mdblist_lists: screens::accounts::MdblistLists,
    tracker_profiles: screens::accounts::TrackerProfiles,
    pack_job: Option<screens::profiles::PackJob>,
    catalog_job: Option<std::sync::mpsc::Receiver<Result<serde_json::Value, String>>>,
    pin_job: Option<screens::profiles::PinJob>,
    pin_change_job: Option<screens::profiles::PinChangeJob>,
    edit_pin: Option<(String, String)>,
    picker_background: Option<String>,
    image_picker: Option<ImagePicker>,
    folder_picker: Option<ImagePicker>,
    pre_present: Option<PrePresent>,
    trailers: playback::trailer::Trailers,
    guide: fluxa_ui::GuideModel,
    guide_state: screens::guide::GuideState,
    poster_data: images::poster_data::PosterData,
    episode_details: screens::episode_details::EpisodeDetails,
    card_logos: images::card_logos::CardLogos,
}

fn current_presence(state: &RendererState) -> system::presence::Presence {
    if !state.settings.bool_value("discordRichPresenceEnabled") {
        return system::presence::Presence::Off;
    }
    if let Some(player) = state.player.as_ref() {
        let mut presence = player.presence();
        let party = state
            .watch_view
            .as_ref()
            .filter(|view| view.room_code.is_some() && view.members.len() > 1)
            .map(|view| (view.members.len() as i32, 6));
        if let system::presence::Presence::Playing { party: slot, .. } = &mut presence {
            *slot = party;
        }
        return presence;
    }
    if state.route == Route::Detail && !state.detail.title.is_empty() {
        return system::presence::Presence::Viewing {
            title: state.detail.title.clone(),
            poster: state
                .detail
                .poster_url
                .clone()
                .filter(|url| url.starts_with("http")),
        };
    }
    let label = match state.route {
        Route::Library => "Browsing the library",
        Route::Discover => "Discovering",
        Route::Calendar => "Checking the calendar",
        Route::Live => "Watching live TV",
        Route::Settings => "In settings",
        _ => "Browsing",
    };
    system::presence::Presence::Browsing(label.to_owned())
}

impl RendererState {
    pub(crate) fn player_full(&self) -> bool {
        self.player.as_ref().is_some_and(|player| !player.minimized)
    }

    fn mirrored(&self) -> bool {
        !self.player_full() && fluxa_core::text_direction::is_rtl_language(&self.home.language)
    }

    fn mirror_x(&self, x: f32) -> f32 {
        if self.mirrored() {
            logical_viewport(self).width - x
        } else {
            x
        }
    }

    fn mirror_position(&self, position: Pos2) -> Pos2 {
        Pos2::new(self.mirror_x(position.x), position.y)
    }

    fn scale(&self) -> f32 {
        if let Some(canvas) = skins::canvas(self.home.form_factor) {
            return self.size[0] as f32 / canvas;
        }
        if self.home.form_factor == fluxa_ui::UiFormFactorJson::Tv {
            return self.size[0] as f32 / 1920.0 * fluxa_ui::metric("tv-zoom");
        }
        let fit = if self.home.form_factor == fluxa_ui::UiFormFactorJson::Desktop {
            let width = self.size[0] as f32 / self.density;
            let height = self.size[1] as f32 / self.density;
            (width / 1920.0).min(height / 1080.0).clamp(1.0, 2.0)
        } else {
            1.0
        };
        self.density * fit
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerPhase {
    Down,
    Move,
    Up,
}

#[derive(Clone, Copy, Debug)]
pub enum MouseButton {
    Primary,
    Secondary,
    Middle,
}

#[derive(Clone, Copy, Debug)]
pub enum KeyInput {
    Key(Key),
    Gamepad(GamepadButton),
    Backspace,
}

#[derive(Clone)]
pub struct FluxaHost(SharedRenderer);

pub fn app_icon_svg(id: &str) -> String {
    fluxa_core::app_icon::app_icon_svg(fluxa_core::app_icon::resolve_app_icon(Some(id)))
}

pub fn app_icon_rgba(id: &str, size: u32) -> Option<image::RgbaImage> {
    fluxa_renderer::svg_icons::rasterize_svg(app_icon_svg(id).as_bytes(), size).ok()
}

#[cfg(not(target_arch = "wasm32"))]
pub use fluxa_effects::{
    complete_challenge, next_challenge_request, set_challenge_solver_available,
};

pub use system::launch_sound::LAUNCH_SOUND;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub use system::launch_sound::take_launch_sound;

pub fn take_haptic() -> u8 {
    fluxa_ui::take_haptic()
}

pub fn set_network_metered(metered: bool) {
    fluxa_effects::set_network_metered(metered);
}

pub fn set_reduce_motion(reduced: bool) {
    fluxa_ui::set_reduce_motion(reduced);
}

impl FluxaHost {
    pub fn new(density: f32, artwork_cache_dir: Option<PathBuf>) -> Self {
        let density = if density.is_finite() && density > 0.0 {
            density
        } else {
            1.0
        };
        Self(Arc::new(Mutex::new(RendererState {
            generation: 0,
            size: [1, 1],
            density,
            artwork_cache_dir,
            safe_bottom: 0.0,
            keyboard_inset: 0.0,
            font_scale: 1.0,
            safe_top: 0.0,
            pending_resize: None,
            gpu: None,
            ui: UiTree::default(),
            rendered_layout: None,
            last_actions: Vec::new(),
            pending_native_actions: Vec::new(),
            interrupted_checked: false,
            thumbnails_pruned: 0,
            backdrop_prefetch: None,
            keyboard_focus_visible: false,
            ime_engaged: None,
            expanded_seen: None,
            load_more_requested_counts: HashMap::new(),
            discover_background_skip: None,
            hero_due: None,
            search_due: None,
            hero_page: 0,
            heroes: screens::hero_badges::HeroBadges::default(),
            prefetched: None,
            touch_start: None,
            pointer_down_at: [0.0; 2],
            pointer_slid: false,
            player_tap: None,
            touch_last: None,
            touch_last_at: None,
            touch_tracker: fluxa_ui::VelocityTracker::default(),
            touch_epoch: Instant::now(),
            touch_anchor_ms: None,
            pointer_event_ms: None,
            touch_scrolled: false,
            pager_grabbed: false,
            mouse_pan: false,
            nav_drag: None,
            touch_down_at: None,
            hold: None,
            confirm_hold: None,
            grip_drag: false,
            field_touch: false,
            hold_opened: false,
            menu_closed_by_press: false,
            card_menu: None,
            search: None,
            detail_modal: false,
            detail_pending: None,
            hover_prefetched: None,
            flow_episodes: 0,
            active_scroll: None,
            scroll_motion: fluxa_ui::ScrollMotion::default(),
            wheel_lock: fluxa_ui::WheelLock::default(),
            wheel_at: Instant::now(),
            scroll_animation_at: Instant::now(),
            window_focused: true,
            focus_before_blur: false,
            focus_gained_at: None,
            home_refreshed_at: Instant::now(),
            route: Route::Home,
            scroll: ScrollStore::default(),
            scroll_regions: (Route::Home, Vec::new()),
            home_focus: Default::default(),
            home: HomeModel::default(),
            library: Default::default(),
            library_tab: LibraryTab::Watchlist,
            library_query: String::new(),
            library_sort: "recent".to_owned(),
            library_type: "all".to_owned(),
            library_list: false,
            library_downloads: false,
            library_download_group: None,
            discover: DiscoverModel::default(),
            folder: FolderModel::default(),
            folder_tab: 0,
            calendar: CalendarModel::default(),
            detail: DetailModel::default(),
            episode_stills: None,
            neighbour_backdrops: Default::default(),
            settings: SettingsModel::default(),
            core_snapshot: None,
            core_generations: None,
            projector: state::projection::Projector::new(),
            core_snapshot_revision: 0,
            last_snapshot_revision: None,
            stream_providers: true,
            media_servers_profile: None,
            notice: None,
            hover: None,
            addon_install: None,
            session: None,
            session_revision: None,
            input_events: Vec::new(),
            field_text: None,
            ime: controls::ime::ImeSession::default(),
            notified_field: 0,
            modifiers: fluxa_input::Modifiers::NONE,
            mouse_position: None,
            cursor: fluxa_ui::gfx::CursorIcon::Default,
            copied: None,
            wants_keyboard: false,
            access: AccessFrame::default(),
            redraw_at: Some(Instant::now()),
            wake_cause: "startup",
            last_frame: Instant::now(),
            last_artwork_poll: Instant::now(),
            busy_until: Instant::now(),
            focus_hint: None,
            auto_focus: None,
            built_route: None,
            left_focus: Vec::new(),
            pressed_tab: None,
            detail_origin: Route::Home,
            search_returns: Vec::new(),
            restore_search: None,
            menu_return: None,
            player: None,
            shuffle: None,
            autoplayed: 0,
            video: None,
            fullscreen_toggle: false,
            quit_requested: false,
            gpu_failure: None,
            minimize_requested: false,
            quit_when_idle: false,
            storage_polled: None,
            shortcut_recording: None,
            pad_prefix: None,
            collections: Default::default(),
            ambient: Default::default(),
            watch: Default::default(),
            watch_view: None,
            watch_panel: false,
            window_fullscreen: false,
            fullscreen_unavailable: false,
            pip: false,
            external_display: false,
            stream_badges: Default::default(),
            applied_app_icon: None,
            updates: Default::default(),
            crash: Default::default(),
            speedtest: Default::default(),
            subtitle_fonts: Default::default(),
            sent_style: Default::default(),
            usenet: Default::default(),
            open_url: None,
            external_play: None,
            cast_scan: Default::default(),
            cast_next: None,
            picked_source: None,
            source_files: None,
            cast_pending: None,
            profiles: None,
            welcome: None,
            welcome_flow: None,
            account_auth: None,
            mdblist_lists: Default::default(),
            tracker_profiles: Default::default(),
            pack_job: None,
            catalog_job: None,
            pin_job: None,
            pin_change_job: None,
            edit_pin: None,
            picker_background: None,
            image_picker: None,
            folder_picker: None,
            pre_present: None,
            trailers: playback::trailer::Trailers::default(),
            guide: Default::default(),
            guide_state: Default::default(),
            poster_data: images::poster_data::PosterData::default(),
            episode_details: screens::episode_details::EpisodeDetails::default(),
            card_logos: images::card_logos::CardLogos::default(),
        })))
    }

    fn with_state<T>(&self, f: impl FnOnce(&mut RendererState) -> T) -> Option<T> {
        self.peek(|state| {
            state.redraw_at = Some(Instant::now());
            f(state)
        })
    }

    fn peek<T>(&self, f: impl FnOnce(&mut RendererState) -> T) -> Option<T> {
        self.0.lock().ok().map(|mut state| f(&mut state))
    }

    pub fn invalidate(&self) {
        self.with_state(|_| ());
    }

    pub fn expose(&self) {
        self.with_state(|state| {
            if let Some(gpu) = state.gpu.as_mut() {
                gpu.forget_presented();
            }
        });
    }

    pub fn set_safe_bottom_inset(&self, inset_dp: f32) {
        self.with_state(|state| {
            state.safe_bottom = if inset_dp.is_finite() {
                inset_dp.max(0.0)
            } else {
                0.0
            };
        });
    }

    pub fn set_font_scale(&self, scale: f32) {
        self.with_state(|state| {
            state.font_scale = if scale.is_finite() {
                scale.clamp(0.85, 1.5)
            } else {
                1.0
            };
        });
    }

    pub fn set_keyboard_inset(&self, inset_dp: f32) {
        self.with_state(|state| {
            let before = state.keyboard_inset;
            state.keyboard_inset = if inset_dp.is_finite() {
                inset_dp.max(0.0)
            } else {
                0.0
            };
            if state.keyboard_inset > before {
                render::layout::reveal_field(state);
            }
        });
    }

    pub fn set_safe_top_inset(&self, inset_dp: f32) {
        self.with_state(|state| {
            state.safe_top = if inset_dp.is_finite() {
                inset_dp.max(0.0)
            } else {
                0.0
            };
        });
    }

    pub fn set_window_focused(&self, focused: bool) {
        self.with_state(|state| {
            if !focused && state.window_focused {
                state.focus_before_blur = state.keyboard_focus_visible;
            }
            if focused && !state.window_focused {
                state.keyboard_focus_visible |= state.focus_before_blur;
                state.focus_gained_at = Some(Instant::now());
            }
            state.window_focused = focused;
            if focused && state.home_refreshed_at.elapsed() >= HOME_REFRESH_FOCUS_MIN {
                state.home_refreshed_at = Instant::now() - HOME_REFRESH_INTERVAL;
            }
        });
    }

    pub fn set_form_factor(&self, form_factor: &str) {
        let form_factor = match render::preview::form_factor(form_factor).as_str() {
            "mobile" => UiFormFactorJson::Mobile,
            "tv" => UiFormFactorJson::Tv,
            "desktop" => UiFormFactorJson::Desktop,
            _ => return,
        };
        fluxa_artwork::look_for_faces(form_factor == UiFormFactorJson::Mobile);
        self.with_state(|state| {
            state.home.form_factor = form_factor;
            reset_ui(state);
        });
    }

    #[cfg(target_os = "linux")]
    pub fn update_libraries_as(&self, platform: &'static str) {
        self.with_state(|state| state.updates.swap = Some(platform));
    }

    pub fn set_platform(&self, platform: &str) {
        let Some(platform) =
            render::preview::platform().or_else(|| fluxa_ui::UiPlatform::parse(platform))
        else {
            return;
        };
        self.with_state(|state| {
            state.home.platform = platform;
            reset_ui(state);
        });
    }

    pub fn skip_launch(&self) {
        self.with_state(|_| fluxa_ui::skip_launch());
    }

    pub fn restyled(&self) {
        self.with_state(reset_ui);
    }

    pub fn set_home_state_json(&self, json: &str) {
        let Ok(home) = serde_json::from_str::<HomeModel>(json) else {
            host_log("ignored invalid home state JSON");
            return;
        };
        self.with_state(|state| {
            let platform = state.home.platform;
            state.home = home;
            state.home.platform = platform;
            state.scroll_sync_models();
            reset_ui(state);
        });
    }

    pub fn set_core_snapshot_json(&self, json: &str) {
        let Ok(snapshot) = serde_json::from_str::<Value>(json) else {
            host_log("ignored invalid shared Core snapshot JSON");
            return;
        };
        self.with_state(|state| {
            state.core_snapshot = Some(Snapshot::from_value(snapshot));
            state.core_snapshot_revision = state.core_snapshot_revision.wrapping_add(1);
            sync_home_from_core_snapshot(state);
            reset_ui(state);
        });
    }

    pub fn accessibility_tree(&self) -> Option<controls::semantics::AccessTree> {
        self.peek(|state| {
            if let Some(gpu) = state.gpu.as_mut().filter(|gpu| !gpu.collect_text) {
                gpu.collect_text = true;
                state.redraw_at = Some(Instant::now());
            }
            rebuild_current_ui(state);
            controls::semantics::tree(state)
        })
    }

    pub fn take_dom_images_json(&self) -> Option<String> {
        images::dom_images::take()
    }

    pub fn accessibility_json(&self) -> Option<String> {
        self.accessibility_tree()
            .and_then(|tree| serde_json::to_string(&tree).ok())
    }

    pub fn snapshot_json(&self) -> Option<String> {
        self.peek(|state| {
            state
                .core_snapshot
                .as_ref()
                .map(|snapshot| snapshot.to_value().to_string())
                .unwrap_or_else(|| "{}".to_owned())
        })
    }

    pub fn take_actions_json(&self) -> Option<String> {
        self.peek(|state| {
            route_actions_to_session(state);
            take_native_actions(state)
        })
    }

    pub fn start_session(&self, data_dir: PathBuf) -> Result<(), String> {
        load_user_theme(&data_dir);
        skins::load(&data_dir);
        playback::player::themes::keep_in(data_dir.join("theme-prints"));
        #[cfg(target_os = "android")]
        fluxa_mpv::set_scratch_dir(data_dir.clone());
        let storage = Storage::open(data_dir.clone())?;
        render::preview::seed_profiles(&storage);
        let session = SessionHandle::open(storage)?;
        screens::profiles::load_profile(&session, false)?;
        let pick = screens::profiles::should_pick_on_start(session.storage());
        let greet = screens::welcome::required(session.storage());
        let background = screens::profiles::picker_settings(session.storage()).background_url;
        self.with_state(|state| {
            system::updates::start(state, &data_dir);
            system::crash::start(state, &data_dir);
            system::subtitle_fonts::start(state, &data_dir);
            render::preview::start(state);
            state.session = Some(session);
            state.picker_background = background;
            if greet {
                screens::welcome::open(state);
            } else if pick {
                screens::profiles::open(state);
            }
        });
        Ok(())
    }

    pub fn media_command(&self, command: &str, value: f64) {
        self.with_state(|state| {
            state
                .pending_native_actions
                .push(NativeAction::MediaCommand {
                    command: command.to_owned(),
                    value,
                })
        });
    }

    pub fn push_action_json(&self, json: &str) -> Result<(), String> {
        let action: NativeAction = serde_json::from_str(json).map_err(|error| error.to_string())?;
        self.with_state(|state| state.pending_native_actions.push(action));
        Ok(())
    }

    pub fn set_image_picker(&self, picker: ImagePicker) {
        self.peek(|state| state.image_picker = Some(picker));
    }

    pub fn set_folder_picker(&self, picker: ImagePicker) {
        self.peek(|state| state.folder_picker = Some(picker));
    }

    pub fn set_pre_present(&self, hook: PrePresent) {
        self.peek(|state| state.pre_present = Some(hook));
    }

    pub fn add_font(&self, data: Vec<u8>) {
        render::gpu::keep_font(data.clone());
        self.with_state(|state| {
            if let Some(gpu) = state.gpu.as_mut() {
                gpu.add_font(data);
            }
        });
    }

    pub fn set_video_backend(&self, backend: Box<dyn VideoBackend>) {
        self.with_state(|state| state.video = Some(backend));
    }

    pub fn close_video(&self) {
        let video = self.with_state(|state| state.video.take());
        drop(video);
    }

    pub fn wants_landscape(&self) -> bool {
        self.peek(|state| {
            state
                .player
                .as_ref()
                .is_some_and(playback::player::PlayerSession::wants_landscape)
        })
        .unwrap_or(false)
    }

    pub fn is_playing(&self) -> bool {
        self.peek(|state| state.player.is_some()).unwrap_or(false)
    }

    /// Whether the player covers the page, unlike the mini player.
    pub fn player_fills_window(&self) -> bool {
        self.peek(|state| state.player_full()).unwrap_or(false)
    }

    pub fn moving_picture(&self) -> bool {
        self.peek(|state| {
            state.player.as_ref().is_some_and(|player| !player.status.paused) || state.ambient.visible()
        })
        .unwrap_or(false)
    }

    pub fn keep_awake(&self) -> bool {
        self.peek(|state| state.player.is_some() || state.ambient.visible())
            .unwrap_or(false)
    }

    pub fn pip_state(&self) -> i32 {
        self.peek(|state| {
            let enabled = state
                .settings
                .value("pictureInPicture")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            match state.player.as_ref() {
                Some(player) if enabled && !state.external_display && player.can_pip() => 1 + player.status.paused as i32,
                _ => 0,
            }
        })
        .unwrap_or(0)
    }

    pub fn set_pip(&self, on: bool) {
        self.peek(|state| state.pip = on);
    }

    pub fn set_external_display(&self, on: bool) {
        self.peek(|state| state.external_display = on);
    }

    pub fn set_window_fullscreen(&self, on: bool) {
        self.peek(|state| state.window_fullscreen = on);
    }

    pub fn player_open(&self) -> bool {
        self.peek(|state| state.player.is_some()).unwrap_or(false)
    }

    pub fn set_fullscreen_available(&self, on: bool) {
        self.peek(|state| state.fullscreen_unavailable = !on);
    }

    pub fn take_fullscreen_toggle(&self) -> bool {
        self.peek(|state| std::mem::take(&mut state.fullscreen_toggle))
            .unwrap_or(false)
    }

    pub fn take_external_play(&self) -> Option<String> {
        self.peek(|state| state.external_play.take()).flatten()
    }

    pub fn external_finished(&self, position: f64, duration: f64) {
        self.with_state(|state| playback::player::external_finished(state, position, duration));
    }

    pub fn external_failed(&self) {
        self.with_state(|state| {
            state::sync::show_notice(state, "toast.external_player_not_found")
        });
    }

    pub fn take_open_url(&self) -> Option<String> {
        self.peek(|state| state.open_url.take()).flatten()
    }

    pub fn open_url_failed(&self) {
        self.with_state(|state| state::sync::show_notice(state, "toast.open_url_failed"));
    }

    pub fn launcher_feed_json(&self) -> Option<String> {
        self.peek(|state| {
            let snapshot = match state.session.as_ref() {
                Some(session) => session.snapshot(),
                None => state.core_snapshot.clone()?,
            };
            Some(screens::launcher::feed(&snapshot).to_string())
        })
        .flatten()
    }

    pub fn take_gpu_failure(&self) -> Option<String> {
        self.peek(|state| state.gpu_failure.take()).flatten()
    }

    pub fn take_exit_request(&self) -> bool {
        self.peek(|state| {
            std::mem::take(&mut state.updates.exit_requested)
                | std::mem::take(&mut state.quit_requested)
                | (state.quit_when_idle && !system::downloads::active(state))
        })
        .unwrap_or(false)
    }

    pub fn request_close(&self) -> bool {
        self.with_state(system::downloads::request_close)
            .unwrap_or(true)
    }

    pub fn take_minimize_request(&self) -> bool {
        self.peek(|state| std::mem::take(&mut state.minimize_requested))
            .unwrap_or(false)
    }

    pub fn window_restored(&self) {
        self.peek(|state| state.quit_when_idle = false);
    }

    pub fn waiting_to_exit(&self) -> bool {
        self.peek(|state| state.quit_when_idle).unwrap_or(false)
    }

    pub fn crash_reports_enabled(&self) -> bool {
        self.peek(|state| {
            state
                .settings
                .values
                .get("crashReports")
                .and_then(Value::as_bool)
                .unwrap_or(true)
        })
        .unwrap_or(true)
    }

    pub fn take_install_apk(&self) -> Option<String> {
        self.peek(|state| state.updates.install_apk.take())
            .flatten()
    }

    pub fn take_app_icon(&self) -> Option<String> {
        self.peek(|state| {
            let icon = fluxa_core::app_icon::resolve_app_icon(state.settings.app_icon());
            if state.applied_app_icon.as_deref() == Some(icon.id.as_str()) {
                return None;
            }
            state.applied_app_icon = Some(icon.id.clone());
            Some(icon.id.clone())
        })
        .flatten()
    }
}

fn current_year_month() -> (i32, u32) {
    let today = jiff::ZonedDateTime::now();
    (today.year().into(), today.month().unsigned_abs().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_icon_setting_lists_every_icon() {
        let row = (0..)
            .map_while(fluxa_ui::settings_row_by_index)
            .find(|row| row.key == fluxa_ui::APP_ICON_KEY)
            .unwrap();
        let ids: Vec<_> = fluxa_core::app_icon::app_icons()
            .iter()
            .map(|icon| icon.id.as_str())
            .collect();
        assert_eq!(row.choices(), ids.as_slice());
    }

    #[test]
    fn the_screensaver_starts_off_on_phones_only() {
        let enabled = |form| {
            let mut settings = fluxa_ui::SettingsModel::default();
            settings.apply_form_defaults(form);
            settings.bool_value("ambientModeEnabled")
        };
        assert!(!enabled(fluxa_ui::UiFormFactorJson::Mobile));
        assert!(enabled(fluxa_ui::UiFormFactorJson::Tv));
        assert!(enabled(fluxa_ui::UiFormFactorJson::Desktop));
    }

    /// Android installs the default icon and closes the app when another one replaces it.
    #[test]
    fn a_fresh_install_keeps_the_default_app_icon() {
        assert_eq!(
            fluxa_ui::SettingsModel::default().app_icon(),
            Some(fluxa_core::app_icon::default_app_icon().id.as_str())
        );
    }

    #[test]
    fn opening_detail_navigates_then_loads_in_the_chosen_language() {
        let profile = json!({"id": "p1"});
        let commands = session_commands(
            &NativeAction::Detail {
                id: "tt1".to_owned(),
                item_type: "movie".to_owned(),
                preview: Value::Null,
            },
            &profile,
            &json!({"language": "tr"}),
        )
        .unwrap();
        assert_eq!(commands[0]["route"], "detail");
        assert_eq!(commands[1]["type"], "detailLoadRequested");
        assert_eq!(commands[1]["language"], "tr");
        assert_eq!(commands[2]["type"], "detailSecondaryRequested");
    }

    #[test]
    fn profile_button_opens_settings() {
        let commands = session_commands(
            &NativeAction::Navigate {
                destination: Route::Settings,
            },
            &Value::Null,
            &Value::Null,
        )
        .unwrap();
        assert_eq!(commands[0]["route"], "settings");
    }

    #[test]
    fn settings_section_stays_with_the_platform() {
        assert!(
            session_commands(
                &NativeAction::SettingsSection { index: 2 },
                &Value::Null,
                &Value::Null
            )
            .is_none()
        );
    }

    #[test]
    fn detail_play_requests_direct_playback_with_the_full_item() {
        let item = json!({"id": "tt1", "type": "movie", "lastVideoId": "tt1:1:2"});
        let commands = session_commands(
            &NativeAction::StartPlayback { item: item.clone() },
            &Value::Null,
            &json!({"language": "tr"}),
        )
        .unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0]["type"], "directPlaybackRequested");
        assert_eq!(commands[0]["meta"], item);
        assert_eq!(commands[0]["language"], "tr");
    }

    #[test]
    fn legacy_import_runs_once_and_keeps_packs_loadable() {
        let dir = std::env::temp_dir().join(format!("fluxa-legacy-{}", std::process::id()));
        let legacy = json!({
            "profiles": [{"id": "p1", "name": "A", "localAddons": ["https://a/manifest.json"]}],
            "activeProfileId": "p1",
            "pickerSettings": {"avatarPacks": [{"id": "https://pack", "repositoryUrl": "r", "title": "t", "avatars": []}]},
        })
        .to_string();
        assert!(import_legacy(dir.clone(), &legacy).unwrap());
        assert!(!import_legacy(dir.clone(), &legacy).unwrap());
        let storage = fluxa_effects::Storage::open(dir.clone()).unwrap();
        assert_eq!(
            storage.read_json("legacy_addons_p1").unwrap(),
            Some(json!(["https://a/manifest.json"]))
        );
        assert_eq!(
            screens::profiles::picker_settings(&storage).avatar_packs[0].manifest_url,
            "https://pack"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn android_prefs_import_merges_credentials_and_addons() {
        let dir = std::env::temp_dir().join(format!("fluxa-prefs-{}", std::process::id()));
        let legacy = json!({
            "prefs": {
                "profiles_list": json!([{"id": "p1", "email": "a@b", "name": "A"}]).to_string(),
                "local_addons_p1": json!(["https://a/manifest.json"]).to_string(),
                "last_active_profile_id": "p1",
            },
            "credentials": {"p1": json!({"authKey": "k", "tmdbApiKey": null}).to_string()},
        })
        .to_string();
        assert!(import_legacy(dir.clone(), &legacy).unwrap());
        let storage = fluxa_effects::Storage::open(dir.clone()).unwrap();
        let profiles = storage.read_json("profiles").unwrap().unwrap();
        assert_eq!(profiles[0]["authKey"], "k");
        assert_eq!(
            storage.read_json("legacy_addons_p1").unwrap(),
            Some(json!(["https://a/manifest.json"]))
        );
        assert_eq!(
            storage.read_json("active_profile_id").unwrap(),
            Some(json!("p1"))
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn back_closes_player_instead_of_navigating() {
        let host = FluxaHost::new(1.0, None);
        host.with_state(|state| {
            state.player = Some(playback::player::PlayerSession::new(json!({})))
        });
        host.key_down(KeyInput::Key(Key::Back));
        assert!(!host.is_playing());
        host.with_state(|state| assert!(state.pending_native_actions.is_empty()));
    }

    #[test]
    fn minimized_player_keeps_playing_under_the_screen() {
        let host = FluxaHost::new(1.0, None);
        host.with_state(|state| {
            let mut session = playback::player::PlayerSession::new(json!({}));
            session.status.has_frame = true;
            state.player = Some(session);
            state.home.form_factor = fluxa_ui::UiFormFactorJson::Desktop;
            state.route = Route::Library;
            playback::player::minimize(state);
            assert!(state.player.is_some());
            assert_eq!(controls::input::active_route(state), Route::Library);
            playback::player::expand(state);
            assert_eq!(controls::input::active_route(state), Route::Player);
        });
    }

    fn released_on(host: &FluxaHost, path: &[f32], list_max: f32) -> Vec<f32> {
        host.with_state(|state| {
            state.player = Some(playback::player::PlayerSession::new(json!({})));
            state.scroll_regions = (
                Route::Player,
                vec![fluxa_ui::ScrollRegion {
                    id: fluxa_ui::ScrollId::Pane(0),
                    axis: fluxa_ui::ScrollAxis::Vertical,
                    rect: fluxa_ui::gfx::Rect::from_min_max(Pos2::ZERO, Pos2::new(400.0, 800.0)),
                    max: list_max,
                    lead: 0.0,
                }],
            );
        });
        host.pointer(PointerPhase::Down, 200.0, path[0]);
        for y in &path[1..] {
            host.pointer(PointerPhase::Move, 200.0, *y);
        }
        host.pointer(PointerPhase::Up, 200.0, path[path.len() - 1]);
        host.with_state(|state| {
            state
                .input_events
                .iter()
                .filter_map(|event| match event {
                    fluxa_input::Event::PointerButton { pos, pressed: false, .. } => Some(pos.y),
                    _ => None,
                })
                .collect()
        })
        .unwrap()
    }

    #[test]
    fn dragging_the_source_list_never_picks_a_source() {
        for list_max in [500.0, 0.0] {
            let host = FluxaHost::new(1.0, None);
            assert_eq!(released_on(&host, &[400.0, 380.0, 340.0], list_max), [-1.0]);
            let host = FluxaHost::new(1.0, None);
            assert_eq!(released_on(&host, &[400.0, 380.0, 400.0], list_max), [-1.0]);
        }
    }

    #[test]
    fn a_slightly_shaky_tap_still_picks_a_source() {
        let host = FluxaHost::new(1.0, None);
        assert_eq!(released_on(&host, &[400.0, 404.0], 500.0), [404.0]);
    }

    #[test]
    fn the_click_that_closes_a_menu_does_not_open_it_again() {
        let host = FluxaHost::new(1.0, None);
        host.with_state(|state| {
            let row = (0..)
                .map_while(fluxa_ui::settings_row_by_index)
                .find(|row| row.key == "preferredAudioLanguage")
                .unwrap();
            menus::card_menu::open_setting(state, row);
            state.input_events.clear();
        });
        let releases = |host: &FluxaHost| {
            host.with_state(|state| {
                std::mem::take(&mut state.input_events)
                    .into_iter()
                    .filter_map(|event| match event {
                        fluxa_input::Event::PointerButton { pos, pressed: false, .. } => Some(pos.y),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap()
        };
        host.mouse_button(MouseButton::Primary, true, 200.0, 400.0);
        host.mouse_button(MouseButton::Primary, false, 200.0, 400.0);
        host.with_state(|state| assert!(state.card_menu.is_none()));
        assert_eq!(releases(&host), [-1.0]);
        host.mouse_button(MouseButton::Primary, true, 200.0, 400.0);
        host.mouse_button(MouseButton::Primary, false, 200.0, 400.0);
        assert_eq!(releases(&host), [400.0]);
    }

    #[test]
    fn continue_watching_follows_the_stream_selection_setting() {
        let picks = |mode: &str| {
            let snapshot = Snapshot::from_value(json!({
                "profile": {"active": {"streamSourceSelectionMode": mode}},
            }));
            let mut player = playback::player::PlayerSession::new(
                json!({"id": "tt1", "type": "series"}),
            );
            player.pick_manually(Some(&snapshot));
            !player.wants_landscape()
        };
        assert!(picks("manual"));
        assert!(!picks("first"));
        assert!(!picks("regex"));
    }

    #[test]
    fn a_touch_the_system_takes_over_is_not_a_tap() {
        let host = FluxaHost::new(1.0, None);
        host.with_state(|state| state.player = Some(playback::player::PlayerSession::new(json!({}))));
        host.pointer(PointerPhase::Down, 200.0, 400.0);
        host.pointer_cancelled(200.0, 400.0);
        host.with_state(|state| {
            assert!(!state.input_events.iter().any(|event| matches!(
                event,
                fluxa_input::Event::PointerButton { pos, pressed: false, .. } if pos.y == 400.0
            )));
        });
    }
}
