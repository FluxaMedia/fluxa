use std::ffi::{CStr, c_char, c_void};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;

use fluxa_mpv::{MpvClientHandle, MpvRenderState};
use glow::HasContext;
use khronos_egl as egl;
use serde_json::Value;
use web_time::Instant;
use wgpu::hal::api::Gles;

use crate::playback::audio::{mpv_options, video_plan};
use crate::playback::mpv::{self, MpvSession};
use crate::{
    PlaybackStats, SpeechEnergy, Thumbnail, ThumbnailPlan, ThumbnailProgress, VideoBackend,
    VideoCommand, VideoStatus, VideoTrack, VoiceActivity,
};

const OPTIONS: [(&str, &str); 9] = [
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

const FRAMES: usize = 3;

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
        if let Err(error) = client.command(&["set", &property, &value]) {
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

struct Gl {
    device: wgpu::Device,
    display: egl::Display,
    context: egl::Context,
    surface: Option<egl::Surface>,
    api: glow::Context,
}

unsafe impl Send for Gl {}

impl Gl {
    fn new(device: &wgpu::Device) -> Result<Self, String> {
        let hal = unsafe { device.as_hal::<Gles>() }.ok_or("not a GLES device")?;
        let adapter = hal.context();
        let instance = adapter.egl_instance().ok_or("no EGL instance")?;
        let display = *adapter.raw_display().ok_or("no EGL display")?;
        let shared = unsafe { egl::Context::from_ptr(adapter.raw_context()) };
        let query = |attribute| {
            instance
                .query_context(display, shared, attribute)
                .map_err(|error| format!("EGL context query failed: {error}"))
        };
        let config = instance
            .choose_first_config(
                display,
                &[egl::CONFIG_ID, query(egl::CONFIG_ID)?, egl::NONE],
            )
            .ok()
            .flatten()
            .ok_or("no EGL config for the video context")?;
        instance
            .bind_api(query(egl::CONTEXT_CLIENT_TYPE)? as egl::Enum)
            .map_err(|error| format!("EGL API unavailable: {error}"))?;
        let attributes = adapter
            .context_attributes()
            .ok_or("no EGL context attributes")?;
        let context = instance
            .create_context(display, config, Some(shared), attributes)
            .map_err(|error| format!("no shared video context: {error}"))?;
        let surface = instance
            .create_pbuffer_surface(display, config, &[egl::WIDTH, 1, egl::HEIGHT, 1, egl::NONE])
            .ok();
        instance
            .make_current(display, surface, surface, Some(context))
            .map_err(|error| format!("video context unusable: {error}"))?;
        let api = unsafe {
            glow::Context::from_loader_function(|name| wgpu::hal::gles::gl_address(name))
        };
        Ok(Self {
            device: device.clone(),
            display,
            context,
            surface,
            api,
        })
    }

    fn with_instance(&self, f: impl FnOnce(&egl::DynamicInstance<egl::EGL1_4>)) {
        if let Some(hal) = unsafe { self.device.as_hal::<Gles>() }
            && let Some(instance) = hal.context().egl_instance()
        {
            f(instance);
        }
    }

    fn enter(&self) {
        self.with_instance(|instance| {
            if let Err(error) =
                instance.make_current(self.display, self.surface, self.surface, Some(self.context))
            {
                eprintln!("fluxa: video context lost: {error}");
            }
        });
    }

    fn frame(&self, size: [u32; 2]) -> Result<Frame, String> {
        let gl = &self.api;
        let (name, framebuffer) = unsafe {
            let name = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(name));
            gl.tex_storage_2d(
                glow::TEXTURE_2D,
                1,
                glow::RGBA8,
                size[0] as i32,
                size[1] as i32,
            );
            let framebuffer = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(name),
                0,
            );
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.finish();
            (name, framebuffer)
        };
        let extent = wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        };
        let texture = unsafe {
            let hal = self.device.as_hal::<Gles>().ok_or("not a GLES device")?;
            hal.texture_from_raw(
                name.0,
                &wgpu::hal::TextureDescriptor {
                    label: Some("mpv overlay"),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUses::RESOURCE | wgpu::TextureUses::COLOR_TARGET,
                    memory_flags: wgpu::hal::MemoryFlags::empty(),
                    view_formats: Vec::new(),
                },
                None,
            )
        };
        let texture = unsafe {
            self.device.create_texture_from_hal::<Gles>(
                texture,
                &wgpu::TextureDescriptor {
                    label: Some("mpv overlay"),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::TextureUses::RESOURCE,
            )
        };
        Ok(Frame {
            texture,
            framebuffer,
        })
    }
}

impl Drop for Gl {
    fn drop(&mut self) {
        self.with_instance(|instance| {
            let _ = instance.make_current(self.display, None, None, None);
            let _ = instance.destroy_context(self.display, self.context);
            if let Some(surface) = self.surface {
                let _ = instance.destroy_surface(self.display, surface);
            }
        });
    }
}

struct Frame {
    texture: wgpu::Texture,
    framebuffer: glow::NativeFramebuffer,
}

struct Player {
    render: MpvRenderState,
    session: MpvSession,
    frames: Vec<Frame>,
    next: usize,
    first_frame: bool,
    started_at: Option<f64>,
    advanced: bool,
    cache_logged: Instant,
}

impl Player {
    fn presented(&mut self, on_plane: bool) -> bool {
        if !self.first_frame {
            return false;
        }
        if !on_plane || self.advanced {
            return true;
        }
        let at = self
            .session
            .client()
            .fast_position_status()
            .time_pos
            .and_then(|value| value.parse::<f64>().ok())
            .unwrap_or(0.0);
        let from = *self.started_at.get_or_insert(at);
        self.advanced = at > from + 0.1;
        self.advanced
    }

    fn open(
        gl: &Gl,
        platform: &[(&str, String)],
        size: [u32; 2],
        url: &str,
        extra: &[(&str, &str)],
        preview: bool,
        plan: &ThumbnailPlan,
        audio: &[(String, String)],
    ) -> Result<Self, String> {
        let options: Vec<(&str, &str)> = OPTIONS
            .iter()
            .copied()
            .chain(platform.iter().map(|(name, value)| (*name, value.as_str())))
            .chain(extra.iter().copied())
            .collect();
        let frames = (0..FRAMES)
            .map(|_| gl.frame(size))
            .collect::<Result<Vec<_>, _>>()?;
        gl.enter();
        let (client, mut render) = MpvClientHandle::new_embedded(&options)?;
        render.create_opengl_context(proc_address)?;
        client.apply_options(audio)?;
        client.set_http_headers(&fluxa_effects::cached_stream_headers(url))?;
        let session = MpvSession::open(client, url, None, preview, plan)?;
        Ok(Self {
            render,
            session,
            frames,
            next: 0,
            first_frame: false,
            started_at: None,
            advanced: false,
            cache_logged: Instant::now(),
        })
    }

    fn close(self, gl: &Gl) {
        let Self {
            render,
            mut session,
            frames,
            ..
        } = self;
        gl.enter();
        session.stop();
        drop(render);
        for frame in &frames {
            unsafe { gl.api.delete_framebuffer(frame.framebuffer) };
        }
        drop(session);
    }

    fn draw(&mut self, gl: &Gl) -> Result<Option<wgpu::TextureView>, String> {
        self.session.events()?;
        if !self.render.take_opengl_update() {
            return Ok(None);
        }
        let frame = &self.frames[self.next];
        let size = [frame.texture.width() as i32, frame.texture.height() as i32];
        gl.enter();
        if !self
            .render
            .render_opengl_frame(frame.framebuffer.0.get(), size[0], size[1])?
        {
            return Ok(None);
        }
        self.render.report_swap();
        unsafe { gl.api.finish() };
        let view = frame.texture.create_view(&Default::default());
        self.next = (self.next + 1) % self.frames.len();
        self.first_frame = true;
        Ok(Some(view))
    }
}

pub struct GlVideo {
    options: Vec<(&'static str, String)>,
    size: [u32; 2],
    player: Option<Player>,
    retired: Option<Player>,
    gl: Option<Gl>,
    error: Option<String>,
    blocked: Option<String>,
    playing: Arc<AtomicBool>,
    plane: bool,
    plan: ThumbnailPlan,
    rect: Option<[f32; 4]>,
    start: Option<String>,
    device_audio: fn() -> Value,
    audio: Vec<(String, String)>,
}

impl GlVideo {
    pub fn new(size: [u32; 2], options: Vec<(&'static str, String)>) -> Self {
        Self {
            options,
            size,
            player: None,
            retired: None,
            gl: None,
            error: None,
            blocked: None,
            playing: Arc::default(),
            plane: false,
            plan: ThumbnailPlan::default(),
            rect: None,
            start: None,
            device_audio: || Value::Null,
            audio: Vec::new(),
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

    fn open(&mut self, device: &wgpu::Device, url: &str, extra: &[(&str, &str)], preview: bool) {
        self.close();
        self.reap();
        self.error = None;
        if let Some(reason) = self.blocked.clone() {
            return self.fail(reason);
        }
        if self.gl.as_ref().is_none_or(|gl| gl.device != *device) {
            self.gl = None;
            match Gl::new(device) {
                Ok(gl) => self.gl = Some(gl),
                Err(error) => return self.fail(error),
            }
        }
        let Some(gl) = self.gl.as_ref() else {
            return;
        };
        gl.enter();
        match Player::open(
            gl,
            &self.options,
            self.size,
            url,
            extra,
            preview,
            &self.plan,
            &self.audio,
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
        if !self.plane {
            if let Some(gl) = self.gl.as_ref() {
                player.close(gl);
            }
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

impl VideoBackend for GlVideo {
    fn configure(&mut self, settings: &Value) {
        if let Some(plan) = video_plan(settings, &(self.device_audio)()) {
            self.audio = mpv_options(&plan);
        }
    }

    fn load(&mut self, _instance: &wgpu::Instance, device: &wgpu::Device, url: &str) {
        let start = self.start.take();
        let extra: Vec<(&str, &str)> = start
            .as_deref()
            .map(|at| ("start", at))
            .into_iter()
            .collect();
        self.open(device, url, &extra, false);
    }

    fn start_at(&mut self, seconds: f64) -> bool {
        if !self.plane {
            return false;
        }
        self.start = Some(format!("{seconds:.3}"));
        true
    }

    fn previews(&self) -> bool {
        self.plane
    }

    fn starts_at(&self) -> bool {
        self.plane
    }

    fn load_preview(&mut self, _instance: &wgpu::Instance, device: &wgpu::Device, url: &str) {
        self.open(device, url, &PREVIEW_OPTIONS, true);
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
            .is_some_and(|player| player.render.opengl_update_pending())
    }

    fn stop(&mut self) {
        self.close();
        self.error = None;
    }

    fn closing(&self) -> bool {
        self.retired.is_some()
    }

    fn reap(&mut self) {
        if let Some(player) = self.retired.take()
            && let Some(gl) = self.gl.as_ref()
        {
            player.close(gl);
        }
    }

    fn command(&mut self, command: VideoCommand) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        let result = player.session.command(command);
        if let Err(error) = result {
            eprintln!("fluxa: mpv command failed: {error}");
        }
    }

    fn render(&mut self, _device: &wgpu::Device) -> Option<wgpu::TextureView> {
        match self.player.as_mut()?.draw(self.gl.as_ref()?) {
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
                    let cache = player.session.client().status();
                    eprintln!(
                        "cache: ahead {:?}s, speed {:?} B/s, video {:?} b/s, audio {:?} b/s",
                        cache.demuxer_cache_duration,
                        cache.cache_speed,
                        cache.video_bitrate,
                        cache.audio_bitrate
                    );
                }
                let has_frame = player.presented(on_plane);
                player.session.status(has_frame, self.error.clone())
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

    fn tracks(&mut self) -> Vec<VideoTrack> {
        self.player
            .as_ref()
            .map(|player| player.session.tracks())
            .unwrap_or_default()
    }

    fn stats(&mut self) -> Option<PlaybackStats> {
        Some(self.player.as_ref()?.session.stats())
    }

    fn dialogue(&mut self) -> Vec<String> {
        self.player
            .as_ref()
            .map(|player| player.session.dialogue())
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
    use super::cover;

    #[test]
    fn wide_hero_grows_downwards_instead_of_leaving_side_gaps() {
        let hero = cover([0.0, 0.0, 1920.0, 950.0], [1920.0, 1080.0]);
        assert_eq!(hero, [0.0, 0.0, 1920.0, 1080.0]);
    }
}
