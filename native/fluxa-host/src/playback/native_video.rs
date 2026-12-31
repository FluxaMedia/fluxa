use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};

use crate::playback::audio::{mpv_options, video_plan};
use crate::playback::mpv::{self, MpvSession};
use crate::{
    ExtractedSubtitle, PlaybackStats, SpeechEnergy, Thumbnail, ThumbnailPlan, ThumbnailProgress,
    VideoBackend, VideoCommand, VideoStatus, VideoTrack, VoiceActivity,
};

#[cfg(target_os = "android")]
pub use fluxa_mpv::set_java_vm;

const BACKGROUND_SKIP: f64 = 10.0;

pub type MediaListener = Box<dyn Fn(Option<&Value>) + Send>;
pub type Placer = Box<dyn Fn(Option<[f32; 4]>) + Send>;

#[derive(Clone, Default)]
pub struct NativeStage(Arc<Mutex<Stage>>);

#[derive(Default)]
struct Stage {
    player: Option<Player>,
    url: Option<String>,
    resume: Option<f64>,
    start: Option<f64>,
    surface: Option<usize>,
    size: [u32; 2],
    settings: Value,
    audio_output: Value,
    plan: ThumbnailPlan,
    shaders: String,
    motion: String,
    fit: String,
    television: bool,
    software: bool,
    media: Value,
    error: Option<String>,
}

struct Player {
    session: MpvSession,
    _render: fluxa_mpv::MpvRenderState,
}

impl NativeStage {
    fn lock(&self) -> MutexGuard<'_, Stage> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_config_dir(&self, directory: PathBuf) {
        if let Err(error) = std::fs::create_dir_all(&directory) {
            eprintln!("fluxa: no mpv config folder: {error}");
        }
        fluxa_mpv::set_user_config_dir(directory);
    }

    pub fn set_television(&self, television: bool) {
        self.lock().television = television;
    }

    pub fn set_audio_output_json(&self, json: &str) {
        if let Ok(output) = serde_json::from_str(json) {
            self.lock().audio_output = output;
        }
    }

    pub fn attach_surface(&self, surface: usize, width: u32, height: u32) {
        let mut stage = self.lock();
        stage.surface = Some(surface);
        stage.size = [width, height];
        if let Some(player) = stage.player.as_ref() {
            if let Err(error) = attach(player.session.client(), surface) {
                eprintln!("fluxa: could not attach the video surface: {error}");
            }
            stage.resize();
            stage.apply_output();
        } else {
            stage.open();
        }
    }

    pub fn resize_surface(&self, width: u32, height: u32) {
        let mut stage = self.lock();
        stage.size = [width, height];
        stage.resize();
    }

    pub fn detach_surface(&self) {
        let mut stage = self.lock();
        stage.surface = None;
        if let Some(player) = stage.player.as_ref()
            && let Err(error) = detach(player.session.client())
        {
            eprintln!("fluxa: could not detach the video surface: {error}");
        }
    }

    pub fn stop(&self) {
        self.lock().stop();
    }

    pub fn reset_volume(&self) {
        let stage = self.lock();
        if let Some(player) = stage.player.as_ref() {
            let client = player.session.client();
            let _ = client.command(&["set", "volume", "100"]);
            let _ = client.command(&["set", "mute", "no"]);
        }
    }

    pub fn media_command(&self, command: &str, value: f64) {
        let mut stage = self.lock();
        let Some(player) = stage.player.as_mut() else {
            return;
        };
        let client = player.session.client_mut();
        let number = |name: &str| {
            client
                .query_property(name)
                .and_then(|value| value.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        let was_paused = client.query_property("pause").as_deref() == Some("yes");
        let duration = number("duration").max(0.0);
        let was_at = number("time-pos");
        let mut paused = was_paused;
        let mut position = was_at;
        match command {
            "play" => paused = false,
            "pause" | "stop" => paused = true,
            "seekTo" => position = value,
            "previous" => position = 0.0,
            "fastForward" => position += BACKGROUND_SKIP,
            "rewind" => position -= BACKGROUND_SKIP,
            _ => return,
        }
        position = position.clamp(0.0, duration);
        if paused != was_paused {
            let _ = client.user_command(if paused {
                "set pause yes"
            } else {
                "set pause no"
            });
        }
        if position != was_at {
            let _ = client.seek_to(position);
        }
        if stage.media.is_object() {
            stage.media["state"] = json!(if paused { "paused" } else { "playing" });
            stage.media["positionMs"] = json!((position * 1000.0) as u64);
        }
    }

    pub fn report_json(&self) -> String {
        let stage = self.lock();
        let client = stage.player.as_ref().map(|player| player.session.client());
        let text = |name: &str| client.and_then(|client| client.query_property(name));
        let number = |name: &str| {
            text(name)
                .and_then(|value| value.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        json!({
            "playing": stage.url.is_some(),
            "backgroundPlayback": stage.settings["backgroundPlayback"].as_bool().unwrap_or(false),
            "fit": stage.fit,
            "width": number("video-out-params/dw"),
            "height": number("video-out-params/dh"),
            "fps": number("container-fps"),
            "displayWidth": number("display-mode-hint/width"),
            "displayHeight": number("display-mode-hint/height"),
            "displayRate": number("display-mode-hint/refresh-rate"),
            "paused": text("pause").as_deref() == Some("yes"),
            "position": number("time-pos"),
            "duration": number("duration"),
            "media": stage.media,
        })
        .to_string()
    }
}

#[cfg(any(target_os = "android", target_vendor = "apple"))]
fn create(
    surface: Option<usize>,
    options: &[(&str, &str)],
) -> Result<(fluxa_mpv::MpvClientHandle, fluxa_mpv::MpvRenderState), String> {
    fluxa_mpv::MpvClientHandle::new_native(surface, options)
}

#[cfg(not(any(target_os = "android", target_vendor = "apple")))]
fn create(
    _surface: Option<usize>,
    _options: &[(&str, &str)],
) -> Result<(fluxa_mpv::MpvClientHandle, fluxa_mpv::MpvRenderState), String> {
    Err("this platform has no native video surface".to_owned())
}

#[cfg(any(target_os = "android", target_vendor = "apple"))]
fn attach(client: &fluxa_mpv::MpvClientHandle, surface: usize) -> Result<(), String> {
    client.attach_surface(surface)
}

#[cfg(not(any(target_os = "android", target_vendor = "apple")))]
fn attach(_client: &fluxa_mpv::MpvClientHandle, _surface: usize) -> Result<(), String> {
    Ok(())
}

#[cfg(any(target_os = "android", target_vendor = "apple"))]
fn detach(client: &fluxa_mpv::MpvClientHandle) -> Result<(), String> {
    client.detach_surface()
}

#[cfg(not(any(target_os = "android", target_vendor = "apple")))]
fn detach(_client: &fluxa_mpv::MpvClientHandle) -> Result<(), String> {
    Ok(())
}

impl Stage {
    fn options(&self, url: &str, plan: &Value) -> Vec<(String, String)> {
        let mut options: Vec<(String, String)> = Vec::new();
        let mut set = |name: &str, value: &str| {
            if !value.is_empty() {
                options.push((name.to_owned(), value.to_owned()));
            }
        };
        let text = |key: &str| plan[key].as_str().unwrap_or_default();
        set("alang", text("audioLanguage"));
        set("slang", text("subtitleLanguage"));
        if cfg!(target_os = "android") {
            set("hwdec-dolby-vision", text("dolbyVisionMode"));
            set("android-dovi-tonemap", text("dolbyVisionTonemap"));
            set("android-display-peak", text("displayPeakNits"));
            let switching = if self.television { "always" } else { "seamless" };
            set("android-frame-rate-switch", switching);
            let [width, height] = self.size;
            if width > 0 && height > 0 {
                set("android-surface-size", &format!("{width}x{height}"));
            }
        }
        if url.starts_with("http://127.0.0.1:") {
            set("network-timeout", "90");
        }
        if cfg!(target_os = "macos") {
            set("profile", &self.shaders);
        }
        for line in text("mpvOptions").lines() {
            if let Some((name, value)) = line.split_once('=') {
                options.push((name.to_owned(), value.to_owned()));
            }
        }
        options
    }

    fn open(&mut self) {
        if self.surface.is_none() || self.player.is_some() {
            return;
        }
        let Some(url) = self.url.clone() else {
            return;
        };
        match self.start_player(&url) {
            Ok(player) => {
                self.player = Some(player);
                if !self.shaders.is_empty() || !self.motion.is_empty() {
                    self.apply_output();
                }
            }
            Err(error) => {
                eprintln!("fluxa: playback failed: {error}");
                self.error = Some(error);
            }
        }
    }

    fn start_player(&self, url: &str) -> Result<Player, String> {
        let plan = video_plan(&self.settings, &self.audio_output).unwrap_or_default();
        let options = self.options(url, &plan);
        let options: Vec<(&str, &str)> = options
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let (client, render) = create(self.surface, &options)?;
        client.apply_options(&mpv_options(&plan))?;
        client.set_http_headers(&fluxa_effects::cached_stream_headers(url))?;
        let session = MpvSession::open(client, url, self.start, false, &self.plan)?;
        Ok(Player {
            session,
            _render: render,
        })
    }

    fn reload(&mut self) {
        let Some(player) = self.player.take() else {
            return;
        };
        self.start = player
            .session
            .client()
            .query_property("time-pos")
            .and_then(|value| value.parse().ok());
        drop(player);
        self.open();
    }

    fn resize(&self) {
        let [width, height] = self.size;
        if cfg!(target_os = "android")
            && width > 0
            && height > 0
            && let Some(player) = self.player.as_ref()
        {
            let size = format!("{width}x{height}");
            let _ = player
                .session
                .client()
                .command(&["set", "android-surface-size", &size]);
        }
    }

    fn apply_output(&self) {
        if !cfg!(target_os = "android") || self.surface.is_none() {
            return;
        }
        let Some(player) = self.player.as_ref() else {
            return;
        };
        let client = player.session.client();
        let set = |name: &str, value: &str| {
            if let Err(error) = client.set_option(name, value) {
                eprintln!("fluxa: {error}");
            }
        };
        if !self.software && self.shaders.is_empty() && self.motion.is_empty() {
            set("glsl-shaders", "");
            set("hwdec", "mediacodec");
            set("vo", "mediacodec_embed");
            return;
        }
        set(
            "hwdec",
            if self.software {
                "mediacodec-copy"
            } else {
                "mediacodec"
            },
        );
        set("gpu-context", "android");
        set("vo", "gpu-next");
        set("glsl-shaders", "");
        if !self.shaders.is_empty() {
            let _ = client.command(&["apply-profile", &self.shaders]);
        }
        let motion = if self.motion.is_empty() {
            "motion-off"
        } else {
            &self.motion
        };
        let _ = client.command(&["apply-profile", motion]);
    }

    fn restore_dropped_video(&mut self) {
        if !cfg!(target_os = "android") || self.software || self.surface.is_none() {
            return;
        }
        let Some(player) = self.player.as_ref() else {
            return;
        };
        let client = player.session.client();
        if client.query_property("current-tracks/video/id").is_some() {
            return;
        }
        let count = client
            .query_property("track-list/count")
            .and_then(|count| count.parse::<usize>().ok())
            .unwrap_or(0);
        let track = |index: usize, name: &str| {
            client.query_property(&format!("track-list/{index}/{name}"))
        };
        let Some(id) = (0..count)
            .find(|&index| {
                track(index, "type").as_deref() == Some("video")
                    && track(index, "image").as_deref() != Some("yes")
            })
            .and_then(|index| track(index, "id"))
        else {
            return;
        };
        self.software = true;
        self.apply_output();
        if let Some(player) = self.player.as_ref() {
            let _ = player.session.client().set_option("vid", &id);
        }
    }

    fn poll(&mut self) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        match player.session.events() {
            Ok(_) => {
                if player.session.take_restart() {
                    self.restore_dropped_video();
                }
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn stop(&mut self) {
        if let Some(mut player) = self.player.take() {
            player.session.stop();
        }
        self.url = None;
        self.start = None;
        self.error = None;
        self.software = false;
        self.media = Value::Null;
    }
}

pub struct NativeVideo {
    stage: NativeStage,
    listener: Option<MediaListener>,
    placer: Option<Placer>,
}

impl NativeVideo {
    pub fn new(stage: NativeStage) -> Self {
        Self {
            stage,
            listener: None,
            placer: None,
        }
    }

    pub fn with_placer(mut self, placer: Placer) -> Self {
        self.placer = Some(placer);
        self
    }

    pub fn with_media_listener(mut self, listener: MediaListener) -> Self {
        self.listener = Some(listener);
        self
    }

    fn session<T>(&self, read: impl FnOnce(&mut MpvSession) -> T) -> Option<T> {
        self.stage
            .lock()
            .player
            .as_mut()
            .map(|player| read(&mut player.session))
    }
}

impl VideoBackend for NativeVideo {
    fn configure(&mut self, settings: &Value) {
        self.stage.lock().settings = settings.clone();
    }

    fn load(&mut self, _instance: &wgpu::Instance, _device: &wgpu::Device, url: &str) {
        let mut stage = self.stage.lock();
        let resume = stage.resume.take();
        stage.stop();
        stage.start = resume;
        stage.url = Some(url.to_owned());
        stage.open();
    }

    fn previews(&self) -> bool {
        cfg!(target_os = "macos")
    }

    fn place_preview(&mut self, rect: Option<[f32; 4]>) {
        if let Some(placer) = self.placer.as_ref() {
            placer(rect);
        }
    }

    fn starts_at(&self) -> bool {
        true
    }

    fn start_at(&mut self, seconds: f64) -> bool {
        self.stage.lock().resume = Some(seconds);
        true
    }

    fn stop(&mut self) {
        self.stage.stop();
        if let Some(listener) = self.listener.as_ref() {
            listener(None);
        }
    }

    fn media_session(&mut self, plan: &Value) {
        self.stage.lock().media = plan.clone();
        if let Some(listener) = self.listener.as_ref() {
            listener(Some(plan));
        }
    }

    fn command(&mut self, command: VideoCommand) {
        let mut stage = self.stage.lock();
        match command {
            VideoCommand::Shaders(shaders) => {
                if shaders != stage.shaders {
                    stage.shaders = shaders;
                    if cfg!(target_os = "macos") {
                        stage.reload();
                    } else {
                        stage.apply_output();
                    }
                }
            }
            VideoCommand::Motion(motion) => {
                if motion != stage.motion {
                    stage.motion = motion;
                    stage.apply_output();
                }
            }
            command => {
                if let VideoCommand::Fit(mode) = &command {
                    stage.fit.clone_from(mode);
                }
                if let Some(player) = stage.player.as_mut()
                    && let Err(error) = player.session.command(command)
                {
                    eprintln!("fluxa: mpv command failed: {error}");
                }
            }
        }
    }

    fn render(&mut self, _device: &wgpu::Device) -> Option<wgpu::TextureView> {
        self.stage.lock().poll();
        None
    }

    fn status(&mut self) -> VideoStatus {
        let mut stage = self.stage.lock();
        stage.poll();
        let error = stage.error.clone();
        match stage.player.as_mut() {
            Some(player) => player.session.status(true, error),
            None => VideoStatus {
                error,
                volume: 100.0,
                ..VideoStatus::default()
            },
        }
    }

    fn tracks(&mut self) -> Vec<VideoTrack> {
        self.session(|session| session.tracks()).unwrap_or_default()
    }

    fn track_count(&mut self) -> usize {
        self.session(|session| session.track_count()).unwrap_or(0)
    }

    fn stats(&mut self) -> Option<PlaybackStats> {
        self.session(|session| session.stats())
    }

    fn dialogue(&mut self) -> Vec<String> {
        self.session(|session| session.dialogue())
            .unwrap_or_default()
    }

    fn analyze_audio(
        &mut self,
        url: &str,
        start: f64,
        length: f64,
    ) -> Option<Receiver<Option<SpeechEnergy>>> {
        Some(mpv::analyze_audio(url, start, length))
    }

    fn analyze_voice(
        &mut self,
        url: &str,
        start: f64,
        length: f64,
    ) -> Option<Receiver<Option<VoiceActivity>>> {
        Some(mpv::analyze_voice(url, start, length))
    }

    fn extract_subtitle(
        &mut self,
        url: &str,
        track: &str,
        start: f64,
        length: f64,
    ) -> Option<Receiver<Option<ExtractedSubtitle>>> {
        Some(mpv::extract_subtitle(url, track, start, length))
    }

    fn thumbnails(&mut self, plan: &ThumbnailPlan) {
        let mut stage = self.stage.lock();
        stage.plan = plan.clone();
        if let Some(player) = stage.player.as_mut() {
            player.session.set_thumbnails(plan);
        }
    }

    fn thumbnail_progress(&mut self) -> Option<ThumbnailProgress> {
        self.session(|session| session.thumbnail_progress())?
    }

    fn release_start(&mut self) {
        let mut stage = self.stage.lock();
        stage.plan.hold = false;
        if let Some(player) = stage.player.as_mut() {
            player.session.release_start();
        }
    }

    fn request_thumbnail(&mut self, time: f64) {
        self.session(|session| session.request_thumbnail(time));
    }

    fn take_thumbnail(&mut self) -> Option<Thumbnail> {
        self.session(|session| session.take_thumbnail())?
    }

    fn passthrough(&self) -> bool {
        true
    }
}
