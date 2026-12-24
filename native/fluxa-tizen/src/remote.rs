//! Test commands from the log page on port 8098 (LogPage.cs), so a computer
//! can open a stream and drive the app while it reads the log:
//!
//! - `/cmd/play?url=<url>` plays a stream URL (as "open file")
//! - `/cmd/key?k=up|down|left|right|enter|back` presses a remote key
//! - `/cmd/media?name=<command>&value=<number>` a player media command
//! - `/cmd/action?json=<NativeAction JSON>` any host action
//! - `/cmd/profile` picks the last profile on "Who's watching?" (not a PIN one)
//! - `/cmd/mpv?name=<property>&value=<value>` sets an mpv property (sid=1)
//!   (also `patches`, `second-plane-colours=on|off` and `prepare-subtitles=on|off`)
//! - `/cmd/surface?op=get|destroy` the window's video sub-surface (a test)
//! - `/cmd/exit` closes the app
//!
//! The launcher's thread queues them; the UI thread runs them at its next
//! tick. The log names each command, never a URL's path or query, because
//! stream links can hold an account key.

use crate::app::Tv;
use fluxa_host::{Key, KeyInput};
use std::ffi::{CStr, c_char, c_int};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

static QUEUE: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn text(value: *const c_char) -> String {
    if value.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(value) }.to_string_lossy().into_owned()
}

fn host_of(url: &str) -> &str {
    url.split("://")
        .nth(1)
        .and_then(|rest| rest.split(['/', '?']).next())
        .unwrap_or("?")
}

static CLOCK: LazyLock<Instant> = LazyLock::new(Instant::now);
/// When the main loop's current turn began, in ms on CLOCK plus one; 0 between turns.
static BUSY_SINCE: AtomicU64 = AtomicU64::new(0);

/// Marks one turn of the main loop for the freeze watch.
pub(crate) struct Busy;

impl Busy {
    pub(crate) fn new() -> Self {
        BUSY_SINCE.store(CLOCK.elapsed().as_millis() as u64 + 1, Ordering::Relaxed);
        Self
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY_SINCE.store(0, Ordering::Relaxed);
    }
}

/// How long the main loop has been in its current turn, in ms. LogPage.cs saves
/// where every thread is when this says Fluxa is frozen.
#[unsafe(no_mangle)]
pub extern "C" fn fluxa_busy_ms() -> c_int {
    match BUSY_SINCE.load(Ordering::Relaxed) {
        0 => 0,
        since => (CLOCK.elapsed().as_millis() as u64 + 1)
            .saturating_sub(since)
            .min(c_int::MAX as u64) as c_int,
    }
}

/// Called by LogPage.cs on its own thread: 0 queued, -1 refused.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_command(kind: *const c_char, value: *const c_char) -> c_int {
    let (kind, value) = (text(kind), text(value));
    let known = ["play", "profile", "mpv", "surface", "key", "media", "action", "handover", "planes", "rate", "gpumeter", "gpukick", "exit"]
        .contains(&kind.as_str());
    if !known || (kind == "play" && !value.contains("://")) {
        return -1;
    }
    match QUEUE.lock() {
        Ok(mut queue) => {
            queue.push((kind, value));
            0
        }
        Err(_) => -1,
    }
}

/// Runs the queued commands; true when there were any.
pub(crate) fn run(tv: &Tv, exit: impl Fn()) -> bool {
    let commands = QUEUE
        .lock()
        .map(|mut queue| std::mem::take(&mut *queue))
        .unwrap_or_default();
    let any = !commands.is_empty();
    for (kind, value) in commands {
        match kind.as_str() {
            "play" => {
                eprintln!("network command: play (host {})", host_of(&value));
                let action =
                    serde_json::json!({"type": "openFile", "uri": value, "title": "Network test"});
                if let Err(error) = tv.host.push_action_json(&action.to_string()) {
                    eprintln!("network command rejected: {error}");
                }
            }
            "profile" => match tv.host.pick_last_profile() {
                Some(_) => eprintln!("network command: picked the last profile on Who's watching"),
                None => eprintln!("network command: profile (no picker open, or a PIN profile)"),
            },
            "mpv" => {
                let (name, setting) = value.split_once(' ').unwrap_or((&value, ""));
                match name {
                    "patches" => eprintln!(
                        "network command: {} colour patches over the second plane",
                        fluxa_host::tv_look::set_patches(setting)
                    ),
                    "second-plane-colours" => {
                        eprintln!("network command: second plane colours {setting}");
                        fluxa_host::tv_look::leave_second_plane_as_is(setting == "off");
                    }
                    "window-pause" => {
                        eprintln!("network command: window frames after a jump every {setting} ms");
                        fluxa_host::video_path::WINDOW_PAUSE
                            .store(setting.parse().unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
                    }
                    "prepare-subtitles" => {
                        eprintln!("network command: subtitles before a free buffer {setting}");
                        fluxa_host::video_path::prepare_subtitles(setting != "off");
                    }
                    _ => {
                        eprintln!("network command: mpv set {name} {setting}");
                        tv.host.mpv_set(name, setting);
                    }
                }
            }
            "planes" => {
                #[cfg(target_os = "linux")]
                crate::video_path::watch_planes();
            }
            "rate" => {
                eprintln!("network command: picture chip told {value} fps");
                #[cfg(target_os = "linux")]
                crate::video_path::set_rate(value.parse().unwrap_or(0.0));
            }
            "gpumeter" => {
                #[cfg(target_os = "linux")]
                if let Ok(ms) = value.parse::<u64>() {
                    eprintln!("network command: GPU load read every {ms} ms");
                    crate::gpu::METER_MS.store(ms.max(5), std::sync::atomic::Ordering::Relaxed);
                }
            }
            "gpukick" => {
                eprintln!("network command: GPU measurement from the start of a picture: {value}");
                #[cfg(target_os = "linux")]
                crate::video_path::set_kick(value == "1");
            }
            "handover" => match value.parse() {
                Ok(ms) => {
                    eprintln!("network command: video path handover {ms} ms");
                    #[cfg(target_os = "linux")]
                    crate::video_path::set_handover(ms);
                    #[cfg(not(target_os = "linux"))]
                    let _: f64 = ms;
                }
                Err(_) => eprintln!("network command: handover needs a number"),
            },
            "key" => {
                eprintln!("network command: key {value}");
                let key = match value.as_str() {
                    "up" => Key::Up,
                    "down" => Key::Down,
                    "left" => Key::Left,
                    "right" => Key::Right,
                    "enter" => Key::Enter,
                    _ => Key::Back,
                };
                tv.host.key_down(KeyInput::Key(key));
            }
            "media" => {
                let (name, number) = value.split_once(' ').unwrap_or((&value, "0"));
                eprintln!("network command: media {name} {number}");
                tv.host
                    .media_command(name, number.parse::<f64>().unwrap_or_default());
            }
            "surface" => eprintln!("network command: {}", crate::ffi::video_surface(&value)),
            "action" => {
                eprintln!("network command: action");
                if let Err(error) = tv.host.push_action_json(&value) {
                    eprintln!("network command rejected: {error}");
                }
            }
            _ => {
                eprintln!("network command: exit");
                exit();
            }
        }
    }
    any
}
