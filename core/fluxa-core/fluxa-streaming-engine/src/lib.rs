#[cfg(feature = "native")]
pub mod http_proxy;
mod torrent_engine;

#[cfg(feature = "native")]
pub mod companion_server;
#[cfg(feature = "native")]
pub mod ffmpeg_locator;
#[cfg(feature = "native")]
pub mod oauth_proxy;
#[cfg(feature = "native")]
pub mod transcode;
#[cfg(feature = "native")]
pub mod usenet_engine;

#[cfg(feature = "native")]
pub use torrent_engine::{set_log_sink, start_torrent_server, stop_torrent_server};
