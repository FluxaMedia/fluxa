//! The single artwork pipeline used by every native Fluxa host.
//!
//! A provider may expose a smaller URL (TMDB currently does), but that is an
//! optional fetch optimization. The important invariant is that every source
//! is fetched asynchronously, decoded away from the UI thread, reduced to the
//! component's target size, and cached by source URL plus target size.
mod fetcher;
pub use fetcher::ArtworkFetcher;
mod decode;
#[cfg(target_os = "linux")]
mod turbojpeg;
#[cfg(target_os = "linux")]
mod libwebp;
use decode::*;
pub use decode::{PlatformDecoder, set_platform_decoder};
#[cfg(test)]
use fetcher::*;
mod blocks;
mod resample;
pub use blocks::{BlockFormat, Packed, resident_estimate, set_block_format};
mod faces;
pub use faces::look_for_faces;
mod framing;
use framing::*;
pub use framing::{FROST_SIZE, Framing};
mod wash;
pub use wash::{WASH_SIZE, neutral_wash, wash};
mod cache;
mod gate;
use gate::*;
#[cfg(unix)]
pub use cache::limit_disk_cache;
use cache::*;

use image::{ImageReader, RgbaImage};
use resample::{Filter, premultiply, resample};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    hash::{Hash, Hasher},
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, SystemTime},
};
use web_time::Instant;

pub mod stream;
pub mod webp_animation;

static FETCH_PROXY: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn set_fetch_proxy(base_url: &str) {
    let _ = FETCH_PROXY.set(base_url.trim_end_matches('/').to_owned());
}

fn proxied(url: &str) -> std::borrow::Cow<'_, str> {
    match FETCH_PROXY.get() {
        Some(base) if url.starts_with("http://") || url.starts_with("https://") => {
            let encoded: String = url
                .bytes()
                .map(|byte| match byte {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        (byte as char).to_string()
                    }
                    _ => format!("%{byte:02X}"),
                })
                .collect();
            std::borrow::Cow::Owned(format!("{base}/proxy?url={encoded}"))
        }
        _ => std::borrow::Cow::Borrowed(url),
    }
}

pub const MAX_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_DECODE_SIDE: u32 = 4096;
pub const MAX_ARTWORK_WIDTH: u32 = 1920;
pub const MAX_ARTWORK_HEIGHT: u32 = 1080;
const LOW_MEMORY_ARTWORK_WIDTH: u32 = 1280;
const LOW_MEMORY_ARTWORK_HEIGHT: u32 = 720;

const LOW_MEMORY_TOTAL_KB: u64 = 3 * 1024 * 1024;

pub fn total_memory_kb() -> Option<u64> {
    static TOTAL: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *TOTAL.get_or_init(|| {
        std::fs::read_to_string("/proc/meminfo")
            .ok()?
            .lines()
            .find_map(|line| line.strip_prefix("MemTotal:"))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    })
}

pub fn low_memory() -> bool {
    total_memory_kb().is_some_and(|total| total < LOW_MEMORY_TOTAL_KB)
}
// A home feed can contain several shelves. Keep enough requests in flight to
// prepare the initial document before the user scrolls, while still bounding
// network and decode pressure. Decoding itself remains on the artwork worker
// runtime, never on the UI thread.
pub const MAX_IN_FLIGHT: usize = 256;
const MAX_DOWNLOADS_IN_FLIGHT: usize = 12;
// Keep background warming from occupying every network/decode slot before
// newly visible artwork gets a chance to start.
const MAX_PREFETCH_IN_FLIGHT: usize = 4;
const MAX_PREFETCH_DECODE_IN_FLIGHT: usize = 3;
const MAX_CACHE_READS_IN_FLIGHT: usize = 2;
// Animated WebP/GIF composition is substantially more CPU- and memory-heavy
// than a poster raster decode. Keep a burst of newly-visible animations from
// occupying every decode worker while the user is scrolling.
const MAX_ANIMATION_DECODE_IN_FLIGHT: usize = 2;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub const MAX_CACHE_BYTES: u64 = 512 * 1024 * 1024;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub const MAX_CACHE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
pub const MAX_CACHE_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const FAILED_REQUEST_RETRY_DELAY: Duration = Duration::from_secs(60);

const PASSED_OVER: &str = "passed over";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Priority {
    Hero,
    #[default]
    Visible,
    Prefetch,
}

#[derive(Clone, Debug)]
pub struct PreparedArtwork {
    pub prefetch: bool,
    /// The original normalized source URL. Hosts use this to associate the
    /// decoded raster with their texture registry.
    pub source_url: String,
    pub target_size: [u32; 2],
    pub image: RgbaImage,
    pub packed: Option<Packed>,
    pub animation_source: Option<stream::MediaSource>,
    pub animation_requested: bool,
    pub transparent_ratio: f32,
    pub tones: [[u8; 3]; 2],
    pub focus: std::sync::Arc<Framing>,
    pub frost: std::sync::Arc<[u8]>,
}

#[derive(Clone, Debug)]
struct Cooked {
    packed: Packed,
    tones: [[u8; 3]; 2],
    focus: std::sync::Arc<Framing>,
    frost: std::sync::Arc<[u8]>,
}

#[derive(Clone, Debug, Default)]
struct PreparedImage {
    image: RgbaImage,
    cooked: Option<Cooked>,
    animation: Option<stream::MediaSource>,
    warm_only: bool,
}

pub fn normalize_url(value: &str) -> Option<String> {
    let value = value.trim();
    if value.starts_with("file://") {
        return Some(value.to_owned());
    }
    if Path::new(value).is_absolute() || value.starts_with("./") || value.starts_with("../") {
        return Some(format!("file://{value}"));
    }
    if value.starts_with("https://") || value.starts_with("http://") {
        Some(value.to_owned())
    } else {
        value
            .strip_prefix("//")
            .map(|rest| format!("https://{rest}"))
    }
}

pub fn bounded_target(target_size: [u32; 2]) -> [u32; 2] {
    let width = target_size[0].max(1);
    let height = target_size[1].max(1);
    let (max_width, max_height) = if low_memory() {
        (LOW_MEMORY_ARTWORK_WIDTH, LOW_MEMORY_ARTWORK_HEIGHT)
    } else {
        (MAX_ARTWORK_WIDTH, MAX_ARTWORK_HEIGHT)
    };
    let scale = (max_width as f32 / width as f32)
        .min(max_height as f32 / height as f32)
        .min(1.0);
    [
        (width as f32 * scale).round().max(1.0) as u32,
        (height as f32 * scale).round().max(1.0) as u32,
    ]
}

/// Return the requested animation dimensions. The decoder adjusts this to
/// fit the animation's actual frame count, preserving every source frame.
pub fn animation_target_size(target_size: [u32; 2]) -> [u32; 2] {
    bounded_target(target_size)
}

pub fn fetch_url(source_url: &str, target_size: [u32; 2]) -> String {
    if !source_url.contains("image.tmdb.org") {
        return source_url.to_owned();
    }
    let marker = "/t/p/";
    let Some(marker_start) = source_url.find(marker) else {
        return source_url.to_owned();
    };
    let path_start = marker_start + marker.len();
    let Some((_, path)) = source_url[path_start..].split_once('/') else {
        return source_url.to_owned();
    };
    let max_side = target_size[0].max(target_size[1]);
    let variant = if max_side <= 400 {
        "w342"
    } else if max_side <= 650 {
        "w500"
    } else if max_side <= 1000 {
        "w780"
    } else if max_side <= 1280 {
        "w1280"
    } else {
        // Hero surfaces can be wider than the largest named TMDB resize
        // variant. Keep the source resolution in that case and let the
        // bounded async decoder produce the exact GPU target size.
        "original"
    };
    format!("{}{variant}/{path}", &source_url[..path_start])
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
pub fn lower_thread_priority() {
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
}

#[cfg(any(not(unix), target_arch = "wasm32"))]
pub fn lower_thread_priority() {}

pub fn request_key(source_url: &str, target_size: [u32; 2]) -> String {
    format!("{}#{}x{}", source_url, target_size[0], target_size[1])
}

#[cfg(not(target_arch = "wasm32"))]
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())
}

#[cfg(target_arch = "wasm32")]
async fn blocking<T>(work: impl FnOnce() -> T) -> Result<T, String> {
    Ok(work())
}

#[cfg(not(target_arch = "wasm32"))]
async fn retry_delay(delay: Duration) {
    tokio::time::sleep(delay).await;
}

#[cfg(target_arch = "wasm32")]
async fn retry_delay(_delay: Duration) {}

async fn fetch_bytes(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    if let Some(path) = url.strip_prefix("file://") {
        return std::fs::read(path).map_err(|error| error.to_string());
    }
    let mut last_error = String::from("unknown artwork error");
    for attempt in 0..3 {
        let response = match client
            .get(proxied(url).as_ref())
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(response) => response,
                Err(error) => {
                    last_error = error.to_string();
                    continue;
                }
            },
            Err(error) => {
                last_error = error.to_string();
                if attempt < 2 {
                    retry_delay(Duration::from_millis(150 * (attempt + 1))).await;
                }
                continue;
            }
        };
        if response
            .content_length()
            .is_some_and(|length| length > MAX_RESPONSE_BYTES)
        {
            return Err("artwork response exceeds 16 MiB".to_owned());
        }
        let bytes = response.bytes().await.map_err(|error| error.to_string())?;
        if bytes.len() as u64 > MAX_RESPONSE_BYTES {
            return Err("artwork response exceeds 16 MiB".to_owned());
        }
        return Ok(bytes.to_vec());
    }
    Err(last_error)
}

#[cfg(test)]
mod proxy_tests {
    #[test]
    fn remote_urls_are_percent_encoded_behind_the_proxy() {
        super::set_fetch_proxy("http://127.0.0.1:19876/");
        assert_eq!(
            super::proxied("https://img.example/a b?x=1"),
            "http://127.0.0.1:19876/proxy?url=https%3A%2F%2Fimg.example%2Fa%20b%3Fx%3D1"
        );
        assert_eq!(super::proxied("file:///tmp/a.png"), "file:///tmp/a.png");
    }
}

#[cfg(test)]
mod tests;
