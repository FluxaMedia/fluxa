use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::Value;
use web_time::Instant;

use crate::{
    DeviceOpener, ExtractedSubtitle, PlaybackStats, SpeechEnergy, Thumbnail, ThumbnailPlan,
    ThumbnailProgress, TrackSelection, VideoBackend, VideoCommand, VideoStatus, VideoTrack, VoiceActivity,
};

const TICK: Duration = Duration::from_millis(4);
const STATUS_INTERVAL: Duration = Duration::from_millis(30);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
const DIALOGUE_KEPT: usize = 256;
const STATS_INTERVAL: Duration = Duration::from_millis(500);

pub type Wake = Arc<dyn Fn() + Send + Sync>;

enum Request {
    Aspect(f32),
    Load {
        generation: u64,
        instance: wgpu::Instance,
        device: wgpu::Device,
        url: String,
        preview: bool,
        start: Option<f64>,
    },
    Stop {
        generation: u64,
    },
    Reap,
    Configure(Value),
    Command(VideoCommand),
    Place(Option<[f32; 4]>),
    MediaSession(Value),
    Thumbnails(ThumbnailPlan),
    RequestThumbnail(f64),
    ReleaseStart,
    AudioLanguages(Vec<String>),
    Analyze {
        url: String,
        start: f64,
        length: f64,
        reply: Sender<Option<SpeechEnergy>>,
    },
    Listen {
        url: String,
        start: f64,
        length: f64,
        reply: Sender<Option<VoiceActivity>>,
    },
    Extract {
        url: String,
        track: String,
        start: f64,
        length: f64,
        reply: Sender<Option<ExtractedSubtitle>>,
    },
}

#[derive(Default)]
struct Snapshot {
    generation: u64,
    status: Option<VideoStatus>,
    tracks: Vec<VideoTrack>,
    tracks_version: u64,
    subtitle: Option<String>,
    line: Option<String>,
    dialogue: VecDeque<String>,
    past_lines: Option<String>,
    stats: Option<PlaybackStats>,
    progress: Option<ThumbnailProgress>,
    thumbnails: VecDeque<Thumbnail>,
    view: Option<wgpu::TextureView>,
}

#[derive(Default)]
struct Shared {
    snapshot: Mutex<Snapshot>,
    latest: AtomicU64,
    stats_wanted: AtomicBool,
    dialogue_wanted: AtomicBool,
    lines_wanted: AtomicBool,
}

impl Shared {
    fn snapshot(&self) -> MutexGuard<'_, Snapshot> {
        self.snapshot
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

pub struct ThreadedVideo {
    requests: Option<Sender<Request>>,
    worker: Option<JoinHandle<()>>,
    shared: Arc<Shared>,
    generation: u64,
    loaded: bool,
    retiring: bool,
    start: Option<f64>,
    aspect: f32,
    device_opener: Option<DeviceOpener>,
    previews: bool,
    passthrough: bool,
    frame_driven: bool,
    starts_at: bool,
}

impl ThreadedVideo {
    pub fn new(backend: impl VideoBackend + 'static, wake: Option<Wake>) -> Self {
        let shared = Arc::new(Shared::default());
        let device_opener = backend.device_opener();
        let previews = backend.previews();
        let passthrough = backend.passthrough();
        let frame_driven = backend.frame_driven();
        let starts_at = backend.starts_at();
        let (requests, inbox) = mpsc::channel();
        let worker = Worker {
            backend: Box::new(backend),
            shared: shared.clone(),
            wake,
            device: None,
            plan_enabled: false,
            tracks_dirty: false,
            track_count: 0,
            polled: None,
            progressed: None,
            measured: None,
        };
        let worker = std::thread::Builder::new()
            .name("fluxa-video".to_owned())
            .spawn(move || worker.run(inbox))
            .inspect_err(|error| eprintln!("fluxa: no video thread: {error}"))
            .ok();
        Self {
            requests: Some(requests),
            worker,
            shared,
            generation: 0,
            loaded: false,
            retiring: false,
            start: None,
            aspect: 0.0,
            device_opener,
            previews,
            passthrough,
            frame_driven,
            starts_at,
        }
    }

    fn send(&self, request: Request) {
        if let Some(requests) = self.requests.as_ref() {
            let _ = requests.send(request);
        }
    }

    fn supersede(&mut self) -> u64 {
        self.generation += 1;
        self.shared.latest.store(self.generation, Ordering::Release);
        self.shared.stats_wanted.store(false, Ordering::Release);
        self.generation
    }

    fn open(&mut self, instance: &wgpu::Instance, device: &wgpu::Device, url: &str, preview: bool) {
        self.loaded = true;
        let request = Request::Load {
            generation: self.supersede(),
            instance: instance.clone(),
            device: device.clone(),
            url: url.to_owned(),
            preview,
            start: if preview { None } else { self.start.take() },
        };
        self.send(request);
    }

    fn current(&self) -> Option<MutexGuard<'_, Snapshot>> {
        let snapshot = self.shared.snapshot();
        (snapshot.generation == self.generation).then_some(snapshot)
    }
}

impl Drop for ThreadedVideo {
    fn drop(&mut self) {
        self.requests = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl VideoBackend for ThreadedVideo {
    fn device_opener(&self) -> Option<DeviceOpener> {
        self.device_opener.clone()
    }

    fn load(&mut self, instance: &wgpu::Instance, device: &wgpu::Device, url: &str) {
        self.open(instance, device, url, false);
    }

    fn load_preview(&mut self, instance: &wgpu::Instance, device: &wgpu::Device, url: &str) {
        self.open(instance, device, url, true);
    }

    fn configure(&mut self, settings: &Value) {
        self.send(Request::Configure(settings.clone()));
    }

    fn previews(&self) -> bool {
        self.previews
    }

    fn place_preview(&mut self, rect: Option<[f32; 4]>) {
        self.send(Request::Place(rect));
    }

    fn display_aspect(&mut self, aspect: f32) {
        if (self.aspect - aspect).abs() > 0.01 {
            self.aspect = aspect;
            self.send(Request::Aspect(aspect));
        }
    }

    fn preview_needs_render(&self) -> bool {
        self.current()
            .is_some_and(|snapshot| snapshot.view.is_some())
    }

    fn stop(&mut self) {
        self.retiring |= std::mem::take(&mut self.loaded);
        self.start = None;
        let generation = self.supersede();
        self.send(Request::Stop { generation });
    }

    fn closing(&self) -> bool {
        self.retiring
    }

    fn reap(&mut self) {
        if std::mem::take(&mut self.retiring) {
            self.send(Request::Reap);
        }
    }

    fn media_session(&mut self, plan: &Value) {
        self.send(Request::MediaSession(plan.clone()));
    }

    fn command(&mut self, command: VideoCommand) {
        if let VideoCommand::SelectTracks(selection) = &command
            && let Some(mut snapshot) = self.current()
        {
            mark_selected(&mut snapshot.tracks, selection);
        }
        self.send(Request::Command(command));
    }

    fn render(&mut self, _device: &wgpu::Device) -> Option<wgpu::TextureView> {
        self.current()?.view.take()
    }

    fn status(&mut self) -> VideoStatus {
        self.current()
            .and_then(|snapshot| snapshot.status.clone())
            .unwrap_or_else(|| VideoStatus {
                volume: 100.0,
                ..VideoStatus::default()
            })
    }

    fn tracks(&mut self) -> Vec<VideoTrack> {
        self.current()
            .map(|snapshot| snapshot.tracks.clone())
            .unwrap_or_default()
    }

    fn tracks_version(&self) -> u64 {
        self.current()
            .map_or(0, |snapshot| snapshot.tracks_version)
    }

    fn track_count(&mut self) -> usize {
        self.current().map_or(0, |snapshot| snapshot.tracks.len())
    }

    fn audio_languages(&mut self, languages: Vec<String>) {
        self.send(Request::AudioLanguages(languages));
    }

    fn analyze_audio(
        &mut self,
        url: &str,
        start: f64,
        length: f64,
    ) -> Option<Receiver<Option<SpeechEnergy>>> {
        let (reply, receiver) = mpsc::channel();
        self.send(Request::Analyze {
            url: url.to_owned(),
            start,
            length,
            reply,
        });
        Some(receiver)
    }

    fn analyze_voice(
        &mut self,
        url: &str,
        start: f64,
        length: f64,
    ) -> Option<Receiver<Option<VoiceActivity>>> {
        let (reply, receiver) = mpsc::channel();
        self.send(Request::Listen {
            url: url.to_owned(),
            start,
            length,
            reply,
        });
        Some(receiver)
    }

    fn extract_subtitle(
        &mut self,
        url: &str,
        track: &str,
        start: f64,
        length: f64,
    ) -> Option<Receiver<Option<ExtractedSubtitle>>> {
        let (reply, receiver) = mpsc::channel();
        self.send(Request::Extract {
            url: url.to_owned(),
            track: track.to_owned(),
            start,
            length,
            reply,
        });
        Some(receiver)
    }

    fn thumbnails(&mut self, plan: &ThumbnailPlan) {
        self.send(Request::Thumbnails(plan.clone()));
    }

    fn starts_at(&self) -> bool {
        self.starts_at
    }

    fn start_at(&mut self, seconds: f64) -> bool {
        self.start = self.starts_at.then_some(seconds);
        self.starts_at
    }

    fn thumbnail_progress(&mut self) -> Option<ThumbnailProgress> {
        self.current()?.progress
    }

    fn release_start(&mut self) {
        self.send(Request::ReleaseStart);
    }

    fn request_thumbnail(&mut self, time: f64) {
        self.send(Request::RequestThumbnail(time));
    }

    fn take_thumbnail(&mut self) -> Option<Thumbnail> {
        self.current()?.thumbnails.pop_front()
    }

    fn passthrough(&self) -> bool {
        self.passthrough
    }

    fn frame_driven(&self) -> bool {
        self.frame_driven
    }

    fn stats(&mut self) -> Option<PlaybackStats> {
        self.shared.stats_wanted.store(true, Ordering::Release);
        self.current()?.stats.clone()
    }

    fn subtitle(&mut self) -> Option<String> {
        self.current()?.subtitle.clone()
    }

    fn past_lines(&mut self) -> Option<String> {
        let found = self.current()?.past_lines.take();
        self.shared.lines_wanted.store(found.is_none(), Ordering::Release);
        found
    }

    fn dialogue(&mut self) -> Vec<String> {
        self.shared.dialogue_wanted.store(true, Ordering::Release);
        self.current()
            .map(|mut snapshot| snapshot.dialogue.drain(..).collect())
            .unwrap_or_default()
    }
}

fn mark_selected(tracks: &mut [VideoTrack], selection: &TrackSelection) {
    for track in tracks {
        let chosen = if track.subtitle {
            selection.subtitle.as_ref()
        } else {
            selection.audio.as_ref()
        };
        if let Some(id) = chosen {
            track.selected = &track.id == id;
        } else if track.subtitle && selection.subtitles_off {
            track.selected = false;
        }
    }
}

struct Worker {
    backend: Box<dyn VideoBackend>,
    shared: Arc<Shared>,
    wake: Option<Wake>,
    device: Option<wgpu::Device>,
    plan_enabled: bool,
    tracks_dirty: bool,
    track_count: usize,
    polled: Option<Instant>,
    progressed: Option<Instant>,
    measured: Option<Instant>,
}

fn due(at: &mut Option<Instant>, interval: Duration) -> bool {
    let due = at.is_none_or(|at| at.elapsed() >= interval);
    if due {
        *at = Some(Instant::now());
    }
    due
}

impl Worker {
    fn run(mut self, inbox: Receiver<Request>) {
        loop {
            let first = if self.device.is_some() {
                match inbox.recv_timeout(TICK) {
                    Ok(request) => Some(request),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match inbox.recv() {
                    Ok(request) => Some(request),
                    Err(_) => break,
                }
            };
            for request in first.into_iter().chain(inbox.try_iter()) {
                self.handle(request);
            }
            self.pump();
        }
        self.backend.stop();
        self.backend.reap();
    }

    fn handle(&mut self, request: Request) {
        match request {
            Request::Load {
                generation,
                instance,
                device,
                url,
                preview,
                start,
            } => {
                if generation < self.shared.latest.load(Ordering::Acquire) {
                    return;
                }
                self.reset(generation);
                if let Some(seconds) = start {
                    self.backend.start_at(seconds);
                }
                let started = Instant::now();
                if preview {
                    self.backend.load_preview(&instance, &device, &url);
                } else {
                    self.backend.load(&instance, &device, &url);
                }
                eprintln!("fluxa: player opened in {:?}", started.elapsed());
                self.device = Some(device);
            }
            Request::Stop { generation } => {
                self.reset(generation);
                self.device = None;
                self.backend.stop();
            }
            Request::Reap => {
                let started = Instant::now();
                self.backend.reap();
                eprintln!("fluxa: player reaped in {:?}", started.elapsed());
            }
            Request::Configure(settings) => self.backend.configure(&settings),
            Request::Command(command) => {
                self.tracks_dirty |= matches!(
                    command,
                    VideoCommand::SelectTracks(_) | VideoCommand::Mpv(_)
                );
                self.backend.command(command);
            }
            Request::Place(rect) => self.backend.place_preview(rect),
            Request::Aspect(aspect) => self.backend.display_aspect(aspect),
            Request::MediaSession(plan) => self.backend.media_session(&plan),
            Request::Thumbnails(plan) => {
                self.plan_enabled = plan.enabled;
                self.backend.thumbnails(&plan);
            }
            Request::RequestThumbnail(time) => self.backend.request_thumbnail(time),
            Request::ReleaseStart => self.backend.release_start(),
            Request::AudioLanguages(languages) => self.backend.audio_languages(languages),
            Request::Analyze {
                url,
                start,
                length,
                reply,
            } => forward(self.backend.analyze_audio(&url, start, length), reply),
            Request::Listen {
                url,
                start,
                length,
                reply,
            } => forward(self.backend.analyze_voice(&url, start, length), reply),
            Request::Extract {
                url,
                track,
                start,
                length,
                reply,
            } => forward(
                self.backend.extract_subtitle(&url, &track, start, length),
                reply,
            ),
        }
    }

    fn reset(&mut self, generation: u64) {
        self.tracks_dirty = true;
        self.track_count = 0;
        self.polled = None;
        self.progressed = None;
        self.measured = None;
        *self.shared.snapshot() = Snapshot {
            generation,
            ..Snapshot::default()
        };
    }

    fn pump(&mut self) {
        let mut changed = false;
        if let Some(device) = self.device.as_ref()
            && let Some(view) = self.backend.render(device)
        {
            self.shared.snapshot().view = Some(view);
            changed = true;
        }
        if due(&mut self.polled, STATUS_INTERVAL) {
            changed |= self.poll();
        }
        if changed && let Some(wake) = self.wake.as_ref() {
            wake();
        }
    }

    fn poll(&mut self) -> bool {
        let status = self.backend.status();
        if self.device.is_none() {
            self.shared.snapshot().status = Some(status);
            return false;
        }
        let (changed, first_frame) = {
            let snapshot = self.shared.snapshot();
            let previous = snapshot.status.as_ref();
            let had_frame = previous.is_some_and(|previous| previous.has_frame);
            let failed = previous.is_some_and(|previous| previous.error.is_some());
            (
                had_frame != status.has_frame || failed != status.error.is_some(),
                status.has_frame && !had_frame,
            )
        };
        let count = self.backend.track_count();
        let tracks = (first_frame || self.tracks_dirty || count != self.track_count).then(|| {
            self.tracks_dirty = false;
            self.track_count = count;
            self.backend.tracks()
        });
        let subtitle = self.backend.subtitle();
        let line = self
            .shared
            .dialogue_wanted
            .load(Ordering::Acquire)
            .then(|| self.backend.dialogue().pop())
            .flatten();
        let past_lines = self
            .shared
            .lines_wanted
            .load(Ordering::Acquire)
            .then(|| self.backend.past_lines())
            .flatten();
        let progress = (self.plan_enabled && due(&mut self.progressed, PROGRESS_INTERVAL))
            .then(|| self.backend.thumbnail_progress());
        let thumbnail = self.backend.take_thumbnail();
        let stats = (self.shared.stats_wanted.load(Ordering::Acquire)
            && due(&mut self.measured, STATS_INTERVAL))
        .then(|| self.backend.stats());
        let mut snapshot = self.shared.snapshot();
        if let Some(tracks) = tracks {
            snapshot.tracks = tracks;
            snapshot.tracks_version += 1;
        }
        if let Some(progress) = progress {
            snapshot.progress = progress;
        }
        if let Some(stats) = stats {
            snapshot.stats = stats;
        }
        snapshot.thumbnails.extend(thumbnail);
        snapshot.subtitle = subtitle;
        if past_lines.is_some() {
            self.shared.lines_wanted.store(false, Ordering::Release);
            snapshot.past_lines = past_lines;
        }
        if snapshot.line != line {
            snapshot.dialogue.extend(line.clone());
            let extra = snapshot.dialogue.len().saturating_sub(DIALOGUE_KEPT);
            snapshot.dialogue.drain(..extra);
            snapshot.line = line;
        }
        snapshot.status = Some(status);
        changed
    }
}

fn forward<T: Send + 'static>(source: Option<Receiver<T>>, reply: Sender<T>) {
    if let Some(source) = source {
        std::thread::spawn(move || {
            if let Ok(value) = source.recv() {
                let _ = reply.send(value);
            }
        });
    }
}
