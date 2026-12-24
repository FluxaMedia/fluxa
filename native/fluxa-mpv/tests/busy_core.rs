//! What the UI may do while mpv's core stands still, as it does for 0.1-0.4 s
//! whenever the TV's player is opened or closed. Here the core opens a pipe
//! nobody reads yet, which holds it just as firmly.
//!
//! Needs a libmpv: cargo test -p fluxa-mpv --test busy_core -- --ignored
#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use fluxa_mpv::MpvClientHandle;

static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Keep;
impl log::Log for Keep {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        LOG.lock().unwrap().push(record.args().to_string());
    }
    fn flush(&self) {}
}

fn silence(path: &Path, seconds: u32) {
    let (rate, bytes) = (8000u32, 8000 * 2 * seconds);
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(b"RIFF").unwrap();
    file.write_all(&(36 + bytes).to_le_bytes()).unwrap();
    file.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x01\0").unwrap();
    file.write_all(&rate.to_le_bytes()).unwrap();
    file.write_all(&(rate * 2).to_le_bytes()).unwrap();
    file.write_all(b"\x02\0\x10\0data").unwrap();
    file.write_all(&bytes.to_le_bytes()).unwrap();
    file.write_all(&vec![0; bytes as usize]).unwrap();
}

fn wait_for(mpv: &mut MpvClientHandle, what: &str, done: impl Fn(&MpvClientHandle) -> bool) {
    let began = Instant::now();
    while !done(mpv) {
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "never: {what}; at {:?}, volume {:?}, mute {:?}, pause {:?}\n{:#?}",
            mpv.fast_position_status().time_pos,
            mpv.cached_static_status().volume,
            mpv.cached_static_status().mute,
            mpv.cached_static_status().pause,
            LOG.lock().unwrap()
        );
        mpv.poll_events();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn quick<R>(what: &str, call: impl FnOnce() -> R) -> R {
    let began = Instant::now();
    let result = call();
    let took = began.elapsed();
    assert!(took < Duration::from_millis(20), "{what} took {took:?}");
    result
}

#[test]
#[ignore = "needs libmpv"]
fn the_ui_never_waits_and_commands_keep_their_order() {
    log::set_logger(&Keep).unwrap();
    log::set_max_level(log::LevelFilter::Info);
    let dir: PathBuf = std::env::temp_dir().join(format!("fluxa-busy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (sound, pipe) = (dir.join("a.wav"), dir.join("pipe"));
    silence(&sound, 600);
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());

    let (mut mpv, _render) = MpvClientHandle::new_embedded(&[
        ("vid", "no"),
        ("ao", "pcm"),
        ("ao-pcm-file", pipe.to_str().unwrap()),
        ("volume", "50"),
    ])
    .unwrap();
    // The start would unpause after the commands below.
    mpv.hold_start(true);
    quick("load", || mpv.load(sound.to_str().unwrap(), None)).unwrap();
    let began = Instant::now();
    while began.elapsed() < Duration::from_millis(700) {
        quick("events", || mpv.poll_events());
        std::thread::sleep(Duration::from_millis(5));
    }

    // Everything the UI does during playback, with the core standing still.
    for args in [
        &["set", "volume", "10"][..],
        &["add", "volume", "5"],
        &["cycle", "mute"],
        &["cycle", "mute"],
        &["cycle", "mute"],
        &["set", "pause", "no"],
        &["seek", "100", "absolute+exact"],
        &["seek", "200.000", "absolute+exact"],
        &["seek", "-10", "relative+exact"],
        &["cycle", "pause"],
        &["set", "no-such-thing", "https://host/secret"],
    ] {
        quick(args[0], || mpv.command_args(args)).unwrap();
    }
    quick("select", || mpv.select_track("sid", "no")).unwrap();
    quick("stats", || mpv.ask_stats());
    quick("status", || mpv.status());
    quick("position", || mpv.fast_position_status());
    quick("static", || mpv.cached_static_status());
    quick("tracks", || mpv.track_options("audio"));
    quick("thumbnails", || mpv.thumbnail_progress());
    quick("events", || mpv.poll_events());

    // The proof that it did stand still: a question that waits.
    let reader = pipe.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        let mut pipe = std::fs::File::open(reader).unwrap();
        let mut buffer = vec![0; 1 << 16];
        while pipe.read(&mut buffer).is_ok_and(|read| read > 0) {}
    });
    let began = Instant::now();
    mpv.query_property("volume");
    let waited = began.elapsed();
    assert!(waited > Duration::from_millis(300), "the core was free: {waited:?}");

    let said = |mpv: &MpvClientHandle| {
        let (now, fixed) = (mpv.fast_position_status(), mpv.cached_static_status());
        let number = |text: Option<String>| text.and_then(|text| text.parse::<f64>().ok());
        (number(now.time_pos), number(fixed.volume), fixed.mute, fixed.pause)
    };
    wait_for(&mut mpv, "190 s, volume 15, muted, paused", |mpv| {
        let (at, volume, mute, pause) = said(mpv);
        at.is_some_and(|at| (at - 190.0).abs() < 0.5)
            && volume == Some(15.0)
            && mute.as_deref() == Some("yes")
            && pause.as_deref() == Some("yes")
    });
    wait_for(&mut mpv, "the audio track", |mpv| {
        mpv.track_options("audio").iter().any(|track| track.selected)
    });
    wait_for(&mut mpv, "the failed command in the log", |_| {
        let log = LOG.lock().unwrap();
        log.iter().any(|line| line.contains("mpv command failed: set no-such-thing"))
    });
    assert!(!LOG.lock().unwrap().iter().any(|line| line.contains("secret")));

    // A file that cannot be opened still ends with an error.
    mpv.load("/no/such/file.mkv", None).unwrap();
    let began = Instant::now();
    let error = loop {
        let ended = mpv.poll_events().into_iter().find_map(|event| match event {
            fluxa_mpv::PlayerEvent::EndFile { error, .. } => error,
            _ => None,
        });
        if let Some(error) = ended {
            break error;
        }
        assert!(began.elapsed() < Duration::from_secs(5), "no error reported");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(!error.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
