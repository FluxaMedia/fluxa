use super::*;
use std::fs::{File, FileTimes};
use std::io::{Read, Write};

#[cfg(unix)]
static LIMITS: std::sync::OnceLock<(u64, u64)> = std::sync::OnceLock::new();

#[cfg(unix)]
pub fn limit_disk_cache(directory: &Path, capacity: u64, reserve: u64) {
    let _ = LIMITS.set((capacity, reserve));
    evict_raster_cache(directory);
}

#[cfg(unix)]
fn available(directory: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(directory.as_os_str().as_bytes()).ok()?;
    let mut stats = std::mem::MaybeUninit::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return None;
    }
    let stats = unsafe { stats.assume_init() };
    Some((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

#[cfg(any(unix, test))]
pub(super) fn budget(total: u64, free: u64, capacity: u64, reserve: u64) -> u64 {
    capacity.min(total.saturating_sub(reserve.saturating_sub(free)))
}

pub(super) fn read_source_cache(path: &Path) -> Option<Vec<u8>> {
    let (mut file, len) = open_cache(path)?;
    let mut bytes = Vec::with_capacity(len);
    (&mut file)
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() == len).then(|| {
        touch(&file);
        bytes
    })
}

pub(super) fn write_source_cache(path: &Path, bytes: &[u8]) {
    write_cache(path, bytes.len(), |file| file.write_all(bytes));
}

fn write_cache(path: &Path, len: usize, write: impl FnOnce(&mut File) -> std::io::Result<()>) {
    if len as u64 > MAX_RESPONSE_BYTES {
        return;
    }
    let Some(directory) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(directory).is_err() {
        return;
    }
    #[cfg(unix)]
    if let Some(&(capacity, reserve)) = LIMITS.get()
        && (len as u64 > capacity
            || available(directory).unwrap_or(0) < reserve.saturating_add(len as u64))
    {
        return;
    }
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_WRITE: AtomicU64 = AtomicU64::new(0);
    let sequence = NEXT_WRITE.fetch_add(1, Ordering::Relaxed);
    let temporary = path.with_extension(format!("{}-{sequence}.part", std::process::id()));
    let Ok(mut file) = File::create_new(&temporary) else {
        return;
    };
    let written = write(&mut file).is_ok();
    drop(file);
    if written && std::fs::rename(&temporary, path).is_ok() {
        evict_raster_cache(directory);
    } else {
        let _ = std::fs::remove_file(temporary);
    }
}

pub(super) const CACHE_MAGIC: &[u8] = b"FXAR4";
const OPAQUE_MAGIC: &[u8] = b"FXAJ1";
const OPAQUE_QUALITY: u8 = 92;
const RASTER_HEADER_LEN: usize = 13;

pub(super) fn cache_path(directory: &Path, key: &str) -> PathBuf {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    directory.join(format!("{:016x}.raster", hasher.finish()))
}

fn open_cache(path: &Path) -> Option<(File, usize)> {
    let file = File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    let age = SystemTime::now()
        .duration_since(metadata.modified().ok()?)
        .ok()?;
    (age <= MAX_CACHE_AGE && metadata.len() <= MAX_RESPONSE_BYTES)
        .then_some((file, metadata.len() as usize))
}

fn touch(file: &File) {
    let _ = file.set_times(FileTimes::new().set_modified(SystemTime::now()));
}

fn decode_opaque(bytes: &[u8]) -> Option<RgbaImage> {
    #[cfg(target_os = "linux")]
    if let Some(image) = crate::turbojpeg::decode(bytes, None) {
        return Some(image);
    }
    image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
        .ok()
        .map(image::DynamicImage::into_rgba8)
}

pub(super) fn read_packed_cache(path: &Path, format: BlockFormat) -> Option<Cooked> {
    let (mut file, len) = open_cache(path)?;
    let mut header = [0; RASTER_HEADER_LEN + 10];
    file.read_exact(&mut header).ok()?;
    if !header.starts_with(format.cache_magic()) {
        return None;
    }
    let word = |at: usize| Some(u32::from_le_bytes(header[at..at + 4].try_into().ok()?));
    let (width, height, columns) = (word(5)?, word(9)?, word(19)? as usize);
    let size = crate::blocks::packed_len(width, height);
    let frost_len = (crate::FROST_SIZE[0] * crate::FROST_SIZE[1] * 4) as usize;
    if columns > 4096 || len != header.len() + columns * 4 + frost_len + size {
        return None;
    }
    let mut focus = vec![0; columns * 4];
    file.read_exact(&mut focus).ok()?;
    let mut frost = vec![0; frost_len];
    file.read_exact(&mut frost).ok()?;
    let mut blocks = vec![0; size];
    file.read_exact(&mut blocks).ok()?;
    touch(&file);
    Some(Cooked {
        packed: Packed {
            format,
            width,
            height,
            blocks: blocks.into(),
        },
        tones: [
            [header[13], header[14], header[15]],
            [header[16], header[17], header[18]],
        ],
        focus: Arc::new(Framing::unpack(
            focus
                .chunks_exact(4)
                .map(|value| f32::from_le_bytes([value[0], value[1], value[2], value[3]])),
        )?),
        frost: frost.into(),
    })
}

pub(super) fn write_packed_cache(path: &Path, cooked: &Cooked) {
    let Cooked {
        packed,
        tones,
        focus,
        frost,
    } = cooked;
    let focus = focus.pack();
    let mut header = Vec::with_capacity(RASTER_HEADER_LEN + 10 + focus.len() * 4);
    header.extend_from_slice(packed.format.cache_magic());
    header.extend_from_slice(&packed.width.to_le_bytes());
    header.extend_from_slice(&packed.height.to_le_bytes());
    header.extend_from_slice(tones.as_flattened());
    header.extend_from_slice(&(focus.len() as u32).to_le_bytes());
    header.extend(focus.iter().flat_map(|value| value.to_le_bytes()));
    header.extend_from_slice(frost);
    write_cache(path, header.len() + packed.blocks.len(), |file| {
        file.write_all(&header)?;
        file.write_all(&packed.blocks)
    });
}

pub(super) fn read_raster_cache(path: &Path) -> Option<RgbaImage> {
    let (mut file, len) = open_cache(path)?;
    let mut header = [0; RASTER_HEADER_LEN];
    file.read_exact(&mut header).ok()?;
    let opaque = header.starts_with(OPAQUE_MAGIC);
    if !opaque && !header.starts_with(CACHE_MAGIC) {
        return None;
    }
    let width = u32::from_le_bytes(header[5..9].try_into().ok()?);
    let height = u32::from_le_bytes(header[9..13].try_into().ok()?);
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    let stored = len.checked_sub(RASTER_HEADER_LEN)?;
    if width == 0 || height == 0 || (!opaque && expected != stored) {
        return None;
    }
    let mut bytes = Vec::with_capacity(stored);
    (&mut file)
        .take(stored as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    let image = if opaque {
        decode_opaque(&bytes)?
    } else {
        RgbaImage::from_raw(width, height, bytes)?
    };
    if image.dimensions() != (width, height) {
        return None;
    }
    touch(&file);
    Some(image)
}

fn jpeg_if_opaque(image: &RgbaImage) -> Option<Vec<u8>> {
    if image.pixels().any(|pixel| pixel.0[3] != 255) {
        return None;
    }
    let rgb: Vec<u8> = image
        .pixels()
        .flat_map(|pixel| [pixel.0[0], pixel.0[1], pixel.0[2]])
        .collect();
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, OPAQUE_QUALITY)
        .encode(
            &rgb,
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgb8,
        )
        .ok()?;
    Some(bytes)
}

pub(super) fn write_raster_cache(path: &Path, image: &RgbaImage) {
    let jpeg = jpeg_if_opaque(image);
    let (magic, payload) = match jpeg.as_deref() {
        Some(bytes) => (OPAQUE_MAGIC, bytes),
        None => (CACHE_MAGIC, image.as_raw().as_slice()),
    };
    let mut header = [0; RASTER_HEADER_LEN];
    header[..5].copy_from_slice(magic);
    header[5..9].copy_from_slice(&image.width().to_le_bytes());
    header[9..].copy_from_slice(&image.height().to_le_bytes());
    write_cache(path, header.len() + payload.len(), |file| {
        file.write_all(&header)?;
        file.write_all(payload)
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn store_raster(path: PathBuf, image: &RgbaImage) {
    type Write = (PathBuf, RgbaImage);
    static WRITER: std::sync::OnceLock<mpsc::SyncSender<Write>> = std::sync::OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (sender, writes) = mpsc::sync_channel::<Write>(8);
        let _ = std::thread::Builder::new()
            .name("fluxa-cache".into())
            .spawn(move || {
                lower_thread_priority();
                for (path, image) in writes {
                    write_raster_cache(&path, &image);
                }
            });
        sender
    });
    let _ = writer.send((path, image.clone()));
}

#[cfg(target_arch = "wasm32")]
pub(super) fn store_raster(path: PathBuf, image: &RgbaImage) {
    write_raster_cache(&path, image);
}

/// Keep the persistent raster cache bounded. Modified time is refreshed by
/// `read_raster_cache`, so oldest-first deletion approximates an LRU without
/// maintaining a separate index that could become stale after a crash.
pub(super) fn evict_raster_cache(directory: &Path) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut files = Vec::new();
    let mut total_bytes = 0_u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if !matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("raster" | "source")
        ) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let modified = metadata.modified().unwrap_or(std::time::UNIX_EPOCH);
        total_bytes = total_bytes.saturating_add(metadata.len());
        files.push((path, metadata.len(), modified));
    }
    let limit = MAX_CACHE_BYTES;
    #[cfg(unix)]
    let limit = LIMITS.get().map_or(limit, |&(capacity, reserve)| {
        budget(
            total_bytes,
            available(directory).unwrap_or(reserve),
            capacity,
            reserve,
        )
    });
    for path in eviction_candidates(files, total_bytes, limit) {
        let _ = std::fs::remove_file(path);
    }
}

pub(super) fn eviction_candidates(
    mut files: Vec<(PathBuf, u64, SystemTime)>,
    total_bytes: u64,
    max_bytes: u64,
) -> Vec<PathBuf> {
    if total_bytes <= max_bytes {
        return Vec::new();
    }
    files.sort_by_key(|(_, _, modified)| *modified);
    let mut remaining = total_bytes;
    let mut paths = Vec::new();
    for (path, size, _) in files {
        if remaining <= max_bytes {
            break;
        }
        remaining = remaining.saturating_sub(size);
        paths.push(path);
    }
    paths
}
