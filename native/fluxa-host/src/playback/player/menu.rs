mod style;
use style::*;
pub(crate) use style::{
    hold_for_picker, resume_after_picker, set_subtitle_font, show_font_problem,
    use_new_subtitle_font,
};
pub(super) use style::{saved_style, tick_subtitle_lift};
mod tracks;
use tracks::*;
pub(super) use tracks::{language_key, remembered_audio, restore_tracks};
mod build;
use build::*;

use super::*;
use fluxa_ui::{PanelRow, PanelStep, PlayerPanel, localized};

const SPEEDS: [f64; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
const ASPECTS: [&str; 5] = ["-1", "16:9", "4:3", "21:9", "1:1"];
const SLEEP_MINUTES: [u32; 5] = [0, 15, 30, 45, 60];
const DELAY_STEP: f64 = 0.1;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Menu {
    Tracks,
    Speed,
    Episodes,
    Chapters,
    Settings,
    UpscalingModes,
    Style,
    Sync,
    SyncCues,
}

const ADDON_PREFIX: &str = "addon:";

enum Item {
    None,
    Audio(String),
    Subtitle(Option<String>),
    Speed(f64),
    Episode(String),
    Seek(f64),
    Aspect,
    AudioDelay(f64),
    ExternalAudio,
    SubtitleDelay(f64),
    Sleep,
    Upscaling,
    UpscalingMode,
    UpscalingPreset(&'static str),
    Fit,
    Stats,
    OpenStyle,
    Style(&'static str),
    StyleStep(&'static str, i32),
    StyleSet(&'static str, &'static str),
    OpenSync,
    Sync(subtitle_sync::Kind),
    SyncReset,
    SyncBack,
    SyncMatches,
    SyncCue(usize),
    Language(bool, String),
    LanguageBack,
    StyleBack,
    StyleReset,
    Font(&'static str),
    FontAdd,
    FontRemove(&'static str),
    CloseMenu,
}

fn row(label: String, value: Option<String>, selected: bool, item: Item) -> (PanelRow, Item) {
    (
        PanelRow {
            label,
            value,
            selected,
            ..Default::default()
        },
        item,
    )
}

fn heading(label: String) -> (PanelRow, Item) {
    (
        PanelRow {
            label,
            heading: true,
            ..Default::default()
        },
        Item::None,
    )
}

fn section(label: String) -> (PanelRow, Item) {
    (
        PanelRow {
            label,
            group: true,
            ..Default::default()
        },
        Item::None,
    )
}

pub(super) fn back(player: &mut PlayerSession) -> bool {
    if player.track_lang.take().is_some() {
        return true;
    }
    let nested = matches!(player.panel, Some(Panel::Menu(Menu::Style | Menu::Sync)));
    if nested {
        player.panel = Some(Panel::Menu(Menu::Tracks));
    }
    nested
}

fn episodes(player: &PlayerSession) -> &[Value] {
    // A resumed card learns its episodes a moment later, so an empty list is not kept.
    if !super::logos::lists_episodes(&player.meta) {
        return &[];
    }
    player.episodes.get_or_init(|| {
        let videos = player.meta.get("videos").cloned().unwrap_or(Value::Null);
        match core_value("playerEpisodes", json!({"videos": videos})) {
            Some(Value::Array(videos)) => videos,
            _ => Vec::new(),
        }
    })
}

pub(super) fn offers_episodes(player: &PlayerSession) -> bool {
    !episodes(player).is_empty() || super::logos::expects_episodes(player)
}

fn episodes_message(player: &PlayerSession) -> Option<String> {
    episodes(player).is_empty().then(|| {
        let key = if player.episodes_failed {
            "player.episodes_failed"
        } else {
            "player.episodes_loading"
        };
        localized(key, &player.language)
    })
}

fn adjacent(player: &PlayerSession, offset: isize) -> Option<String> {
    let current = player.overlay.current_id()?;
    let list = episodes(player);
    let index = list
        .iter()
        .position(|video| video.get("id").and_then(Value::as_str) == Some(current))?;
    let target = list.get(index.checked_add_signed(offset)?)?;
    target.get("id").and_then(Value::as_str).map(str::to_owned)
}

pub(super) fn has_previous(player: &PlayerSession) -> bool {
    adjacent(player, -1).is_some()
}

fn items(player: &PlayerSession, menu: Menu) -> (String, Vec<(PanelRow, Item)>) {
    let (title, mut rows) = build_items(player, menu);
    if menu == Menu::Tracks {
        if splits(player, menu) {
            split_notes(player, &mut rows);
        } else {
            subtitle_chips(player, &mut rows);
        }
    }
    (title, rows)
}

fn splits(player: &PlayerSession, menu: Menu) -> bool {
    menu == Menu::Tracks && player.compact && player.track_lang.is_none()
}

pub(super) fn model(player: &PlayerSession, menu: Menu) -> PlayerPanel {
    let (title, rows) = items(player, menu);
    PlayerPanel {
        title,
        message: match menu {
            Menu::Style => style_message(player),
            Menu::Episodes => episodes_message(player),
            _ => None,
        },
        rows: rows.into_iter().map(|(row, _)| row).collect(),
        list: true,
        tuning: menu == Menu::Style,
        split: splits(player, menu),
        chips: player.compact && menu == Menu::Speed,
        look: (menu == Menu::Style)
            .then(|| style_sample(player))
            .flatten(),
    }
}

pub(super) fn page(state: &RendererState) -> Option<(Option<Menu>, Option<(bool, String)>)> {
    state.player.as_ref().map(|player| {
        let menu = match player.panel {
            Some(Panel::Menu(menu)) => Some(menu),
            _ => None,
        };
        (menu, player.track_lang.clone())
    })
}

pub(super) fn open(state: &mut RendererState, menu: Menu) {
    state.scroll_reset_panes(Route::Player);
    if matches!(menu, Menu::Tracks)
        && let Some(video) = state.video.as_mut()
        && let Some(player) = state.player.as_mut()
    {
        player.tracks = video.tracks();
    }
    let style = saved_style(&state.settings);
    if let Some(player) = state.player.as_mut() {
        player.style = style;
        player.font_problem = None;
        player.track_lang = None;
        let toggled = matches!(player.panel, Some(Panel::Menu(open)) if open == menu);
        player.panel = (!toggled).then_some(Panel::Menu(menu));
        if menu == Menu::Episodes
            && !toggled
            && let Some(session) = state.session.as_ref()
        {
            super::logos::retry_episodes(player, session, &session.snapshot());
        }
        player.touch();
    }
}

pub(super) fn activate_row(state: &mut RendererState, menu: Menu, index: usize) {
    let Some(player) = state.player.as_mut() else {
        return;
    };
    let Some((_, item)) = items(player, menu).1.into_iter().nth(index) else {
        return;
    };
    player.touch();
    player.font_problem = None;
    match item {
        Item::None => {}
        Item::Language(subtitles, name) => player.track_lang = Some((subtitles, name)),
        Item::LanguageBack => player.track_lang = None,
        Item::CloseMenu => player.panel = None,
        Item::StyleBack => player.panel = Some(Panel::Menu(Menu::Tracks)),
        Item::Audio(id) => select(
            state,
            TrackSelection {
                audio: Some(id),
                ..Default::default()
            },
        ),
        Item::Subtitle(Some(id)) if id.starts_with(ADDON_PREFIX) => {
            let index = id[ADDON_PREFIX.len()..].parse().unwrap_or(usize::MAX);
            if let (Some(video), Some(player)) = (state.video.as_mut(), state.player.as_mut()) {
                super::overlay::load_addon_subtitle(player, video.as_mut(), index, true);
                player.tracks = video.tracks();
            }
        }
        Item::Subtitle(Some(id)) => select(
            state,
            TrackSelection {
                subtitle: Some(id),
                ..Default::default()
            },
        ),
        Item::Subtitle(None) => select(
            state,
            TrackSelection {
                subtitles_off: true,
                ..Default::default()
            },
        ),
        Item::Speed(speed) => {
            player.speed = speed;
            player.panel = None;
            command(state, VideoCommand::SetSpeed(speed));
        }
        Item::Episode(id) => start_episode(state, &id),
        Item::Seek(time) => {
            player.panel = None;
            command(state, VideoCommand::SeekTo(time));
        }
        Item::Aspect => {
            player.aspect = (player.aspect + 1) % ASPECTS.len();
            let value = ASPECTS[player.aspect];
            mpv(state, "video-aspect-override", value);
        }
        Item::AudioDelay(step) => {
            player.audio_delay = ((player.audio_delay + step) * 10.0).round() / 10.0;
            let value = player.audio_delay.to_string();
            mpv(state, "audio-delay", &value);
        }
        Item::SubtitleDelay(step) => subtitle_sync::nudge(state, step),
        Item::OpenStyle => player.panel = Some(Panel::Menu(Menu::Style)),
        Item::OpenSync => {
            if !player.sync.busy() {
                player.sync.message = None;
            }
            player.sync.matches_open = false;
            player.panel = Some(Panel::Menu(Menu::Sync));
        }
        Item::ExternalAudio => external_audio::begin(state),
        Item::Sync(kind) => subtitle_sync::begin(state, kind),
        Item::SyncReset => subtitle_sync::reset(state),
        Item::SyncBack => player.panel = Some(Panel::Menu(Menu::Tracks)),
        Item::SyncMatches => player.sync.matches_open = !player.sync.matches_open,
        Item::SyncCue(index) => subtitle_sync::pick_cue(state, index),
        Item::Style(key) => flip_style(state, key),
        Item::StyleStep(key, direction) => shift_style(state, key, direction),
        Item::StyleSet(key, option) => put_style(state, vec![(key, json!(option))]),
        Item::StyleReset => reset_style(state),
        Item::Font(name) => set_subtitle_font(state, name),
        Item::FontAdd => crate::system::subtitle_fonts::add(state),
        Item::FontRemove(name) => crate::system::subtitle_fonts::remove(state, name),
        Item::Upscaling => super::toggle_upscaling(state),
        Item::UpscalingMode => player.panel = Some(Panel::Menu(Menu::UpscalingModes)),
        Item::UpscalingPreset(mode) => {
            player.panel = Some(Panel::Menu(Menu::Settings));
            super::set_upscaling(state, mode);
        }
        Item::Fit => super::step_fit(state, 1, true),
        Item::Stats => super::toggle_stats(state),
        Item::Sleep => {
            player.sleep = (player.sleep + 1) % SLEEP_MINUTES.len();
            player.sleep_at = (SLEEP_MINUTES[player.sleep] > 0).then(|| {
                Instant::now() + Duration::from_secs(u64::from(SLEEP_MINUTES[player.sleep]) * 60)
            });
        }
    }
}

pub(super) fn mpv(state: &mut RendererState, name: &str, value: &str) {
    command(
        state,
        VideoCommand::Mpv(vec!["set".to_owned(), name.to_owned(), value.to_owned()]),
    );
}

fn select(state: &mut RendererState, selection: TrackSelection) {
    let audio = selection.audio.is_some();
    command(state, VideoCommand::SelectTracks(selection));
    if let (Some(video), Some(player)) = (state.video.as_mut(), state.player.as_mut()) {
        player.tracks = video.tracks();
    }
    remember_tracks(state, audio);
}

fn start_episode(state: &mut RendererState, id: &str) {
    let Some(player) = state.player.as_ref() else {
        return;
    };
    let mut item = player.meta.clone();
    if let Some(fields) = item.as_object_mut() {
        fields
            .retain(|key, _| !key.starts_with("last") && key != "timeOffset" && key != "untracked");
        fields.insert("lastVideoId".to_owned(), json!(id));
    }
    close(state);
    state
        .pending_native_actions
        .push(NativeAction::StartPlayback { item });
}

pub(super) fn previous(state: &mut RendererState) {
    let Some(id) = state
        .player
        .as_ref()
        .and_then(|player| adjacent(player, -1))
    else {
        return;
    };
    start_episode(state, &id);
}

pub(super) fn tick_sleep(state: &mut RendererState) {
    let Some(player) = state.player.as_mut() else {
        return;
    };
    if player.sleep_at.is_some_and(|at| Instant::now() >= at) {
        player.sleep_at = None;
        player.sleep = 0;
        if !player.status.paused {
            command(state, VideoCommand::TogglePause);
        }
    }
}
