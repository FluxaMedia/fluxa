//! The "Hi10P picture path" setting: pictures mpv draws whole go out through
//! the TV's own video path instead of Fluxa's window. The platform hands out
//! surfaces to draw into and shows each finished one when it is due.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use glow::HasContext;
use khronos_egl as egl;
use web_time::Instant;

pub const IMAGES: usize = 5;

/// What the platform provides.
pub struct Platform {
    /// Opens the path for pictures of this size and tells the TV their frame
    /// rate (0: does not); the surfaces to draw into.
    pub start: fn(u32, u32, f64) -> Option<[*mut c_void; IMAGES]>,
    /// 0 while it opens, 1 once open, below 0 if that failed.
    pub state: fn() -> i32,
    /// A free surface.
    pub take: fn() -> Option<usize>,
    /// Shows a surface when due (None: at once), or gives it back undrawn.
    pub give: fn(usize, bool, Option<Duration>),
    pub stop: fn(),
    /// How much later than Fluxa's window the TV shows this path, at this
    /// frame rate.
    pub delay: fn(f64) -> Option<Duration>,
    /// The screen's refreshes a second, once measured.
    pub refresh: fn() -> Option<f64>,
}

static PLATFORM: OnceLock<Platform> = OnceLock::new();
/// The setting, for the next video.
pub(crate) static WANTED: AtomicBool = AtomicBool::new(false);
/// Whether the TV is told the frame rate, for the next video.
pub(crate) static ANNOUNCE: AtomicBool = AtomicBool::new(true);
/// The open video's frames in 1000 s, 0 until known.
static FRAME_RATE: AtomicU32 = AtomicU32::new(0);

pub fn set_platform(platform: Platform) {
    let _ = PLATFORM.set(platform);
}

pub(crate) fn wanted() -> bool {
    WANTED.load(Ordering::Relaxed) && PLATFORM.get().is_some()
}

pub(crate) fn set_frame_rate(fps: f64) {
    FRAME_RATE.store((fps * 1000.0).round() as u32, Ordering::Relaxed);
}

/// The frame rate to announce; waits a moment for mpv to tell it.
fn announced_rate() -> f64 {
    if !ANNOUNCE.load(Ordering::Relaxed) {
        return 0.0;
    }
    for _ in 0..60 {
        let rate = FRAME_RATE.load(Ordering::Relaxed);
        if rate > 0 {
            return f64::from(rate) / 1000.0;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    0.0
}

pub(crate) fn delay(fps: f64) -> Option<Duration> {
    PLATFORM.get().and_then(|platform| (platform.delay)(fps))
}

/// The speed at which every picture takes a whole number of refreshes, or that
/// and a half: 23.976 fps on a 60.00 Hz screen otherwise repeats one step of its
/// 2-3 rhythm every 8 s, a small hitch in a pan. None while the screen's rate is
/// unknown; 1 if it would take more than 0.15%.
pub(crate) fn even_speed(fps: f64) -> Option<f64> {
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
}

impl VideoPath {
    /// None if the TV does not let us; the reason is in the log.
    pub(super) fn open(
        instance: &egl::DynamicInstance<egl::EGL1_4>,
        display: egl::Display,
        gl: &glow::Context,
        size: [u32; 2],
    ) -> Option<Self> {
        let platform = PLATFORM.get()?;
        let find = |name: &str| instance.get_proc_address(name).map(|found| found as *const c_void);
        let (create, destroy, target) = (
            find("eglCreateImageKHR")?,
            find("eglDestroyImageKHR")?,
            find("glEGLImageTargetTexture2DOES")?,
        );
        let create: CreateImage = unsafe { std::mem::transmute(create) };
        let target: TargetTexture = unsafe { std::mem::transmute(target) };
        let Some(surfaces) = (platform.start)(size[0], size[1], announced_rate()) else {
            (platform.stop)();
            return None;
        };
        let mut path = Self {
            platform,
            display: display.as_ptr(),
            destroy_image: unsafe { std::mem::transmute(destroy) },
            targets: Vec::new(),
        };
        for surface in surfaces {
            let made = unsafe { path.target(create, target, surface, gl) };
            if let Err(error) = made {
                eprintln!("video path: {error}");
                path.close(gl);
                return None;
            }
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
        eprintln!("video path: open after {} ms", began.elapsed().as_millis());
        Some(path)
    }

    unsafe fn target(
        &mut self,
        create: CreateImage,
        target: TargetTexture,
        surface: *mut c_void,
        gl: &glow::Context,
    ) -> Result<(), String> {
        let kept = [IMAGE_PRESERVED, 1, egl::NONE];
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
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            target(glow::TEXTURE_2D, image);
            gl.bind_texture(glow::TEXTURE_2D, None);
            let framebuffer = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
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

    /// Hands over a drawn picture once the GPU is done with it.
    pub(super) fn give(&self, gl: &glow::Context, index: usize, due: Option<Instant>) {
        unsafe {
            if let Ok(fence) = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) {
                gl.client_wait_sync(fence, glow::SYNC_FLUSH_COMMANDS_BIT, 100_000_000);
                gl.delete_sync(fence);
            }
        }
        let wait = due.map(|due| due.saturating_duration_since(Instant::now()));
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
