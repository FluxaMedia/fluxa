use super::*;

#[derive(Clone, Debug, Default)]
pub struct VideoStatus {
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub muted: bool,
    pub volume: f64,
    pub has_frame: bool,
    pub error: Option<String>,
    pub chapters: Vec<(f64, String)>,
    pub buffering: Option<f32>,
    pub stalled: bool,
    /// A jump has not reached its place yet.
    pub seeking: bool,
    pub buffered: f64,
    pub ended: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VoiceActivity {
    pub start: f64,
    pub frame_seconds: f64,
    pub probabilities: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpeechEnergy {
    pub start: f64,
    pub frame_seconds: f64,
    pub energies: Vec<f64>,
}

pub struct Thumbnail {
    pub time: f64,
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThumbnailPlan {
    pub enabled: bool,
    pub url: Option<String>,
    pub headers: Vec<(String, String)>,
    pub interval: f64,
    pub sheet: bool,
    pub keyframes: bool,
    pub hold: bool,
    pub cache: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct ThumbnailProgress {
    pub done: usize,
    pub count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ExtractedSubtitle {
    pub text: String,
    pub dialogue: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct VideoTrack {
    pub id: String,
    pub subtitle: bool,
    pub language: Option<String>,
    pub title: Option<String>,
    pub selected: bool,
    pub external: bool,
    pub forced: bool,
    pub commentary: bool,
    pub format: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct TrackSelection {
    pub audio: Option<String>,
    pub subtitle: Option<String>,
    pub secondary_subtitle: Option<String>,
    pub subtitles_off: bool,
}

#[derive(Clone, Debug)]
pub enum VideoCommand {
    TogglePause,
    Seek(f64),
    SeekTo(f64),
    ToggleMute,
    SetVolume(f64),
    SetSpeed(f64),
    Shaders(String),
    Motion(String),
    Fit(String),
    SelectTracks(TrackSelection),
    Mpv(Vec<String>),
    /// The same; since no command waits for mpv any more.
    MpvLater(Vec<String>),
}

pub type DeviceOpener = Arc<
    dyn Fn(
            &wgpu::Adapter,
            &wgpu::DeviceDescriptor<'_>,
        ) -> Result<(wgpu::Device, wgpu::Queue), String>
        + Send
        + Sync,
>;

pub trait VideoBackend: Send {
    fn device_opener(&self) -> Option<DeviceOpener> {
        None
    }
    fn load(&mut self, instance: &wgpu::Instance, device: &wgpu::Device, url: &str);
    fn configure(&mut self, _settings: &Value) {}
    fn previews(&self) -> bool {
        true
    }
    fn load_preview(&mut self, instance: &wgpu::Instance, device: &wgpu::Device, url: &str) {
        self.load(instance, device, url);
    }
    fn place_preview(&mut self, _rect: Option<[f32; 4]>) {}
    fn display_aspect(&mut self, _aspect: f32) {}

    fn preview_needs_render(&self) -> bool {
        true
    }
    fn stop(&mut self);
    fn closing(&self) -> bool {
        false
    }
    fn reap(&mut self) {}
    fn media_session(&mut self, _plan: &Value) {}
    fn command(&mut self, command: VideoCommand);
    /// The renderer's queue, before render (the TV's video drawing thread
    /// clears its textures with it).
    fn set_queue(&mut self, _queue: &wgpu::Queue) {}
    /// Where the window is drawn for new pictures only: whether a
    /// new video picture is waiting. None redraws on every screen refresh.
    fn picture_ready(&self) -> Option<bool> {
        None
    }
    /// Whether the pictures reach the screen without the window.
    fn beside_window(&self) -> bool {
        false
    }
    /// Whether the window has to be drawn anew though nothing in it changed.
    /// `still`: it shows nothing but the video.
    fn window_stale(&mut self, _still: bool) -> bool {
        false
    }
    fn render(&mut self, device: &wgpu::Device) -> Option<wgpu::TextureView>;
    fn status(&mut self) -> VideoStatus;
    fn tracks(&mut self) -> Vec<VideoTrack> {
        Vec::new()
    }
    /// Changes when `tracks` may tell something new.
    fn tracks_version(&self) -> u64 {
        0
    }
    fn track_count(&mut self) -> usize {
        0
    }
    fn analyze_audio(
        &mut self,
        _url: &str,
        _start: f64,
        _length: f64,
    ) -> Option<Receiver<Option<SpeechEnergy>>> {
        None
    }

    fn analyze_voice(
        &mut self,
        _url: &str,
        _start: f64,
        _length: f64,
    ) -> Option<Receiver<Option<VoiceActivity>>> {
        None
    }
    fn extract_subtitle(
        &mut self,
        _url: &str,
        _track: &str,
        _start: f64,
        _length: f64,
    ) -> Option<Receiver<Option<ExtractedSubtitle>>> {
        None
    }
    fn thumbnails(&mut self, _plan: &ThumbnailPlan) {}
    fn starts_at(&self) -> bool {
        false
    }
    fn start_at(&mut self, _seconds: f64) -> bool {
        false
    }
    /// The audio languages to open the next video with, best first.
    fn audio_languages(&mut self, _languages: Vec<String>) {}
    fn thumbnail_progress(&mut self) -> Option<ThumbnailProgress> {
        None
    }
    fn release_start(&mut self) {}
    fn request_thumbnail(&mut self, _time: f64) {}
    fn take_thumbnail(&mut self) -> Option<Thumbnail> {
        None
    }
    fn passthrough(&self) -> bool {
        false
    }
    fn frame_driven(&self) -> bool {
        self.passthrough()
    }
    fn stats(&mut self) -> Option<PlaybackStats> {
        None
    }
    fn subtitle(&mut self) -> Option<String> {
        None
    }
    /// Every subtitle line read so far, as JSON: to be called until it is there.
    fn past_lines(&mut self) -> Option<String> {
        None
    }
    fn dialogue(&mut self) -> Vec<String> {
        Vec::new()
    }
}
