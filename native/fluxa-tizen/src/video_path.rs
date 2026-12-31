use std::ffi::{c_int, c_void};

use fluxa_host::video_path::{IMAGES, Platform, Route, set_platform};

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
    fn fluxa_video_path_buffers(buffers: *mut *mut c_void, pattern: *mut c_int) -> c_int;
    fn fluxa_video_path_take() -> c_int;
    fn fluxa_video_path_give(index: c_int, drawn: c_int, due: i64);
    fn fluxa_video_path_now() -> i64;
    fn fluxa_video_path_stop();
    fn fluxa_video_path_refresh() -> f64;
    fn fluxa_video_path_window_changes() -> u32;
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
                    (fps * 100.0 + 0.001) as c_int,
                    -HOLD_MS,
                    route as c_int,
                    images.as_mut_ptr(),
                )
            };
            (started != 0).then_some(images)
        },
        state: || unsafe { fluxa_video_path_state() },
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
        refresh: || {
            let rate = unsafe { fluxa_video_path_refresh() };
            (rate > 0.0).then_some(rate)
        },
    });
}
