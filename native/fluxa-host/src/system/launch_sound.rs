use std::sync::atomic::{AtomicBool, Ordering};

pub const LAUNCH_SOUND: &[u8] = include_bytes!("../../../../shared/brand/audio/raw/launch.m4a");

static SOUNDED: AtomicBool = AtomicBool::new(false);

pub(crate) fn follow(launch: f32) {
    if launch == f32::INFINITY {
        SOUNDED.store(false, Ordering::Relaxed);
    } else if !SOUNDED.swap(true, Ordering::Relaxed) {
        ring();
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn ring() {
    std::thread::spawn(|| {
        if let Err(error) = play() {
            crate::host_log(format!("launch sound: {error}"));
        }
    });
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn play() -> Result<(), String> {
    use std::time::Duration;
    use web_time::Instant;

    let (mut mpv, _render) = fluxa_mpv::MpvClientHandle::new_embedded(&[
        ("config", "no"),
        ("vo", "null"),
        ("vid", "no"),
        ("keep-open", "no"),
        ("cache", "no"),
    ])?;
    let hex: String = LAUNCH_SOUND
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    mpv.command_args(&["loadfile", &format!("hex://{hex}")])?;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(8) {
        for event in mpv.poll_events() {
            if let fluxa_mpv::PlayerEvent::EndFile { error, .. } = event {
                return error.map_or(Ok(()), Err);
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err("timed out".to_owned())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
static PENDING: AtomicBool = AtomicBool::new(false);

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn ring() {
    PENDING.store(true, Ordering::Relaxed);
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub fn take_launch_sound() -> bool {
    PENDING.swap(false, Ordering::Relaxed)
}
