use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
use web_time::Instant;

use std::sync::mpsc::{Receiver, channel};

use crate::playback::voice;
use crate::{
    ExtractedSubtitle, PlaybackStats, SpeechEnergy, Thumbnail, ThumbnailPlan, ThumbnailProgress,
    TrackSelection, VideoCommand, VideoStatus, VideoTrack, VoiceActivity,
};

const THUMBNAIL_WIDTH: &str = "320";
const THUMBNAIL_RETRY: Duration = Duration::from_millis(150);
const THUMBNAIL_PATIENCE: Duration = Duration::from_secs(4);

pub fn thumbnail_url(url: &str) -> String {
    if url.contains("/stream/fname") {
        format!("{url}&role=auxiliary")
    } else {
        url.to_owned()
    }
}

pub fn list_tracks(client: &fluxa_mpv::MpvClientHandle) -> Vec<VideoTrack> {
    [("audio", false), ("sub", true)]
        .into_iter()
        .flat_map(|(kind, subtitle)| {
            client
                .track_options(kind)
                .into_iter()
                .map(move |option| VideoTrack {
                    id: option.id,
                    subtitle,
                    language: option.lang,
                    title: Some(option.label),
                    selected: option.selected,
                    external: option.external,
                    forced: option.forced,
                    commentary: option.commentary,
                    format: option.format,
                })
        })
        .collect()
}

pub fn set_fit(client: &fluxa_mpv::MpvClientHandle, mode: &str) -> Result<(), String> {
    let (keepaspect, panscan) = match mode {
        "fill" => ("yes", "1"),
        "stretch" => ("no", "0"),
        "original" => ("yes", "0"),
        _ => ("yes", "0"),
    };
    client.command_args(&["set", "keepaspect", keepaspect])?;
    client.command_args(&["set", "panscan", panscan])
}

/// Nothing here waits for mpv: its core can be busy for 0.4 s, and this is the
/// thread of the UI. mpv runs the commands in the order they are sent, which is
/// also why none of them may go another way.
pub fn command(client: &fluxa_mpv::MpvClientHandle, command: VideoCommand) -> Result<(), String> {
    match command {
        VideoCommand::TogglePause => client.command_args(&["cycle", "pause"]),
        VideoCommand::ToggleMute => client.command_args(&["cycle", "mute"]),
        VideoCommand::Seek(delta) => client.command_args(&["seek", &delta.to_string(), "relative"]),
        VideoCommand::SeekTo(position) => {
            client.command_args(&["seek", &format!("{position:.3}"), "absolute+exact"])
        }
        VideoCommand::SelectTracks(selection) => select_tracks(client, &selection),
        VideoCommand::SetVolume(volume) => {
            client.command_args(&["set", "volume", &volume.to_string()])
        }
        VideoCommand::SetSpeed(rate) => client.command_args(&["set", "speed", &rate.to_string()]),
        VideoCommand::MpvLater(args) | VideoCommand::Mpv(args) => {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            client.command_args(&args)
        }
        VideoCommand::Fit(mode) => set_fit(client, &mode),
        VideoCommand::Shaders(_) | VideoCommand::Motion(_) => Ok(()),
    }
}

pub fn select_tracks(
    client: &fluxa_mpv::MpvClientHandle,
    selection: &TrackSelection,
) -> Result<(), String> {
    if let Some(audio) = &selection.audio {
        client.select_track("aid", audio)?;
    }
    match (&selection.subtitle, selection.subtitles_off) {
        (Some(subtitle), _) => {
            if client.secondary_subtitle().as_ref() == Some(subtitle) {
                client.select_track("secondary-sid", "no")?;
            }
            client.select_track("sid", subtitle)?
        }
        (None, true) => client.select_track("sid", "no")?,
        (None, false) => {}
    }
    let secondary = selection.secondary_subtitle.as_deref().unwrap_or("no");
    client.select_track("secondary-sid", secondary)
}

/// `playing`: does not wait for mpv, whose core may be busy, and so cannot tell
/// whether this libmpv has thumbnails.
pub fn enable_thumbnails(
    client: &fluxa_mpv::MpvClientHandle,
    url: &str,
    plan: &ThumbnailPlan,
    playing: bool,
) -> bool {
    let set = |name: &str, value: &str| {
        if playing {
            client.command_args(&["set", name, value])
        } else {
            client.set_option(name, value)
        }
    };
    if !plan.enabled {
        let _ = set("thumbnails", "no");
        return false;
    }
    let source = plan
        .url
        .clone()
        .filter(|source| source != url)
        .unwrap_or_else(|| thumbnail_url(url));
    let external = if source != url { source.as_str() } else { "" };
    if set("thumbnail-url", external).is_err() {
        return false;
    }
    if !external.is_empty() {
        let headers = plan
            .headers
            .iter()
            .map(|(name, value)| format!("{name}: {value}").replace(',', "\\,"))
            .collect::<Vec<_>>()
            .join(",");
        let _ = set("thumbnail-http-header-fields", &headers);
    }
    let tuning = [
        ("thumbnail-width", Some(THUMBNAIL_WIDTH.to_owned())),
        (
            "thumbnail-interval",
            Some(plan.interval.max(5.0).to_string()),
        ),
        (
            "thumbnail-keyframes",
            Some(if plan.keyframes { "yes" } else { "no" }.to_owned()),
        ),
        (
            "thumbnail-sweep",
            Some(if plan.sheet { "yes" } else { "no" }.to_owned()),
        ),
        ("thumbnail-delay", Some("0".to_owned())),
        (
            "thumbnail-cache",
            Some(plan.cache.clone().unwrap_or_default()),
        ),
    ];
    for (name, value) in tuning {
        if let Some(value) = value {
            let _ = set(name, &value);
        }
    }
    match set("thumbnails", "yes") {
        Ok(()) => true,
        Err(error) => {
            eprintln!("[fluxa] seek thumbnails unavailable: {error}");
            false
        }
    }
}

#[derive(Default)]
pub struct SeekPreview {
    wanted: Option<(f64, Instant)>,
    tried: Option<Instant>,
    /// Questions mpv has not answered yet.
    asked: usize,
}

impl SeekPreview {
    pub fn request(&mut self, client: &fluxa_mpv::MpvClientHandle, time: f64) {
        self.wanted = Some((time, Instant::now()));
        self.attempt(client);
    }

    pub fn take(&mut self, client: &mut fluxa_mpv::MpvClientHandle) -> Option<Thumbnail> {
        let mut ready = None;
        while ready.is_none()
            && let Some((time, found)) = client.take_thumbnail()
        {
            self.asked = self.asked.saturating_sub(1);
            ready = self.accept(time, found);
        }
        let due = self.tried.is_none_or(|at| at.elapsed() >= THUMBNAIL_RETRY);
        if due && self.asked == 0 && self.wanted.is_some() {
            self.attempt(client);
        }
        ready
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The answer for `time`, unless another picture is wanted by now.
    fn accept(&mut self, time: f64, found: Option<fluxa_mpv::SeekThumbnail>) -> Option<Thumbnail> {
        let found = found?;
        let (_, since) = self.wanted.filter(|(wanted, _)| *wanted == time)?;
        crate::host_log(format!(
            "seek picture for {time:.1} s: from {:.1} s, after {} ms",
            found.time,
            since.elapsed().as_millis()
        ));
        if found.exact {
            self.wanted = None;
        }
        Some(Thumbnail {
            time: found.time,
            size: [found.width, found.height],
            rgba: found.rgba,
        })
    }

    fn attempt(&mut self, client: &fluxa_mpv::MpvClientHandle) {
        let Some((time, since)) = self.wanted else {
            return;
        };
        if since.elapsed() >= THUMBNAIL_PATIENCE {
            self.wanted = None;
            return;
        }
        self.tried = Some(Instant::now());
        self.asked += usize::from(client.ask_thumbnail(time));
    }
}

#[derive(Default)]
pub struct Chapters {
    list: Vec<(f64, String)>,
}

impl Chapters {
    fn update(&mut self, client: &mut fluxa_mpv::MpvClientHandle) {
        if let Some(list) = client.take_chapters() {
            self.list = list;
        }
    }

    pub fn list(&self) -> &[(f64, String)] {
        &self.list
    }
}

pub fn buffering(position: &fluxa_mpv::PlayerPositionStatus) -> Option<f32> {
    let number = |value: Option<&String>| value.and_then(|value| value.parse::<f32>().ok());
    if position.paused_for_cache.as_deref() == Some("yes")
        && let Some(state) = number(position.cache_buffering_state.as_ref())
    {
        return Some(state / 100.0);
    }
    number(position.demuxer_cache_duration.as_ref())
        .filter(|seconds| *seconds > 0.0)
        .map(|seconds| (seconds / 5.0).min(1.0))
}

pub fn status(
    client: &mut fluxa_mpv::MpvClientHandle,
    has_frame: bool,
    chapters: &Chapters,
    error: Option<String>,
) -> VideoStatus {
    let position = client.fast_position_status();
    let status = client.cached_static_status();
    let number = |value: Option<&str>| value.and_then(|value| value.parse().ok());
    VideoStatus {
        position: number(position.time_pos.as_deref()).unwrap_or(0.0),
        duration: number(status.duration.as_deref()).unwrap_or(0.0),
        paused: status.pause.as_deref() == Some("yes"),
        muted: status.mute.as_deref() == Some("yes"),
        volume: number(status.volume.as_deref()).unwrap_or(100.0),
        has_frame: has_frame && client.video_visible(),
        error,
        chapters: chapters.list().to_vec(),
        buffering: buffering(&position),
        stalled: position.paused_for_cache.as_deref() == Some("yes"),
        seeking: position.seeking.as_deref() == Some("yes"),
        buffered: number(position.demuxer_cache_duration.as_deref()).unwrap_or(0.0),
        ended: status.eof_reached.as_deref() == Some("yes"),
    }
}

/// From mpv's last answers, and asks for the next ones: none of this waits.
pub fn stats(client: &mut fluxa_mpv::MpvClientHandle) -> PlaybackStats {
    client.ask_stats();
    let status = client.status();
    let node = |name: &str| {
        client
            .answer(name)
            .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
            .and_then(|value| value.as_object().cloned())
    };
    let dovi = node("dolby-vision-summary").map(|mut summary| {
        summary.extend(node("dolby-vision-status").unwrap_or_default());
        serde_json::Value::Object(summary)
    });
    let number = |value: &Option<String>| value.as_deref().and_then(|v| v.parse::<f64>().ok());
    let count = |value: &Option<String>| number(value).map(|v| v as u64);
    let text = |value: &Option<String>| value.clone().filter(|v| !v.is_empty());
    let size = |name: &str| client.answer(name)?.parse::<u32>().ok();
    PlaybackStats {
        container: text(&status.file_format),
        video_codec: text(&status.video_codec),
        hwdec: text(&status.hwdec_current),
        width: number(&status.width).map(|v| v as u32),
        height: number(&status.height).map(|v| v as u32),
        fps: number(&status.fps),
        container_fps: number(&status.container_fps),
        display_fps: number(&status.display_fps),
        video_bitrate: number(&status.video_bitrate),
        primaries: text(&status.color_primaries),
        gamma: text(&status.color_gamma),
        out_primaries: text(&status.video_out_primaries),
        out_gamma: text(&status.video_out_gamma),
        peak: number(&status.sig_peak),
        audio_codec: text(&status.audio_codec),
        sample_rate: number(&status.audio_samplerate).map(|v| v as u32),
        channels: text(&status.audio_channels),
        audio_bitrate: number(&status.audio_bitrate),
        cache_seconds: number(&status.demuxer_cache_duration),
        cache_speed: number(&status.cache_speed),
        decoder_drops: count(&status.decoder_frame_drop_count),
        renderer_drops: count(&status.frame_drop_count),
        mistimed: count(&status.mistimed_frame_count),
        vo_delayed: count(&status.vo_delayed_frame_count),
        avsync: number(&status.avsync),
        dovi,
        video_decoder: client
            .answer("current-tracks/video/decoder")
            .filter(|name| !name.is_empty()),
        audio: node("audio-status").map(serde_json::Value::Object),
        output_width: size("osd-width"),
        output_height: size("osd-height"),
        tv_plane: node("tizen-video").map(serde_json::Value::Object),
        shaders: client
            .answer("glsl-shaders")
            .map(|list| !list.trim_matches(['[', ']', '"', ' ']).is_empty()),
    }
}

pub fn analyze_audio(url: &str, start: f64, length: f64) -> Receiver<Option<SpeechEnergy>> {
    let analysis = fluxa_mpv::analyze_speech(url, start, length);
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let energy = analysis.recv().ok().flatten().map(|energy| SpeechEnergy {
            start: energy.start,
            frame_seconds: energy.frame_seconds,
            energies: energy.energies,
        });
        let _ = sender.send(energy);
    });
    receiver
}

pub fn analyze_voice(url: &str, start: f64, length: f64) -> Receiver<Option<VoiceActivity>> {
    let url = url.to_owned();
    in_background(move || {
        let samples = fluxa_mpv::record(&url, start, length)?;
        Some(voice::detect(start, 1.0, &samples))
    })
}

pub fn extract_subtitle(
    url: &str,
    track: &str,
    start: f64,
    length: f64,
) -> Receiver<Option<ExtractedSubtitle>> {
    let (url, track) = (url.to_owned(), track.to_owned());
    in_background(move || {
        let lines = fluxa_mpv::subtitle_lines(&url, &track, start, length)?;
        if lines.is_empty() {
            return None;
        }
        let (timed, dialogue): (Vec<_>, Vec<_>) = lines
            .into_iter()
            .map(|line| ((line.start, line.end, line.text), line.ass))
            .unzip();
        Some(ExtractedSubtitle {
            text: voice::timed_text(&timed),
            dialogue: dialogue.into_iter().flatten().collect(),
        })
    })
}

fn in_background<T: Send + 'static>(
    work: impl FnOnce() -> Option<T> + Send + 'static,
) -> Receiver<Option<T>> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let _ = sender.send(work());
    });
    receiver
}

fn competes_with_startup(url: &str, plan: &ThumbnailPlan) -> bool {
    plan.enabled && !plan.hold && plan.url.as_deref().is_none_or(|source| source == url)
}

pub struct MpvSession {
    /// Where to start, until mpv is given the file.
    unopened: Option<Option<f64>>,
    client: fluxa_mpv::MpvClientHandle,
    url: String,
    preview: bool,
    plan: ThumbnailPlan,
    chapters: Chapters,
    seek_preview: SeekPreview,
    restarted: bool,
    thumbnails_wait: bool,
}

const KEPT_INDEXES: usize = 64;
static INDEX_DIR: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn keep_index_in(dir: PathBuf) {
    if INDEX_DIR.set(dir.clone()).is_ok() {
        std::thread::spawn(move || prune_indexes(&dir, KEPT_INDEXES));
    }
}

fn prune_indexes(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in files.into_iter().skip(keep) {
        let _ = std::fs::remove_file(path);
    }
}

impl MpvSession {
    pub fn open(
        client: fluxa_mpv::MpvClientHandle,
        url: &str,
        start_at: Option<f64>,
        preview: bool,
        plan: &ThumbnailPlan,
    ) -> Result<Self, String> {
        let mut session = Self::prepare(client, url, start_at, preview, plan)?;
        session.start()?;
        Ok(session)
    }

    /// A session whose file mpv opens only at `start`, for a render context
    /// that is still being made: a file that opens sooner gets no picture, and
    /// on Tizen the two could block the main loop for good.
    pub fn prepare(
        mut client: fluxa_mpv::MpvClientHandle,
        url: &str,
        start_at: Option<f64>,
        preview: bool,
        plan: &ThumbnailPlan,
    ) -> Result<Self, String> {
        let thumbnails_wait = !preview && competes_with_startup(url, plan);
        if thumbnails_wait {
            let _ = client.set_option("thumbnails", "no");
        } else if !preview {
            let active = enable_thumbnails(&client, url, plan, false);
            client.hold_start(plan.hold && active);
            if active && plan.url.as_deref().is_some_and(|source| source != url) {
                let _ = client.reload_thumbnails();
            }
        }
        let index = INDEX_DIR.get().filter(|_| !preview);
        let _ = client.set_option(
            "curl-index-cache",
            &index.map_or_else(Default::default, |dir| dir.to_string_lossy()),
        );
        Ok(Self {
            client,
            url: url.to_owned(),
            unopened: Some(start_at),
            preview,
            plan: plan.clone(),
            chapters: Chapters::default(),
            seek_preview: SeekPreview::default(),
            restarted: false,
            thumbnails_wait,
        })
    }

    /// Gives mpv the file. Only the first call does anything.
    pub fn start(&mut self) -> Result<(), String> {
        match self.unopened.take() {
            Some(start_at) => self.client.load(&self.url, start_at),
            None => Ok(()),
        }
    }

    pub fn client(&self) -> &fluxa_mpv::MpvClientHandle {
        &self.client
    }

    pub fn client_mut(&mut self) -> &mut fluxa_mpv::MpvClientHandle {
        &mut self.client
    }

    pub fn events(&mut self) -> Result<bool, String> {
        let mut loaded = false;
        for event in self.client.poll_events() {
            match event {
                fluxa_mpv::PlayerEvent::EndFile {
                    error: Some(error), ..
                } => {
                    for line in self.client.recent_log_lines() {
                        eprintln!("mpv: {line}");
                    }
                    return Err(error);
                }
                fluxa_mpv::PlayerEvent::FileLoaded => loaded = true,
                fluxa_mpv::PlayerEvent::PlaybackRestart => self.restarted = true,
                _ => {}
            }
        }
        self.chapters.update(&mut self.client);
        Ok(loaded)
    }

    pub fn take_restart(&mut self) -> bool {
        std::mem::take(&mut self.restarted)
    }

    pub fn command(&self, request: VideoCommand) -> Result<(), String> {
        command(&self.client, request)
    }

    pub fn track_count(&self) -> usize {
        self.client.track_count()
    }

    pub fn tracks(&self) -> Vec<VideoTrack> {
        list_tracks(&self.client)
    }

    pub fn status(&mut self, has_frame: bool, error: Option<String>) -> VideoStatus {
        let status = status(&mut self.client, has_frame, &self.chapters, error);
        if self.thumbnails_wait && status.has_frame && !status.stalled {
            self.thumbnails_wait = false;
            enable_thumbnails(&self.client, &self.url, &self.plan, true);
            let _ = self.client.reload_thumbnails();
        }
        status
    }

    pub fn past_lines(&mut self) -> Option<String> {
        self.client.subtitle_lines()
    }

    pub fn dialogue(&self) -> Vec<String> {
        self.client.dialogue().into_iter().collect()
    }

    pub fn tracks_version(&self) -> u64 {
        self.client.tracks_version()
    }

    pub fn stats(&mut self) -> PlaybackStats {
        stats(&mut self.client)
    }

    pub fn set_thumbnails(&mut self, plan: &ThumbnailPlan) {
        if self.plan == *plan {
            return;
        }
        self.plan = plan.clone();
        self.thumbnails_wait &= competes_with_startup(&self.url, plan);
        if self.preview || self.thumbnails_wait {
            return;
        }
        enable_thumbnails(&self.client, &self.url, plan, true);
        let _ = self.client.reload_thumbnails();
    }

    pub fn thumbnail_progress(&self) -> Option<ThumbnailProgress> {
        if self.preview {
            return None;
        }
        let (done, count) = self.client.thumbnail_progress()?;
        Some(ThumbnailProgress { done, count })
    }

    pub fn request_thumbnail(&mut self, time: f64) {
        if !self.preview {
            self.seek_preview.request(&self.client, time);
        }
    }

    pub fn take_thumbnail(&mut self) -> Option<Thumbnail> {
        if self.preview {
            return None;
        }
        self.seek_preview.take(&mut self.client)
    }

    pub fn release_start(&mut self) {
        self.client.release_start();
    }

    /// In its turn like every command: overtaking a `loadfile` still on its way, the
    /// file was opened after all, while closing.
    pub fn stop(&mut self) {
        let _ = self.client.command_args(&["stop"]);
        self.seek_preview.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_picture_of_another_place_is_not_shown() {
        let found = |time, exact| {
            Some(fluxa_mpv::SeekThumbnail {
                width: 1,
                height: 1,
                time,
                exact,
                rgba: vec![0; 4],
            })
        };
        let mut preview = SeekPreview::default();
        preview.wanted = Some((90.0, Instant::now()));
        assert!(preview.accept(10.0, found(10.0, true)).is_none());
        // Near the place: shown, and the exact one still wanted.
        assert!(preview.accept(90.0, found(88.5, false)).is_some());
        assert!(preview.accept(90.0, found(90.0, true)).is_some());
        assert!(preview.wanted.is_none());
        preview.clear();
        assert!(preview.accept(90.0, found(90.0, true)).is_none());
    }
}
