use super::menu::{self, Menu};
use super::*;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, TryRecvError};

const WINDOW_SECONDS: f64 = 90.0;
const WINDOW_POSITIONS: [f64; 3] = [0.1, 0.45, 0.75];
const BRIDGES: usize = 5;
const TRACK_POLL: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct SyncState {
    job: Option<Job>,
    pub(super) message: Option<(&'static str, Option<String>)>,
    pub(super) captured: f64,
    pub(super) cues: Vec<(f64, String)>,
    pub(super) matches_open: bool,
    pub(super) auto: HashSet<String>,
    fixes: HashMap<String, Fix>,
    shown: Option<Shown>,
    polled: Option<Instant>,
}

impl SyncState {
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }
}

#[derive(Clone)]
struct Fix {
    scale: f64,
    segments: Vec<(f64, f64)>,
}

impl Fix {
    fn segment(&self, position: f64) -> usize {
        self.segments
            .iter()
            .rposition(|(from, delay)| from * self.scale + delay <= position)
            .unwrap_or(0)
    }

    fn delay(&self, segment: usize) -> f64 {
        self.segments.get(segment).map_or(0.0, |(_, delay)| *delay)
    }
}

struct Shown {
    url: String,
    fix: Fix,
    segment: usize,
}

struct Job {
    url: String,
    subtitle: Receiver<Option<String>>,
    text: Option<String>,
    stage: Stage,
}

enum Stage {
    Loading,
    Embedded {
        track: String,
        starts: Vec<f64>,
        length: f64,
        pending: Option<Receiver<Option<super::backend::ExtractedSubtitle>>>,
        collected: String,
    },
    Addon(Receiver<Option<String>>),
    Audio {
        starts: Vec<f64>,
        length: f64,
        pending: Option<Receiver<Option<VoiceActivity>>>,
        windows: Vec<Value>,
        fetching: Vec<Receiver<Option<String>>>,
        bridges: Vec<String>,
    },
    Matching(Receiver<Option<Fix>>),
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Manual,
    Track(usize),
    Addon(usize),
    Audio,
}

pub(super) struct Reference {
    pub(super) kind: Kind,
    pub(super) label: String,
    pub(super) source: String,
}

enum Step {
    Wait,
    Done,
}

pub(super) fn active_url(player: &PlayerSession) -> Option<String> {
    let external = |track: &&VideoTrack| track.subtitle && track.external;
    let track = player
        .tracks
        .iter()
        .filter(external)
        .find(|track| track.selected)?;
    let twin = player
        .tracks
        .iter()
        .filter(external)
        .filter(|other| other.title == track.title)
        .position(|other| other.id == track.id)?;
    let listed = &player.overlay.addon_subtitles;
    let named = |entry: &&Value| entry["label"].as_str() == track.title.as_deref();
    player
        .overlay
        .addon_loaded
        .iter()
        .filter_map(|index| listed.get(*index))
        .filter(named)
        .nth(twin)
        .or_else(|| listed.iter().find(named))
        .or_else(|| (listed.len() == 1).then(|| &listed[0]))?["url"]
        .as_str()
        .map(str::to_owned)
}

fn has_text(track: &VideoTrack) -> bool {
    let format = track.format.as_deref().unwrap_or_default();
    let format = format.to_ascii_lowercase();
    !["pgs", "dvd", "dvb", "vobsub", "xsub"]
        .iter()
        .any(|picture| format.contains(picture))
}

pub(super) fn references(player: &PlayerSession, language: &str) -> Vec<Reference> {
    let named = |code: Option<&str>, title: Option<&str>| {
        let code = code.filter(|code| !code.is_empty());
        match code.and_then(menu::language_key) {
            Some(key) => fluxa_ui::localized(&key, language),
            None => code.or(title).unwrap_or("Subtitle").to_uppercase(),
        }
    };
    let active = active_url(player);
    let embedded = player
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| track.subtitle && !track.external && has_text(track))
        .map(|(index, track)| Reference {
            kind: Kind::Track(index),
            label: named(track.language.as_deref(), track.title.as_deref()),
            source: fluxa_ui::localized("player.embedded", language),
        });
    let addons = player
        .overlay
        .addon_subtitles
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry["url"].is_string() && entry["url"].as_str() != active.as_deref())
        .map(|(index, entry)| Reference {
            kind: Kind::Addon(index),
            label: named(entry["lang"].as_str(), entry["label"].as_str()),
            source: entry["addonName"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| fluxa_ui::localized("player.external", language)),
        });
    let mut found: Vec<Reference> = embedded.chain(addons).collect();
    let mut totals: HashMap<String, usize> = HashMap::new();
    for reference in &found {
        *totals.entry(reference.label.clone()).or_default() += 1;
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    for reference in &mut found {
        if totals[&reference.label] > 1 {
            let nth = seen.entry(reference.label.clone()).or_default();
            *nth += 1;
            reference.label = format!("{} {nth}", reference.label);
        }
    }
    found
}

fn say(player: &mut PlayerSession, key: &'static str, arg: Option<String>) {
    player.sync.message = Some((key, arg));
}

fn windows(duration: f64) -> (Vec<f64>, f64) {
    if duration <= WINDOW_SECONDS * 4.0 {
        return (vec![0.0], duration.max(WINDOW_SECONDS));
    }
    let starts = WINDOW_POSITIONS
        .iter()
        .map(|position| (duration * position).min(duration - WINDOW_SECONDS))
        .collect();
    (starts, WINDOW_SECONDS)
}

fn english(language: Option<&str>) -> bool {
    language.is_some_and(|code| code.to_ascii_lowercase().starts_with("en"))
}

fn embedded_stage(player: &PlayerSession, index: usize) -> Option<Stage> {
    let track = player.tracks.get(index)?;
    let (starts, length) = windows(player.status.duration);
    Some(Stage::Embedded {
        track: track.id.clone(),
        starts,
        length,
        pending: None,
        collected: String::new(),
    })
}

fn addon_stage(player: &PlayerSession, index: usize) -> Option<Stage> {
    let url = player.overlay.addon_subtitles.get(index)?["url"].as_str()?;
    Some(Stage::Addon(crate::playback::trailer::fetch_text(url)))
}

fn audio_stage(player: &PlayerSession, active: &str) -> Stage {
    let mut others: Vec<&Value> = player
        .overlay
        .addon_subtitles
        .iter()
        .filter(|entry| entry["url"].as_str().is_some_and(|url| url != active))
        .collect();
    others.sort_by_key(|entry| !english(entry["lang"].as_str()));
    let mut languages = HashSet::new();
    let (mut chosen, repeats): (Vec<&Value>, Vec<&Value>) = others
        .into_iter()
        .partition(|entry| languages.insert(entry["lang"].as_str()));
    chosen.extend(repeats);
    let fetching = chosen
        .iter()
        .take(BRIDGES)
        .filter_map(|entry| entry["url"].as_str())
        .map(crate::playback::trailer::fetch_text)
        .collect();
    let (starts, length) = windows(player.status.duration);
    Stage::Audio {
        starts,
        length,
        pending: None,
        windows: Vec::new(),
        fetching,
        bridges: Vec::new(),
    }
}

pub(super) fn begin(state: &mut RendererState, kind: Kind) {
    if let (Some(video), Some(player)) = (state.video.as_mut(), state.player.as_mut()) {
        player.tracks = video.tracks();
    }
    let Some(player) = state.player.as_mut() else {
        return;
    };
    let Some(url) = active_url(player) else {
        say(player, "player.sync_unavailable", None);
        return;
    };
    let stage = match kind {
        Kind::Manual => Some(Stage::Loading),
        Kind::Track(index) => embedded_stage(player, index),
        Kind::Addon(index) => addon_stage(player, index),
        Kind::Audio => Some(audio_stage(player, &url)),
    };
    let Some(stage) = stage else {
        say(player, "player.sync_unavailable", None);
        return;
    };
    player.sync.captured = player.status.position;
    player.sync.job = Some(Job {
        subtitle: crate::playback::trailer::fetch_text(&url),
        url,
        text: None,
        stage,
    });
    say(player, "player.sync_loading", None);
}

pub(super) fn reset(state: &mut RendererState) {
    if let Some(player) = state.player.as_mut() {
        forget(player);
        player.subtitle_delay = 0.0;
        say(player, "player.sync_reset_done", None);
    }
    menu::mpv(state, "sub-delay", "0");
    menu::mpv(state, "sub-speed", "1");
}

fn forget(player: &mut PlayerSession) {
    player.sync.job = None;
    player.sync.shown = None;
    player.sync.auto.clear();
    if let Some(url) = active_url(player) {
        player.sync.fixes.remove(&url);
    }
}

pub(super) fn nudge(state: &mut RendererState, step: f64) {
    let Some(player) = state.player.as_mut() else {
        return;
    };
    player.subtitle_delay = ((player.subtitle_delay + step) * 10.0).round() / 10.0;
    let value = player.subtitle_delay.to_string();
    menu::mpv(state, "sub-delay", &value);
}

pub(super) fn pick_cue(state: &mut RendererState, index: usize) {
    let Some(player) = state.player.as_ref() else {
        return;
    };
    let Some((start, _)) = player.sync.cues.get(index) else {
        return;
    };
    let plan = core_value(
        "subtitleSyncApply",
        json!({"capturedTime": player.sync.captured, "cueStart": start}),
    );
    let delay = plan.and_then(|plan| plan["delaySeconds"].as_f64());
    let Some(player) = state.player.as_mut() else {
        return;
    };
    player.panel = Some(Panel::Menu(Menu::Sync));
    let Some(delay) = delay else {
        say(player, "player.sync_failed", None);
        return;
    };
    forget(player);
    player.subtitle_delay = delay;
    say(player, "player.sync_applied", Some(format!("{delay:+.1}s")));
    menu::mpv(state, "sub-delay", &delay.to_string());
    menu::mpv(state, "sub-speed", "1");
}

fn show(state: &mut RendererState, url: String, fix: Fix) {
    let Some(player) = state.player.as_mut() else {
        return;
    };
    let segment = fix.segment(player.status.position);
    let delay = fix.delay(segment);
    let scale = fix.scale;
    player.subtitle_delay = delay;
    player.sync.auto.extend(
        player
            .tracks
            .iter()
            .find(|track| track.subtitle && track.selected && track.external)
            .map(|track| track.id.clone()),
    );
    player.sync.shown = Some(Shown { url, fix, segment });
    menu::mpv(state, "sub-delay", &delay.to_string());
    menu::mpv(state, "sub-speed", &scale.to_string());
}

fn fail(state: &mut RendererState, key: &'static str) {
    if let Some(player) = state.player.as_mut() {
        say(player, key, None);
    }
}

fn poll<T>(receiver: &Receiver<Option<T>>) -> Result<Option<T>, ()> {
    match receiver.try_recv() {
        Ok(Some(value)) => Ok(Some(value)),
        Ok(None) | Err(TryRecvError::Disconnected) => Err(()),
        Err(TryRecvError::Empty) => Ok(None),
    }
}

fn follow(state: &mut RendererState) {
    let Some(player) = state.player.as_mut() else {
        return;
    };
    if player.sync.job.is_none() && player.sync.shown.is_none() && player.sync.fixes.is_empty() {
        return;
    }
    if player
        .sync
        .polled
        .is_none_or(|at| at.elapsed() >= TRACK_POLL)
    {
        player.sync.polled = Some(Instant::now());
        if let Some(video) = state.video.as_mut() {
            player.tracks = video.tracks();
        }
    }
    let active = active_url(player);
    if player
        .sync
        .job
        .as_ref()
        .is_some_and(|job| Some(&job.url) != active.as_ref())
    {
        player.sync.job = None;
    }
    if player
        .sync
        .shown
        .as_ref()
        .is_some_and(|shown| Some(&shown.url) != active.as_ref())
    {
        player.sync.shown = None;
        player.subtitle_delay = 0.0;
        menu::mpv(state, "sub-delay", "0");
        menu::mpv(state, "sub-speed", "1");
        return;
    }
    let position = player.status.position;
    if let Some(shown) = player.sync.shown.as_mut() {
        let segment = shown.fix.segment(position);
        if segment != shown.segment {
            let step = shown.fix.delay(segment) - shown.fix.delay(shown.segment);
            shown.segment = segment;
            player.subtitle_delay = ((player.subtitle_delay + step) * 10.0).round() / 10.0;
            let value = player.subtitle_delay.to_string();
            menu::mpv(state, "sub-delay", &value);
        }
        return;
    }
    let Some(url) = active else {
        return;
    };
    if let Some(fix) = player.sync.fixes.get(&url).cloned() {
        show(state, url, fix);
    }
}

pub(super) fn tick(state: &mut RendererState) {
    follow(state);
    let Some(mut job) = state
        .player
        .as_mut()
        .and_then(|player| player.sync.job.take())
    else {
        return;
    };
    if let Step::Wait = advance(state, &mut job)
        && let Some(player) = state.player.as_mut()
    {
        player.sync.job = Some(job);
    }
}

fn advance(state: &mut RendererState, job: &mut Job) -> Step {
    if job.text.is_none() {
        match poll(&job.subtitle) {
            Ok(text) => job.text = text,
            Err(()) => {
                fail(state, "player.sync_failed");
                return Step::Done;
            }
        }
    }
    match job.stage {
        Stage::Loading => match job.text.as_deref() {
            Some(text) => manual(state, text),
            None => Step::Wait,
        },
        Stage::Embedded { .. } => embedded(state, job),
        Stage::Addon(_) => addon(state, job),
        Stage::Audio { .. } => audio(state, job),
        Stage::Matching(_) => matched(state, job),
    }
}

fn manual(state: &mut RendererState, text: &str) -> Step {
    let Some(player) = state.player.as_mut() else {
        return Step::Done;
    };
    let captured = player.sync.captured;
    let plan = core_value(
        "subtitleSyncCapture",
        json!({"subtitleText": text, "currentTime": captured}),
    );
    let cues: Vec<(f64, String)> = plan
        .as_ref()
        .and_then(|plan| plan["cues"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|cue| Some((cue["start"].as_f64()?, cue["text"].as_str()?.to_owned())))
        .collect();
    if cues.is_empty() {
        say(player, "player.sync_failed", None);
        return Step::Done;
    }
    player.sync.cues = cues;
    player.panel = Some(Panel::Menu(Menu::SyncCues));
    Step::Done
}

fn embedded(state: &mut RendererState, job: &mut Job) -> Step {
    let Stage::Embedded {
        track,
        starts,
        length,
        pending,
        collected,
    } = &mut job.stage
    else {
        return Step::Done;
    };
    if let Some(receiver) = pending.as_ref() {
        match poll(receiver) {
            Ok(None) => return Step::Wait,
            Ok(Some(text)) => {
                collected.push_str(&text.text);
                collected.push_str("\n\n");
            }
            Err(()) => {}
        }
        *pending = None;
    }
    if let Some(start) = starts.pop() {
        *pending = state
            .player
            .as_ref()
            .and_then(|player| player.loaded_url.clone())
            .and_then(|url| {
                state
                    .video
                    .as_mut()?
                    .extract_subtitle(&url, track, start, *length)
            });
        return Step::Wait;
    }
    if collected.is_empty() {
        fail(state, "player.sync_failed");
        return Step::Done;
    }
    let Some(text) = job.text.as_deref() else {
        return Step::Wait;
    };
    job.stage = Stage::Matching(estimate(
        json!({"subtitleText": text, "referenceText": collected}),
    ));
    Step::Wait
}

fn addon(state: &mut RendererState, job: &mut Job) -> Step {
    let Some(text) = job.text.as_deref() else {
        return Step::Wait;
    };
    let Stage::Addon(receiver) = &job.stage else {
        return Step::Done;
    };
    match poll(receiver) {
        Ok(Some(reference)) => {
            job.stage = Stage::Matching(estimate(
                json!({"subtitleText": text, "referenceText": reference}),
            ));
            Step::Wait
        }
        Ok(None) => Step::Wait,
        Err(()) => {
            fail(state, "player.sync_failed");
            Step::Done
        }
    }
}

fn matched(state: &mut RendererState, job: &mut Job) -> Step {
    let Stage::Matching(receiver) = &job.stage else {
        return Step::Done;
    };
    match poll(receiver) {
        Ok(Some(fix)) => finish(state, job, fix),
        Ok(None) => Step::Wait,
        Err(()) => {
            fail(state, "player.sync_failed");
            Step::Done
        }
    }
}

fn audio(state: &mut RendererState, job: &mut Job) -> Step {
    let Stage::Audio {
        starts,
        length,
        pending,
        windows,
        fetching,
        bridges,
    } = &mut job.stage
    else {
        return Step::Done;
    };
    fetching.retain(|receiver| match poll(receiver) {
        Ok(Some(text)) => {
            bridges.push(text);
            false
        }
        Ok(None) => true,
        Err(()) => false,
    });
    if let Some(receiver) = pending.as_ref() {
        match poll(receiver) {
            Ok(None) => return Step::Wait,
            Ok(Some(voice)) => windows.push(json!({
                "start": voice.start,
                "frameSeconds": voice.frame_seconds,
                "probabilities": voice.probabilities,
            })),
            Err(()) => {}
        }
        *pending = None;
    }
    if let Some(start) = starts.pop() {
        *pending = state
            .player
            .as_ref()
            .and_then(|player| player.loaded_url.clone())
            .and_then(|url| state.video.as_mut()?.analyze_voice(&url, start, *length));
        if pending.is_some()
            && let Some(player) = state.player.as_mut()
        {
            say(player, "player.sync_analyzing", None);
        }
        return Step::Wait;
    }
    if windows.is_empty() {
        fail(state, "player.sync_unavailable_audio");
        return Step::Done;
    }
    if !fetching.is_empty() {
        return Step::Wait;
    }
    let Some(text) = job.text.as_deref() else {
        return Step::Wait;
    };
    let request = json!({
        "subtitleText": text,
        "windows": windows,
        "bridges": bridges,
    });
    job.stage = Stage::Matching(estimate(request));
    Step::Wait
}

fn estimate(request: Value) -> Receiver<Option<Fix>> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let work = move || {
        let _ = sender.send(solve(request));
    };
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(work);
    #[cfg(target_arch = "wasm32")]
    work();
    receiver
}

fn solve(request: Value) -> Option<Fix> {
    let plan = core_value("subtitleSyncEstimate", request)?;
    let segments = plan["segments"]
        .as_array()?
        .iter()
        .filter_map(|segment| Some((segment["from"].as_f64()?, segment["delay"].as_f64()?)))
        .collect::<Vec<_>>();
    let scale = plan["scale"].as_f64()?;
    let scale = if (scale - 1.0).abs() < 0.0005 {
        1.0
    } else {
        scale
    };
    (!segments.is_empty()).then_some(Fix { scale, segments })
}

fn finish(state: &mut RendererState, job: &Job, fix: Fix) -> Step {
    let Some(player) = state.player.as_mut() else {
        return Step::Done;
    };
    player.sync.fixes.insert(job.url.clone(), fix.clone());
    let delay = fix.delay(fix.segment(player.status.position));
    say(player, "player.sync_applied", Some(format!("{delay:+.1}s")));
    show(state, job.url.clone(), fix);
    Step::Done
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::VoiceActivity;
    use crate::playback::mpv;

    fn media() -> (String, String) {
        let folder = std::env::var("FLUXA_TEST_SYNC").expect("FLUXA_TEST_SYNC");
        let late = std::fs::read_to_string(format!("{folder}/late.srt")).expect("late.srt");
        (format!("{folder}/movie.mkv"), late)
    }

    fn assert_moved_back(fix: Option<Fix>) {
        let delay = fix.expect("fix").segments[0].1;
        assert!((delay + 7.3).abs() < 0.3, "delay {delay}");
    }

    #[test]
    #[ignore = "needs libmpv and FLUXA_TEST_SYNC"]
    fn late_subtitles_move_back_onto_the_speech() {
        let (movie, late) = media();
        let (starts, length) = windows(420.0);
        let heard: Vec<Value> = starts
            .iter()
            .filter_map(|start| mpv::analyze_voice(&movie, *start, length).recv().ok()?)
            .map(|voice: VoiceActivity| {
                json!({
                    "start": voice.start,
                    "frameSeconds": voice.frame_seconds,
                    "probabilities": voice.probabilities,
                })
            })
            .collect();
        assert_eq!(heard.len(), starts.len());
        assert_moved_back(solve(
            json!({"subtitleText": late, "windows": heard, "bridges": []}),
        ));
    }

    #[test]
    #[ignore = "needs libmpv and FLUXA_TEST_SYNC"]
    fn late_subtitles_move_back_onto_an_embedded_track() {
        let (movie, late) = media();
        let (starts, length) = windows(420.0);
        let reference: String = starts
            .iter()
            .rev()
            .filter_map(|start| {
                mpv::extract_subtitle(&movie, "1", *start, length)
                    .recv()
                    .ok()?
            })
            .map(|subtitle| subtitle.text)
            .collect();
        assert_moved_back(solve(
            json!({"subtitleText": late, "referenceText": reference}),
        ));
    }
}
