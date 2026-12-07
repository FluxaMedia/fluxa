use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;

use fluxa_host::mpv::{self, Chapters};
use fluxa_host::{PlaybackStats, VideoBackend, VideoCommand, VideoStatus, VideoTrack};
use fluxa_mpv::{MpvClientHandle, MpvRenderState, PlayerEvent};
use glow::HasContext;
use wgpu::hal::api::Gles;

type EglGetProcAddress = unsafe extern "C" fn(*const c_char) -> *mut c_void;

struct Gl {
    egl: EglGetProcAddress,
    gles: libloading::Library,
}

static GL: OnceLock<Gl> = OnceLock::new();

unsafe extern "C" fn proc_address(_: *mut c_void, name: *const c_char) -> *mut c_void {
    let Some(gl) = GL.get() else {
        return std::ptr::null_mut();
    };
    let address = unsafe { (gl.egl)(name) };
    if !address.is_null() {
        return address;
    }
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    unsafe { gl.gles.get::<*mut c_void>(name) }.map_or(std::ptr::null_mut(), |symbol| *symbol)
}

fn load_proc_address() -> Result<(), String> {
    if GL.get().is_some() {
        return Ok(());
    }
    let library = unsafe { libloading::Library::new("libEGL.so.1") }.map_err(|e| e.to_string())?;
    let egl = unsafe {
        *library
            .get::<EglGetProcAddress>(b"eglGetProcAddress")
            .map_err(|e| e.to_string())?
    };
    std::mem::forget(library);
    let gles = unsafe { libloading::Library::new("libGLESv2.so.2") }.map_err(|e| e.to_string())?;
    let _ = GL.set(Gl { egl, gles });
    Ok(())
}

fn with_gl<R>(device: &wgpu::Device, f: impl FnOnce(&glow::Context) -> R) -> Result<R, String> {
    let hal = unsafe { device.as_hal::<Gles>() }.ok_or("not a GLES device")?;
    let gl = hal.context().lock();
    let vertex_array = unsafe { gl.get_parameter_i32(glow::VERTEX_ARRAY_BINDING) };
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
    render: MpvRenderState,
    client: MpvClientHandle,
    texture: wgpu::Texture,
    framebuffer: glow::NativeFramebuffer,
    device: wgpu::Device,
    first_frame: bool,
    chapters: Chapters,
}

impl Player {
    fn open(
        device: &wgpu::Device,
        window: usize,
        size: [u32; 2],
        url: &str,
    ) -> Result<Self, String> {
        load_proc_address()?;
        let window = window.to_string();
        let (mut client, mut render) = MpvClientHandle::new_embedded(&[
            ("wid", &window),
            ("ao", "esplus"),
            ("hwdec", "no"),
            ("audio-channels", "stereo"),
            ("vd-queue-enable", "yes"),
            ("vd-queue-max-secs", "2"),
            ("gapless-audio", "no"),
            ("hr-seek", "no"),
            ("sub-font-provider", "none"),
            ("cache-secs", "20"),
            ("demuxer-max-bytes", "48MiB"),
        ])?;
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
        client.load(url, None)?;
        Ok(Self {
            render,
            client,
            texture,
            framebuffer,
            device: device.clone(),
            first_frame: false,
            chapters: Chapters::default(),
        })
    }

    fn close(self) {
        let Self {
            render,
            client,
            framebuffer,
            device,
            ..
        } = self;
        let _ = client.command(&["stop"]);
        let _ = with_gl(&device, |gl| unsafe {
            drop(render);
            gl.delete_framebuffer(framebuffer);
        });
        drop(client);
    }

    fn draw(&mut self, device: &wgpu::Device) -> Result<Option<wgpu::TextureView>, String> {
        for event in self.client.poll_events() {
            match event {
                PlayerEvent::EndFile {
                    error: Some(error), ..
                } => {
                    for line in self.client.recent_log_lines() {
                        eprintln!("mpv: {line}");
                    }
                    return Err(error);
                }
                PlayerEvent::FileLoaded => self.chapters.load(&self.client),
                _ => {}
            }
        }
        let size = [self.texture.width() as i32, self.texture.height() as i32];
        let framebuffer = self.framebuffer.0.get();
        let render = &mut self.render;
        let drawn = with_gl(device, |_| {
            let drawn = render.render_opengl_frame(framebuffer, size[0], size[1]);
            if matches!(drawn, Ok(true)) {
                render.report_swap();
            }
            drawn
        })??;
        if !drawn {
            return Ok(None);
        }
        self.first_frame = true;
        Ok(Some(self.texture.create_view(&Default::default())))
    }
}

pub struct TizenVideo {
    window: usize,
    size: [u32; 2],
    player: Option<Player>,
    error: Option<String>,
}

impl TizenVideo {
    pub fn new(window: usize, size: [u32; 2]) -> Self {
        Self {
            window,
            size,
            player: None,
            error: None,
        }
    }

    fn fail(&mut self, error: String) {
        eprintln!("fluxa: playback failed: {error}");
        self.close();
        self.error = Some(error);
    }

    fn close(&mut self) {
        if let Some(player) = self.player.take() {
            player.close();
        }
    }
}

impl VideoBackend for TizenVideo {
    fn load(&mut self, _instance: &wgpu::Instance, device: &wgpu::Device, url: &str) {
        self.close();
        self.error = None;
        match Player::open(device, self.window, self.size, url) {
            Ok(player) => self.player = Some(player),
            Err(error) => self.fail(error),
        }
    }

    fn previews(&self) -> bool {
        false
    }

    fn stop(&mut self) {
        self.close();
        self.error = None;
    }

    fn command(&mut self, command: VideoCommand) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        let client = &player.client;
        let result = match command {
            VideoCommand::TogglePause => client.command(&["cycle", "pause"]),
            VideoCommand::ToggleMute => client.command(&["cycle", "mute"]),
            VideoCommand::Seek(delta) => client.command(&["seek", &delta.to_string(), "relative"]),
            VideoCommand::SeekTo(position) => client.seek_to(position),
            VideoCommand::SelectTracks(selection) => mpv::select_tracks(client, &selection),
            VideoCommand::SetVolume(volume) => {
                client.command(&["set", "volume", &volume.to_string()])
            }
            VideoCommand::SetSpeed(rate) => client.command(&["set", "speed", &rate.to_string()]),
            VideoCommand::Mpv(args) => {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                client.command(&args)
            }
            VideoCommand::Fit(mode) => mpv::set_fit(client, &mode),
            VideoCommand::Shaders(_) | VideoCommand::Motion(_) => Ok(()),
        };
        if let Err(error) = result {
            eprintln!("fluxa: mpv command failed: {error}");
        }
    }

    fn render(&mut self, device: &wgpu::Device) -> Option<wgpu::TextureView> {
        match self.player.as_mut()?.draw(device) {
            Ok(view) => view,
            Err(error) => {
                self.fail(error);
                None
            }
        }
    }

    fn status(&mut self) -> VideoStatus {
        match self.player.as_mut() {
            Some(player) => mpv::status(
                &mut player.client,
                player.first_frame,
                &player.chapters,
                self.error.clone(),
            ),
            None => VideoStatus {
                error: self.error.clone(),
                volume: 100.0,
                ..VideoStatus::default()
            },
        }
    }

    fn tracks(&mut self) -> Vec<VideoTrack> {
        self.player
            .as_ref()
            .map(|player| mpv::list_tracks(&player.client))
            .unwrap_or_default()
    }

    fn stats(&mut self) -> Option<PlaybackStats> {
        Some(mpv::stats(&self.player.as_ref()?.client))
    }

    fn release_start(&mut self) {
        if let Some(player) = self.player.as_mut() {
            player.client.release_start();
        }
    }

    fn passthrough(&self) -> bool {
        true
    }
}
