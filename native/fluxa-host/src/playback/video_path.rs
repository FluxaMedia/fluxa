//! The "Hi10P picture path" setting: pictures mpv draws whole go out through
//! the TV's own video path instead of Fluxa's window. The platform hands out
//! surfaces to draw into and shows each finished one when it is due.
//!
//! Those surfaces are RGB and the platform converts them for the TV, a second
//! drawing of every picture. With "onepass" mpv draws Y, U and V straight into
//! the TV's buffers (GL_EXT_YUV_target), subtitles included; whatever does not allow that leads
//! back to the usual way.
//!
//! Videos the TV decodes for mpv can go the same way in one pass, but to the
//! TV's second video plane (the "TV subtitle lead" setting's "plane2"): the
//! decoder's own picture stays on the main one, below ours.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use glow::HasContext;
use khronos_egl as egl;
use web_time::Instant;

pub const IMAGES: usize = 5;

/// How the pictures reach the TV.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Drawn as RGB; the platform draws them again for the TV.
    TwoPass = 0,
    /// Drawn into the TV's own buffers.
    OnePass = 1,
    /// The same, on the second video plane.
    SecondPlane = 2,
}

/// What the platform provides.
pub struct Platform {
    /// Opens the path for pictures of this size and tells the TV their frame
    /// rate (0: does not); the surfaces to draw into. Only for `TwoPass`: the
    /// other routes have none yet, but `buffers` once open.
    pub start: fn(u32, u32, f64, Route) -> Option<[*mut c_void; IMAGES]>,
    /// 0 while it opens, 1 once open, below 0 if that failed.
    pub state: fn() -> i32,
    /// Whether the display has our picture, on top of the decoder's.
    pub shown: fn() -> bool,
    /// The TV's own buffers, and which of them, if any, the platform drew its
    /// test pattern into (see `VideoPath::probe`).
    pub buffers: fn() -> (Vec<*mut c_void>, Option<usize>),
    /// A free surface.
    pub take: fn() -> Option<usize>,
    /// Shows a surface when due (in ns, below 0 if that has passed; None: at once), or gives it back undrawn.
    pub give: fn(usize, bool, Option<i64>),
    pub stop: fn(),
    /// How often the display got another picture on the layer of the windows.
    pub window_changes: fn() -> u32,
    /// The second plane probe (fluxa-tizen plane2.c): starts it for a window of
    /// this size, whether it still works, ends it.
    pub start_probe: fn(u32, u32) -> bool,
    pub probe_works: fn() -> bool,
    pub stop_probe: fn(),
    /// The screen's refreshes a second, once measured.
    pub refresh: fn() -> Option<f64>,
}

static PLATFORM: OnceLock<Platform> = OnceLock::new();
/// The setting, for the next video.
pub(crate) static WANTED: AtomicBool = AtomicBool::new(false);
/// Whether the TV is told the frame rate, for the next video.
pub(crate) static ANNOUNCE: AtomicBool = AtomicBool::new(true);
/// Whether mpv draws into the TV's own buffers, for the next video.
pub(crate) static ONE_PASS: AtomicBool = AtomicBool::new(false);
/// Whether the next video runs the second plane probe instead.
pub(crate) static PROBE: AtomicBool = AtomicBool::new(false);
/// Whether videos the TV decodes for mpv go to its second video plane.
pub(crate) static SECOND_PLANE: AtomicBool = AtomicBool::new(false);
/// Whether our pictures there get the TV's colour space (the TV colours setting).
pub(crate) static TV_COLORS: AtomicBool = AtomicBool::new(true);

/// Whether mpv draws the next picture's subtitles while no buffer is free.
pub(crate) static PREPARE: AtomicBool = AtomicBool::new(true);

/// Test: the frames of our own window around a jump. While pictures go past the
/// window, both need the GPU, and it gives each a turn of up to 100 ms.
struct Window {
    jumped: Option<Instant>,
    position: f64,
    since: Option<Instant>,
    frames: Vec<(&'static str, u32)>,
}
static WINDOW: std::sync::Mutex<Window> =
    std::sync::Mutex::new(Window { jumped: None, position: 0.0, since: None, frames: Vec::new() });
/// Milliseconds between two window frames just after a jump, 0: as ever.
pub static WINDOW_PAUSE: AtomicU32 = AtomicU32::new(250);

pub(crate) fn note_position(position: f64, buffering: bool) {
    if let Ok(mut window) = WINDOW.lock() {
        if buffering || (position - window.position).abs() > 2.0 {
            window.jumped = Some(Instant::now());
        }
        window.position = position;
    }
}

pub(crate) fn note_window_frame(cause: &'static str) {
    let Ok(mut window) = WINDOW.lock() else { return };
    let now = Instant::now();
    if window.jumped.is_none_or(|at| now - at > Duration::from_secs(4)) {
        return;
    }
    match window.frames.iter_mut().find(|(name, _)| *name == cause) {
        Some((_, count)) => *count += 1,
        None => window.frames.push((cause, 1)),
    }
    let since = *window.since.get_or_insert(now);
    if now - since >= Duration::from_millis(500) {
        eprintln!("window frames after a jump, {} ms: {:?}", (now - since).as_millis(), window.frames);
        window.since = None;
        window.frames.clear();
    }
}

/// The earliest moment for the next window frame.
pub(crate) fn window_pause(last: Instant) -> Option<Instant> {
    let pause = WINDOW_PAUSE.load(Ordering::Relaxed);
    let jumped = WINDOW.lock().ok()?.jumped?;
    (pause > 0 && jumped.elapsed() < Duration::from_millis(1500))
        .then(|| last + Duration::from_millis(pause.into()))
}

/// Whether the open video is on the second plane right now.
pub(crate) fn on_second_plane() -> bool {
    ON_SECOND_PLANE.load(Ordering::Relaxed)
}

pub fn prepare_subtitles(on: bool) {
    PREPARE.store(on, Ordering::Relaxed);
}
/// Whether one does now. The TV's own clock then times pictures and sound, so
/// the speed stays as it is.
static ON_SECOND_PLANE: AtomicBool = AtomicBool::new(false);
/// The open video's frames in 1000 s, 0 until known.
static FRAME_RATE: AtomicU32 = AtomicU32::new(0);

pub fn set_platform(platform: Platform) {
    let _ = PLATFORM.set(platform);
}

/// After one of the TV's own menus its window system goes on composing our window
/// with every video picture, though nothing in it changes. That takes twice the
/// GPU time and delays pictures. It ends once the window is drawn anew.
#[derive(Default)]
pub(super) struct Calm {
    since: Option<(Instant, u32)>,
    tries: usize,
    frames: u32,
}

impl Calm {
    const LOOK: Duration = Duration::from_secs(2);
    /// How many frames in a row, try by try; then no more until it was quiet.
    const FRAMES: [u32; 4] = [2, 12, 30, 60];

    /// Whether to draw the window anew in this frame. `still`: it shows nothing
    /// but the video.
    pub(super) fn draw(&mut self, still: bool) -> bool {
        let Some(platform) = PLATFORM.get() else {
            return false;
        };
        let (now, changes) = (Instant::now(), (platform.window_changes)());
        if !still {
            (self.since, self.frames) = (None, 0);
            return false;
        }
        if self.frames > 0 {
            self.frames -= 1;
            self.since = None;
            return true;
        }
        let Some((since, before)) = self.since else {
            self.since = Some((now, changes));
            return false;
        };
        if now - since < Self::LOOK {
            return false;
        }
        self.since = Some((now, changes));
        let changed = changes.wrapping_sub(before);
        if changed < 16 {
            if self.tries > 0 {
                eprintln!("video path: the TV left the window alone after {} tries", self.tries);
            }
            self.tries = 0;
            return false;
        }
        let Some(&frames) = Self::FRAMES.get(self.tries) else {
            return false;
        };
        self.tries += 1;
        self.frames = frames;
        eprintln!("video path: the TV composed the window {changed} times in 2 s for nothing, drawing it anew {frames} times");
        false
    }

    pub(super) fn drawing(&self) -> bool {
        self.frames > 0
    }
}

pub(crate) fn wanted() -> bool {
    WANTED.load(Ordering::Relaxed) && PLATFORM.get().is_some()
}

pub(crate) fn second_plane_wanted() -> bool {
    SECOND_PLANE.load(Ordering::Relaxed) && PLATFORM.get().is_some()
}

/// The second plane probe while it runs; the window is empty meanwhile.
pub(super) struct Probe(&'static Platform);

impl Probe {
    pub(super) fn wanted() -> bool {
        PROBE.load(Ordering::Relaxed) && PLATFORM.get().is_some()
    }

    pub(super) fn start(size: [u32; 2]) -> Option<Self> {
        let platform = PLATFORM.get()?;
        (platform.start_probe)(size[0], size[1]).then_some(Self(platform))
    }

    pub(super) fn works(&self) -> bool {
        (self.0.probe_works)()
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        (self.0.stop_probe)();
    }
}

pub(crate) fn set_frame_rate(fps: f64) {
    FRAME_RATE.store((fps * 1000.0).round() as u32, Ordering::Relaxed);
}

/// The frame rate to announce; waits a moment for mpv to tell it.
fn announced_rate() -> f64 {
    if !ANNOUNCE.load(Ordering::Relaxed) {
        return 0.0;
    }
    frame_rate()
}

fn frame_rate() -> f64 {
    for _ in 0..60 {
        let rate = FRAME_RATE.load(Ordering::Relaxed);
        if rate > 0 {
            return f64::from(rate) / 1000.0;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    0.0
}

/// The speed at which every picture takes a whole number of refreshes, or that
/// and a half: 23.976 fps on a 60.00 Hz screen otherwise repeats one step of its
/// 2-3 rhythm every 8 s, a small hitch in a pan. None while the screen's rate is
/// unknown; 1 if it would take more than 0.15%.
pub(crate) fn even_speed(fps: f64) -> Option<f64> {
    if ON_SECOND_PLANE.load(Ordering::Relaxed) {
        return None;
    }
    let refresh = PLATFORM.get().and_then(|platform| (platform.refresh)())?;
    Some(fit(refresh, fps))
}

fn fit(refresh: f64, fps: f64) -> f64 {
    let each = (refresh / fps * 2.0).round() / 2.0;
    let speed = refresh / (each * fps);
    if (speed - 1.0).abs() < 0.0015 { speed } else { 1.0 }
}

const NATIVE_SURFACE_TIZEN: u32 = 0x32A1;
const IMAGE_PRESERVED: i32 = 0x30D2;
type CreateImage =
    unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void, *const i32) -> *mut c_void;
type DestroyImage = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
type TargetTexture = unsafe extern "C" fn(u32, *mut c_void);

const TEXTURE_EXTERNAL: u32 = 0x8D65;

const WHOLE: &str = "#version 300 es
    void main() {
        vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
        gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
    }";
const DRAW_PATTERN: &str = "#version 300 es
    #extension GL_EXT_YUV_target : require
    precision highp float;
    layout(yuv) out vec4 yuv;
    void main() {
        vec2 odd = mod(floor(gl_FragCoord.xy), 2.0);
        yuv = vec4(100.0, 64.0 + 128.0 * odd.x, 64.0 + 128.0 * odd.y, 255.0) / 255.0;
    }";
const READ_YUV: &str = "#version 300 es
    #extension GL_EXT_YUV_target : require
    #extension GL_OES_EGL_image_external_essl3 : enable
    precision highp float;
    uniform highp __samplerExternal2DY2YEXT picture;
    uniform vec2 from, size;
    out vec4 yuv;
    void main() {
        yuv = vec4(texture(picture, (gl_FragCoord.xy + from) / size).rgb, 1.0);
    }";

unsafe fn program(gl: &glow::Context, fragment: &str) -> Result<glow::NativeProgram, String> {
    unsafe {
        let program = gl.create_program()?;
        let mut failed = None;
        for (kind, source) in [(glow::VERTEX_SHADER, WHOLE), (glow::FRAGMENT_SHADER, fragment)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                failed = Some(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            // Goes with the program.
            gl.delete_shader(shader);
        }
        gl.link_program(program);
        if failed.is_none() && !gl.get_program_link_status(program) {
            failed = Some(gl.get_program_info_log(program));
        }
        match failed {
            None => Ok(program),
            Some(error) => {
                gl.delete_program(program);
                Err(format!("test shader: {}", error.trim()))
            }
        }
    }
}

struct Target {
    image: *mut c_void,
    texture: glow::NativeTexture,
    framebuffer: glow::NativeFramebuffer,
}

/// The open video path, on the thread mpv draws on.
pub(super) struct VideoPath {
    platform: &'static Platform,
    display: *mut c_void,
    destroy_image: DestroyImage,
    targets: Vec<Target>,
    route: Route,
}

impl VideoPath {
    /// None if the TV does not let us; the reason is in the log.
    pub(super) fn open(
        instance: &egl::DynamicInstance<egl::EGL1_4>,
        display: egl::Display,
        gl: &glow::Context,
        size: [u32; 2],
    ) -> Option<Self> {
        let rate = announced_rate();
        // The TV has four buffers: at 50 or 60 pictures a second too few are
        // free while mpv draws ahead.
        if ONE_PASS.load(Ordering::Relaxed) && rate > 1.0 && rate < 30.5 {
            if let Some(path) =
                Self::open_as(instance, display, gl, size, rate, Route::OnePass)
            {
                return Some(path);
            }
            eprintln!("video path: not in one pass, drawing twice instead");
        } else if ONE_PASS.load(Ordering::Relaxed) {
            eprintln!("video path: one pass only up to 30 fps, this is {rate:.2}");
        }
        Self::open_as(instance, display, gl, size, rate, Route::TwoPass)
    }

    /// For a video the TV decodes: on its second video plane.
    pub(super) fn open_second_plane(
        instance: &egl::DynamicInstance<egl::EGL1_4>,
        display: egl::Display,
        gl: &glow::Context,
        size: [u32; 2],
    ) -> Option<Self> {
        let rate = frame_rate();
        // Three buffers.
        if rate > 30.5 {
            eprintln!("video path: the second plane only up to 30 fps, this is {rate:.2}");
            return None;
        }
        let path = Self::open_as(instance, display, gl, size, rate, Route::SecondPlane);
        ON_SECOND_PLANE.store(path.is_some(), Ordering::Relaxed);
        path
    }

    /// The usual way, after one pass failed on a picture.
    pub(super) fn open_two_pass(
        instance: &egl::DynamicInstance<egl::EGL1_4>,
        display: egl::Display,
        gl: &glow::Context,
        size: [u32; 2],
    ) -> Option<Self> {
        Self::open_as(instance, display, gl, size, announced_rate(), Route::TwoPass)
    }

    fn open_as(
        instance: &egl::DynamicInstance<egl::EGL1_4>,
        display: egl::Display,
        gl: &glow::Context,
        size: [u32; 2],
        rate: f64,
        route: Route,
    ) -> Option<Self> {
        let one_pass = route != Route::TwoPass;
        let platform = PLATFORM.get()?;
        let find = |name: &str| instance.get_proc_address(name).map(|found| found as *const c_void);
        let (create, destroy, target) = (
            find("eglCreateImageKHR")?,
            find("eglDestroyImageKHR")?,
            find("glEGLImageTargetTexture2DOES")?,
        );
        let create: CreateImage = unsafe { std::mem::transmute(create) };
        let target: TargetTexture = unsafe { std::mem::transmute(target) };
        if one_pass && !gl.supported_extensions().contains("GL_EXT_YUV_target") {
            eprintln!("video path: no GL_EXT_YUV_target");
            return None;
        }
        let Some(surfaces) = (platform.start)(size[0], size[1], rate, route) else {
            (platform.stop)();
            return None;
        };
        let mut path = Self {
            platform,
            display: display.as_ptr(),
            destroy_image: unsafe { std::mem::transmute(destroy) },
            targets: Vec::new(),
            route,
        };
        if !one_pass && !path.import(create, target, &surfaces, gl) {
            path.close(gl);
            return None;
        }
        let began = Instant::now();
        while (platform.state)() == 0 && began.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(5));
        }
        if (platform.state)() <= 0 {
            eprintln!("video path: not open, drawing into the window instead");
            path.close(gl);
            return None;
        }
        if one_pass {
            let (buffers, pattern) = (platform.buffers)();
            let usable = !buffers.is_empty()
                && path.import(create, target, &buffers, gl)
                && match unsafe { path.probe(gl, size, pattern) } {
                    Ok(()) => true,
                    Err(error) => {
                        eprintln!("video path: one pass: {error}");
                        false
                    }
                };
            if !usable {
                path.close(gl);
                return None;
            }
        }
        eprintln!("video path: open after {} ms", began.elapsed().as_millis());
        Some(path)
    }

    fn import(
        &mut self,
        create: CreateImage,
        target: TargetTexture,
        surfaces: &[*mut c_void],
        gl: &glow::Context,
    ) -> bool {
        for surface in surfaces {
            if let Err(error) = unsafe { self.target(create, target, *surface, gl) } {
                eprintln!("video path: {error}");
                return false;
            }
        }
        true
    }

    /// Draws a test pattern into each of the TV's buffers and reads it back,
    /// before mpv does: whether drawing Y, U and V works at all, and whether the
    /// buffer looks the same when the TV's library drew the pattern itself.
    /// Y is 100 everywhere; U is 64 and 192 in turn along a row, V down a
    /// column, so what the GPU stores for 2x2 pixels tells how it averages.
    unsafe fn probe(&self, gl: &glow::Context, size: [u32; 2], pattern: Option<usize>) -> Result<(), String> {
        unsafe {
            let draw = program(gl, DRAW_PATTERN)?;
            let read = program(gl, READ_YUV);
            let result = read.and_then(|read| {
                let result = self.probe_with(gl, size, pattern, draw, read);
                gl.delete_program(read);
                result
            });
            gl.use_program(None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.bind_texture(TEXTURE_EXTERNAL, None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.delete_program(draw);
            result
        }
    }

    unsafe fn probe_with(
        &self,
        gl: &glow::Context,
        size: [u32; 2],
        pattern: Option<usize>,
        draw: glow::NativeProgram,
        read: glow::NativeProgram,
    ) -> Result<(), String> {
        unsafe {
            let seen = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(seen));
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, 4, 4);
            gl.bind_texture(glow::TEXTURE_2D, None);
            let small = gl.create_framebuffer()?;
            // The 4x4 pixels in the middle, as stored.
            let look = |target: &Target| {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(small));
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(seen),
                    0,
                );
                gl.viewport(0, 0, 4, 4);
                gl.use_program(Some(read));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(TEXTURE_EXTERNAL, Some(target.texture));
                let middle = gl.get_uniform_location(read, "from");
                let half = |side: u32| (side / 4 * 2) as f32;
                gl.uniform_2_f32(middle.as_ref(), half(size[0]), half(size[1]));
                let whole = gl.get_uniform_location(read, "size");
                gl.uniform_2_f32(whole.as_ref(), size[0] as f32, size[1] as f32);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                let mut pixels = [0u8; 64];
                gl.read_pixels(
                    0,
                    0,
                    4,
                    4,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelPackData::Slice(Some(&mut pixels)),
                );
                [pixels[20], pixels[21], pixels[22]]
            };
            while gl.get_error() != glow::NO_ERROR {}
            let by_egl = pattern.and_then(|at| self.targets.get(at)).map(&look);
            let mut by_us = Vec::new();
            for target in &self.targets {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.framebuffer));
                gl.viewport(0, 0, size[0] as i32, size[1] as i32);
                gl.use_program(Some(draw));
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                by_us.push(look(target));
            }
            let error = gl.get_error();
            gl.delete_framebuffer(small);
            gl.delete_texture(seen);
            eprintln!(
                "video path: test pattern Y 100, U and V 64/192: drawn by the TV's library {by_egl:?}, \
                 by us {by_us:?}, GL error {error:#x}"
            );
            let right = |yuv: &[u8; 3]| {
                yuv[0].abs_diff(100) <= 2 && yuv[1..].iter().all(|c| (60..=196).contains(c))
            };
            if error != glow::NO_ERROR || !by_egl.iter().chain(&by_us).all(right) {
                return Err("the test pattern came back wrong".into());
            }
            Ok(())
        }
    }

    unsafe fn target(
        &mut self,
        create: CreateImage,
        target: TargetTexture,
        surface: *mut c_void,
        gl: &glow::Context,
    ) -> Result<(), String> {
        let kept = [IMAGE_PRESERVED, 1, egl::NONE];
        let kind = if self.one_pass() { TEXTURE_EXTERNAL } else { glow::TEXTURE_2D };
        unsafe {
            let image = create(
                self.display,
                std::ptr::null_mut(),
                NATIVE_SURFACE_TIZEN,
                surface,
                kept.as_ptr(),
            );
            if image.is_null() {
                return Err("a surface is not usable as an image".into());
            }
            let texture = gl.create_texture()?;
            gl.bind_texture(kind, Some(texture));
            target(kind, image);
            if self.one_pass() {
                gl.tex_parameter_i32(kind, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
                gl.tex_parameter_i32(kind, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
            }
            gl.bind_texture(kind, None);
            let framebuffer = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                kind,
                Some(texture),
                0,
            );
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            self.targets.push(Target {
                image,
                texture,
                framebuffer,
            });
            if status != glow::FRAMEBUFFER_COMPLETE {
                return Err(format!("mpv cannot draw into a surface ({status:#x})"));
            }
        }
        Ok(())
    }

    /// Whether the TV still has it; it can take it back at any time.
    pub(super) fn alive(&self) -> bool {
        (self.platform.state)() > 0
    }

    pub(super) fn take(&self) -> Option<usize> {
        (self.platform.take)()
    }

    pub(super) fn framebuffer(&self, index: usize) -> u32 {
        self.targets[index].framebuffer.0.get()
    }

    /// Whether the framebuffers take Y, U and V instead of RGB.
    pub(super) fn one_pass(&self) -> bool {
        self.route != Route::TwoPass
    }

    pub(super) fn second_plane(&self) -> bool {
        self.route == Route::SecondPlane
    }

    /// Whether the window may be emptied: on the second plane not before our
    /// picture covers the decoder's own.
    pub(super) fn shown(&self) -> bool {
        !self.second_plane() || (self.platform.shown)()
    }

    /// Hands over a drawn picture once the GPU is done with it. On the second
    /// plane the platform waits for that, and mpv can go on drawing.
    pub(super) fn give(&self, gl: &glow::Context, index: usize, due: Option<Instant>) {
        let asked = Instant::now();
        if self.route != Route::SecondPlane {
            unsafe {
                if let Ok(fence) = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) {
                    gl.client_wait_sync(fence, glow::SYNC_FLUSH_COMMANDS_BIT, 100_000_000);
                    gl.delete_sync(fence);
                }
            }
        }
        let took = asked.elapsed();
        if took > Duration::from_millis(20) {
            eprintln!("video path: the GPU took {} ms more for a picture", took.as_millis());
        }
        // Overdue has to stay overdue: cut off at now, every picture that took
        // long to draw moved the rhythm.
        let now = Instant::now();
        let wait = due.map(|due| match due.checked_duration_since(now) {
            Some(ahead) => ahead.as_nanos() as i64,
            None => -(now.duration_since(due).as_nanos() as i64),
        });
        (self.platform.give)(index, true, wait);
    }

    pub(super) fn give_back(&self, index: usize) {
        (self.platform.give)(index, false, None);
    }

    pub(super) fn close(self, gl: &glow::Context) {
        for target in &self.targets {
            unsafe {
                gl.delete_framebuffer(target.framebuffer);
                gl.delete_texture(target.texture);
                (self.destroy_image)(self.display, target.image);
            }
        }
        (self.platform.stop)();
        ON_SECOND_PLANE.store(false, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn film_fits_the_screen() {
        let film = 24000.0 / 1001.0;
        assert!((fit(60.0, film) - 1.001).abs() < 1e-6);
        assert!((fit(60.0 / 1.001, film) - 1.0).abs() < 1e-6);
        assert!((fit(60.0 / 1.001, 24.0) - 1.0 / 1.001).abs() < 1e-6);
        assert!((fit(50.0, 25.0) - 1.0).abs() < 1e-6);
        // 24 fps at 50 Hz would take 4%: left alone.
        assert_eq!(fit(50.0, 24.0), 1.0);
        assert_eq!(fit(50.0, film), 1.0);
    }
}
