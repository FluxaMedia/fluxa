mod torrent_engine;

#[cfg(feature = "native")]
pub mod ffmpeg_locator;
#[cfg(feature = "native")]
pub mod usenet_engine;

#[cfg(feature = "native")]
pub use torrent_engine::{set_log_sink, start_torrent_server, stop_torrent_server};
