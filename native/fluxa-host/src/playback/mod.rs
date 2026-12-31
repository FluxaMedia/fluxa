pub(crate) mod external;
pub mod audio;
pub(crate) mod bridge_video;
pub(crate) mod cast;
#[cfg(feature = "gl-video")]
pub mod gl_video;
#[cfg(feature = "gl-video")]
pub(crate) mod gl_thread;
#[cfg(feature = "gl-video")]
pub mod video_path;
#[cfg(feature = "gl-video")]
pub(crate) use video_path::window_is_clear;
/// Only a TV shows the video beside the window.
#[cfg(not(feature = "gl-video"))]
pub(crate) fn window_is_clear() -> bool {
    false
}
pub mod hdr;
#[cfg(not(target_arch = "wasm32"))]
pub mod mpv;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod native_video;
pub(crate) mod player;
#[cfg(not(target_arch = "wasm32"))]
pub mod threaded;
pub(crate) mod trailer;
pub mod tv_look;
pub(crate) mod voice;
