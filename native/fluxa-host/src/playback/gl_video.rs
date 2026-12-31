use std::ffi::{CStr, c_char, c_void};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;

use fluxa_mpv::{MpvClientHandle, MpvRenderState};
use glow::HasContext;
use serde_json::Value;
use web_time::Instant;
use wgpu::hal::api::Gles;

use crate::playback::audio::{mpv_options, video_plan};
use crate::playback::mpv::{self, MpvSession};
use crate::{
    ExtractedSubtitle, PlaybackStats, SpeechEnergy, Thumbnail, ThumbnailPlan, ThumbnailProgress,
    VideoBackend, VideoCommand, VideoStatus, VideoTrack, VoiceActivity,
};

const OPTIONS: [(&str, &str); 9] = [
    ("hwdec", "no"),
    ("vd-queue-enable", "yes"),
    ("vd-queue-max-secs", "2"),
    ("gapless-audio", "no"),
    ("hr-seek", "no"),
    ("sub-font-provider", "none"),
    ("cache-secs", "20"),
    ("demuxer-max-bytes", "48MiB"),
    // Of what was played, more than this many seconds only while the TV has memory to spare.
    // By size alone (below, and mpv adds what is not used ahead) it was 90 s of a Hi10P video.
    ("demuxer-spare-back-secs", "30"),
];

const PREVIEW_OPTIONS: [(&str, &str); 2] = [("mute", "yes"), ("loop-file", "inf")];

fn cover([x, y, w, h]: [f32; 4], [width, height]: [f32; 2]) -> [f32; 4] {
    let (left, top) = (x.max(0.0), y.max(0.0));
    let w = (x + w).min(width) - left;
    let h = (y + h).min(height) - top;
    let wide = w.max(h * 16.0 / 9.0).min(width);
    let tall = h.max(w * 9.0 / 16.0).min(height);
    let x = (left + (w - wide) / 2.0).clamp(0.0, width - wide);
    let y = (top + (h - tall) / 2.0).clamp(0.0, height - tall);
    [x, y, wide, tall]
}

fn place(client: &MpvClientHandle, size: [u32; 2], rect: Option<[f32; 4]>) {
    let [width, height] = size.map(|side| side as f32);
    let [x, y, w, h] = rect.map_or([0.0, 0.0, width, height], |rect| {
        cover(rect, [width, height])
    });
    for (side, margin) in [
        ("left", x / width),
        ("top", y / height),
        ("right", 1.0 - (x + w) / width),
        ("bottom", 1.0 - (y + h) / height),
    ] {
        let property = format!("video-margin-ratio-{side}");
        let value = margin.clamp(0.0, 1.0).to_string();
        if let Err(error) = client.command_args(&["set", &property, &value]) {
            eprintln!("fluxa: could not place video: {error}");
        }
    }
}

pub fn prepare_config(directory: &Path, system_fonts: &[&str]) {
    let target = directory.join("subfont.ttf");
    if std::fs::create_dir_all(directory).is_ok() && !target.exists() {
        let copied = system_fonts
            .iter()
            .any(|font| std::fs::copy(font, &target).is_ok());
        if !copied && let Err(error) = std::fs::write(&target, epaint_default_fonts::UBUNTU_LIGHT) {
            eprintln!("fluxa: no subtitle font: {error}");
        }
    }
    fluxa_mpv::set_user_config_dir(directory.to_path_buf());
}

unsafe extern "C" fn proc_address(_: *mut c_void, name: *const c_char) -> *mut c_void {
    unsafe { CStr::from_ptr(name) }
        .to_str()
        .map_or(std::ptr::null_mut(), |name| {
            wgpu::hal::gles::gl_address(name).cast_mut()
        })
}

pub(super) fn with_gl<R>(device: &wgpu::Device, f: impl FnOnce(&glow::Context) -> R) -> Result<R, String> {
    let hal = unsafe { device.as_hal::<Gles>() }.ok_or("not a GLES device")?;
    let gl = hal.context().lock();
    let vertex_array = unsafe { gl.get_parameter_i32(glow::VERTEX_ARRAY_BINDING) };
    unsafe {
        for unit in 0..gl.get_parameter_i32(glow::MAX_TEXTURE_IMAGE_UNITS) as u32 {
            gl.bind_sampler(unit, None);
        }
    }
    let result = f(&gl);
    unsafe {
        gl.bind_vertex_array(
            std::num::NonZeroU32::new(vertex_array as u32).map(glow::NativeVertexArray),
        );
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.active_texture(glow::TEXTURE0);
        gl.disable(glow::SCISSOR_TEST);
        gl.disable(glow::BLEND);
    }
    Ok(result)
}

struct Player {
    /// None while mpv draws on its own thread (thread).
    render: Option<MpvRenderState>,
    thread: Option<super::gl_thread::RenderThread>,
    session: MpvSession,
    /// Only when mpv draws on the UI thread (render).
    target: Option<(wgpu::Texture, glow::NativeFramebuffer)>,
    size: [u32; 2],
    device: wgpu::Device,
    first_frame: bool,
    started_at: Option<f64>,
    advanced: bool,
    cache_logged: Instant,
    /// Every 10 s: mpv's dropped frames and GPU time, for the log.
    perf_logged: Instant,
    drops: [i64; 3],
    /// GPU and CPU time of each new mpv frame, for the 10 s log line.
    timer: GpuTimer,
    /// How much later the sound plays (s), while the TV's video path shows the
    /// pictures.
    /// The pictures go out through the TV's video path.
    outside: bool,
    fps: f64,
    /// The speed that fits the video to the screen, once set.
    even: Option<f64>,
}

/// GPU time of mpv's drawing, with GL_EXT_disjoint_timer_query: each new
/// frame starts a query, and results are read only once the GPU has them, a
/// few frames later, so drawing never waits for a result.
#[derive(Default)]
struct GpuTimer {
    pending: std::collections::VecDeque<glow::NativeQuery>,
    free: Vec<glow::NativeQuery>,
    unsupported: bool,
    gpu_ns: Vec<u64>,
    cpu_ns: Vec<u64>,
}

const TIME_ELAPSED_EXT: u32 = 0x88BF;
const GPU_DISJOINT_EXT: u32 = 0x8FBB;

impl GpuTimer {
    fn begin(&mut self, gl: &glow::Context) -> bool {
        if self.unsupported {
            return false;
        }
        let query = match self.free.pop() {
            Some(query) => query,
            None => match unsafe { gl.create_query() } {
                Ok(query) => query,
                Err(_) => {
                    self.unsupported = true;
                    return false;
                }
            },
        };
        unsafe {
            while gl.get_error() != glow::NO_ERROR {}
            gl.begin_query(TIME_ELAPSED_EXT, query);
            if gl.get_error() != glow::NO_ERROR {
                self.unsupported = true;
                gl.delete_query(query);
                return false;
            }
        }
        self.pending.push_back(query);
        true
    }

    fn end(&mut self, gl: &glow::Context) {
        unsafe { gl.end_query(TIME_ELAPSED_EXT) };
    }

    /// Reads the results the GPU has finished, oldest first, without waiting.
    fn collect(&mut self, gl: &glow::Context) {
        let disjoint = unsafe { gl.get_parameter_i32(GPU_DISJOINT_EXT) } != 0;
        while let Some(&query) = self.pending.front() {
            let ready =
                unsafe { gl.get_query_parameter_u32(query, glow::QUERY_RESULT_AVAILABLE) } != 0;
            if !ready {
                break;
            }
            let ns = unsafe { gl.get_query_parameter_u32(query, glow::QUERY_RESULT) };
            self.pending.pop_front();
            self.free.push(query);
            if !disjoint {
                self.gpu_ns.push(u64::from(ns));
            }
        }
    }

    fn line(&mut self) -> String {
        fn summary(values: &mut Vec<u64>) -> String {
            if values.is_empty() {
                return "none".into();
            }
            values.sort_unstable();
            let ms = |ns: u64| ns as f64 / 1e6;
            let line = format!(
                "avg {:.1} ms, p90 {:.1}, max {:.1} ({} frames)",
                ms(values.iter().sum::<u64>() / values.len() as u64),
                ms(values[values.len() * 9 / 10]),
                ms(values[values.len() - 1]),
                values.len()
            );
            values.clear();
            line
        }
        let gpu = if self.unsupported {
            "no timer".to_owned()
        } else {
            summary(&mut self.gpu_ns)
        };
        format!("GPU {gpu} | CPU {}", summary(&mut self.cpu_ns))
    }
}

impl Player {
    /// mpv's last 10 s: frames dropped at drawing, in the decoder and drawn
    /// late. (Reading vo-passes here stalled drawing for 240 ms, and it had
    /// no timings on the TV.)
    fn perf_line(&mut self) -> String {
        let client = self.session.client();
        let count = |name: &str| {
            client
                .diagnostic(name)
                .and_then(|value| value.trim().parse::<i64>().ok())
                .unwrap_or(0)
        };
        let now = [
            count("frame-drop-count"),
            count("decoder-frame-drop-count"),
            count("vo-delayed-frame-count"),
        ];
        let [drawing, decoder, late] = [0, 1, 2].map(|at| now[at] - self.drops[at]);
        self.drops = now;
        format!(
            "mpv 10s: dropped {drawing} at drawing, {decoder} in the decoder, {late} late | \
             drawing a new frame: {}",
            self.timer.line()
        )
    }

    fn presented(&mut self, on_plane: bool) -> bool {
        if !self.first_frame {
            return false;
        }
        if !on_plane || self.advanced {
            return true;
        }
        let Some(at) = self
            .session
            .client()
            .fast_position_status()
            .time_pos
            .and_then(|value| value.parse::<f64>().ok())
        else {
            return false;
        };
        let from = *self.started_at.get_or_insert(at);
        self.advanced = at > from + 0.1;
        self.advanced
    }

    fn open(
        device: &wgpu::Device,
        platform: &[(&str, String)],
        size: [u32; 2],
        url: &str,
        extra: &[(&str, &str)],
        start_at: Option<f64>,
        preview: bool,
        plan: &ThumbnailPlan,
        audio: &[(String, String)],
        threaded: bool,
    ) -> Result<Self, String> {
        let options: Vec<(&str, &str)> = OPTIONS
            .iter()
            .copied()
            .chain(platform.iter().map(|(name, value)| (*name, value.as_str())))
            .chain(extra.iter().copied())
            .collect();
        let (client, mut render) = MpvClientHandle::new_embedded(&options)?;
        let (mut render, thread) = if threaded {
            match super::gl_thread::RenderThread::start(device, size, render, proc_address) {
                Ok(thread) => (None, Some(thread)),
                Err((error, Some(render))) => {
                    eprintln!("video drawing thread: not used ({error})");
                    (Some(render), None)
                }
                Err((error, None)) => return Err(format!("video drawing thread: {error}")),
            }
        } else {
            (Some(render), None)
        };
        let target = match render.as_mut() {
            Some(render) => Some(Self::target(device, size, render)?),
            None => None,
        };
        client.apply_options(audio)?;
        client.set_http_headers(&fluxa_effects::cached_stream_headers(url))?;
        let mut session = MpvSession::prepare(client, url, start_at, preview, plan)?;
        // The drawing thread is still making its context: see draw.
        if thread.is_none() {
            session.start()?;
        }
        Ok(Self {
            render,
            thread,
            session,
            target,
            size,
            device: device.clone(),
            first_frame: false,
            started_at: None,
            advanced: false,
            cache_logged: Instant::now(),
            perf_logged: Instant::now(),
            drops: [0; 3],
            timer: GpuTimer::default(),
            outside: false,
            fps: 0.0,
            even: None,
        })
    }

    /// What mpv draws into on the UI thread, and its render context.
    fn target(
        device: &wgpu::Device,
        size: [u32; 2],
        render: &mut MpvRenderState,
    ) -> Result<(wgpu::Texture, glow::NativeFramebuffer), String> {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mpv overlay"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let name = match unsafe { texture.as_hal::<Gles>() }.map(|hal| hal.inner.clone()) {
            Some(wgpu::hal::gles::TextureInner::Texture { raw, .. }) => raw,
            _ => return Err("mpv overlay is not a GL texture".into()),
        };
        let framebuffer = with_gl(device, |gl| unsafe {
            let framebuffer = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(name),
                0,
            );
            render.create_opengl_context(proc_address)?;
            Ok::<_, String>(framebuffer)
        })??;
        Ok((texture, framebuffer))
    }

    fn close(self) {
        let Self {
            render,
            thread,
            mut session,
            target,
            device,
            timer,
            ..
        } = self;
        session.stop();
        if let Some(thread) = thread {
            thread.stop();
        }
        let _ = with_gl(&device, |gl| unsafe {
            drop(render);
            if let Some((_, framebuffer)) = target {
                gl.delete_framebuffer(framebuffer);
            }
            for query in timer.pending.into_iter().chain(timer.free) {
                gl.delete_query(query);
            }
        });
        drop(session);
    }

    fn draw(&mut self, device: &wgpu::Device) -> Result<Option<wgpu::TextureView>, String> {
        let began = Instant::now();
        self.session.events()?;
        slow("mpv's messages", began);
        if let Some(thread) = self.thread.as_mut() {
            match thread.poll_start() {
                None => {}
                Some(Ok(())) => {
                    eprintln!("video drawing thread: started");
                    self.session.start()?;
                }
                Some(Err((error, render))) => {
                    eprintln!("video drawing thread: not used ({error})");
                    if let Some(thread) = self.thread.take() {
                        thread.stop();
                    }
                    let Some(mut render) = render else {
                        return Err(format!("video drawing thread: {error}"));
                    };
                    self.target = Some(Self::target(device, self.size, &mut render)?);
                    self.render = Some(render);
                    self.session.start()?;
                    return Ok(None);
                }
            }
        }
        if let Some(thread) = self.thread.as_mut() {
            thread.drain_cpu(&mut self.timer.cpu_ns);
            let began = Instant::now();
            let view = thread.take(device);
            slow("taking the picture", began);
            if view.is_some() {
                self.first_frame = true;
            }
            return Ok(view);
        }
        let (Some(render), Some((texture, framebuffer))) = (self.render.as_mut(), &self.target)
        else {
            return Ok(None);
        };
        if !render.take_opengl_update() {
            return Ok(None);
        }
        let size = [texture.width() as i32, texture.height() as i32];
        let framebuffer = framebuffer.0.get();
        let timer = &mut self.timer;
        let drawn = with_gl(device, |gl| {
            timer.collect(gl);
            let timing = timer.begin(gl);
            let began = Instant::now();
            let drawn = render.render_opengl_frame(framebuffer, size[0], size[1]);
            if timing {
                timer.end(gl);
            }
            if matches!(drawn, Ok(true)) {
                timer.cpu_ns.push(began.elapsed().as_nanos() as u64);
                render.report_swap();
            }
            drawn
        })??;
        if !drawn {
            return Ok(None);
        }
        self.first_frame = true;
        Ok(Some(texture.create_view(&Default::default())))
    }
}

pub struct GlVideo {
    options: Vec<(&'static str, String)>,
    size: [u32; 2],
    player: Option<Player>,
    retired: Option<Player>,
    error: Option<String>,
    blocked: Option<String>,
    playing: Arc<AtomicBool>,
    plane: bool,
    plan: ThumbnailPlan,
    rect: Option<[f32; 4]>,
    start: Option<f64>,
    device_audio: fn() -> Value,
    /// mpv's sound options for this TV and the settings, for the next video.
    audio: Vec<(String, String)>,
    audio_languages: String,
    /// mpv's subtitle options from the settings, for the next video.
    subtitles: Vec<(&'static str, String)>,
    /// The "Video drawing thread" setting, for the next video.
    threaded: bool,
    calm: super::video_path::Calm,
    /// The "Video redraw" setting: redraw only when a new picture is ready.
    redraw_on_pictures: bool,
    /// The speed chosen in the player menu.
    speed: f64,
}

/// Whether there is memory to keep some 20 s of what was played. mpv's own 50 MB are
/// 10 to 12 s at 35 Mbit/s: one step back just missed them and was fetched again.
fn more_behind() -> bool {
    const NEEDED_KB: u64 = 350 * 1024;
    let free = std::fs::read_to_string("/proc/meminfo").ok().and_then(|text| {
        let line = text.lines().find_map(|line| line.strip_prefix("MemAvailable:"))?;
        line.split_whitespace().next()?.parse::<u64>().ok()
    });
    let more = free.is_some_and(|free| free >= NEEDED_KB);
    eprintln!("kept behind the picture: {} MB ({} MB free)", if more { 90 } else { 50 }, free.unwrap_or(0) / 1024);
    more
}

/// Says which step kept the thread of the UI waiting.
fn slow(step: &str, began: Instant) {
    let took = began.elapsed().as_millis();
    if took >= 12 {
        eprintln!("UI thread: {step} took {took} ms");
    }
}

impl GlVideo {
    /// On the TV's video path: notes the frame rate, then fits the speed to it.
    /// The sound needs no delay there. The display driver says that its video
    /// layer is 202 ms behind the window at 24 fps, but that is not so for
    /// pictures from an app: with that delay the sound was heard late.
    fn match_path(&mut self) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        let outside = player.thread.as_ref().is_some_and(|thread| thread.outside());
        if outside && !player.outside {
            let fps = player.session.client().frame_rate();
            player.fps = fps.unwrap_or(24000.0 / 1001.0);
        }
        let second = super::video_path::on_second_plane();
        if outside != player.outside && !second {
            // The path shows each picture at its time by itself, so mpv may draw them
            // as far ahead as there are buffers: after a jump the GPU is up to 100 ms late.
            let ahead = if outside { "0.08" } else { "0" };
            let args = ["set", "video-queue-offset", ahead].map(str::to_owned).to_vec();
            if let Err(error) = player.session.command(VideoCommand::Mpv(args)) {
                eprintln!("fluxa: video-queue-offset not set: {error}");
            }
        }
        player.outside = outside;
        super::video_path::set_outside(outside);
        self.match_screen(outside);
    }

    /// Plays the least bit faster or slower (0.1%) so that every picture fits the
    /// screen's refreshes. Another speed the user chose stays as it is.
    fn match_screen(&mut self, outside: bool) {
        let normal = self.speed == 1.0;
        let Some(player) = self.player.as_mut() else {
            return;
        };
        if !outside || !normal || player.even.is_some() || player.fps <= 0.0 {
            return;
        }
        let Some(speed) = super::video_path::even_speed(player.fps) else {
            return;
        };
        player.even = Some(speed);
        eprintln!("video path: {:.3} fps plays at {speed:.6} to fit the screen", player.fps);
        if (speed - 1.0).abs() > 1e-5 {
            self.set_speed(speed, false);
        }
    }

    /// `stretch`: keep the pitch, for speeds one would hear.
    fn set_speed(&mut self, speed: f64, stretch: bool) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        let stretch = if stretch { "yes" } else { "no" };
        for (name, value) in [
            ("audio-pitch-correction", stretch.to_owned()),
            ("speed", speed.to_string()),
        ] {
            let args = vec!["set".to_owned(), name.to_owned(), value];
            if let Err(error) = player.session.command(VideoCommand::Mpv(args)) {
                eprintln!("fluxa: {name} not set: {error}");
            }
        }
    }

    pub fn new(size: [u32; 2], options: Vec<(&'static str, String)>) -> Self {
        Self {
            options,
            size,
            player: None,
            retired: None,
            error: None,
            blocked: None,
            playing: Arc::default(),
            plane: false,
            plan: ThumbnailPlan::default(),
            subtitles: Vec::new(),
            threaded: false,
            redraw_on_pictures: false,
            calm: Default::default(),
            speed: 1.0,
            rect: None,
            start: None,
            device_audio: || Value::Null,
            audio: Vec::new(),
            audio_languages: String::new(),
        }
    }

    pub fn audio_output(mut self, output: fn() -> Value) -> Self {
        self.device_audio = output;
        self
    }

    pub fn on_plane(mut self) -> Self {
        self.plane = true;
        self
    }

    fn open(
        &mut self,
        device: &wgpu::Device,
        url: &str,
        extra: &[(&str, &str)],
        start_at: Option<f64>,
        preview: bool,
    ) {
        self.close();
        self.reap();
        self.error = None;
        self.speed = 1.0;
        super::video_path::set_frame_rate(0.0);
        if let Some(reason) = self.blocked.clone() {
            return self.fail(reason);
        }
        match Player::open(
            device,
            &self.options,
            self.size,
            url,
            extra,
            start_at,
            preview,
            &self.plan,
            &self.audio,
            self.threaded && !preview,
        ) {
            Ok(player) => {
                if self.rect.is_some() {
                    place(player.session.client(), self.size, self.rect);
                }
                self.player = Some(player);
            }
            Err(error) => self.fail(error),
        }
    }

    pub fn blocked(mut self, reason: Option<String>) -> Self {
        self.blocked = reason;
        self
    }

    pub fn playing(&self) -> Arc<AtomicBool> {
        self.playing.clone()
    }

    fn fail(&mut self, error: String) {
        eprintln!("fluxa: playback failed: {error}");
        self.close();
        self.error = Some(error);
    }

    fn close(&mut self) {
        self.playing.store(false, Ordering::Relaxed);
        let Some(player) = self.player.take() else {
            return;
        };
        super::video_path::set_outside(false);
        if !self.plane {
            return player.close();
        }
        if let Err(error) = player
            .session
            .client()
            .command_args(&["set", "pause", "yes"])
        {
            eprintln!("fluxa: could not pause before closing: {error}");
        }
        self.retired = Some(player);
    }
}

/// Environment read by mpv and libass when a video opens.
fn set_env(name: &str, value: &str) {
    if std::env::var(name).as_deref() != Ok(value) {
        unsafe { std::env::set_var(name, value) };
    }
}

/// How mpv treats 10-bit H.264, which the TV's decoder refuses.
fn set_hi10p(settings: &Value) {
    let mode = match settings.get("hi10pEngine").and_then(Value::as_str) {
        Some("off") => "off",
        // Leaves out the deblocking: close, but not the picture as it was encoded.
        Some("fast") => "fast",
        _ => "quality",
    };
    set_env("MPV_ESPLUS_HI10P", mode);
}

/// libass's drawing mode: exact, or with lighter edges for busy scenes.
fn set_subtitle_engine(settings: &Value) {
    let mode = match settings.get("subtitleEngine").and_then(Value::as_str) {
        Some("exact") => "0",
        Some("ultra") => "2",
        _ => "1",
    };
    set_env("LIBASS_EXPERIMENTAL_EDGES", mode);
}

/// Test switches for the subtitle renderer: Nuvio's engine and its split
/// render (read by mpv when a video opens), and mpv's render-ahead options.
fn subtitle_renderer(settings: &Value) -> Vec<(&'static str, String)> {
    let get = |key: &str| settings.get(key).and_then(Value::as_str);
    let nuvio = get("subtitleRenderer") != Some("standard");
    set_env("MPV_NV_ENGINE", if nuvio { "1" } else { "0" });
    let split = get("subtitleSplit") != Some("off");
    set_env("MPV_NV_ASS_SPLIT", if split { "1" } else { "0" });
    let threads = match get("subtitleThreads") {
        Some("off") => "0",
        Some(n @ ("1" | "2" | "3")) => n,
        _ => "-1",
    };
    let late = match get("subtitleLateFrames") {
        Some(s @ ("0" | "0.1" | "0.25" | "0.5")) => s,
        _ => "-1",
    };
    let adaptive = get("subtitleAdaptiveScale") == Some("on");
    // How far back mpv reads a subtitle track you pick during playback. mpv
    // drops what it read ahead and downloads again from there, so 10 s
    // stalled video for about half a second; 0 s did not stall and still
    // showed the new track at once (tested on the TV).
    let lookback = match get("subtitleSwitchLookback") {
        Some(s @ ("0" | "1" | "3" | "5" | "10")) => s,
        _ => "0",
    };
    set_env("MPV_SUB_SWITCH_LOOKBACK", lookback);
    // Subtitles over the TV's own video plane (HEVC, 8-bit H.264): how much
    // later Fluxa's picture reaches the screen than the TV's video, so mpv
    // draws the subtitles of the frame the TV shows when they appear. Off
    // keeps mpv's timing (about one frame ahead). Videos mpv draws itself
    // (Hi10P) are not affected.
    let tv_lead = match get("tvSubtitleLead") {
        Some(ms @ ("auto" | "-300" | "-250" | "-200" | "-150" | "-100" | "-50" | "0" | "20" | "40" | "60" | "80"
            | "100" | "120" | "160" | "200")) => ms,
        // TV sync: the TV holds Fluxa's window back itself, so no shift. The same
        // with the pictures on the second video plane: the subtitles are in them.
        Some("sync" | "plane2") => "off",
        _ => "auto",
    };
    set_env("MPV_ESPLUS_SUB_LEAD", tv_lead);
    // Picture timing: hold each finished picture until this long before its
    // frame is due, so pictures (and subtitles over the TV's own video) reach
    // the screen at the same point of their frame in light and heavy scenes.
    let present_lead_us = match get("videoPresentLead") {
        Some("asap") => -1,
        // Follow the screen refresh: taken early, then held by the presenter
        // until a safe point of its refresh.
        Some("refresh") => 26_000,
        Some(ms @ ("0" | "8" | "24" | "33")) => ms.parse::<i64>().unwrap_or(16) * 1000,
        _ => 16_000,
    };
    super::gl_thread::PRESENT_LEAD_US.store(present_lead_us, std::sync::atomic::Ordering::Relaxed);
    crate::render::refresh::FOLLOW.store(
        get("videoPresentLead") == Some("refresh"),
        std::sync::atomic::Ordering::Relaxed,
    );
    // "TV sync" test: the window gets a synced video surface, so the TV may
    // hold Fluxa's picture back by its own video processing delay (GV Sync).
    set_env(
        "MPV_ESPLUS_VIDEO_SYNC",
        if matches!(get("tvSubtitleLead"), Some("sync" | "plane2")) { "1" } else { "0" },
    );
    vec![
        ("sub-ass-render-threads", threads.to_owned()),
        ("sub-ass-late-frames", late.to_owned()),
        ("sub-ass-adaptive-scale", if adaptive { "yes" } else { "no" }.to_owned()),
    ]
}

/// Test switches for how a picture mpv decodes (Hi10P) reaches the GPU:
/// through a pixel buffer (opengl-pbo) instead of a direct copy, and decoded
/// straight into memory the renderer uploads from (vd-lavc-dr; it hung on the
/// first picture in nuvioNL, so off unless asked).
fn video_upload(settings: &Value) -> Vec<(&'static str, String)> {
    let get = |key: &str| settings.get(key).and_then(Value::as_str);
    let buffered = get("hi10pUpload") == Some("buffer");
    let direct = matches!(get("hi10pDirect"), Some("on" | "cached"));
    // Cached: the decoder's buffers are mapped CPU-cached and flushed before
    // each upload, instead of uncached (slow for the decoder to read back).
    set_env("MPV_GL_MAP_CACHED", if get("hi10pDirect") == Some("cached") { "1" } else { "0" });
    // Zero-copy: the decoder writes into the TV's own buffers and the GPU reads those. It is
    // the normal way; without the TV's functions mpv uses ordinary memory by itself.
    let zero_copy = matches!(get("hi10pDirect"), None | Some("zerocopy" | "zcheck"));
    set_env("MPV_TBM_DR", if zero_copy { "1" } else { "0" });
    set_env("MPV_TBM_CHECK", if get("hi10pDirect") == Some("zcheck") { "1" } else { "0" });
    // mpv says whether direct rendering is used only in its verbose log.
    set_env("FLUXA_MPV_LOG", if direct { "v" } else { "info" });
    // Decoded frames mpv queues before playback starts after a seek or at
    // the start. Off by default: on the TV it cut few drops and made every
    // seek start about 0.3 s later.
    let lead = match get("restartLead") {
        Some(n @ ("0" | "6" | "12" | "24")) => n,
        _ => "0",
    };
    set_env("MPV_RESTART_LEAD", lead);
    // Test settings for Hi10P: Tizen CPU boosting of the decoder threads (read
    // by fluxa-tizen every 2 s), mpv uploading 16-bit planes as byte pairs, and
    // which libmpv build loads after the next restart.
    set_env("FLUXA_CPU_BOOST", get("hi10pBoost").unwrap_or("off"));
    set_env("MPV_TEX16_BYTES", if get("hi10pTextures") == Some("integer") { "0" } else { "1" });
    super::video_path::WANTED.store(
        matches!(get("hi10pScreen"), Some("tv" | "tvplain" | "chip" | "chiponce" | "onepass")),
        std::sync::atomic::Ordering::Relaxed,
    );
    // mpv starts the sound when the first picture is drawn, not before the path is open.
    set_env("MPV_START_DRAWN", if super::video_path::wanted() { "1" } else { "0" });
    super::video_path::ANNOUNCE.store(
        get("hi10pScreen") != Some("tvplain"),
        std::sync::atomic::Ordering::Relaxed,
    );
    super::video_path::ONE_PASS.store(
        matches!(get("hi10pScreen"), Some("onepass" | "chiponce")),
        std::sync::atomic::Ordering::Relaxed,
    );
    // Read by fluxa-tizen when it opens the path (chip.c).
    set_env("FLUXA_VIDEO_CHIP", if matches!(get("hi10pScreen"), Some("chip" | "chiponce")) { "1" } else { "0" });
    // Videos the TV decodes for mpv: shown on the second video plane, with the
    // subtitles in the picture. The TV's decoder must then leave the second
    // scaler alone. The probe, not in the menu, only tries that plane.
    let second = get("tvSubtitleLead") == Some("plane2");
    super::video_path::SECOND_PLANE.store(second, std::sync::atomic::Ordering::Relaxed);
    super::video_path::TV_COLORS
        .store(get("tvColors") == Some("on"), std::sync::atomic::Ordering::Relaxed);
    let probe = !second && get("hi10pScreen") == Some("plane2");
    super::video_path::PROBE.store(probe, std::sync::atomic::Ordering::Relaxed);
    set_env("MPV_ESPLUS_VIDEO_RESOURCE", if second || probe { "0" } else { "3" });
    set_env("MPV_CATCHUP_SKIP", if get("hi10pCatchup") == Some("on") { "1" } else { "0" });
    // TV audio: Surround (lossless PCM, up to 7.1, the track's own rate; mpv
    // steps down when the TV refuses a format) or Stereo 16-bit 48 kHz.
    let surround = get("tvAudio") != Some("stereo");
    set_env("MPV_ESPLUS_AUDIO", if surround { "surround" } else { "stereo" });
    if let Ok(dir) = std::env::var("FLUXA_DATA_DIR") {
        let marker = std::path::Path::new(&dir).join("libmpv-variant");
        let _ = match get("decoderBuild") {
            Some("tuned") => std::fs::write(&marker, "tuned"),
            _ => std::fs::remove_file(&marker),
        };
    }
    let mut options = vec![
        ("opengl-pbo", if buffered { "yes" } else { "no" }.to_owned()),
        // Without it the decoder never asks for the TV's buffers. "auto" leaves other videos
        // in ordinary memory where mapped memory is slow to read.
        ("vd-lavc-dr", if direct { "yes" } else if zero_copy { "auto" } else { "no" }.to_owned()),
        // The second plane shows each picture at its time by itself, so mpv may
        // let go of one 20 ms early. The next is then drawn that much sooner;
        // until its own time mpv held it, never more than 42 ms ahead at 24 fps.
        ("video-queue-offset", if second { "0.02" } else { "0" }.to_owned()),
    ];
    // A shader cache mpv can write to (its default is under HOME, which the
    // TV app may not have), so the GPU does not compile them at every start.
    if let Ok(dir) = std::env::var("FLUXA_DATA_DIR") {
        let shaders = std::path::Path::new(&dir).join("mpv-shaders");
        let _ = std::fs::create_dir_all(&shaders);
        options.push(("gpu-shader-cache-dir", shaders.to_string_lossy().into_owned()));
    }
    // Decoder threads for videos mpv decodes (Hi10P); the TV app sets 3.
    if let Some(threads) = get("hi10pThreads").filter(|n| ["2", "3", "4", "5", "6"].contains(n)) {
        eprintln!("decoder threads: {threads}");
        options.push(("vd-lavc-threads", threads.to_owned()));
    }
    // Seconds of decoded pictures mpv keeps ready (2 by default; a 1080p
    // 10-bit picture is about 6 MB, so 2 s of 24 fps is about 290 MB).
    if let Some(secs) = Some(get("hi10pQueue").unwrap_or("1")).filter(|s| ["1", "0.5"].contains(s)) {
        eprintln!("decoded frame queue: {secs} s");
        options.push(("vd-queue-max-secs", secs.to_owned()));
    }
    // GPU load test: extra deblocking-like passes over every picture mpv
    // draws (shaders written at start by the Tizen app), to find the GPU
    // time left over while a video plays.
    let passes = get("gpuLoadTest")
        .filter(|n| ["1", "2", "4", "8", "16", "c1", "c2", "c4"].contains(n));
    if let (Some(passes), Ok(dir)) = (passes, std::env::var("FLUXA_GPU_LOAD_DIR")) {
        eprintln!("GPU load test: +{passes} passes on every picture");
        options.push(("glsl-shaders", format!("{dir}/load-{passes}.glsl")));
    }
    options
}

/// Of the plan only what is about the sound: the buffers are this file's, made for
/// a TV with little memory. "Stereo" in "TV audio" stays stereo on every output.
fn sound_options(settings: &Value, output: &Value, tv: bool) -> Vec<(String, String)> {
    let stereo = tv && settings.get("tvAudio").and_then(Value::as_str) == Some("stereo");
    let output = if stereo {
        serde_json::json!({ "maxChannels": 2 })
    } else {
        output.clone()
    };
    let Some(plan) = video_plan(settings, &output) else {
        return Vec::new();
    };
    mpv_options(&plan)
        .into_iter()
        .filter(|(name, _)| !tv || name.starts_with("audio-") || name == "af")
        .map(|(name, value)| {
            // The TV takes every layout as it is. A list of layouts makes mpv convert
            // sound that is in none of them, such as 5.1(side).
            if tv && name == "audio-channels" && value.starts_with("7.1") {
                (name, "auto".to_owned())
            } else {
                (name, value)
            }
        })
        .collect()
}

impl VideoBackend for GlVideo {
    fn configure(&mut self, settings: &Value) {
        self.audio = sound_options(settings, &(self.device_audio)(), self.plane);
        if self.plane {
            set_hi10p(settings);
            set_subtitle_engine(settings);
            self.subtitles = subtitle_renderer(settings);
            self.subtitles.extend(video_upload(settings));
            self.threaded = settings.get("videoDrawThread").and_then(Value::as_str) != Some("off");
            self.redraw_on_pictures =
                settings.get("videoRedraw").and_then(Value::as_str) != Some("refresh");
        }
    }

    fn load(&mut self, _instance: &wgpu::Instance, device: &wgpu::Device, url: &str) {
        let start = self.start.take();
        let subtitles = self.subtitles.clone();
        let languages = std::mem::take(&mut self.audio_languages);
        let extra: Vec<(&str, &str)> = (!languages.is_empty())
            .then_some(("alang", languages.as_str()))
            .into_iter()
            .chain(subtitles.iter().map(|(k, v)| (*k, v.as_str())))
            .chain(more_behind().then_some(("demuxer-max-back-bytes", "90MiB")))
            .collect();
        self.open(device, url, &extra, start, false);
    }

    fn audio_languages(&mut self, languages: Vec<String>) {
        self.audio_languages = languages.join(",");
    }

    fn start_at(&mut self, seconds: f64) -> bool {
        self.start = Some(seconds);
        true
    }

    fn starts_at(&self) -> bool {
        true
    }

    fn previews(&self) -> bool {
        self.plane
    }

    fn load_preview(&mut self, _instance: &wgpu::Instance, device: &wgpu::Device, url: &str) {
        self.open(device, url, &PREVIEW_OPTIONS, None, true);
    }

    fn place_preview(&mut self, rect: Option<[f32; 4]>) {
        self.rect = rect;
        if let Some(player) = self.player.as_ref() {
            place(player.session.client(), self.size, rect);
        }
    }

    fn preview_needs_render(&self) -> bool {
        self.player
            .as_ref()
            .is_some_and(|player| {
                player
                    .render
                    .as_ref()
                    .is_some_and(MpvRenderState::opengl_update_pending)
            })
    }

    fn stop(&mut self) {
        self.close();
        self.error = None;
    }

    fn closing(&self) -> bool {
        self.retired.is_some()
    }

    fn reap(&mut self) {
        if let Some(player) = self.retired.take() {
            let started = Instant::now();
            player.close();
            eprintln!("fluxa: player torn down in {:?}", started.elapsed());
        }
    }

    fn command(&mut self, command: VideoCommand) {
        if let VideoCommand::SetSpeed(speed) = &command {
            self.speed = *speed;
            if let Some(player) = self.player.as_mut()
                && player.even.take().is_some()
            {
                // Back at normal speed, match_screen() sets it again.
                return self.set_speed(*speed, true);
            }
        }
        let Some(player) = self.player.as_mut() else {
            return;
        };
        let result = player.session.command(command);
        if let Err(error) = result {
            eprintln!("fluxa: mpv command failed: {error}");
        }
    }

    fn picture_ready(&self) -> Option<bool> {
        if !self.redraw_on_pictures {
            return None;
        }
        let player = self.player.as_ref()?;
        if !player.first_frame {
            return None;
        }
        if self.calm.drawing() {
            return Some(true);
        }
        Some(match (player.thread.as_ref(), player.render.as_ref()) {
            (Some(thread), _) => thread.has_ready(),
            (None, Some(render)) => render.opengl_update_pending(),
            (None, None) => true,
        })
    }

    fn beside_window(&self) -> bool {
        self.player
            .as_ref()
            .is_some_and(|player| player.first_frame && player.outside)
            && !self.calm.drawing()
    }

    fn window_stale(&mut self, still: bool) -> bool {
        let outside = self.player.as_ref().is_some_and(|player| player.outside);
        self.calm.draw(still && outside)
    }

    fn render(&mut self, device: &wgpu::Device) -> Option<wgpu::TextureView> {
        let began = Instant::now();
        self.match_path();
        slow("fitting the video path", began);
        match self.player.as_mut()?.draw(device) {
            Ok(view) => view,
            Err(error) => {
                self.fail(error);
                None
            }
        }
    }

    fn status(&mut self) -> VideoStatus {
        let on_plane = self.plane;
        let status = match self.player.as_mut() {
            Some(player) => {
                if player.first_frame && player.cache_logged.elapsed().as_secs() >= 3 {
                    player.cache_logged = Instant::now();
                    // Nothing here may wait for mpv: this is the thread that
                    // shows the pictures. The numbers are the answers to the
                    // questions asked 3 s ago.
                    let client = player.session.client();
                    let cache = client.fast_position_status();
                    eprintln!(
                        "cache: ahead {:?}s, speed {:?} B/s, video {:?} b/s, audio {:?} b/s",
                        cache.demuxer_cache_duration,
                        cache.cache_speed,
                        client.diagnostic("video-bitrate"),
                        client.diagnostic("audio-bitrate")
                    );
                    client.ask_diagnostics();
                }
                if player.first_frame && player.perf_logged.elapsed().as_secs() >= 10 {
                    player.perf_logged = Instant::now();
                    eprintln!("{}", player.perf_line());
                }
                let has_frame = player.presented(on_plane);
                let status = player.session.status(has_frame, self.error.clone());
                if !player.first_frame
                    && let Some(fps) = player.session.client().frame_rate()
                {
                    super::video_path::set_frame_rate(fps);
                }
                status
            }
            None => VideoStatus {
                error: self.error.clone(),
                volume: 100.0,
                ..VideoStatus::default()
            },
        };
        self.playing
            .store(status.duration > 0.0 && !status.paused, Ordering::Relaxed);
        status
    }

    fn track_count(&mut self) -> usize {
        self.player
            .as_ref()
            .map_or(0, |player| player.session.track_count())
    }

    fn past_lines(&mut self) -> Option<String> {
        self.player.as_mut()?.session.past_lines()
    }

    fn dialogue(&mut self) -> Vec<String> {
        self.player
            .as_ref()
            .map(|player| player.session.dialogue())
            .unwrap_or_default()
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

    fn tracks(&mut self) -> Vec<VideoTrack> {
        self.player
            .as_ref()
            .map(|player| player.session.tracks())
            .unwrap_or_default()
    }

    fn tracks_version(&self) -> u64 {
        self.player
            .as_ref()
            .map_or(0, |player| player.session.tracks_version())
    }

    fn stats(&mut self) -> Option<PlaybackStats> {
        Some(self.player.as_mut()?.session.stats())
    }

    fn analyze_audio(
        &mut self,
        url: &str,
        start: f64,
        length: f64,
    ) -> Option<Receiver<Option<SpeechEnergy>>> {
        Some(mpv::analyze_audio(url, start, length))
    }

    fn thumbnails(&mut self, plan: &ThumbnailPlan) {
        self.plan = plan.clone();
        if let Some(player) = self.player.as_mut() {
            player.session.set_thumbnails(plan);
        }
    }

    fn thumbnail_progress(&mut self) -> Option<ThumbnailProgress> {
        self.player.as_ref()?.session.thumbnail_progress()
    }

    fn release_start(&mut self) {
        if let Some(player) = self.player.as_mut() {
            player.session.release_start();
        }
    }

    fn request_thumbnail(&mut self, time: f64) {
        if let Some(player) = self.player.as_mut() {
            player.session.request_thumbnail(time);
        }
    }

    fn take_thumbnail(&mut self) -> Option<Thumbnail> {
        self.player.as_mut()?.session.take_thumbnail()
    }

    fn passthrough(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey video through the drawing thread, shown by wgpu.
    /// Needs a libmpv and a GLES driver (Mesa's software one will do).
    #[test]
    #[ignore = "needs libmpv and GLES"]
    fn a_picture_of_the_drawing_thread_reaches_the_ui() {
        let file = std::env::temp_dir().join(format!("fluxa-grey-{}.y4m", std::process::id()));
        let mut film = b"YUV4MPEG2 W64 H64 F25:1 Ip A1:1 C420jpeg\n".to_vec();
        for _ in 0..100 {
            film.extend_from_slice(b"FRAME\n");
            film.resize(film.len() + 64 * 64, 200);
            film.resize(film.len() + 64 * 32, 128);
        }
        std::fs::write(&file, film).unwrap();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::GL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let limits = wgpu::Limits::downlevel_webgl2_defaults();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        }))
        .unwrap();
        let size = [64, 64];
        let mut video = GlVideo::new(size, vec![("ao", "null".into())]);
        video.threaded = true;
        video.load(&instance, &device, file.to_str().unwrap());
        let began = Instant::now();
        let mut shown = 0;
        // More pictures than slots: each slot is drawn again after wgpu took it over.
        while shown < 20 {
            assert!(began.elapsed().as_secs() < 20, "{shown} pictures, {:?}", video.error);
            let _ = video.status();
            let Some(view) = video.render(&device) else {
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            };
            shown += 1;
            let grey = pixel(&device, &queue, &view);
            assert!(grey[0].abs_diff(214) < 4 && grey[3] == 255, "picture {shown}: {grey:?}");
        }
        assert!(video.player.as_ref().unwrap().thread.is_some());
        video.stop();
        let _ = std::fs::remove_file(file);
    }

    /// The middle of a texture, drawn into another one and read back.
    fn pixel(device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView) -> [u8; 4] {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(
                "@group(0) @binding(0) var t: texture_2d<f32>;
                 @vertex fn v(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
                     return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0); }
                 @fragment fn f() -> @location(0) vec4f { return textureLoad(t, vec2i(32, 32), 0); }"
                    .into(),
            ),
        });
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: None,
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: None,
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            }],
        });
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d::default(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 256,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.create_view(&Default::default()),
                    depth_slice: None,
                    resolve_target: None,
                    ops: Default::default(),
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d::default(),
        );
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = buffer.slice(..).get_mapped_range().unwrap();
        [bytes[0], bytes[1], bytes[2], bytes[3]]
    }

    #[test]
    fn wide_hero_grows_downwards_instead_of_leaving_side_gaps() {
        let hero = cover([0.0, 0.0, 1920.0, 950.0], [1920.0, 1080.0]);
        assert_eq!(hero, [0.0, 0.0, 1920.0, 1080.0]);
    }
}
