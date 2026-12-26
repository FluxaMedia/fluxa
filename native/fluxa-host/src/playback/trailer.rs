use std::sync::{Arc, mpsc::Receiver};
use std::time::Duration;

use fluxa_ui::HeroTrailer;
use serde_json::{Map, Value, json};
use web_time::Instant;

use crate::playback::player::VideoCommand;
use crate::{Key, KeyInput, RendererState, Route, core_value, profile_language};

const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const GROW: f64 = 0.32;
const CONTROLS_LINGER: f32 = 3.0;
const SKIP: f64 = 10.0;

#[derive(Clone, Copy)]
struct Expanded {
    since: Instant,
    closing: bool,
    restore: bool,
}

impl Expanded {
    fn linear(&self, now: Instant) -> f64 {
        (now.duration_since(self.since).as_secs_f64() / GROW).min(1.0)
    }

    fn progress(&self, now: Instant) -> f64 {
        let eased = 1.0 - (1.0 - self.linear(now)).powi(3);
        if self.closing { 1.0 - eased } else { eased }
    }
}

#[derive(Default)]
pub(crate) struct Trailers {
    expanded: Option<Expanded>,
    fetched: Map<String, Value>,
    fetched_ids: Vec<Value>,
    fetching: Option<Receiver<Vec<(String, Value)>>>,
    targets: Vec<Value>,
    active: Option<Active>,
    requests: u64,
    sound: bool,
    click: Option<(Instant, fluxa_ui::gfx::Pos2)>,
    swallow_release: bool,
    opening: Option<(Instant, u64)>,
    direct_only: bool,
}

pub(crate) struct AmbientVideo {
    pub(crate) texture: Option<fluxa_ui::gfx::TextureId>,
    pub(crate) finished: bool,
    pub(crate) failed: bool,
}

#[derive(Clone)]
pub(crate) enum TrailerSource {
    YouTube(String),
    Direct(String),
}

struct Active {
    key: String,
    poster: bool,
    ambient: bool,
    urls: Vec<String>,
    sources: Vec<TrailerSource>,
    next: usize,
    due: Instant,
    request: Option<String>,
    loaded: bool,
    failed: bool,
    finished: bool,
    last_position: f64,
    duration: f64,
    paused: bool,
    subtitle: Option<Receiver<Option<String>>>,
    cues: Vec<Cue>,
    cue: Option<String>,
    hero: bool,
    audible: bool,
    texture: Option<fluxa_ui::gfx::TextureId>,
}

impl Trailers {
    pub(crate) fn expanded(&self) -> bool {
        self.expanded.is_some_and(|expanded| !expanded.closing)
    }

    pub(crate) fn expanded_shown(&self) -> bool {
        self.expanded.is_some()
    }

    pub(crate) fn playing(&self) -> bool {
        self.active.as_ref().is_some_and(|active| {
            !active.ambient && active.loaded && !active.failed && !active.finished
        })
    }

    pub(crate) fn ambient_video(&self, key: &str) -> Option<AmbientVideo> {
        self.active
            .as_ref()
            .filter(|active| active.ambient && active.key == key)
            .map(|active| AmbientVideo {
                texture: active.texture,
                finished: active.finished,
                failed: active.failed,
            })
    }

    pub(crate) fn inputs(&self) -> Arc<Value> {
        Arc::new(json!({"fetched": self.fetched, "ids": self.fetched_ids}))
    }

    pub(crate) fn playable(&self, urls: Vec<String>) -> Vec<String> {
        if !self.direct_only {
            return urls;
        }
        trailer_sources(&urls)
            .into_iter()
            .filter_map(|source| match source {
                TrailerSource::Direct(url) => Some(url),
                TrailerSource::YouTube(_) => None,
            })
            .collect()
    }

    fn set_direct_only(&mut self, direct_only: bool) {
        if self.direct_only != direct_only {
            self.direct_only = direct_only;
            self.fetched_ids.clear();
        }
    }

    fn playable_or_fetched(&self, id: &str, urls: Vec<String>) -> Vec<String> {
        let urls = self.playable(urls);
        if urls.is_empty() {
            self.fetched_urls(id)
        } else {
            urls
        }
    }

    fn fetched_urls(&self, id: &str) -> Vec<String> {
        self.playable(trailer_urls(self.fetched.get(id)))
    }

    fn urls_for(&self, id: &str, raw: &Value) -> Vec<String> {
        self.playable_or_fetched(id, trailer_urls(raw.get("trailers")))
    }

    pub(crate) fn set_targets(&mut self, targets: Vec<Value>) {
        self.targets = targets
            .into_iter()
            .filter(|target| {
                target
                    .get("id")
                    .is_some_and(|id| !self.fetched_ids.contains(id))
            })
            .collect();
    }
}

fn trailer_urls(trailers: Option<&Value>) -> Vec<String> {
    trailers
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|trailer| {
            ["url", "link"]
                .into_iter()
                .find_map(|key| trailer.get(key).and_then(Value::as_str))
        })
        .take(6)
        .map(ToOwned::to_owned)
        .collect()
}

struct Wanted {
    key: String,
    urls: Vec<String>,
    delay: f64,
    poster: bool,
    ambient: bool,
    hero: bool,
}

fn wanted(state: &RendererState, kind: &mut String) -> Option<Wanted> {
    if state.player.is_some() {
        return None;
    }
    if let Some(request) = state
        .gpu
        .as_ref()
        .and_then(|gpu| fluxa_ui::take_video_request(&gpu.ui))
    {
        *kind = request.kind;
        let urls = state
            .trailers
            .playable_or_fetched(&request.item, request.urls);
        return Some(Wanted {
            key: request.item,
            urls,
            delay: request.delay,
            hero: request.hero,
            poster: false,
            ambient: false,
        });
    }
    let settings = &state.settings;
    if settings.bool_value("autoplayTrailer")
        && let Some(slide) = crate::screens::ambient::current_slide(state)
    {
        let urls = state
            .trailers
            .playable_or_fetched(&slide.id, slide.trailers.clone());
        return Some(Wanted {
            key: slide.id.clone(),
            urls,
            delay: 0.0,
            hero: false,
            poster: false,
            ambient: true,
        });
    }
    let delay = |key: &str| settings.number_value(key).unwrap_or(2.0).max(0.0);
    if state.detail_modal && !state.detail.id.is_empty() {
        if settings.bool_value("autoplayTrailer")
            && let Some(poster) = state
                .gpu
                .as_ref()
                .and_then(|gpu| fluxa_ui::previewed_poster(&gpu.ui))
                .filter(|poster| poster.trailer)
        {
            return Some(Wanted {
                urls: state.trailers.urls_for(&poster.id, &poster.raw),
                key: poster.id,
                delay: delay("autoplayTrailerDelaySecs"),
                hero: false,
                poster: true,
                ambient: false,
            });
        }
        return Some(Wanted {
            key: state.detail.id.clone(),
            urls: state.trailers.playable(state.detail.trailers.clone()),
            delay: delay("autoplayTrailerDelaySecs"),
            hero: false,
            poster: false,
            ambient: false,
        });
    }
    match state.route {
        Route::Home => {
            let context = &state.gpu.as_ref()?.ui;
            if settings.bool_value("autoplayTrailer")
                && let Some(poster) = fluxa_ui::previewed_poster(context)
                    .filter(|poster| poster.trailer)
                    .or_else(|| fluxa_ui::expanded_poster(context))
            {
                return Some(Wanted {
                    urls: state.trailers.urls_for(&poster.id, &poster.raw),
                    key: poster.id,
                    delay: delay("autoplayTrailerDelaySecs"),
                    hero: false,
                    poster: true,
                    ambient: false,
                });
            }
            if !settings.bool_value("autoplayTrailer") || !state.home.show_hero_section {
                return None;
            }
            let hero = focus_hero(state)?;
            let key = hero.item_id.clone()?;
            let urls = state.trailers.playable_or_fetched(&key, hero.trailers);
            Some(Wanted {
                key,
                urls,
                delay: delay("autoplayTrailerDelaySecs"),
                hero: false,
                poster: false,
                ambient: false,
            })
        }
        Route::Detail if settings.bool_value("autoplayTrailer") && !state.detail.id.is_empty() => {
            Some(Wanted {
                key: state.detail.id.clone(),
                urls: state.trailers.playable(state.detail.trailers.clone()),
                delay: delay("autoplayTrailerDelaySecs"),
                hero: false,
                poster: false,
                ambient: false,
            })
        }
        _ => None,
    }
}

pub(crate) fn window_op(state: &mut RendererState, op: &str) {
    match op {
        "fullscreen" => state.fullscreen_toggle = true,
        "trailer" => expand(state),
        "trailer_close" => collapse(state),
        "trailer_toggle" => command(state, VideoCommand::TogglePause),
        "trailer_sound" => state.trailers.sound = !state.trailers.sound,
        "trailer_back" => command(state, VideoCommand::Seek(-SKIP)),
        "trailer_forward" => command(state, VideoCommand::Seek(SKIP)),
        _ => {}
    }
}

pub(crate) fn key(state: &mut RendererState, input: KeyInput) -> bool {
    if !state.trailers.expanded() {
        return false;
    }
    let op = match input {
        KeyInput::Key(Key::Back | Key::Escape) => "trailer_close",
        KeyInput::Key(Key::Enter) => "trailer_toggle",
        KeyInput::Key(Key::Left) => "trailer_back",
        KeyInput::Key(Key::Right) => "trailer_forward",
        _ => return true,
    };
    window_op(state, op);
    true
}

fn command(state: &mut RendererState, command: VideoCommand) {
    if state.trailers.expanded()
        && let Some(video) = state.video.as_mut()
    {
        video.command(command);
    }
}

fn mute(state: &mut RendererState, on: bool) {
    if let Some(video) = state.video.as_mut() {
        let value = if on { "yes" } else { "no" };
        video.command(VideoCommand::Mpv(
            ["set", "mute", value].map(str::to_owned).to_vec(),
        ));
    }
}

pub(crate) fn opens_hero(action: &fluxa_skin::ResolvedAction) -> bool {
    action.args.get("hero").is_some()
}

pub(crate) fn hold_hero_open(state: &mut RendererState, node: u64) -> bool {
    let (Some(gpu), Some(position)) = (state.gpu.as_ref(), state.mouse_position) else {
        return false;
    };
    if !fluxa_ui::video_playing(&gpu.ui)
        || !fluxa_ui::over_video(&gpu.ui, position)
        || !crate::skins::skin_action(node).is_some_and(|action| opens_hero(&action))
    {
        return false;
    }
    state.trailers.opening = Some((Instant::now() + DOUBLE_CLICK, node));
    true
}

fn open_held_hero(state: &mut RendererState) {
    if state
        .trailers
        .opening
        .is_some_and(|(due, _)| Instant::now() >= due)
        && let Some((_, node)) = state.trailers.opening.take()
    {
        crate::state::actions::remember_actions(
            state,
            vec![fluxa_renderer::ui::UiAction::Activated(node)],
        );
    }
}

pub(crate) fn double_click(
    state: &mut RendererState,
    pressed: bool,
    position: fluxa_ui::gfx::Pos2,
) -> bool {
    if !pressed {
        return std::mem::take(&mut state.trailers.swallow_release);
    }
    let again =
        state.trailers.click.take().is_some_and(|(at, from)| {
            at.elapsed() < DOUBLE_CLICK && (position - from).length() < 8.0
        });
    if !again {
        state.trailers.click = Some((Instant::now(), position));
        return false;
    }
    let Some(gpu) = state.gpu.as_ref() else {
        return false;
    };
    let over = fluxa_ui::over_video(&gpu.ui, position);
    let action = state
        .ui
        .hit_test([position.x, position.y])
        .and_then(crate::skins::skin_action);
    if state.trailers.expanded() {
        let control = action.is_some_and(|action| {
            action.args.get("op").and_then(Value::as_str) != Some("trailer_toggle")
        });
        if control {
            return false;
        }
        collapse(state);
        state.trailers.swallow_release = true;
        return true;
    }
    let held = state.trailers.opening.take().is_some();
    let taken = action.is_some_and(|action| !held && !opens_hero(&action));
    if !over || taken || state.trailers.expanded.is_some() {
        return false;
    }
    expand(state);
    state.trailers.swallow_release = state.trailers.expanded();
    state.trailers.swallow_release
}

fn expand(state: &mut RendererState) {
    let ready = state.trailers.active.as_ref().is_some_and(|active| {
        !active.ambient && !active.failed && !active.finished && active.texture.is_some()
    });
    if !ready || state.trailers.expanded.is_some() {
        return;
    }
    let restore = !state.window_fullscreen;
    state.fullscreen_toggle |= restore;
    state.trailers.expanded = Some(Expanded {
        since: Instant::now(),
        closing: false,
        restore,
    });
    mute(state, false);
}

pub(crate) fn collapse(state: &mut RendererState) {
    let Some(expanded) = state.trailers.expanded.filter(|expanded| !expanded.closing) else {
        return;
    };
    state.fullscreen_toggle |= expanded.restore && state.window_fullscreen;
    state.trailers.expanded = Some(Expanded {
        since: Instant::now(),
        closing: true,
        restore: false,
    });
    mute(state, true);
    if let Some(active) = state.trailers.active.as_mut() {
        active.audible = false;
    }
    if state
        .trailers
        .active
        .as_ref()
        .is_some_and(|active| active.paused)
        && let Some(video) = state.video.as_mut()
    {
        video.command(VideoCommand::TogglePause);
    }
}

fn settle_expanded(state: &mut RendererState) {
    let lost = state.player.is_some()
        || state
            .trailers
            .active
            .as_ref()
            .is_none_or(|active| active.failed);
    if lost {
        collapse(state);
    }
    let now = Instant::now();
    if lost
        || state
            .trailers
            .expanded
            .is_some_and(|expanded| expanded.closing && expanded.linear(now) >= 1.0)
    {
        state.trailers.expanded = None;
    }
}

fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn focus_hero(state: &RendererState) -> Option<fluxa_ui::HomeHero> {
    if state.home.hero_pinned() {
        return state.home.focus_hero();
    }
    let context = &state.gpu.as_ref()?.ui;
    fluxa_ui::active_home_hero(context, &state.home).cloned()
}

fn queue_focus_hero(state: &mut RendererState) {
    if state.route != Route::Home || !state.settings.bool_value("autoplayTrailer") {
        return;
    }
    let Some(hero) = state.home.focus_hero().filter(|_| state.home.hero_pinned()) else {
        return;
    };
    let Some(id) = hero.item_id.clone() else {
        return;
    };
    let trailers = &mut state.trailers;
    let id = Value::String(id);
    let queued = trailers
        .targets
        .iter()
        .any(|target| target.get("id") == Some(&id));
    if trailers
        .playable_or_fetched(id.as_str().unwrap_or_default(), hero.trailers.clone())
        .is_empty()
        && !queued
        && !trailers.fetched_ids.contains(&id)
    {
        trailers.targets.push(hero.raw);
    }
}

fn fetch(state: &mut RendererState) {
    let trailers = &mut state.trailers;
    if let Some(receiver) = trailers.fetching.as_ref() {
        let Ok(found) = receiver.try_recv() else {
            return;
        };
        trailers.fetching = None;
        for (id, list) in found {
            if list.as_array().is_some_and(|items| !items.is_empty()) {
                trailers.fetched.insert(id.clone(), list);
            }
            trailers.fetched_ids.push(Value::String(id));
        }
        state.last_snapshot_revision = None;
        return;
    }
    if trailers.targets.is_empty() {
        return;
    }
    let Some(session) = state.session.as_ref() else {
        return;
    };
    let groups = core_value(
        "tmdbEnrichment",
        json!({
            "step": "groups",
            "prefs": &*state.settings.values,
            "language": profile_language(
                session
                    .snapshot()
                    .pointer("/profile/active")
                    .unwrap_or(&Value::Null),
            ),
        }),
    )
    .unwrap_or(Value::Null);
    let api_key = Some(&state.settings)
        .filter(|_| !trailers.direct_only && groups["trailers"] == true)
        .and_then(|settings| settings.str_value("tmdbApiKey"))
        .unwrap_or_default()
        .to_owned();
    let language = groups["language"].as_str().unwrap_or("en-US").to_owned();
    let targets = std::mem::take(&mut trailers.targets);
    trailers.fetching = Some(
        session
            .executor()
            .fetch_trailers(targets, api_key, language),
    );
}

fn reset(state: &mut RendererState) {
    let Some(active) = state.trailers.active.take() else {
        return;
    };
    if active.loaded
        && state.player.is_none()
        && let Some(video) = state.video.as_mut()
    {
        video.stop();
    }
    if let (Some(texture), Some(gpu)) = (active.texture, state.gpu.as_mut())
        && texture != fluxa_ui::DOM_TRAILER
    {
        gpu.textures.lock().free(texture);
    }
}

pub(crate) fn subtitle_url(resolution: &Value, profile: Option<&Value>) -> Option<String> {
    let profile = profile.unwrap_or(&Value::Null);
    if profile.get("autoEnableSubtitles").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let tracks = resolution
        .get("subtitles")?
        .as_array()
        .filter(|tracks| !tracks.is_empty())?;
    let language = profile_language(profile);
    let track = core_value(
        "trailerSubtitleSelectionPlan",
        json!({
            "tracks": tracks,
            "preferred": profile.get("preferredSubtitleLanguage"),
            "secondary": profile.get("secondarySubtitleLanguage"),
            "systemLanguage": language,
        }),
    )
    .filter(|track| !track.is_null())?;
    core_value(
        "normalizeTrailerSubtitleUrl",
        json!({"url": track.get("url")?}),
    )?
    .as_str()
    .map(ToOwned::to_owned)
}

fn youtube_ids(urls: &[String]) -> Vec<String> {
    if urls.is_empty() {
        return Vec::new();
    }
    core_value("trailerYoutubeVideoIds", json!({"urls": urls}))
        .and_then(|ids| {
            ids.as_array().map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            })
        })
        .unwrap_or_default()
}

pub(crate) fn trailer_sources(urls: &[String]) -> Vec<TrailerSource> {
    urls.iter()
        .map(|url| match youtube_ids(std::slice::from_ref(url)).pop() {
            Some(id) => TrailerSource::YouTube(id),
            None => TrailerSource::Direct(url.clone()),
        })
        .collect()
}

fn queue_ambient(state: &mut RendererState) {
    if !state.settings.bool_value("autoplayTrailer") {
        return;
    }
    let Some(slide) = crate::screens::ambient::current_slide(state) else {
        return;
    };
    let id = Value::String(slide.id.clone());
    let raw = slide.raw.clone();
    let missing = state
        .trailers
        .playable_or_fetched(&slide.id, slide.trailers.clone())
        .is_empty();
    let trailers = &mut state.trailers;
    let queued = trailers
        .targets
        .iter()
        .any(|target| target.get("id") == Some(&id));
    if missing && !queued && !trailers.fetched_ids.contains(&id) {
        trailers.targets.push(raw);
    }
}

fn queue_expanded(state: &mut RendererState) {
    if !(state.route == Route::Home || state.detail_modal)
        || !state.settings.bool_value("autoplayTrailer")
    {
        return;
    }
    let Some(gpu) = state.gpu.as_ref() else {
        return;
    };
    let Some(poster) = fluxa_ui::previewed_poster(&gpu.ui)
        .filter(|poster| poster.trailer)
        .or_else(|| fluxa_ui::expanded_poster(&gpu.ui))
    else {
        return;
    };
    let trailers = &mut state.trailers;
    let id = Value::String(poster.id.clone());
    let queued = trailers
        .targets
        .iter()
        .any(|target| target.get("id") == Some(&id));
    if trailers.urls_for(&poster.id, &poster.raw).is_empty()
        && !queued
        && !trailers.fetched_ids.contains(&id)
    {
        trailers.targets.push(poster.raw);
    }
}

pub(crate) fn tick(state: &mut RendererState) {
    open_held_hero(state);
    state
        .trailers
        .set_direct_only(!state.settings.bool_value("youtubeTrailersInApp"));
    if let Some(rect) = crate::images::dom_images::take_hole()
        && let Some(video) = state.video.as_mut()
    {
        video.place_preview(rect);
    }
    queue_expanded(state);
    queue_focus_hero(state);
    queue_ambient(state);
    fetch(state);
    settle_expanded(state);
    let mut kind = String::new();
    let wanted = if state.trailers.expanded.is_some() {
        play(state);
        publish(state);
        return;
    } else {
        wanted(state, &mut kind)
    };
    if let Some(wanted) = wanted.as_ref().filter(|wanted| wanted.urls.is_empty()) {
        queue_requested(state, &wanted.key, &kind);
    }
    let current = state
        .trailers
        .active
        .as_ref()
        .map(|active| (active.key.as_str(), active.poster, active.ambient));
    if current
        != wanted
            .as_ref()
            .map(|wanted| (wanted.key.as_str(), wanted.poster, wanted.ambient))
    {
        reset(state);
        if let Some(wanted) = wanted {
            state.trailers.active = Some(Active {
                sources: trailer_sources(&wanted.urls),
                urls: wanted.urls,
                key: wanted.key,
                poster: wanted.poster,
                ambient: wanted.ambient,
                next: 0,
                due: Instant::now() + Duration::from_secs_f64(wanted.delay),
                request: None,
                loaded: false,
                failed: false,
                finished: false,
                last_position: 0.0,
                duration: 0.0,
                paused: false,
                subtitle: None,
                cues: Vec::new(),
                cue: None,
                hero: wanted.hero,
                audible: false,
                texture: None,
            });
        }
    } else if let (Some(active), Some(wanted)) = (state.trailers.active.as_mut(), wanted)
        && !active.loaded
        && active.request.is_none()
        && active.urls != wanted.urls
    {
        active.sources = trailer_sources(&wanted.urls);
        active.urls = wanted.urls;
        active.next = 0;
        active.failed = false;
    }
    hold_for_backdrop(state);
    resolve(state);
    play(state);
    sound(state);
    publish(state);
}

fn hold_for_backdrop(state: &mut RendererState) {
    let loading = state
        .gpu
        .as_ref()
        .is_some_and(|gpu| gpu.artwork.backdrop_loading());
    let Some(active) = state
        .trailers
        .active
        .as_mut()
        .filter(|active| loading && !active.loaded && !active.poster && !active.ambient)
    else {
        return;
    };
    let delay = state
        .settings
        .number_value("autoplayTrailerDelaySecs")
        .unwrap_or(2.0)
        .max(0.0);
    active.due = Instant::now() + Duration::from_secs_f64(delay);
}

fn sound(state: &mut RendererState) {
    let on = state.trailers.sound;
    let Some(active) = state
        .trailers
        .active
        .as_mut()
        .filter(|active| active.hero && active.texture.is_some() && active.audible != on)
    else {
        return;
    };
    active.audible = on;
    mute(state, !on);
}

fn queue_requested(state: &mut RendererState, id: &str, kind: &str) {
    let Some(raw) = fluxa_ui::card_raw(id)
        .or_else(|| (!kind.is_empty()).then(|| serde_json::json!({"id": id, "type": kind})))
    else {
        return;
    };
    let trailers = &mut state.trailers;
    if trailers.fetching.is_some() {
        return;
    }
    let key = Value::String(id.to_owned());
    if trailers.urls_for(id, &raw).is_empty()
        && !trailers.fetched_ids.contains(&key)
        && !trailers
            .targets
            .iter()
            .any(|target| target.get("id") == Some(&key))
    {
        trailers.targets.push(raw);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use fluxa_effects::{fetch_text, range_proxy};

#[cfg(target_arch = "wasm32")]
pub(crate) fn range_proxy(_url: &str) -> Option<String> {
    None
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn fetch_text(_url: &str) -> std::sync::mpsc::Receiver<Option<String>> {
    std::sync::mpsc::channel().1
}

fn resolve(state: &mut RendererState) {
    let RendererState {
        trailers,
        session,
        video,
        gpu,
        ..
    } = state;
    let (Some(active), Some(session)) = (trailers.active.as_mut(), session.as_ref()) else {
        return;
    };
    if active.loaded || active.failed || Instant::now() < active.due {
        return;
    }
    if video.as_ref().is_some_and(|video| !video.previews()) {
        active.failed = true;
        return;
    }
    if let Some(request) = active.request.as_deref() {
        let snapshot = session.snapshot();
        let Some(resolution) = snapshot
            .get("trailer")
            .and_then(|trailer| trailer.get("resolutions"))
            .and_then(|resolutions| resolutions.get(request))
        else {
            return;
        };
        active.request = None;
        let url = resolution
            .get("streamUrl")
            .and_then(Value::as_str)
            .filter(|_| resolution.get("status").and_then(Value::as_str) == Some("ok"));
        match (url, video.as_mut(), gpu.as_ref()) {
            (Some(url), Some(video), Some(gpu)) => {
                let proxied = range_proxy(url);
                video.load_preview(
                    &gpu.instance,
                    &gpu.device,
                    proxied.as_deref().unwrap_or(url),
                );
                active.subtitle = subtitle_url(resolution, Some(&crate::state::actions::preferences(&snapshot)))
                    .map(|url| fetch_text(&url));
                active.loaded = true;
            }
            (Some(_), _, _) => active.failed = true,
            (None, _, _) => active.next += 1,
        }
        return;
    }
    if session.has_queued_dispatches() {
        return;
    }
    let Some(source) = active.sources.get(active.next).cloned() else {
        active.failed = true;
        return;
    };
    let video_id = match source {
        TrailerSource::Direct(url) => {
            if let (Some(video), Some(gpu)) = (video.as_mut(), gpu.as_ref()) {
                let proxied = range_proxy(&url);
                video.load_preview(
                    &gpu.instance,
                    &gpu.device,
                    proxied.as_deref().unwrap_or(url.as_str()),
                );
                active.loaded = true;
            }
            return;
        }
        TrailerSource::YouTube(id) => id,
    };
    trailers.requests += 1;
    let request_id = format!("native-trailer-{}", trailers.requests);
    let action = json!({
        "type": "trailerResolveRequested",
        "requestId": request_id,
        "videoId": video_id,
        "maxHeight": 1080,
    });
    match session.dispatch(action) {
        Ok(()) => active.request = Some(request_id),
        Err(_) => active.failed = true,
    }
}

fn play(state: &mut RendererState) {
    let RendererState {
        trailers,
        video,
        gpu,
        ..
    } = state;
    let (Some(active), Some(video), Some(gpu)) =
        (trailers.active.as_mut(), video.as_mut(), gpu.as_mut())
    else {
        return;
    };
    if !active.loaded || active.failed {
        return;
    }
    let status = video.status();
    if status.error.is_some() {
        video.stop();
        active.loaded = false;
        if active.next + 1 < active.sources.len() {
            active.next += 1;
        } else {
            active.failed = true;
        }
        if let Some(texture) = active.texture.take()
            && texture != fluxa_ui::DOM_TRAILER
        {
            gpu.textures.lock().free(texture);
        }
        return;
    }
    active.duration = status.duration;
    active.paused = status.paused;
    if !active.finished
        && trailers.expanded.is_none()
        && status.duration > 0.0
        && (status.position + 0.6 >= status.duration
            || status.position + 1.0 < active.last_position)
    {
        active.finished = true;
    }
    active.last_position = status.position;
    if let Some(receiver) = active.subtitle.as_ref()
        && let Ok(text) = receiver.try_recv()
    {
        active.cues = text.map(|text| parse_cues(&text)).unwrap_or_default();
        active.subtitle = None;
    }
    active.cue = active
        .cues
        .iter()
        .find(|cue| cue.start <= status.position && status.position < cue.end)
        .map(|cue| cue.text.clone());
    let plane = crate::images::dom_images::plane();
    if plane {
        video.render(&gpu.device);
        active.texture = status.has_frame.then_some(fluxa_ui::DOM_TRAILER);
    } else if crate::images::dom_images::enabled() {
        active.texture = status.has_frame.then_some(fluxa_ui::DOM_TRAILER);
    } else if let Some(view) = video.render(&gpu.device) {
        if let Some(old) = active.texture.take() {
            gpu.textures.lock().free(old);
        }
        active.texture = Some(gpu.textures.lock().register_native(&gpu.device, &view));
    }
}

fn publish(state: &mut RendererState) {
    let active = state
        .trailers
        .active
        .as_ref()
        .filter(|active| !active.failed && !active.ambient);
    if let Some(gpu) = state.gpu.as_ref() {
        let now = Instant::now();
        let still = gpu.ui.input(|input| input.time_since_pointer_moved());
        fluxa_ui::set_expanded_trailer(
            &gpu.ui,
            state.trailers.expanded.zip(active).map(|(expanded, active)| {
                json!({
                    "progress": expanded.progress(now),
                    "controls": !expanded.closing && (active.paused || still < CONTROLS_LINGER),
                    "playIcon": if active.paused { "PlayFilled" } else { "PauseFilled" },
                    "ratio": if active.duration > 0.0 {
                        (active.last_position / active.duration).clamp(0.0, 1.0)
                    } else {
                        0.0
                    },
                    "time": format!("{} / {}", clock(active.last_position), clock(active.duration)),
                })
            }),
        );
        fluxa_ui::set_playing_video(
            &gpu.ui,
            active.and_then(|active| {
                Some(fluxa_ui::PlayingVideo {
                    item: active.key.clone(),
                    texture: active.texture?,
                    subtitle: active.cue.clone(),
                    finished: active.finished,
                })
            }),
        );
    }
    state.home.trailer_sound = state.trailers.sound;
    state.home.trailer = active
        .filter(|active| state.route == Route::Home && !active.poster)
        .map(|active| HeroTrailer {
            item_id: active.key.clone(),
            texture: active.texture,
            finished: active.finished,
            subtitle: active.cue.clone(),
        });
    state.home.poster_trailer = active
        .filter(|active| state.route == Route::Home && active.poster)
        .map(|active| HeroTrailer {
            item_id: active.key.clone(),
            texture: active.texture,
            finished: active.finished,
            subtitle: None,
        });
    state.detail.preview_trailer = active
        .filter(|active| active.poster && state.detail_modal)
        .map(|active| HeroTrailer {
            item_id: active.key.clone(),
            texture: active.texture,
            finished: active.finished,
            subtitle: None,
        });
    state.detail.trailer = active
        .filter(|active| {
            (state.route == Route::Detail || state.detail_modal) && active.key == state.detail.id
        })
        .and_then(|active| active.texture);
    state.detail.trailer_subtitle = active
        .filter(|active| {
            (state.route == Route::Detail || state.detail_modal) && active.key == state.detail.id
        })
        .and_then(|active| active.cue.clone());
}

pub(crate) fn next_redraw(state: &RendererState, now: Instant) -> Option<Instant> {
    let active = state.trailers.active.as_ref();
    let fetching = state
        .trailers
        .fetching
        .is_some()
        .then(|| state.last_frame + Duration::from_millis(100));
    if state
        .trailers
        .expanded
        .is_some_and(|expanded| expanded.linear(now) < 1.0 || expanded.closing)
    {
        return Some(now);
    }
    let playing = active.filter(|active| !active.failed).map(|active| {
        if active.loaded {
            if state
                .video
                .as_ref()
                .is_some_and(|video| video.preview_needs_render())
            {
                now
            } else {
                state.last_frame + Duration::from_millis(50)
            }
        } else if active.request.is_some() {
            state.last_frame + Duration::from_millis(50)
        } else {
            active.due.max(now)
        }
    });
    [fetching, playing].into_iter().flatten().min()
}

struct Cue {
    start: f64,
    end: f64,
    text: String,
}

fn timestamp(value: &str) -> Option<f64> {
    let mut seconds = 0.0;
    for part in value.trim().split(':') {
        seconds = seconds * 60.0 + part.parse::<f64>().ok()?;
    }
    Some(seconds)
}

fn parse_cues(vtt: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    let mut lines = vtt.lines();
    while let Some(line) = lines.next() {
        let Some((start, rest)) = line.split_once("-->") else {
            continue;
        };
        let end = rest.split_whitespace().next().unwrap_or("");
        let (Some(start), Some(end)) = (timestamp(start), timestamp(end)) else {
            continue;
        };
        let mut text = String::new();
        let mut in_tag = false;
        for line in lines.by_ref().take_while(|line| !line.trim().is_empty()) {
            if !text.is_empty() {
                text.push('\n');
            }
            for character in line.chars() {
                match character {
                    '<' => in_tag = true,
                    '>' => in_tag = false,
                    _ if !in_tag => text.push(character),
                    _ => {}
                }
            }
        }
        let text = text
            .replace("&nbsp;", " ")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&amp;", "&");
        if !text.trim().is_empty() {
            cues.push(Cue { start, end, text });
        }
    }
    cues
}
