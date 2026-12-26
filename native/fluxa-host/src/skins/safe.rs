use super::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

const STRIKES: u32 = 2;
const SETTLED_FRAMES: u32 = 10;

static PAUSED: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
static FRAMES: AtomicU32 = AtomicU32::new(SETTLED_FRAMES);

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("skin-start")
}

pub(super) fn strikes(data_dir: &Path) -> u32 {
    std::fs::read_to_string(file(data_dir))
        .ok()
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

pub(super) fn paused() -> bool {
    PAUSED.load(Relaxed)
}

pub(super) fn starting(data_dir: &Path) {
    let first = !STARTED.swap(true, Relaxed);
    if first {
        PAUSED.store(strikes(data_dir) >= STRIKES, Relaxed);
    }
    let styled = ["active-skin", "custom.css", "theme.css"]
        .iter()
        .any(|name| data_dir.join(name).exists());
    if paused() || !styled {
        return;
    }
    let count = strikes(data_dir);
    let count = if first { count + 1 } else { count.max(1) };
    if let Err(error) = std::fs::write(file(data_dir), count.to_string()) {
        crate::host_log(format!("skin-start: {error}"));
        return;
    }
    FRAMES.store(0, Relaxed);
}

pub(super) fn frame_drawn() {
    if FRAMES.load(Relaxed) >= SETTLED_FRAMES || FRAMES.fetch_add(1, Relaxed) + 1 != SETTLED_FRAMES
    {
        return;
    }
    if let Some(data_dir) = data_dir() {
        let _ = std::fs::remove_file(file(&data_dir));
    }
}

pub(crate) fn resume() {
    let Some(data_dir) = data_dir() else {
        return;
    };
    let _ = std::fs::remove_file(file(&data_dir));
    PAUSED.store(false, Relaxed);
    load(&data_dir);
}

#[cfg(test)]
pub(super) fn restart() {
    PAUSED.store(false, Relaxed);
    STARTED.store(false, Relaxed);
}
