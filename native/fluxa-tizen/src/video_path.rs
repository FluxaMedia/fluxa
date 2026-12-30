//! The TV's own video path for pictures mpv draws (video_path.c).

use std::ffi::{c_int, c_void};

use fluxa_host::video_path::{IMAGES, Platform, Route, set_platform};

/// How long after they are due pictures go out: one refresh. mpv starts drawing
/// 41 ms before, and some were ready only a few ms before their refresh, or after
/// it. The sound waits as much longer.
const HOLD_MS: c_int = 17;

unsafe extern "C" {
    fn fluxa_video_path_start(
        window: *mut c_void,
        width: c_int,
        height: c_int,
        fps_x100: c_int,
        lead_ms: c_int,
        route: c_int,
        images: *mut *mut c_void,
    ) -> c_int;
    fn fluxa_video_path_state() -> c_int;
    fn fluxa_video_path_shown() -> c_int;
    fn fluxa_video_path_buffers(buffers: *mut *mut c_void, pattern: *mut c_int) -> c_int;
    fn fluxa_video_path_take() -> c_int;
    fn fluxa_video_path_give(index: c_int, drawn: c_int, due: i64);
    fn fluxa_video_path_now() -> i64;
    fn fluxa_video_path_stop();
    fn fluxa_video_path_refresh() -> f64;
    fn fluxa_video_path_window_changes() -> u32;
    fn fluxa_video_path_handover(us: c_int);
    fn fluxa_video_path_kick(on: c_int);
    fn fluxa_video_path_wait_elsewhere(on: c_int);
    fn fluxa_plane_watch();
    fn fluxa_video_path_rate(fps_x100: c_int);
    fn fluxa_plane2_start(window: *mut c_void, width: c_int, height: c_int) -> c_int;
    fn fluxa_plane2_working() -> c_int;
    fn fluxa_plane2_stop();
}

/// For tests: how far into its refresh (ms) a picture is handed to the TV.
pub fn set_handover(ms: f64) {
    unsafe { fluxa_video_path_handover((ms * 1000.0).round() as c_int) }
}

/// For tests: whether the thread that hands pictures over waits for the GPU.
pub fn set_wait_elsewhere(on: bool) {
    unsafe { fluxa_video_path_wait_elsewhere(c_int::from(on)) }
}

pub fn set_kick(on: bool) {
    unsafe { fluxa_video_path_kick(c_int::from(on)) }
}

/// For tests: the frame rate the picture chip is told, 0 for the film's own.
pub fn set_rate(fps: f64) {
    unsafe { fluxa_video_path_rate((fps * 100.0 + 0.001) as c_int) }
}

/// For tests: logs for 30 s which picture the display has on each plane.
pub fn watch_planes() {
    unsafe { fluxa_plane_watch() }
}

pub fn register() {
    set_platform(Platform {
        start: |width, height, fps, route: Route| {
            let window = crate::ffi::WINDOW.load(std::sync::atomic::Ordering::Relaxed);
            let mut images = [std::ptr::null_mut(); IMAGES];
            let started = unsafe {
                fluxa_video_path_start(
                    window as *mut c_void,
                    width as c_int,
                    height as c_int,
                    // Cut off, not rounded, as the TV's player has it: 2397.
                    (fps * 100.0 + 0.001) as c_int,
                    -HOLD_MS,
                    route as c_int,
                    images.as_mut_ptr(),
                )
            };
            (started != 0).then_some(images)
        },
        state: || unsafe { fluxa_video_path_state() },
        shown: || unsafe { fluxa_video_path_shown() != 0 },
        buffers: || {
            let mut buffers = [std::ptr::null_mut(); IMAGES];
            let mut pattern = -1;
            let count = unsafe { fluxa_video_path_buffers(buffers.as_mut_ptr(), &mut pattern) };
            let count = usize::try_from(count).unwrap_or(0);
            (buffers[..count].to_vec(), usize::try_from(pattern).ok())
        },
        take: || usize::try_from(unsafe { fluxa_video_path_take() }).ok(),
        now: || unsafe { fluxa_video_path_now() },
        give: |index, drawn, due: Option<i64>| unsafe {
            fluxa_video_path_give(index as c_int, drawn.into(), due.unwrap_or(0));
        },
        window_changes: || unsafe { fluxa_video_path_window_changes() },
        stop: || unsafe { fluxa_video_path_stop() },
        start_probe: |width, height| {
            let window = crate::ffi::WINDOW.load(std::sync::atomic::Ordering::Relaxed);
            unsafe {
                fluxa_plane2_start(window as *mut c_void, width as c_int, height as c_int) != 0
            }
        },
        probe_works: || unsafe { fluxa_plane2_working() != 0 },
        stop_probe: || unsafe { fluxa_plane2_stop() },
        refresh: || {
            let rate = unsafe { fluxa_video_path_refresh() };
            (rate > 0.0).then_some(rate)
        },
    });
}
