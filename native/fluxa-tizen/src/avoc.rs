//! The TV's picture state (libavoc): HDR, picture mode, colour space and the
//! motion and game settings, logged when the app starts and whenever it
//! changes, to explain subtitle timing and colour over the TV's own video
//! plane. The signatures come from a disassembly of libavoc.so and one of
//! them crashed the app on the TV, so every function is first tried once in
//! a child process: one that crashes or hangs there is never called by the
//! app itself. Return codes are logged before any value is trusted.

use std::ffi::c_int;
use std::time::{Duration, Instant};

type Init = unsafe extern "C" fn() -> c_int;
type Get3 = unsafe extern "C" fn(c_int, *mut c_int, c_int) -> c_int;
type Get1 = unsafe extern "C" fn(*mut c_int) -> c_int;
type Delay = unsafe extern "C" fn(*mut u32, u32) -> c_int;

#[derive(Clone, Copy)]
enum Call {
    One(Get1),
    Three(Get3),
    Delay(Delay),
}

impl Call {
    /// Return code and value.
    unsafe fn run(self) -> (c_int, i64) {
        unsafe {
            match self {
                Call::One(f) => {
                    let mut v: c_int = -1;
                    let rc = f(&mut v);
                    (rc, v as i64)
                }
                Call::Three(f) => {
                    let mut v: c_int = -1;
                    let rc = f(0, &mut v, 0);
                    (rc, v as i64)
                }
                Call::Delay(f) => {
                    let mut v: u32 = 0;
                    let rc = f(&mut v, 0);
                    (rc, v as i64)
                }
            }
        }
    }
}

const GET1: &[(&str, &[u8])] = &[
    ("hdr status", b"avoc_get_hdr_status\0"),
    ("hdr type", b"avoc_get_hdr_type\0"),
];
const GET3: &[(&str, &[u8])] = &[
    ("picture mode", b"avoc_get_picture_mode\0"),
    ("color space", b"avoc_get_color_space\0"),
    ("color tone", b"avoc_get_color_tone_mode\0"),
    ("gamma", b"avoc_get_gamma\0"),
    ("backlight", b"avoc_get_backlight\0"),
    ("dynamic contrast", b"avoc_get_dynamic_contrast\0"),
    ("film mode", b"avoc_get_film_mode\0"),
    ("auto motion plus", b"avoc_get_auto_motion_plus\0"),
    ("game mode", b"avoc_get_game_mode\0"),
];

pub fn start() {
    // Off unless asked for: probing libavoc forks children while the GPU and
    // audio are starting, and it froze or crashed the app on the TV.
    if std::env::var_os("FLUXA_AVOC").is_none() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("fluxa-avoc".into())
        .spawn(run);
}

/// Runs init and one call in a child process. None if it crashed or hung.
fn try_in_child(init: Init, call: Call) -> Option<String> {
    let mut ends = [0 as c_int; 2];
    if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
        return None;
    }
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return None;
    }
    if pid == 0 {
        let (rc, value) = unsafe {
            init();
            call.run()
        };
        let text = format!("{rc} {value}");
        unsafe {
            libc::write(ends[1], text.as_ptr().cast(), text.len());
            libc::_exit(0);
        }
    }
    unsafe { libc::close(ends[1]) };
    let started = Instant::now();
    let mut status: c_int = 0;
    let done = loop {
        let r = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if r == pid {
            break true;
        }
        if started.elapsed() > Duration::from_secs(3) {
            unsafe {
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, &mut status, 0);
            }
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut buf = [0u8; 64];
    let n = unsafe { libc::read(ends[0], buf.as_mut_ptr().cast(), buf.len()) };
    unsafe { libc::close(ends[0]) };
    if !done {
        eprintln!("avoc: probe hung for 3 s");
        return None;
    }
    if libc::WIFSIGNALED(status) {
        eprintln!("avoc: probe died with signal {}", libc::WTERMSIG(status));
        return None;
    }
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

fn run() {
    let library = ["libavoc.so", "libavoc.so.0", "libavoc.so.1"]
        .iter()
        .find_map(|name| unsafe { libloading::Library::new(*name) }.ok());
    let Some(library) = library else {
        eprintln!("avoc: libavoc.so is not loadable");
        return;
    };
    let Ok(init) = (unsafe { library.get::<Init>(b"avoc_init_gdbus_connections\0") }).map(|f| *f) else {
        eprintln!("avoc: avoc_init_gdbus_connections is missing");
        return;
    };
    let mut calls: Vec<(&str, Call)> = Vec::new();
    for (label, symbol) in GET1 {
        if let Ok(f) = unsafe { library.get::<Get1>(*symbol) } {
            calls.push((label, Call::One(*f)));
        }
    }
    for (label, symbol) in GET3 {
        if let Ok(f) = unsafe { library.get::<Get3>(*symbol) } {
            calls.push((label, Call::Three(*f)));
        }
    }
    if let Ok(f) = unsafe { library.get::<Delay>(b"avoc_get_delay\0") } {
        calls.push(("av delay ms", Call::Delay(*f)));
    }
    // Try each one where a crash cannot take the app down.
    let mut safe: Vec<(&str, Call)> = Vec::new();
    for (label, call) in calls {
        match try_in_child(init, call) {
            Some(result) => {
                eprintln!("avoc: probe {label}: rc and value {result}");
                safe.push((label, call));
            }
            None => eprintln!("avoc: probe {label}: crashed or hung, not used"),
        }
    }
    if safe.is_empty() {
        return;
    }
    eprintln!("avoc: init returned {}", unsafe { init() });
    let mut last = String::new();
    loop {
        let mut line = String::from("avoc:");
        for (label, call) in &safe {
            let (rc, value) = unsafe { call.run() };
            if rc == 0 {
                line.push_str(&format!(" {label} {value},"));
            } else {
                line.push_str(&format!(" {label} rc {rc},"));
            }
        }
        if line != last {
            eprintln!("{}", line.trim_end_matches(','));
            last = line;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}
