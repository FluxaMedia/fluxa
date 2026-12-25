use super::menu::{self, Menu};
use super::*;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, TryRecvError};

const WINDOW_SECONDS: f64 = 90.0;
const WINDOW_POSITIONS: [f64; 3] = [0.1, 0.45, 0.75];
const AUTO_MIN_DURATION: f64 = 600.0;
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
    fixes: HashMap<String, Option<Fix>>,
    shown: Option<Shown>,
    polled: Option<Instant>,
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
    kind: Kind,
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
        pending: Option<Receiver<Option<String>>>,
        collected: String,
    },
    Audio {
        starts: Vec<f64>,
        length: f64,
        pending: Option<Receiver<Option<VoiceActivity>>>,
        windows: Vec<Value>,
        fetching: Vec<Receiver<Option<String>>>,
        bridges: Vec<String>,
        embedded: String,
    },
    Matching(Receiver<Option<Fix>>),
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Manual,
    Reference(usize),
    Audio,
    Auto,
}

enum Step {
    Wait,
    Done,
}

pub(super) fn active_url(player: &PlayerSession) -> Option<String> {
    let track = player
        .tracks
        .iter()
        .find(|track| track.subtitle && track.selected && track.external)?;
    let listed = &player.overlay.addon_subtitles;
    listed
        .iter()
        .find(|entry| entry["label"].as_str() == track.title.as_deref())
        .or_else(|| (listed.len() == 1).then(|| &listed[0]))?["url"]
        .as_str()
        .map(str::to_owned)
}

pub(super) fn references(player: &PlayerSession, language: &str) -> Vec<(usize, String)> {
    let mut labels: Vec<(usize, String)> = player
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| track.subtitle && !track.external)
        .map(|(index, track)| {
            let code = track.language.as_deref().filter(|code| !code.is_empty());
            let label = match code.and_then(menu::language_key) {
                Some(key) => fluxa_ui::localized(key, language),
                None => code
                    .or(track.title.as_deref())
                    .unwrap_or("Subtitle")
                    .to_uppercase(),
            };
            (index, label)
        })
        .collect();
    let totals: Vec<usize> = labels
        .iter()
        .map(|(_, label)| labels.iter().filter(|(_, other)| other == label).count())
        .collect();
    let mut seen: Vec<String> = Vec::new();
    for ((_, label), total) in labels.iter_mut().zip(totals) {
        if total > 1 {
            let nth = seen.iter().filter(|prev| *prev == label).count() + 1;
            seen.push(label.clone());
            *label = format!("{label} {nth}");
        }
    }
    labels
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

fn embedded_stage(player: &PlayerSession, index: Option<usize>) -> Option<Stage> {
    let usable = |track: &&VideoTrack| {
        track.subtitle
            && !track.external
            && !track
                .title
                .as_deref()
                .is_some_and(|title| title.to_ascii_lowercase().contains("forced"))
    };
    let track = match index {
        Some(index) => player.tracks.get(index),
        None => player
            .tracks
            .iter()
            .filter(usable)
            .find(|track| english(track.language.as_deref()))
            .or_else(|| player.tracks.iter().find(usable)),
    }?;
    let (starts, length) = windows(player.status.duration);
    Some(Stage::Embedded {
        track: track.id.clone(),
        starts,
        length,
        pending: None,
        collected: String::new(),
    })
}

fn audio_stage(player: &PlayerSession, active: &str, embedded: String) -> Stage {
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
        embedded,
    }
}

pub(super) fn begin(state: &mut RendererState, kind: Kind) {
    if let (Some(video), Some(player)) = (state.video.as_mut(), state.player.as_mut()) {
        player.tracks = video.tracks();
    }
    let extracts = state
        .video
        .as_ref()
        .is_some_and(|video| video.extracts_subtitles());
    let Some(player) = state.player.as_mut() else {
        return;
    };
    let Some(url) = active_url(player) else {
        say(player, "player.sync_unavailable", None);
        return;
    };
    let stage = match kind {
        Kind::Manual => Some(Stage::Loading),
        Kind::Reference(index) => extracts
            .then(|| embedded_stage(player, Some(index)))
            .flatten(),
        Kind::Audio => Some(audio_stage(player, &url, String::new())),
        Kind::Auto => extracts
            .then(|| embedded_stage(player, None))
            .flatten()
            .or_else(|| Some(audio_stage(player, &url, String::new()))),
    };
    let Some(stage) = stage else {
        say(player, "player.sync_unavailable", None);
        return;
    };
    player.sync.captured = player.status.position;
    player.sync.job = Some(Job {
        kind,
        subtitle: crate::playback::trailer::fetch_text(&url),
        url,
        text: None,
        stage,
    });
    say(player, "player.sync_loading", None);
}

pub(super) fn reset(state: &mut RendererState) {
    if let Some(player) = state.player.as_mut() {
        keep_hands_off(player);
        player.subtitle_delay = 0.0;
        player.sync.auto.clear();
        say(player, "player.sync_reset_done", None);
    }
    menu::mpv(state, "sub-delay", "0");
    menu::mpv(state, "sub-speed", "1");
}

fn keep_hands_off(player: &mut PlayerSession) {
    player.sync.job = None;
    player.sync.shown = None;
    if let Some(url) = active_url(player) {
        player.sync.fixes.insert(url, None);
    }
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
    keep_hands_off(player);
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
    if let Some(known) = player.sync.fixes.get(&url) {
        if let Some(fix) = known.clone() {
            show(state, url, fix);
        }
        return;
    }
    if player.sync.job.is_none()
        && player.status.duration >= AUTO_MIN_DURATION
        && player.subtitle_delay == 0.0
    {
        begin(state, Kind::Auto);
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
    match advance(state, &mut job) {
        Step::Wait => {
            if let Some(player) = state.player.as_mut() {
                player.sync.job = Some(job);
            }
        }
        Step::Done => {
            if job.kind == Kind::Auto
                && let Some(player) = state.player.as_mut()
            {
                player.sync.fixes.entry(job.url).or_insert(None);
            }
        }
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
                collected.push_str(&text);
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
    let collected = std::mem::take(collected);
    if job.kind == Kind::Auto {
        let Some(player) = state.player.as_ref() else {
            return Step::Done;
        };
        job.stage = audio_stage(player, &job.url, collected);
        return Step::Wait;
    }
    let Some(text) = job.text.as_deref() else {
        return Step::Wait;
    };
    job.stage = Stage::Matching(estimate(
        json!({"subtitleText": text, "referenceText": collected}),
    ));
    Step::Wait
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
        embedded,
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
    if windows.is_empty() && embedded.is_empty() {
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
        "referenceText": embedded,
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
    if job.kind == Kind::Auto && player.subtitle_delay != 0.0 {
        return Step::Done;
    }
    player.sync.fixes.insert(job.url.clone(), Some(fix.clone()));
    let delay = fix.delay(fix.segment(player.status.position));
    say(player, "player.sync_applied", Some(format!("{delay:+.1}s")));
    if job.kind != Kind::Auto {
        player.panel = Some(Panel::Menu(Menu::Sync));
    }
    show(state, job.url.clone(), fix);
    Step::Done
}
