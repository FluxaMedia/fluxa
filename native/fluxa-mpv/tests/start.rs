//! Resuming, replacing and closing a file, against a real libmpv:
//! cargo test -p fluxa-mpv --test start -- --ignored
#![cfg(target_os = "linux")]

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use fluxa_mpv::{MpvClientHandle, MpvRenderState};

const SPARE: &[(&str, &str)] = &[("vid", "no"), ("ao", "null")];

fn wav(seconds: u32) -> Vec<u8> {
    let (rate, bytes) = (8000u32, 16000 * seconds);
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + bytes).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(bytes.to_le_bytes());
    wav.resize(wav.len() + bytes as usize, 0);
    wav
}

fn file(name: &str, content: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("fluxa-{}-{name}", std::process::id()));
    std::fs::write(&path, content).unwrap();
    path
}

fn player(more: &[(&str, &str)]) -> (MpvClientHandle, MpvRenderState) {
    MpvClientHandle::new_embedded(&[SPARE, more].concat()).unwrap()
}

fn wait_for(mpv: &mut MpvClientHandle, what: &str, done: impl Fn(&MpvClientHandle) -> bool) {
    let began = Instant::now();
    while !done(mpv) {
        let now = (position(mpv), mpv.cached_static_status().pause);
        assert!(began.elapsed() < Duration::from_secs(5), "never: {what}; {now:?}");
        mpv.poll_events();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn position(mpv: &MpvClientHandle) -> Option<f64> {
    mpv.fast_position_status().time_pos?.parse().ok()
}

fn plays(mpv: &MpvClientHandle) -> bool {
    mpv.cached_static_status().pause.as_deref() == Some("no")
        && position(mpv).is_some_and(|at| at > 0.1)
}

#[test]
#[ignore = "needs libmpv"]
fn resumes_where_it_was_told_to() {
    let sound = file("resume.wav", &wav(300));
    let (mut mpv, _render) = player(&[]);
    mpv.load(sound.to_str().unwrap(), Some(100)).unwrap();
    wait_for(&mut mpv, "playing at 100 s", |mpv| {
        plays(mpv) && position(mpv).is_some_and(|at| at >= 100.0)
    });
}

/// A source that cannot jump: a pipe.
#[test]
#[ignore = "needs libmpv"]
fn plays_from_the_start_when_it_cannot_resume() {
    for cache in ["no", "yes"] {
        let pipe = std::env::temp_dir().join(format!("fluxa-{}-{cache}.pipe", std::process::id()));
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let writer = pipe.clone();
        std::thread::spawn(move || {
            let mut pipe = std::fs::OpenOptions::new().write(true).open(writer).unwrap();
            let _ = pipe.write_all(&wav(600));
        });
        let (mut mpv, _render) = player(&[("cache", cache), ("demuxer-max-bytes", "1MiB")]);
        mpv.load(pipe.to_str().unwrap(), Some(500)).unwrap();
        wait_for(&mut mpv, cache, plays);
    }
}

/// What a refused audio format does: the same file again, at the same place, while
/// the restart of the first one is still unread.
#[test]
#[ignore = "needs libmpv"]
fn a_replaced_file_does_not_use_up_the_resume_point() {
    let (first, second) = (file("first.wav", &wav(300)), file("second.wav", &wav(300)));
    let (mut mpv, _render) = player(&[]);
    mpv.load(first.to_str().unwrap(), None).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    mpv.load(second.to_str().unwrap(), Some(100)).unwrap();
    wait_for(&mut mpv, "the second file, playing", |mpv| {
        plays(mpv) && mpv.cached_static_status().path.as_deref() == second.to_str()
    });
    assert!(position(&mpv).unwrap() >= 100.0, "{:?}", position(&mpv));
}

/// Closing right after opening, while mpv's core stands still (it opens a pipe
/// nobody reads yet): the file must not be opened any more.
#[test]
#[ignore = "needs libmpv"]
fn stop_comes_after_the_file_it_stops() {
    let pipe = std::env::temp_dir().join(format!("fluxa-{}-stop.pipe", std::process::id()));
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let (first, second) = (file("a.wav", &wav(30)), file("b.wav", &wav(30)));
    let (mut mpv, _render) = player(&[("ao", "pcm"), ("ao-pcm-file", pipe.to_str().unwrap())]);
    mpv.load(first.to_str().unwrap(), None).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    mpv.load(second.to_str().unwrap(), None).unwrap();
    mpv.command_args(&["stop"]).unwrap();
    std::thread::spawn(move || std::io::copy(&mut std::fs::File::open(pipe).unwrap(), &mut std::io::sink()));
    std::thread::sleep(Duration::from_millis(500));
    let began = Instant::now();
    while began.elapsed() < Duration::from_millis(500) {
        mpv.poll_events();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(mpv.query_property("idle-active").as_deref(), Some("yes"));
}

#[test]
#[ignore = "needs libmpv"]
fn a_refused_track_does_not_stay_chosen() {
    let words = b"1\n00:00:00,000 --> 00:01:00,000\nhello\n";
    let (sound, one, two) = (file("t.wav", &wav(300)), file("1.srt", words), file("2.srt", words));
    let (mut mpv, _render) = player(&[]);
    mpv.load(sound.to_str().unwrap(), None).unwrap();
    wait_for(&mut mpv, "playing", plays);
    for sub in [&one, &two] {
        mpv.command_args(&["sub-add", sub.to_str().unwrap(), "auto"]).unwrap();
    }
    wait_for(&mut mpv, "two tracks", |mpv| mpv.track_options("sub").len() == 2);
    let chosen = |mpv: &MpvClientHandle| -> Vec<String> {
        let tracks = mpv.track_options("sub").into_iter();
        tracks.filter(|track| track.selected).map(|track| track.id).collect()
    };
    let settle = |mpv: &mut MpvClientHandle| {
        for _ in 0..60 {
            mpv.poll_events();
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    mpv.select_track("sid", "1").unwrap();
    mpv.select_track("secondary-sid", "2").unwrap();
    assert_eq!(chosen(&mpv), ["1", "2"], "at once");
    settle(&mut mpv);
    assert_eq!(chosen(&mpv), ["1", "2"]);
    // In use as the second subtitles already: mpv refuses it.
    mpv.select_track("sid", "2").unwrap();
    assert_eq!(chosen(&mpv), ["2"], "at once");
    settle(&mut mpv);
    let truth: Vec<String> = ["sid", "secondary-sid"]
        .iter()
        .filter_map(|name| mpv.query_property(name).filter(|id| id != "no" && id != "auto"))
        .collect();
    let mut shown = chosen(&mpv);
    shown.sort();
    println!("mpv plays {truth:?}, shown {shown:?}");
    assert_ne!(shown, ["2"], "the refused choice stayed");
}
