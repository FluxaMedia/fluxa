#[cfg(target_arch = "wasm32")]
use std::collections::HashMap;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use crate::playback::audio::video_plan;
use crate::{
    ExtractedSubtitle, PlaybackStats, Thumbnail, ThumbnailPlan, ThumbnailProgress, VideoBackend,
    VideoCommand, VideoStatus, VideoTrack, VoiceActivity,
};
use serde_json::{Value, json};

#[derive(Default)]
pub struct VideoBridge {
    requests: Vec<Value>,
    settings: Value,
    audio_output: Value,
    status: VideoStatus,
    tracks: Vec<VideoTrack>,
    subtitle: Option<String>,
    dialogue: Option<String>,
    stats: Option<PlaybackStats>,
    thumbnail: Option<Thumbnail>,
    thumbnail_progress: Option<ThumbnailProgress>,
    #[cfg(target_arch = "wasm32")]
    asked: u32,
    #[cfg(target_arch = "wasm32")]
    voices: HashMap<u32, std::sync::mpsc::Sender<Option<VoiceActivity>>>,
    #[cfg(target_arch = "wasm32")]
    captions: HashMap<u32, std::sync::mpsc::Sender<Option<ExtractedSubtitle>>>,
}

#[cfg(target_arch = "wasm32")]
impl VideoBridge {
    fn listen(&mut self, url: &str, start: f64, length: f64) -> Receiver<Option<VoiceActivity>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        self.asked += 1;
        self.voices.insert(self.asked, sender);
        self.requests.push(json!({
            "type": "listen",
            "id": self.asked,
            "url": url,
            "start": start,
            "length": length,
            "rate": crate::playback::voice::RATE,
        }));
        receiver
    }

    fn read_captions(
        &mut self,
        url: &str,
        track: &str,
        start: f64,
        length: f64,
    ) -> Receiver<Option<ExtractedSubtitle>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        self.asked += 1;
        self.captions.insert(self.asked, sender);
        self.requests.push(json!({
            "type": "readSubtitle",
            "id": self.asked,
            "url": url,
            "track": track,
            "start": start,
            "length": length,
        }));
        receiver
    }

    pub fn heard(&mut self, id: u32, start: f64, speed: f64, samples: &[i16]) {
        if let Some(sender) = self.voices.remove(&id) {
            let voice = (!samples.is_empty())
                .then(|| crate::playback::voice::detect(start, speed, samples));
            let _ = sender.send(voice);
        }
    }

    pub fn set_captions_json(&mut self, id: u32, json: &str) {
        let Some(sender) = self.captions.remove(&id) else {
            return;
        };
        let lines: Vec<(f64, f64, String)> = serde_json::from_str(json).unwrap_or_default();
        let found = (!lines.is_empty()).then(|| ExtractedSubtitle {
            text: crate::playback::voice::timed_text(&lines),
            dialogue: Vec::new(),
        });
        let _ = sender.send(found);
    }

    fn forget_questions(&mut self) {
        self.voices.clear();
        self.captions.clear();
    }
}

impl VideoBridge {
    pub fn take_requests(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.requests)
    }

    pub fn set_audio_output_json(&mut self, json: &str) {
        let Ok(output) = serde_json::from_str(json) else {
            return;
        };
        self.audio_output = output;
        self.push_config();
    }

    fn push_config(&mut self) {
        let Some(Value::Object(mut plan)) = video_plan(&self.settings, &self.audio_output) else {
            return;
        };
        plan.insert("type".to_owned(), json!("configure"));
        plan.insert(
            "backgroundPlayback".to_owned(),
            json!(self.settings["backgroundPlayback"].as_bool().unwrap_or(false)),
        );
        self.requests.push(Value::Object(plan));
    }

    pub fn set_status(&mut self, mut status: VideoStatus) {
        status.chapters = std::mem::take(&mut self.status.chapters);
        self.status = status;
    }

    pub fn set_thumbnail(&mut self, thumbnail: Thumbnail) {
        self.thumbnail = Some(thumbnail);
    }

    pub fn set_thumbnail_progress(&mut self, progress: ThumbnailProgress) {
        self.thumbnail_progress = Some(progress);
    }

    pub fn set_chapters(&mut self, chapters: Vec<(f64, String)>) {
        self.status.chapters = chapters;
    }

    pub fn set_stats_json(&mut self, json: &str) {
        let Ok(Value::Object(properties)) = serde_json::from_str::<Value>(json) else {
            return;
        };
        let text = |name: &str| {
            properties
                .get(name)
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        let number = |name: &str| text(name).and_then(|value| value.parse::<f64>().ok());
        let node = |name: &str| properties.get(name).and_then(Value::as_object).cloned();
        let dovi = node("dolby-vision-summary").map(|mut summary| {
            summary.extend(node("dolby-vision-status").unwrap_or_default());
            Value::Object(summary)
        });
        let count = |name: &str| number(name).map(|value| value as u64);
        self.stats = Some(PlaybackStats {
            container: text("file-format"),
            video_codec: text("video-codec"),
            hwdec: text("hwdec-current"),
            width: number("width").map(|value| value as u32),
            height: number("height").map(|value| value as u32),
            fps: number("estimated-vf-fps"),
            container_fps: number("container-fps"),
            display_fps: number("display-fps"),
            video_bitrate: number("video-bitrate"),
            primaries: text("video-params/primaries"),
            gamma: text("video-params/gamma"),
            out_primaries: text("video-out-params/primaries"),
            out_gamma: text("video-out-params/gamma"),
            peak: number("video-params/sig-peak"),
            audio_codec: text("audio-codec-name"),
            sample_rate: number("audio-params/samplerate").map(|value| value as u32),
            channels: text("audio-params/channels"),
            audio_bitrate: number("audio-bitrate"),
            video_decoder: text("current-tracks/video/decoder"),
            cache_seconds: number("demuxer-cache-duration"),
            cache_speed: number("cache-speed"),
            decoder_drops: count("decoder-frame-drop-count"),
            renderer_drops: count("frame-drop-count"),
            mistimed: count("mistimed-frame-count"),
            vo_delayed: count("vo-delayed-frame-count"),
            avsync: number("avsync"),
            dovi,
            audio: node("audio-status").map(Value::Object),
            ..PlaybackStats::default()
        });
    }

    pub fn set_subtitle(&mut self, text: Option<String>) {
        self.subtitle = text;
    }

    pub fn set_dialogue(&mut self, text: String) {
        self.dialogue = Some(text).filter(|text| !text.is_empty());
    }

    pub fn set_tracks(&mut self, tracks: Vec<VideoTrack>) {
        self.tracks = tracks;
    }

    pub fn set_tracks_json(&mut self, json: &str) {
        let Ok(items) = serde_json::from_str::<Vec<Value>>(json) else {
            return;
        };
        let text = |item: &Value, key: &str| {
            item.get(key)
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        let flag =
            |item: &Value, key: &str| item.get(key).and_then(Value::as_bool).unwrap_or(false);
        self.tracks = items
            .iter()
            .filter_map(|item| {
                Some(VideoTrack {
                    id: text(item, "id")?,
                    subtitle: flag(item, "subtitle"),
                    language: text(item, "language"),
                    title: text(item, "title"),
                    selected: flag(item, "selected"),
                    external: flag(item, "external"),
                    forced: flag(item, "forced"),
                    commentary: flag(item, "commentary"),
                    format: text(item, "format"),
                })
            })
            .collect();
    }

    pub fn set_chapters_json(&mut self, json: &str) {
        let Ok(items) = serde_json::from_str::<Vec<Value>>(json) else {
            return;
        };
        self.status.chapters = items
            .iter()
            .filter_map(|item| {
                Some((
                    item.get("startMs")?.as_u64()? as f64 / 1000.0,
                    item.get("title")?.as_str()?.to_owned(),
                ))
            })
            .collect();
    }
}

pub struct BridgeVideo(pub Arc<Mutex<VideoBridge>>);

impl BridgeVideo {
    fn send(&self, request: Value) {
        if let Ok(mut bridge) = self.0.lock() {
            bridge.requests.push(request);
        }
    }
}

impl VideoBackend for BridgeVideo {
    fn configure(&mut self, settings: &Value) {
        if let Ok(mut bridge) = self.0.lock() {
            bridge.settings = settings.clone();
            bridge.push_config();
        }
    }

    fn load(&mut self, _instance: &wgpu::Instance, _device: &wgpu::Device, url: &str) {
        if let Ok(mut bridge) = self.0.lock() {
            bridge.status = VideoStatus::default();
            bridge.tracks.clear();
            bridge.subtitle = None;
            bridge.dialogue = None;
            bridge.stats = None;
            bridge.thumbnail = None;
            bridge.thumbnail_progress = None;
        }
        #[cfg(not(target_arch = "wasm32"))]
        let headers = fluxa_effects::cached_stream_headers(url);
        #[cfg(target_arch = "wasm32")]
        let headers: Vec<(String, String)> = Vec::new();
        self.send(json!({"type": "load", "url": url, "headers": headers}));
    }

    fn load_preview(&mut self, _instance: &wgpu::Instance, _device: &wgpu::Device, url: &str) {
        if let Ok(mut bridge) = self.0.lock() {
            bridge.status = VideoStatus::default();
        }
        self.send(json!({"type": "loadPreview", "url": url}));
    }

    fn place_preview(&mut self, rect: Option<[f32; 4]>) {
        self.send(json!({"type": "previewWindow", "rect": rect}));
    }

    fn stop(&mut self) {
        if let Ok(mut bridge) = self.0.lock() {
            bridge.status = VideoStatus::default();
            bridge.tracks.clear();
            bridge.subtitle = None;
            bridge.dialogue = None;
            bridge.stats = None;
            bridge.thumbnail = None;
            bridge.thumbnail_progress = None;
        }
        #[cfg(target_arch = "wasm32")]
        if let Ok(mut bridge) = self.0.lock() {
            bridge.forget_questions();
        }
        self.send(json!({"type": "stop"}));
    }

    fn media_session(&mut self, plan: &Value) {
        self.send(json!({"type": "mediaSession", "plan": plan}));
    }

    fn command(&mut self, command: VideoCommand) {
        let request = match command {
            VideoCommand::TogglePause => json!({"type": "togglePause"}),
            VideoCommand::Seek(delta) => json!({"type": "seek", "seconds": delta}),
            VideoCommand::SeekTo(position) => json!({"type": "seekTo", "seconds": position}),
            VideoCommand::ToggleMute => json!({"type": "toggleMute"}),
            VideoCommand::SetVolume(volume) => json!({"type": "setVolume", "value": volume}),
            VideoCommand::SetSpeed(rate) => json!({"type": "setSpeed", "value": rate}),
            VideoCommand::SelectTracks(selection) => {
                if let Ok(mut bridge) = self.0.lock() {
                    for track in bridge.tracks.iter_mut() {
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
                json!({
                    "type": "selectTracks",
                    "audio": selection.audio,
                    "subtitle": selection.subtitle,
                    "secondarySubtitle": selection.secondary_subtitle,
                    "subtitlesOff": selection.subtitles_off,
                })
            }
            VideoCommand::Mpv(args) | VideoCommand::MpvLater(args) => json!({"type": "mpv", "args": args}),
            VideoCommand::Shaders(profile) => json!({"type": "shaders", "profile": profile}),
            VideoCommand::Motion(profile) => json!({"type": "motion", "profile": profile}),
            VideoCommand::Fit(mode) => json!({"type": "fit", "mode": mode}),
        };
        self.send(request);
    }

    fn render(&mut self, _device: &wgpu::Device) -> Option<wgpu::TextureView> {
        None
    }

    fn stats(&mut self) -> Option<PlaybackStats> {
        self.0.lock().ok()?.stats.clone()
    }

    fn status(&mut self) -> VideoStatus {
        self.0
            .lock()
            .map(|bridge| bridge.status.clone())
            .unwrap_or_default()
    }

    fn subtitle(&mut self) -> Option<String> {
        self.0.lock().ok()?.subtitle.clone()
    }

    fn dialogue(&mut self) -> Vec<String> {
        self.0
            .lock()
            .ok()
            .and_then(|bridge| bridge.dialogue.clone())
            .into_iter()
            .collect()
    }

    fn tracks(&mut self) -> Vec<VideoTrack> {
        self.0
            .lock()
            .map(|bridge| bridge.tracks.clone())
            .unwrap_or_default()
    }

    fn analyze_voice(
        &mut self,
        url: &str,
        start: f64,
        length: f64,
    ) -> Option<Receiver<Option<VoiceActivity>>> {
        #[cfg(target_arch = "wasm32")]
        return Some(self.0.lock().ok()?.listen(url, start, length));
        #[cfg(not(target_arch = "wasm32"))]
        Some(crate::playback::mpv::analyze_voice(url, start, length))
    }

    fn extract_subtitle(
        &mut self,
        url: &str,
        track: &str,
        start: f64,
        length: f64,
    ) -> Option<Receiver<Option<ExtractedSubtitle>>> {
        #[cfg(target_arch = "wasm32")]
        return Some(
            self.0
                .lock()
                .ok()?
                .read_captions(url, track, start, length),
        );
        #[cfg(not(target_arch = "wasm32"))]
        Some(crate::playback::mpv::extract_subtitle(
            url, track, start, length,
        ))
    }

    fn thumbnails(&mut self, plan: &ThumbnailPlan) {
        self.send(json!({
            "type": "thumbnails",
            "enabled": plan.enabled,
            "url": plan.url,
            "headers": plan.headers,
            "interval": plan.interval,
            "sheet": plan.sheet,
            "keyframesOnly": plan.keyframes,
            "hold": plan.hold && plan.enabled,
            "cache": plan.cache,
        }));
    }

    fn thumbnail_progress(&mut self) -> Option<ThumbnailProgress> {
        self.0.lock().ok()?.thumbnail_progress
    }

    fn release_start(&mut self) {
        self.send(json!({"type": "releaseStart"}));
    }

    fn request_thumbnail(&mut self, time: f64) {
        self.send(json!({"type": "thumbnail", "time": time}));
    }

    fn take_thumbnail(&mut self) -> Option<Thumbnail> {
        self.0.lock().ok()?.thumbnail.take()
    }

    fn passthrough(&self) -> bool {
        true
    }
}
