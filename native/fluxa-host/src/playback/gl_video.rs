use std::ffi::{CStr, c_char, c_void};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::thread::JoinHandle;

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

const OPTIONS: [(&str, &str); 10] = [
    ("network-timeout", "15"),
    ("hwdec", "no"),
    ("video-timing-offset", "0"),
    ("vd-queue-enable", "yes"),
    ("vd-queue-max-secs", "2"),
    ("gapless-audio", "no"),
    ("hr-seek", "no"),
    ("sub-font-provider", "none"),
    ("cache-secs", "20"),
    ("demuxer-max-bytes", "48MiB"),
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

    /// Ends mpv on a thread of its own, which is returned.
    fn close(self) -> Option<JoinHandle<()>> {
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
        let began = Instant::now();
        std::thread::Builder::new()
            .name("mpv-end".into())
            .spawn(move || {
                drop(session);
                eprintln!("fluxa: mpv ended in {:?}", began.elapsed());
            })
            .ok()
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

struct Waiting {
    device: wgpu::Device,
    url: String,
    extra: Vec<(String, String)>,
    start_at: Option<f64>,
    preview: bool,
    commands: Vec<VideoCommand>,
}

pub struct GlVideo {
    options: Vec<(&'static str, String)>,
    size: [u32; 2],
    player: Option<Player>,
    retired: Option<Player>,
    /// The last player's mpv, while it ends. A stuck connection may hold it for seconds.
    ending: Option<JoinHandle<()>>,
    /// The video to open once it has ended: the TV has one decoder.
    waiting: Option<Waiting>,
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
            let client = player.session.client();
            let fps = client.film_rate().or_else(|| client.told_rate());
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
            ending: None,
            waiting: None,
            error: None,
            blocked: None,
            playing: Arc::default(),
            plane: false,
            plan: ThumbnailPlan::default(),
            subtitles: Vec::new(),
            threaded: false,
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
        if self.ending.as_ref().is_some_and(|ending| !ending.is_finished()) {
            self.error = None;
            self.waiting = Some(Waiting {
                device: device.clone(),
                url: url.to_owned(),
                extra: extra
                    .iter()
                    .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                    .collect(),
                start_at,
                preview,
                commands: Vec::new(),
            });
            return;
        }
        self.ending = None;
        self.error = None;
        self.speed = 1.0;
        super::video_path::set_frame_rate(None, None);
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

    fn open_waiting(&mut self) {
        if self.ending.as_ref().is_some_and(|ending| !ending.is_finished()) {
            return;
        }
        let Some(next) = self.waiting.take() else {
            return;
        };
        let extra: Vec<_> = next
            .extra
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        self.open(&next.device, &next.url, &extra, next.start_at, next.preview);
        for command in next.commands {
            VideoBackend::command(self, command);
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
        self.waiting = None;
        let Some(player) = self.player.take() else {
            return;
        };
        super::video_path::set_outside(false);
        if !self.plane {
            self.ending = player.close();
            return;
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

impl Drop for GlVideo {
    fn drop(&mut self) {
        self.close();
        VideoBackend::reap(self);
        if let Some(ending) = self.ending.take() {
            // The TV needs its main loop to let the player go.
            let _ = fluxa_mpv::while_serving(|| ending.join());
        }
    }
}

/// Environment read by mpv when a video opens.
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

/// Where the subtitles of a video the TV decodes go. "auto": into the picture on a TV whose
/// colours are known, as only there the picture mpv draws looks like the TV's own.
fn subtitle_mode(setting: Option<&str>, colours_known: bool) -> &'static str {
    match setting {
        Some("overlay") => "overlay",
        Some("picture") => "picture",
        Some("reference") => "reference",
        _ if colours_known => "picture",
        _ => "overlay",
    }
}

/// What mpv and the video path need to know on a TV, set before a video opens.
fn tv_options(settings: &Value) -> Vec<(&'static str, String)> {
    use std::sync::atomic::Ordering::Relaxed;
    let get = |key: &str| settings.get(key).and_then(Value::as_str);
    // Videos the TV decodes: it shows its own picture, with the subtitles in the app's
    // window above it. Or the pictures come to mpv, which draws the subtitles into them and
    // shows them on the second video plane ("picture") or in the window ("reference", which
    // the TV refreshes at 50 Hz).
    let subtitles = subtitle_mode(get("tvSubtitles"), super::tv_look::colours_known());
    let second_plane = subtitles == "picture";
    let in_picture = second_plane || subtitles == "reference";
    super::video_path::SECOND_PLANE.store(second_plane, Relaxed);
    super::video_path::TV_COLORS.store(get("tvColors") != Some("off"), Relaxed);
    // The window reaches the screen later than the TV's own video.
    set_env("MPV_ESPLUS_SUB_LEAD", if in_picture { "off" } else { "auto" });
    set_env("MPV_ESPLUS_VIDEO_SYNC", if in_picture { "1" } else { "0" });
    // The TV's decoder must leave the second scaler alone.
    set_env("MPV_ESPLUS_VIDEO_RESOURCE", if second_plane { "0" } else { "3" });
    // The sound starts when the first picture is drawn, not before the path is open.
    set_env("MPV_START_DRAWN", if super::video_path::wanted() { "1" } else { "0" });
    // Lossless PCM up to 7.1, or 16-bit stereo at 48 kHz.
    let stereo = get("tvAudio") == Some("stereo");
    set_env("MPV_ESPLUS_AUDIO", if stereo { "stereo" } else { "surround" });
    set_env("MPV_TBM_DR", "1");
    // 16-bit planes go up as byte pairs: this GPU has no such textures.
    set_env("MPV_TEX16_BYTES", "1");
    // Reading back for a newly picked subtitle track stalled the video.
    set_env("MPV_SUB_SWITCH_LOOKBACK", "0");
    let mut options = vec![
        // The decoder writes into the TV's own buffers and the GPU reads those. "auto"
        // leaves other videos in ordinary memory where mapped memory is slow to read.
        ("vd-lavc-dr", "auto".to_owned()),
        // Of what was played, more than this many seconds only while the TV has memory to
        // spare. By size alone it was 90 s of a Hi10P video.
        ("demuxer-spare-back-secs", "30".to_owned()),
        // mpv draws on its own thread, so it may begin before the picture is due.
        ("video-timing-offset", "0.05".to_owned()),
        // A 1080p 10-bit picture is about 6 MB.
        ("vd-queue-max-secs", "1".to_owned()),
        // The second plane shows each picture at its time by itself, so mpv may let go of
        // one 20 ms early. The next is then drawn that much sooner.
        ("video-queue-offset", if second_plane { "0.02" } else { "0" }.to_owned()),
    ];
    // mpv's default is under HOME, which the app may not have. Without a cache the GPU
    // compiles the shaders at every start.
    if let Ok(dir) = std::env::var("FLUXA_DATA_DIR") {
        let shaders = std::path::Path::new(&dir).join("mpv-shaders");
        let _ = std::fs::create_dir_all(&shaders);
        options.push(("gpu-shader-cache-dir", shaders.to_string_lossy().into_owned()));
    }
    options
}

/// Of the plan only what is about the sound: the buffers are this file's, made for
/// a TV with little memory. "TV audio" by itself takes the best the output carries;
/// each other choice stays on every output.
fn sound_options(settings: &Value, output: &Value, tv: bool) -> Vec<(String, String)> {
    let chosen = settings.get("tvAudio").and_then(Value::as_str).filter(|_| tv);
    let output = match chosen {
        Some("stereo") => serde_json::json!({ "maxChannels": 2 }),
        Some("surround") => serde_json::json!({"passthrough": ["eac3", "ac3"], "maxChannels": 8}),
        Some("dolby") => {
            serde_json::json!({"passthrough": ["ac3"], "maxChannels": 2, "ac3Encode": true})
        }
        _ => output.clone(),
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
            self.subtitles = tv_options(settings);
            self.threaded = true;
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
            .chain((self.plane && more_behind()).then_some(("demuxer-max-back-bytes", "90MiB")))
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
            self.ending = player.close();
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
        if let Some(waiting) = self.waiting.as_mut() {
            waiting.commands.push(command);
            return;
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
        if !self.plane {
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
        self.open_waiting();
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
                if !player.first_frame {
                    let client = player.session.client();
                    super::video_path::set_frame_rate(client.film_rate(), client.told_rate());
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

    #[test]
    fn subtitles_go_into_the_picture_by_themselves_only_on_a_known_tv() {
        assert_eq!(subtitle_mode(None, true), "picture");
        assert_eq!(subtitle_mode(Some("auto"), true), "picture");
        assert_eq!(subtitle_mode(Some("auto"), false), "overlay");
        assert_eq!(subtitle_mode(Some("overlay"), true), "overlay");
        assert_eq!(subtitle_mode(Some("picture"), false), "picture");
    }

    #[test]
    fn sound_goes_out_untouched_where_the_output_can_carry_it() {
        let hdmi = serde_json::json!({"passthrough": ["eac3", "ac3"], "maxChannels": 8});
        let optical = serde_json::json!(
            {"passthrough": ["eac3", "ac3"], "maxChannels": 2, "ac3Encode": true}
        );
        let of = |chosen: &str, output: &Value| {
            let settings = serde_json::json!({ "tvAudio": chosen });
            sound_options(&settings, output, true)
                .into_iter()
                .collect::<std::collections::HashMap<_, _>>()
        };
        let sent = |options: &std::collections::HashMap<String, String>, name: &str| {
            options.get(name).cloned().unwrap_or_default()
        };
        let auto = of("auto", &hdmi);
        assert_eq!(sent(&auto, "audio-spdif"), "eac3,ac3");
        assert_eq!(sent(&auto, "audio-channels"), "auto");
        assert_eq!(sent(&auto, "af"), "");
        // Dolby tracks stay as they are; others with more than two channels become AC3.
        let auto = of("auto", &optical);
        assert_eq!(sent(&auto, "audio-spdif"), "eac3,ac3");
        assert_eq!(sent(&auto, "af"), "lavcac3enc");
        // For a TV that does not convert Dolby Digital Plus: that becomes AC3 here too.
        let dolby = of("dolby", &hdmi);
        assert_eq!(sent(&dolby, "audio-spdif"), "ac3");
        assert_eq!(sent(&dolby, "af"), "lavcac3enc");
        assert_eq!(of("surround", &optical), of("auto", &hdmi));
        let stereo = of("stereo", &hdmi);
        assert_eq!(sent(&stereo, "audio-spdif"), "");
        assert_eq!(sent(&stereo, "audio-channels"), "stereo");
    }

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
