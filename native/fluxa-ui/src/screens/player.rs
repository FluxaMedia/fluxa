use crate::geometry::flex;
use crate::*;

mod overlay;
mod panel;
mod stats;

mod tokens;

pub use overlay::{ChapterSpan, NextEpisodeCard, SegmentSpan, SkipCard, SkipKind};
pub use panel::{PanelRow, PanelStep, PlayerPanel, SyncRole};
pub use stats::StatsSection;
pub use tokens::subtitle_lift;

mod panels;
mod sources;

use sources::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerToast {
    pub text: String,
    pub level: Option<f32>,
    pub opacity: f32,
    pub gauge: Option<ToastGauge>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ToastGauge {
    Brightness,
    Volume,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerLit {
    pub subtitles: bool,
    pub casting: bool,
    pub stats: bool,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct PlayerSpeaker {
    pub name: String,
    pub actor: Option<String>,
    pub photo: Option<String>,
    pub speaking: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PlayerModel {
    pub title: String,
    pub video: Option<TextureId>,
    pub video_hole: bool,
    pub passthrough: bool,
    pub external: bool,
    pub subtitle: Option<String>,
    pub watch_button: bool,
    pub locked: bool,
    pub watch: Option<WatchTogetherModel>,
    pub status: Option<(String, String)>,
    pub error: Option<String>,
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub muted: bool,
    pub volume: f64,
    pub volume_max: f64,
    pub lit: PlayerLit,
    pub open: Option<&'static str>,
    pub speed: f64,
    pub party: usize,
    pub boost: bool,
    pub stats: Vec<StatsSection>,
    pub stats_health: String,
    pub controls_visible: bool,
    pub bar_only: bool,
    pub overlay_mounted: bool,
    pub loading_mounted: bool,
    pub show_pause_info: bool,
    pub logo: Option<String>,
    pub episode_title: Option<String>,
    pub episode_image: Option<String>,
    pub season_episode: Option<(i64, i64)>,
    pub synopsis: Option<String>,
    pub description: Option<String>,
    pub people: Vec<DetailCastMember>,
    pub speakers: Vec<PlayerSpeaker>,
    pub chapters: Vec<(f64, String)>,
    pub buffered: f64,
    pub chapter_spans: Vec<ChapterSpan>,
    pub segment_spans: Vec<SegmentSpan>,
    pub mark_preview: Option<SegmentSpan>,
    pub skip: Option<SkipCard>,
    pub next_episode: Option<NextEpisodeCard>,
    pub thumbnail: Option<(f64, TextureId)>,
    pub filmstrip: Vec<(f64, TextureId, Vec2)>,
    pub filmstrip_step: f64,
    pub warnings: Vec<(String, String, String)>,
    pub warnings_elapsed: Option<f32>,
    pub language: String,
    pub upscaling: String,
    pub recommendations: Vec<HomeHero>,
    pub recommendation_index: usize,
    pub background: Option<String>,
    pub load_progress: Option<f32>,
    pub scrub: Option<f64>,
    pub seek_step: f64,
    pub sources: Option<std::sync::Arc<Vec<PlayerSource>>>,
    pub playing_badges: Vec<SourceBadge>,
    pub source_filter: Option<String>,
    pub source_chips_offset: f32,
    pub sources_loading: bool,
    pub sources_pending: Vec<String>,
    pub sources_hidden: Vec<(&'static str, usize)>,
    pub sources_hidden_shown: bool,
    pub sources_failed: Vec<String>,
    pub addon_order: Vec<String>,
    pub toast: Option<PlayerToast>,
    pub panel: Option<PlayerPanel>,
    pub dim: f32,
    pub options: PlayerOptions,
    pub has_next: bool,
    pub has_previous: bool,
    pub has_episodes: bool,
    pub can_change_source: bool,
    pub can_open_externally: bool,
    pub can_watch: bool,
    pub trailer: bool,
    pub minimized: bool,
    pub minimizable: bool,
    pub pip: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerOptions {
    pub title: bool,
    pub up_next: bool,
    pub audio_subtitles: bool,
    pub speed: bool,
    pub episodes: bool,
    pub next_episode: bool,
    pub settings: bool,
    pub volume: bool,
    pub fullscreen: bool,
    pub cast: bool,
    pub mark_segment: bool,
    pub segments: bool,
    pub chapters: bool,
    pub speakers: bool,
    pub gestures: bool,
    pub double_tap: bool,
    pub center_controls: bool,
}

impl Default for PlayerOptions {
    fn default() -> Self {
        Self {
            title: true,
            up_next: true,
            audio_subtitles: true,
            speed: true,
            episodes: true,
            next_episode: true,
            settings: true,
            volume: true,
            fullscreen: true,
            cast: true,
            mark_segment: true,
            segments: true,
            chapters: true,
            speakers: true,
            gestures: true,
            double_tap: true,
            center_controls: true,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct PlayerSource {
    pub addon: String,
    pub name: String,
    pub detail: String,
    pub badges: Vec<SourceBadge>,
    pub badges_top: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SourceBadge {
    pub label: String,
    pub fill: Option<Color32>,
    pub text: Option<Color32>,
    pub border: Option<Color32>,
    pub outline: bool,
    pub glass: bool,
    pub image: Option<String>,
    pub essential: bool,
}

pub const CONTENT_WARNING_SECONDS: f32 = 6.0;

impl PlayerModel {
    fn has_video(&self) -> bool {
        self.video.is_some() || self.passthrough
    }

    fn chapter_at(&self, time: f64) -> Option<&str> {
        self.chapters
            .iter()
            .rev()
            .find(|(start, _)| *start <= time)
            .map(|(_, title)| title.as_str())
            .filter(|title| !title.trim().is_empty())
    }

    pub fn addons(&self) -> Vec<&str> {
        let mut addons: Vec<&str> = Vec::new();
        for source in self.sources.iter().flat_map(|sources| sources.iter()) {
            if !addons.contains(&source.addon.as_str()) {
                addons.push(&source.addon);
            }
        }
        if self.sources_loading {
            for addon in &self.sources_pending {
                if !addons.contains(&addon.as_str()) {
                    addons.push(addon);
                }
            }
        }
        addons.sort_by_key(|addon| {
            self.addon_order
                .iter()
                .position(|listed| listed == addon)
                .unwrap_or(usize::MAX)
        });
        addons
    }

    fn visible_sources(&self) -> impl Iterator<Item = (usize, &PlayerSource)> {
        self.sources
            .iter()
            .flat_map(|sources| sources.iter())
            .enumerate()
            .filter(|(_, source)| {
                self.source_filter
                    .as_deref()
                    .is_none_or(|addon| addon == source.addon)
            })
    }
}

pub fn is_sources_modal(viewport: Viewport, player: &PlayerModel) -> bool {
    sources_modal(viewport)
        && player.recommendations.is_empty()
        && player.sources.is_some()
        && !player.has_video()
}

impl PlayerModel {
    pub fn overlay_shown(&self) -> bool {
        let tuning = self.panel.as_ref().is_some_and(|panel| panel.tuning);
        !self.pip
            && !tuning
            && (!self.has_video()
                || self.controls_visible
                || (self.paused && !self.pause_info_shown())
                || self.panel.is_some())
    }

    /// The pause screen takes the place of the controls, which would shine through it.
    fn pause_info_shown(&self) -> bool {
        self.show_pause_info && !self.pip && !self.external
    }
}

pub fn player_skinnable(player: &PlayerModel) -> bool {
    player.recommendations.is_empty() && !player.minimized
}

static SKIN_CUE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_skin_cue(on: bool) {
    SKIN_CUE.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn player_base(
    context: &crate::gfx::Context,
    viewport: Viewport,
    player: &PlayerModel,
) -> Vec<(u32, fluxa_scene::Node)> {
    use fluxa_scene::{Fill, Node, Picture, Primitive};
    let reveal = crate::theme::motion::arrival_over(
        context,
        Id::new("player-video-reveal"),
        player.has_video(),
        crate::vars::px("player-video-reveal-ms") / 1000.0,
        crate::theme::motion::Ease::Token,
    );
    let mut nodes = Vec::new();
    if !player.recommendations.is_empty() || (player.sources.is_some() && !player.has_video()) {
        return nodes;
    }
    let screen = crate::gfx::rect_at(Pos2::ZERO, Vec2::new(viewport.width, viewport.height));
    let clip = crate::skin::scene_rect(screen);
    let mut quad = |rect: Rect, radius: f32, color: Color32, texture: Option<TextureId>| {
        let slot = nodes.len() as u32;
        nodes.push((
            slot,
            Node {
                layer: -1_000 + slot as i32,
                clip,
                rounded: None,
                primitive: Primitive::Quad {
                    rect: crate::skin::scene_rect(rect),
                    radii: [radius; 4],
                    fill: Fill::Solid(crate::skin::rgba(color)),
                    border: None,
                    picture: texture.map(|texture| Picture {
                        texture: crate::skin::texture_key(texture),
                        uv: fluxa_scene::Rect::new(0.0, 0.0, 1.0, 1.0),
                    }),
                    backdrop: 0.0,
                },
            },
        ));
    };
    let watching = player.watch.as_ref().filter(|_| !player.passthrough);
    let (rect, side) = match watching {
        Some(_) => {
            let width = if viewport.form_factor == UiFormFactor::Tv {
                crate::vars::scaled("player-panel-wide", screen.width())
            } else {
                crate::vars::scaled("player-panel-narrow", screen.width())
            };
            let (left, right) = screen.split_left_right_at_x(screen.right() - width);
            crate::geometry::metrics::enter(viewport);
            quad(left, 0.0, crate::geometry::metrics::theme().surface, None);
            (
                left.shrink(crate::vars::px("player-watch-inset")),
                Some(right),
            )
        }
        None => (screen, None),
    };
    let letterbox = crate::vars::paint("player-letterbox");
    let radius = crate::vars::px("player-video-radius");
    let mut hole = None;
    match player.video {
        Some(texture) if player.video_hole || texture == crate::DOM_TRAILER => {
            quad(
                rect,
                if side.is_some() { radius } else { 0.0 },
                letterbox,
                None,
            );
            hole = Some(if side.is_some() { fit_16_9(rect) } else { rect });
        }
        Some(texture) if side.is_some() => {
            quad(rect, radius, letterbox, None);
            quad(fit_16_9(rect), 0.0, Color32::WHITE, Some(texture));
        }
        Some(texture) if player.passthrough => quad(rect, 0.0, Color32::WHITE, Some(texture)),
        Some(texture) => {
            quad(rect, 0.0, letterbox, None);
            quad(rect, 0.0, Color32::WHITE, Some(texture));
        }
        None => {}
    }
    drop(quad);
    if let Some(at) = hole {
        let slot = nodes.len() as u32;
        nodes.push((
            slot,
            Node {
                layer: -1_000 + slot as i32,
                clip,
                rounded: None,
                primitive: Primitive::Hole {
                    rect: crate::skin::scene_rect(at),
                    radius: 0.0,
                    plane: std::sync::Arc::new(fluxa_scene::Plane::video()),
                },
            },
        ));
    }
    if reveal < 1.0 && player.has_video() {
        let slot = nodes.len() as u32;
        nodes.push((
            slot,
            crate::skin::scene_quad(
                -1_000 + slot as i32,
                rect,
                screen,
                Fill::Solid(crate::skin::rgba(Color32::from_black_alpha(
                    ((1.0 - reveal) * 255.0) as u8,
                ))),
                None,
            ),
        ));
    }
    nodes
}

pub fn player_cue(
    viewport: Viewport,
    player: &PlayerModel,
    shaper: &crate::skin::SharedShaper,
) -> Vec<(u32, fluxa_scene::Node)> {
    use fluxa_scene::{Node, Primitive, Rgba};
    let Some(text) = player.subtitle.as_deref().filter(|text| !text.is_empty()) else {
        return Vec::new();
    };
    let lift = crate::vars::px(if player.controls_visible {
        "player-cue-lift"
    } else {
        "player-cue-lift-hidden"
    });
    let screen = crate::gfx::rect_at(Pos2::ZERO, Vec2::new(viewport.width, viewport.height));
    let size = crate::vars::px("control-text-xl");
    vec![(0, cue_node(shaper, text, screen, size, lift, -500))]
}

pub(crate) fn cue_node(
    shaper: &crate::skin::SharedShaper,
    text: &str,
    area: crate::gfx::Rect,
    size: f32,
    lift: f32,
    layer: i32,
) -> fluxa_scene::Node {
    use fluxa_scene::{Node, Primitive, Rgba};
    let shaped = shaper.lock().unwrap().shape(
        text,
        fluxa_text::Style {
            size,
            weight: 500.0,
            line_height: None,
            italic: false,
            tracking: 0.0,
            family: None,
            align: fluxa_text::Align::Center,
            lines: 0,
        },
        Some(area.width() * 0.8),
    );
    Node {
        layer,
        clip: crate::skin::scene_rect(area),
        rounded: None,
        primitive: Primitive::Text {
            origin: [
                area.center().x - shaped.width * 0.5,
                area.bottom() - lift - shaped.height,
            ],
            shaped,
            color: Rgba([255, 255, 255, 255]),
            scale: 1.0,
        },
    }
}

pub fn format_time(seconds: f64) -> String {
    let total = seconds.max(0.0).floor() as u64;
    let (hours, minutes, seconds) = (total / 3600, (total / 60) % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

pub fn torrent_status_lines(status: Option<&serde_json::Value>) -> (String, String) {
    let Some(status) = status else {
        return (
            "Resolving torrent metadata…".to_owned(),
            "Connecting to trackers and discovering peers".to_owned(),
        );
    };
    let text = |key: &str| status.get(key).and_then(serde_json::Value::as_str);
    let number = |key: &str| {
        status
            .get(key)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    if status.get("stat").and_then(serde_json::Value::as_i64) == Some(-1) {
        return (
            "Torrent stream reported an error".to_owned(),
            text("error")
                .filter(|error| !error.trim().is_empty())
                .unwrap_or("Still waiting for the selected torrent")
                .to_owned(),
        );
    }
    let phase = text("phase")
        .or_else(|| text("stat_string"))
        .unwrap_or("resolving_metadata");
    if phase == "initializing"
        && status.get("resolving").and_then(serde_json::Value::as_bool) == Some(false)
        && text("hash").is_none_or(str::is_empty)
    {
        return (
            "Torrent metadata has not resolved yet".to_owned(),
            "The selected source is still waiting for a metadata response".to_owned(),
        );
    }
    let peers = number("active_peers");
    let peer_total = number("total_peers");
    let percent = status
        .get("preload")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0)
        .round()
        .clamp(0.0, 100.0) as u64;
    let downloaded = number("loaded_size");
    let speed = status
        .get("download_speed")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0);
    let headline = match phase {
        "resolving_metadata" | "initializing" | "resolving" => "Fetching torrent metadata…",
        "connecting_peers" => "Discovering peers…",
        "buffering_startup" => "Downloading startup buffer…",
        "rebuffering" => "Refilling playback buffer…",
        "seeking" => "Preparing the requested playback position…",
        "streaming" => "Torrent buffer ready · starting video…",
        "stalled" => "Torrent transfer is paused",
        "error" => "Torrent stream reported an error",
        "status_unavailable" => "Checking torrent engine status…",
        _ if peers == 0 => "Discovering peers…",
        _ => "Downloading torrent data…",
    };
    if phase == "status_unavailable" {
        return (
            headline.to_owned(),
            text("error")
                .unwrap_or("No response from the torrent status endpoint")
                .to_owned(),
        );
    }
    let peers = if peer_total > 0 {
        format!("{peers}/{peer_total} peers")
    } else {
        format!("{peers} peers")
    };
    let mib = 1024.0 * 1024.0;
    let downloaded = if downloaded as f64 >= mib {
        format!("{:.1} MiB downloaded", downloaded as f64 / mib)
    } else {
        format!("{} KiB downloaded", downloaded / 1024)
    };
    let speed = if speed >= mib {
        format!("{:.1} MiB/s", speed / mib)
    } else if speed >= 1024.0 {
        format!("{:.0} KiB/s", speed / 1024.0)
    } else {
        format!("{speed:.0} B/s")
    };
    (
        headline.to_owned(),
        format!("{peers} · {percent}% buffer · {downloaded} · {speed}"),
    )
}

fn fit_16_9(area: Rect) -> Rect {
    let wide = area.width() / area.height().max(1.0) > 16.0 / 9.0;
    let size = if wide {
        Vec2::new(area.height() * 16.0 / 9.0, area.height())
    } else {
        Vec2::new(area.width(), area.width() * 9.0 / 16.0)
    };
    flex::anchored(area, Align2::CENTER_CENTER, size, 0.0)
}

pub fn player_data(player: &PlayerModel) -> serde_json::Value {
    player_data_for(player, false)
}

pub fn player_data_for(player: &PlayerModel, mobile: bool) -> serde_json::Value {
    let language = player.language.as_str();
    let t = |key: &str| localized(key, language);
    let episode = player
        .season_episode
        .map(|(season, number)| crate::episode_code(season.into(), number.into(), ""))
        .into_iter()
        .chain(player.episode_title.clone())
        .collect::<Vec<_>>()
        .join("  ·  ");
    let playing_at = if player.duration > 600.0 {
        player.position.floor()
    } else {
        player.position
    };
    let position = player.scrub.unwrap_or(playing_at);
    let quiet = player.muted || player.volume <= 0.0;
    let paced = player.speed > 0.0 && (player.speed - 1.0).abs() > 0.001;
    let button = |op: &str, on: bool| {
        let open = player.open == Some(op);
        let tone = match (open, on) {
            (true, _) => "open",
            (false, true) => "lit",
            _ => "",
        };
        serde_json::json!({"on": on || open, "tone": tone})
    };
    let heard = if player.muted { 0.0 } else { player.volume };
    let mut data = serde_json::json!({
        "cue": player.subtitle.clone().unwrap_or_default(),
        "cueSkin": SKIN_CUE.load(std::sync::atomic::Ordering::Relaxed),
        "title": player.title,
        "episode": episode,
        "visible": player.overlay_shown() && !player.bar_only && !player.locked,
        "barVisible": player.overlay_shown() && !player.locked,
        "buttonsOn": !player.bar_only,
        "mounted": !player.locked && (player.overlay_shown() || player.overlay_mounted),
        "hasVideo": player.has_video(),
        "trailer": player.trailer,
        "controlsOn": player.controls_visible,
        "cardClass": if player.controls_visible { "above-controls" } else { "above-edge" },
        "chapterMarks": if player.options.chapters {
            player
                .chapter_spans
                .iter()
                .skip(1)
                .map(|chapter| serde_json::json!({"start": chapter.start_fraction, "span": 0.0015}))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        },
        "segmentBands": if player.options.segments {
            player
                .segment_spans
                .iter()
                .map(|segment| serde_json::json!({
                    "start": segment.start_fraction,
                    "span": (segment.end_fraction - segment.start_fraction).max(0.0),
                    "tint": segment.kind.band(),
                }))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        },
        "panelOpen": player.panel.is_some(),
        "aside": if player.open.is_some() && player.panel.is_some() { "aside" } else { "" },
        "buttons": {
            "tracks": button("tracks", player.lit.subtitles),
            "speed": button("speed", paced),
            "episodes": button("episodes", false),
            "settings": button("settings", false),
            "cast": button("cast", player.lit.casting),
            "watch": button("watch", player.party > 0),
            "info": button("info", player.lit.stats),
            "mute": button("mute", quiet),
        },
        "speedLabel": if paced { format!("{}x", player.speed) } else { String::new() },
        "partyLabel": if player.party > 0 { player.party.to_string() } else { String::new() },
        "volumeLevel": heard,
        "volumeMax": player.volume_max,
        "volumeRatio": if player.volume_max > 0.0 { (heard / player.volume_max).clamp(0.0, 1.0) } else { 0.0 },
        "paused": player.paused,
        "minimizable": player.minimizable,
        "playIcon": if player.paused { "PlayFilled" } else { "PauseFilled" },
        "muted": player.muted,
        "muteIcon": if quiet { "VolumeMuted" } else { "Volume" },
        "position": position,
        "scrub": player.scrub,
        "duration": player.duration,
        "buffered": player.buffered,
        "played": if player.duration > 0.0 { (position / player.duration).clamp(0.0, 1.0) } else { 0.0 },
        "bufferedTo": if player.duration > 0.0 { ((player.position + player.buffered) / player.duration).clamp(0.0, 1.0) } else { 0.0 },
        "elapsed": format_time(position),
        "remaining": format_time((player.duration - position).max(0.0)),
        "hasPrevious": player.has_previous,
        "hasNext": player.has_next,
        "hasEpisodes": player.has_episodes && player.options.episodes,
        "audioSubtitles": player.options.audio_subtitles,
        "speed": player.options.speed,
        "settings": player.options.settings,
        "volume": player.options.volume,
        "volumeClass": if player.external { "volume-shown" } else { "desktop-only" },
        "external": player.external && player.has_video(),
        "externalLabel": t("player.playing_external"),
        "fullscreen": player.options.fullscreen,
        "cast": player.options.cast,
        "changeSource": player.can_change_source,
        "openExternally": player.can_open_externally,
        "openExternallyLabel": t("common.external_player"),
        "canWatch": player.can_watch,
        "info": !player.title.is_empty(),
        "panel": player.panel.as_ref().map(|panel| panel_data(panel, mobile, language)),
        "watch": player.watch.as_ref().map(crate::watch_data),
        "skip": player.skip.as_ref().filter(|_| !player.locked).map(|card| serde_json::json!({
            "label": t(card.kind.label_key()),
            "progress": card.progress,
        })),
        "next": player.next_episode.as_ref().map(|card| serde_json::json!({
            "label": t("player.next_label").replace("%s", &card.label),
            "title": if card.still_watching { t("player.still_watching") } else { card.title.clone() },
            "thumb": card.thumbnail,
            "play": match card.countdown {
                Some(seconds) => t("player.playing_in_seconds").replace("%s", &seconds.to_string()),
                None => t("player.play"),
            },
            "cancel": t("common.cancel"),
        })),
        "warnings": if player.warnings_elapsed.is_some() {
            player.warnings.iter().enumerate().map(|(index, (label, severity, level))| serde_json::json!({
                "label": label,
                "severity": format!(" · {severity}"),
                "level": level,
                "index": index,
            })).collect()
        } else {
            Vec::new()
        },
        "episodeTitle": player.episode_title,
        "pause": player.pause_info_shown(),
        "pauseLabel": t("player.youre_watching"),
        "chapter": player
            .chapter_at(player.position)
            .map(|title| format!("{}: {title}", t("player.chapter"))),
        "description": player.description,
        "people": player.people.iter().map(|person| serde_json::json!({
            "name": person.name,
            "role": person.role,
            "photo": person.photo,
        })).collect::<Vec<_>>(),
        "mentionedLabel": t("player.mentioned_in_scene"),
        "mentioned": player.speakers.iter().map(|one| serde_json::json!({
            "name": one.name,
            "role": one.actor,
            "photo": one.photo,
        })).collect::<Vec<_>>(),
        "speakersOn": player.options.speakers
            && !player.speakers.is_empty()
            && !player.show_pause_info
            && player.warnings_elapsed.is_none()
            && player.panel.is_none()
            && !player.pip,
        "speakersLabel": t("player.in_this_scene"),
        "speakers": player.speakers.iter().map(|speaker| serde_json::json!({
            "name": speaker.name,
            "actor": speaker.actor,
            "photo": speaker.photo,
            "tone": if speaker.speaking { "speaking" } else { "" },
        })).collect::<Vec<_>>(),
        "stats": stats::stats_data(player, mobile),
        "loading": !player.has_video(),
        "loadingMounted": !player.has_video() || player.loading_mounted,
        "background": player.background,
        "logo": player.logo,
        "hasLoadProgress": player.load_progress.is_some(),
        "loadProgress": player.load_progress.unwrap_or(0.0),
        "logoReveal": player.load_progress.unwrap_or(1.0),
        "status": player
            .status
            .as_ref()
            .map(|(headline, _)| headline.clone())
            .unwrap_or_else(|| t("player.status_starting_playback")),
        "error": player.error,
        "errorTitle": t("player.playback_error"),
        "buffering": player.has_video() && !player.pip && player.status.is_some(),
        "dim": player.dim > 0.0,
        "dimTint": format!("#000000{:02x}", (player.dim.clamp(0.0, 1.0) * 255.0) as u8),
        "labels": {
            "close": t("common.close"),
        },
    });
    extend(
        &mut data,
        serde_json::json!({
            "locked": player.locked && player.controls_visible,
            "lockLabel": t("player.lock"),
            "unlockLabel": t("player.unlock"),
            "centerControls": player.options.center_controls,
            "seekStep": format!("{}", player.seek_step),
            "speedText": t("player.speed_label").replace("%s", &format!("{}x", player.speed)),
            "tracksLabel": t("player.audio_and_subtitles"),
            "episodesLabel": t("player.episodes"),
            "nextLabel": t("a11y.next_episode"),
        }),
    );
    if player.panel.as_ref().is_some_and(|panel| panel.split) {
        extend(
            &mut data,
            serde_json::json!({"visible": false, "barVisible": false}),
        );
    }
    data
}

pub fn player_toast_data(player: &PlayerModel, mobile: bool) -> Option<(serde_json::Value, f32)> {
    let toast = player.toast.as_ref()?;
    let gauge = toast.gauge.zip(toast.level).filter(|_| mobile);
    let data = serde_json::json!({
        "text": toast.text,
        "gauge": gauge.is_some(),
        "left": matches!(gauge, Some((ToastGauge::Brightness, _))),
        "right": matches!(gauge, Some((ToastGauge::Volume, _))),
        "icon": match gauge {
            Some((ToastGauge::Brightness, _)) => "Sun",
            _ => "Volume",
        },
        "fill": format!("{:.1}vh", gauge.map_or(0.0, |(_, level)| level.clamp(0.0, 1.0)) * 34.0),
    });
    Some((data, toast.opacity))
}

pub fn sources_data(player: &PlayerModel) -> serde_json::Value {
    let language = player.language.as_str();
    let t = |key: &str| localized(key, language);
    let hex = |color: Option<Color32>| {
        color
            .map(|color| {
                let [r, g, b, a] = color.to_srgba_unmultiplied();
                format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
            })
            .unwrap_or_default()
    };
    let show_addon = player.source_filter.is_none();
    let rows: Vec<_> = player
        .visible_sources()
        .map(|(index, source)| {
            let badges: Vec<_> = source
                .badges
                .iter()
                .map(|badge| {
                    serde_json::json!({
                        "label": badge.label,
                        "style": if badge.glass { "glass-badge" } else { "" },
                        "fill": if badge.outline { String::new() } else { hex(badge.fill) },
                        "text": hex(badge.text),
                        "border": hex(badge.border.or(badge.outline.then_some(badge.fill).flatten())),
                    })
                })
                .collect();
            serde_json::json!({
                "node": (NODE_PLAYER_SOURCE_BASE + index as u64).to_string(),
                "name": source.name,
                "detail": source.detail,
                "addon": if show_addon { source.addon.clone() } else { String::new() },
                "badges": badges,
                "badgesTop": source.badges_top && !badges.is_empty(),
                "badgesBottom": !source.badges_top && !badges.is_empty(),
            })
        })
        .collect();
    let addons = player.addons();
    let filters: Vec<_> = std::iter::once((None, t("player.streams_all")))
        .filter(|_| !addons.is_empty())
        .chain(addons.iter().map(|addon| (Some(*addon), addon.to_string())))
        .enumerate()
        .map(|(index, (addon, label))| {
            serde_json::json!({
                "node": (NODE_PLAYER_SOURCE_FILTER_BASE + index as u64).to_string(),
                "label": label,
                "selected": player.source_filter.as_deref() == addon,
            })
        })
        .collect();
    let season = player.season_episode.map(|(season, episode)| {
        crate::numbered_episode(&player.language, season.into(), episode.into())
    });
    let waiting = player.sources_loading && !player.sources_pending.is_empty();
    let hidden_total: usize = player.sources_hidden.iter().map(|(_, count)| count).sum();
    let hidden_label = if hidden_total == 0 {
        String::new()
    } else if player.sources_hidden_shown {
        t("sources.hidden_hide")
    } else {
        let parts: Vec<String> = player
            .sources_hidden
            .iter()
            .map(|(group, count)| format!("{count} {}", t(&format!("sources.hidden_{group}"))))
            .collect();
        t("sources.hidden_show")
            .replacen("%s", &hidden_total.to_string(), 1)
            .replacen("%s", &parts.join(", "), 1)
    };
    let failed = if player.sources_failed.is_empty() {
        String::new()
    } else {
        t("sources.no_answer").replace("%s", &player.sources_failed.join(", "))
    };
    serde_json::json!({
        "title": player.title,
        "logo": player.logo,
        "hidden": hidden_label,
        "hiddenNode": NODE_PLAYER_SOURCES_HIDDEN.to_string(),
        "failed": failed,
        "backdrop": player.episode_image.as_deref().or(player.background.as_deref()),
        "season": season,
        "episode": player.episode_title,
        "overview": player.synopsis,
        "waiting": if waiting {
            t("player.streams_waiting").replace("%s", &player.sources_pending.join(", "))
        } else {
            String::new()
        },
        "empty": rows.is_empty() && !player.sources_loading,
        "emptyText": t("player.streams_empty"),
        "loading": player.sources_loading,
        "retryNode": NODE_PLAYER_SOURCES_RETRY.to_string(),
        "closeNode": NODE_PLAYER_CLOSE.to_string(),
        "filters": filters,
        "rows": rows,
    })
}

pub fn recommendations_data(player: &PlayerModel) -> serde_json::Value {
    let language = player.language.as_str();
    let count = player.recommendations.len();
    let index = player.recommendation_index.min(count.saturating_sub(1));
    let Some(hero) = player.recommendations.get(index) else {
        return serde_json::Value::Null;
    };
    let dots: Vec<_> = (0..count)
        .filter(|_| count > 1)
        .map(|dot| {
            serde_json::json!({
                "node": (NODE_PLAYER_RECOMMENDATION_BASE + dot as u64).to_string(),
                "active": dot == index,
            })
        })
        .collect();
    serde_json::json!({
        "video": player.video.is_some(),
        "backdrop": hero.background_url,
        "logo": hero.logo_url.as_deref().filter(|url| !url.trim().is_empty()),
        "title": hero.title,
        "eyebrow": hero.eyebrow,
        "description": hero.description,
        "dots": dots,
        "play": localized("common.play", language),
        "details": localized("hero.more_info", language),
        "playNode": NODE_PLAYER_RECOMMENDATION_PLAY.to_string(),
        "detailsNode": NODE_PLAYER_RECOMMENDATION_DETAILS.to_string(),
        "closeNode": NODE_PLAYER_RECOMMENDATIONS_CLOSE.to_string(),
    })
}

pub fn has_recommendations_view(player: &PlayerModel) -> bool {
    !player.recommendations.is_empty()
}

pub fn has_sources_view(player: &PlayerModel) -> bool {
    player.recommendations.is_empty() && player.sources.is_some() && !player.has_video()
}

fn color_hex(color: Color32) -> String {
    let [red, green, blue, alpha] = color.to_srgba_unmultiplied();
    format!("#{red:02x}{green:02x}{blue:02x}{alpha:02x}")
}

fn sync_data(panel: &PlayerPanel) -> serde_json::Value {
    let find = |role: SyncRole| {
        panel
            .rows
            .iter()
            .enumerate()
            .find(|(_, row)| row.sync == Some(role))
    };
    if find(SyncRole::Reading).is_none() {
        return serde_json::Value::Null;
    }
    let item = |role: SyncRole| {
        find(role).map(|(index, row)| {
            serde_json::json!({"index": index, "label": row.label, "detail": row.detail})
        })
    };
    let reading = find(SyncRole::Reading).map(|(_, row)| {
        let (number, suffix) = row
            .label
            .strip_suffix('s')
            .map_or((row.label.as_str(), ""), |number| (number, "s"));
        serde_json::json!({"number": number, "suffix": suffix, "status": row.value})
    });
    let rows = |role: SyncRole| -> Vec<_> {
        panel
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.sync == Some(role))
            .map(|(index, row)| {
                serde_json::json!({
                    "index": index,
                    "label": row.label,
                    "detail": row.detail,
                    "selected": row.selected,
                })
            })
            .collect()
    };
    serde_json::json!({
        "back": item(SyncRole::Back),
        "reset": item(SyncRole::Reset),
        "reading": reading,
        "minus": item(SyncRole::Minus),
        "plus": item(SyncRole::Plus),
        "auto": item(SyncRole::Auto),
        "methods": rows(SyncRole::Method),
        "choices": rows(SyncRole::Choice),
    })
}

fn extend(data: &mut serde_json::Value, more: serde_json::Value) {
    if let (Some(data), serde_json::Value::Object(more)) = (data.as_object_mut(), more) {
        data.extend(more);
    }
}

fn panel_data(panel: &PlayerPanel, mobile: bool, language: &str) -> serde_json::Value {
    let row_data = |index: usize, row: &PanelRow| {
        let kind = match row.step {
            Some(PanelStep::Value) => "value",
            Some(PanelStep::Swatches(_)) => "swatches",
            Some(PanelStep::Choices(_)) => "choices",
            _ => "plain",
        };
        let trail: Vec<_> = match row.step {
            Some(PanelStep::Swatches(count) | PanelStep::Choices(count)) => (1..=count)
                .filter_map(|offset| {
                    let part = panel.rows.get(index + offset)?;
                    Some(serde_json::json!({
                        "index": index + offset,
                        "label": part.label,
                        "color": part.value,
                        "selected": part.selected,
                    }))
                })
                .collect(),
            _ => Vec::new(),
        };
        let removable = panel
            .rows
            .get(index + 1)
            .is_some_and(|next| next.step == Some(PanelStep::Remove));
        let mut value = serde_json::Map::new();
        value.insert("trailing".into(), (!panel.split && row.selected).into());
        value.insert("marked".into(), (panel.split && row.selected).into());
        value.insert("unmarked".into(), (panel.split && !row.selected).into());
        value.insert("index".into(), index.into());
        value.insert("label".into(), row.label.clone().into());
        value.insert("value".into(), row.value.clone().into());
        value.insert("selected".into(), row.selected.into());
        value.insert("primary".into(), row.primary.into());
        value.insert("action".into(), true.into());
        value.insert("switch".into(), row.switch.is_some().into());
        value.insert("on".into(), row.switch.unwrap_or(false).into());
        value.insert(
            "detail".into(),
            row.detail.clone().or_else(|| row.subline.clone()).into(),
        );
        value.insert("thumb".into(), row.thumbnail.clone().into());
        value.insert("badge".into(), row.badge.clone().into());
        value.insert("icon".into(), row.icon.clone().into());
        value.insert("chevron".into(), row.chevron.into());
        value.insert("separated".into(), row.separated.into());
        value.insert("kind".into(), kind.into());
        value.insert("plain".into(), (kind == "plain" && !removable).into());
        value.insert("value_kind".into(), (kind == "value").into());
        value.insert("removable".into(), removable.into());
        value.insert("minus".into(), (index + 1).into());
        value.insert("plus".into(), (index + 2).into());
        value.insert("trail".into(), trail.into());
        value.insert("chips".into(), row.chips.clone().into());
        value.insert("swatches".into(), (kind == "swatches").into());
        value.insert("choices".into(), (kind == "choices").into());
        serde_json::Value::Object(value)
    };
    let mut back = None;
    let mut reset = None;
    let mut links = Vec::new();
    let mut columns: Vec<(Option<String>, Vec<serde_json::Value>)> = Vec::new();
    for (index, row) in panel.rows.iter().enumerate().take(PLAYER_PANEL_ROW_LIMIT) {
        if row.back {
            back = Some(index);
        } else if row.reset {
            reset = Some(serde_json::json!({"index": index, "label": row.label}));
        } else if row.heading || row.group {
            columns.push((Some(row.label.clone()), Vec::new()));
        } else if row.step.is_some_and(PanelStep::follows_lead) {
            continue;
        } else if panel.split && row.chevron {
            links.push(serde_json::json!({"index": index, "label": row.label, "value": row.value}));
        } else {
            if columns.is_empty() {
                columns.push((None, Vec::new()));
            }
            if let Some(column) = columns.last_mut() {
                column.1.push(row_data(index, row));
            }
        }
    }
    let tall = columns.iter().any(|(_, rows)| rows.len() > 9);
    let last = columns.len().saturating_sub(1);
    let columns: Vec<_> = columns
        .into_iter()
        .enumerate()
        .map(|(at, (heading, rows))| serde_json::json!({"heading": heading, "rows": rows, "last": at == last}))
        .collect();
    serde_json::json!({
        "tall": tall,
        "sizeClass": if panel.rows.iter().any(|row| row.thumbnail.is_some()) {
            "media"
        } else if panel.tuning {
            "tuning"
        } else {
            ""
        },
        "title": panel.title,
        "message": panel.message,
        "back": back,
        "hasBack": back.is_some(),
        "reset": reset,
        "columns": columns,
        "split": panel.split,
        "links": links,
        "sync": sync_data(panel),
        "chipsSheet": panel.chips && mobile,
        "current": panel
            .rows
            .iter()
            .find(|row| row.selected)
            .map(|row| row.value.clone().unwrap_or_else(|| row.label.clone())),
        "chipRows": panel
            .rows
            .iter()
            .enumerate()
            .take(PLAYER_PANEL_ROW_LIMIT)
            .filter(|(_, row)| !row.heading)
            .map(|(index, row)| serde_json::json!({"index": index, "label": row.label, "selected": row.selected}))
            .collect::<Vec<_>>(),
        "look": panel.look.as_ref().map(|look| serde_json::json!({
            "sample": localized("settings.subtitle_preview_text", language),
            "text": color_hex(look.text),
            "background": color_hex(look.background),
            "bold": look.bold,
        })),
    })
}
