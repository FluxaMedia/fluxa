//! The TV's own video path for pictures mpv draws (video_path.c).

use std::ffi::{c_int, c_void};
use std::time::Duration;

use fluxa_host::video_path::{IMAGES, Platform, set_platform};

/// How long before they are due pictures go out. mpv starts drawing about 41 ms
/// before; asking for more hands them over whenever they are done, at no fixed
/// point of the refresh.
const LEAD_MS: c_int = 0;

unsafe extern "C" {
    fn fluxa_video_path_start(
        window: *mut c_void,
        width: c_int,
        height: c_int,
        lead_ms: c_int,
        images: *mut *mut c_void,
    ) -> c_int;
    fn fluxa_video_path_state() -> c_int;
    fn fluxa_video_path_take() -> c_int;
    fn fluxa_video_path_give(index: c_int, drawn: c_int, due_in: i64);
    fn fluxa_video_path_stop();
    fn fluxa_video_path_delay(fps_x100: c_int) -> c_int;
    fn fluxa_video_path_refresh() -> f64;
}

pub fn register() {
    set_platform(Platform {
        start: |width, height| {
            let window = crate::ffi::WINDOW.load(std::sync::atomic::Ordering::Relaxed);
            let mut images = [std::ptr::null_mut(); IMAGES];
            let started = unsafe {
                fluxa_video_path_start(
                    window as *mut c_void,
                    width as c_int,
                    height as c_int,
                    LEAD_MS,
                    images.as_mut_ptr(),
                )
            };
            (started != 0).then_some(images)
        },
        state: || unsafe { fluxa_video_path_state() },
        take: || usize::try_from(unsafe { fluxa_video_path_take() }).ok(),
        give: |index, drawn, due_in: Option<Duration>| unsafe {
            let due_in = due_in.map_or(-1, |due| due.as_nanos() as i64);
            fluxa_video_path_give(index as c_int, drawn.into(), due_in);
        },
        stop: || unsafe { fluxa_video_path_stop() },
        delay: |fps| {
            let delay = unsafe { fluxa_video_path_delay((fps * 100.0).round() as c_int) };
            u64::try_from(delay).ok().map(Duration::from_millis)
        },
        refresh: || {
            let rate = unsafe { fluxa_video_path_refresh() };
            (rate > 0.0).then_some(rate)
        },
    });
}
