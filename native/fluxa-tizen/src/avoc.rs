//! The TV's picture state (libavoc): HDR, picture mode, colour space and the
//! motion and game settings, logged when the app starts and whenever it
//! changes, to explain subtitle timing and colour over the TV's own video
//! plane. Signatures come from a disassembly of libavoc.so: getters take
//! (unused, out value, type) and send `type` to the TV's service; the return
//! code is logged before any value is trusted.

use std::ffi::c_int;
use std::time::Duration;

type Init = unsafe extern "C" fn() -> c_int;
type Get3 = unsafe extern "C" fn(c_int, *mut c_int, c_int) -> c_int;
type Get1 = unsafe extern "C" fn(*mut c_int) -> c_int;
type Delay = unsafe extern "C" fn(*mut u32, u32) -> c_int;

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
const GET1: &[(&str, &[u8])] = &[
    ("hdr status", b"avoc_get_hdr_status\0"),
    ("hdr type", b"avoc_get_hdr_type\0"),
];

pub fn start() {
    let _ = std::thread::Builder::new()
        .name("fluxa-avoc".into())
        .spawn(run);
}

fn run() {
    let library = ["libavoc.so", "libavoc.so.0", "libavoc.so.1"]
        .iter()
        .find_map(|name| unsafe { libloading::Library::new(*name) }.ok());
    let Some(library) = library else {
        eprintln!("avoc: libavoc.so is not loadable");
        return;
    };
    match unsafe { library.get::<Init>(b"avoc_init_gdbus_connections\0") } {
        Ok(init) => eprintln!("avoc: init returned {}", unsafe { init() }),
        Err(_) => {
            eprintln!("avoc: avoc_init_gdbus_connections is missing");
            return;
        }
    }
    let get3: Vec<(&str, Option<Get3>)> = GET3
        .iter()
        .map(|(label, symbol)| (*label, unsafe { library.get::<Get3>(*symbol) }.ok().map(|f| *f)))
        .collect();
    let get1: Vec<(&str, Option<Get1>)> = GET1
        .iter()
        .map(|(label, symbol)| (*label, unsafe { library.get::<Get1>(*symbol) }.ok().map(|f| *f)))
        .collect();
    let delay = unsafe { library.get::<Delay>(b"avoc_get_delay\0") }.ok().map(|f| *f);
    let mut last = String::new();
    loop {
        let mut line = String::from("avoc:");
        let mut show = |label: &str, rc: c_int, value: i64| {
            if rc == 0 {
                line.push_str(&format!(" {label} {value},"));
            } else {
                line.push_str(&format!(" {label} rc {rc},"));
            }
        };
        for (label, get) in &get1 {
            if let Some(get) = get {
                let mut value: c_int = -1;
                let rc = unsafe { get(&mut value) };
                show(label, rc, value as i64);
            }
        }
        for (label, get) in &get3 {
            if let Some(get) = get {
                let mut value: c_int = -1;
                let rc = unsafe { get(0, &mut value, 0) };
                show(label, rc, value as i64);
            }
        }
        if let Some(delay) = delay {
            let mut value: u32 = 0;
            let rc = unsafe { delay(&mut value, 0) };
            show("av delay ms", rc, value as i64);
        }
        if line != last {
            eprintln!("{}", line.trim_end_matches(','));
            last = line;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}
