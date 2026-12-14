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

pub(super) fn read_raster_cache(path: &Path) -> Option<RgbaImage> {
    let (mut file, len) = open_cache(path)?;
    let mut header = [0; RASTER_HEADER_LEN];
    file.read_exact(&mut header).ok()?;
    if !header.starts_with(CACHE_MAGIC) {
        return None;
    }
    let width = u32::from_le_bytes(header[5..9].try_into().ok()?);
    let height = u32::from_le_bytes(header[9..13].try_into().ok()?);
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if width == 0 || height == 0 || expected != len.checked_sub(RASTER_HEADER_LEN)? {
        return None;
    }
    let mut pixels = Vec::with_capacity(expected);
    (&mut file)
        .take(expected as u64)
        .read_to_end(&mut pixels)
        .ok()?;
    let image = RgbaImage::from_raw(width, height, pixels)?;
    touch(&file);
    Some(image)
}

pub(super) fn write_raster_cache(path: &Path, image: &RgbaImage) {
    let mut header = [0; RASTER_HEADER_LEN];
    header[..5].copy_from_slice(CACHE_MAGIC);
    header[5..9].copy_from_slice(&image.width().to_le_bytes());
    header[9..].copy_from_slice(&image.height().to_le_bytes());
    write_cache(path, header.len() + image.as_raw().len(), |file| {
        file.write_all(&header)?;
        file.write_all(image.as_raw())
    });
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
