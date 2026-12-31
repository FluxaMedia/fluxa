//! What the TV's own code says on stderr goes into the app's session log (fluxa-crash),
//! next to the lines of the app and mpv. Playback says a lot that only helps once something
//! went wrong, so those lines wait in a ring of 1 MB. They are written after trouble, with
//! what follows it, or when somebody opens the log page. The load of the TV is measured
//! only after trouble as well.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// The ring with its two positions in front.
const RING_BYTES: usize = HEAD + (1 << 20);
const HEAD: usize = 16;
/// How long everything is written, and the load measured, after trouble.
const AFTER: Duration = Duration::from_secs(60);
const SLOW_FRAME_MS: u32 = 100;

static MEASURE: AtomicBool = AtomicBool::new(false);
/// Where the app keeps its files.
pub static DATA: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
static ALWAYS: AtomicBool = AtomicBool::new(false);
static KEEPER: Mutex<Option<Keeper>> = Mutex::new(None);

/// Whether the load of the TV is worth measuring now.
pub fn measure() -> bool {
    MEASURE.load(Relaxed) || ALWAYS.load(Relaxed)
}

/// "/cmd/details?on=1": measure and write all the time, for tests.
#[cfg_attr(not(feature = "tv-tests"), allow(dead_code))]
pub fn details(on: bool) {
    ALWAYS.store(on, Relaxed);
}

fn with(work: impl FnOnce(&mut Keeper) -> String) {
    let Ok(mut keeper) = KEEPER.lock() else {
        return;
    };
    // Written under the lock, so lines keep their order.
    for line in work(keeper.get_or_insert_with(Keeper::new)).lines() {
        fluxa_host::session_log::write(line.to_owned());
    }
}

/// A line of the TV's own code.
pub fn ours(text: &str) {
    let line = fluxa_host::session_log::stamped(text);
    with(|keeper| keeper.take(text, Some(line), Instant::now()));
}

/// A line of the app or mpv: it is in the session log already.
pub fn app(text: &str) {
    with(|keeper| keeper.take(text, None, Instant::now()));
}

/// The app could not start, perhaps before the session log was opened.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn failed(error: &str) {
    ours(&format!("fluxa: {error}"));
    if let Some(data) = DATA.get().filter(|_| !fluxa_host::session_log::is_open()) {
        fluxa_host::session_log::open(data);
    }
    fluxa_host::flush_log(Duration::from_millis(500));
}

/// For the log page: what waits goes into the file first.
#[unsafe(no_mangle)]
pub extern "C" fn fluxa_log_show() {
    with(|keeper| keeper.ring.take());
    fluxa_host::flush_log(Duration::from_millis(500));
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Kind {
    Trouble,
    Written,
    Routine,
}

/// The number before `word`, as in "3 late".
fn count_before(text: &str, word: &str) -> u64 {
    text.find(word)
        .and_then(|at| text[..at].rsplit(' ').next()?.parse().ok())
        .unwrap_or(0)
}

fn slow_frame_ms(text: &str) -> Option<u32> {
    let (_, rest) = text.strip_prefix("Slow ")?.split_once("): ")?;
    rest.split_once("ms")?.0.parse().ok()
}

fn kind(text: &str) -> Kind {
    if let Some(ms) = slow_frame_ms(text) {
        return if ms >= SLOW_FRAME_MS { Kind::Written } else { Kind::Routine };
    }
    if text.contains("subtitle stats: ") {
        let lost = count_before(text, " late,") + count_before(text, " LOST");
        return if lost > 0 { Kind::Trouble } else { Kind::Routine };
    }
    const TROUBLE: [&str; 7] = [
        "rhythm broken",
        "panicked at",
        "stands still for",
        "fluxa: frozen",
        "refused this audio",
        "a picture was left out",
        "EndFile error",
    ];
    if TROUBLE.iter().any(|word| text.contains(word)) {
        return Kind::Trouble;
    }
    const WRITTEN: [&str; 13] = [
        "[error]",
        "[fatal]",
        "[warn]",
        "fluxa: ",
        "stall: ",
        "start playback",
        "loading player",
        "player closed",
        "languages wanted",
        "network command",
        "phone page",
        "WHO",
        "Slow ",
    ];
    if WRITTEN.iter().any(|word| text.contains(word)) {
        return Kind::Written;
    }
    Kind::Routine
}

/// One line for a whole video instead of one for each slow frame.
#[derive(Default)]
struct Counts {
    uneven: u64,
    late: u64,
    slow: u64,
    worst_ms: u32,
}

impl Counts {
    fn see(&mut self, text: &str) {
        if text.contains("rhythm broken") {
            self.uneven += 1;
        } else if text.contains("subtitle stats: ") {
            self.late += count_before(text, " late,") + count_before(text, " LOST");
        } else if let Some(ms) = slow_frame_ms(text) {
            self.slow += 1;
            self.worst_ms = self.worst_ms.max(ms);
        }
    }

    fn line(&self) -> String {
        format!(
            "video: {} uneven pictures, {} late subtitles, {} slow frames of the window, worst {} ms",
            self.uneven, self.late, self.slow, self.worst_ms
        )
    }
}

/// Text in a circle. In front: how much was ever put in, and from where it is not
/// written to the log yet.
struct Ring(Box<[u8]>);

impl Ring {
    fn at(&self, place: usize) -> u64 {
        u64::from_le_bytes(self.0[place..place + 8].try_into().unwrap())
    }

    fn set(&mut self, place: usize, value: u64) {
        self.0[place..place + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn put(&mut self, line: &[u8]) {
        let room = self.0.len() - HEAD;
        let (line, end) = (&line[..line.len().min(room)], self.at(0));
        let at = (end % room as u64) as usize;
        let first = line.len().min(room - at);
        self.0[HEAD + at..][..first].copy_from_slice(&line[..first]);
        self.0[HEAD..][..line.len() - first].copy_from_slice(&line[first..]);
        self.set(0, end + line.len() as u64);
    }

    /// Everything that waits, without a line whose start was overwritten.
    fn read(&self) -> Vec<u8> {
        let room = (self.0.len() - HEAD) as u64;
        let (end, from) = (self.at(0), self.at(8));
        let start = from.max(end.saturating_sub(room));
        let text: Vec<u8> = (start..end).map(|at| self.0[HEAD + (at % room) as usize]).collect();
        if start == from {
            return text;
        }
        let line = text.iter().position(|byte| *byte == b'\n').map_or(text.len(), |at| at + 1);
        text[line..].to_vec()
    }

    fn take(&mut self) -> String {
        let text = self.read();
        self.set(8, self.at(0));
        String::from_utf8_lossy(&text).into_owned()
    }
}

/// Lines in, and what is to be written now out.
struct Keeper {
    counts: Counts,
    ring: Ring,
    trouble: Option<Instant>,
}

impl Keeper {
    fn new() -> Self {
        let ring = Ring(vec![0; RING_BYTES].into_boxed_slice());
        Self { counts: Counts::default(), ring, trouble: None }
    }

    /// `line`: as it is to be written, none if it is written already.
    fn take(&mut self, text: &str, line: Option<String>, now: Instant) -> String {
        if text.contains("loading player") {
            self.counts = Counts::default();
        }
        self.counts.see(text);
        let kind = kind(text);
        if kind == Kind::Trouble {
            self.trouble = Some(now);
        }
        let lately = self.trouble.is_some_and(|at| now.duration_since(at) < AFTER);
        MEASURE.store(lately, Relaxed);
        let mut out = String::new();
        if lately || ALWAYS.load(Relaxed) {
            out = self.ring.take();
        }
        if let Some(line) = line.map(|line| line + "\n") {
            if kind == Kind::Written || lately || ALWAYS.load(Relaxed) {
                out.push_str(&line);
            } else {
                self.ring.put(line.as_bytes());
            }
        }
        if text.contains("player closed") {
            let sum = std::mem::take(&mut self.counts).line();
            out.push_str(&fluxa_host::session_log::stamped(&sum));
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn give(keeper: &mut Keeper, text: &str, now: Instant) -> String {
        keeper.take(text, Some(format!("[1.0] {text}")), now)
    }

    #[test]
    fn routine_lines_wait_for_trouble() {
        let (mut keeper, now) = (Keeper::new(), Instant::now());
        assert_eq!(give(&mut keeper, "status: state PLAYING", now), "");
        assert_eq!(give(&mut keeper, "subtitle stats: 37 on time, 0 late, 0 held, 0 LOST", now), "");
        assert_eq!(give(&mut keeper, "Slow frame on home (woke by ui): 24ms screens=15ms", now), "");
        assert!(give(&mut keeper, "loading player url host=x", now).contains("loading"));
        let all = give(&mut keeper, "video path: rhythm broken: on screen 5", now);
        assert_eq!(all.lines().count(), 4);
        assert!(all.starts_with("[1.0] status"));
        assert_eq!(keeper.trouble, Some(now));
        assert!(!give(&mut keeper, "status: state PLAYING", now + Duration::from_secs(59)).is_empty());
        assert_eq!(give(&mut keeper, "status: state PLAYING", now + Duration::from_secs(61)), "");
    }

    #[test]
    fn a_line_of_the_app_is_not_written_twice_but_can_be_trouble() {
        let (mut keeper, now) = (Keeper::new(), Instant::now());
        assert_eq!(give(&mut keeper, "status: state PLAYING", now), "");
        assert_eq!(keeper.take("[ffmpeg] [error]: gone", None, now), "");
        let late = keeper.take("subtitle stats: 30 on time, 2 late, 0 held, 0 LOST", None, now);
        assert_eq!(late, "[1.0] status: state PLAYING\n");
    }

    #[test]
    fn a_closed_video_is_summed_up_in_one_line() {
        let (mut keeper, now) = (Keeper::new(), Instant::now());
        keeper.take("loading player url host=x", None, now);
        for ms in [24, 45, 28] {
            keeper.take(&format!("Slow frame on home (woke by ui): {ms}ms x"), None, now);
        }
        give(&mut keeper, "video path: rhythm broken: on screen 5", now);
        keeper.take("subtitle stats: 30 on time, 2 late, 0 held, 0 LOST", None, now);
        let closed = keeper.take("player closed at 5.3s of 1447.0s", None, now);
        assert!(closed.ends_with(
            "video: 1 uneven pictures, 2 late subtitles, 3 slow frames of the window, worst 45 ms\n"
        ));
    }

    #[test]
    fn tells_trouble_from_routine() {
        assert_eq!(kind("subtitle stats: 30 on time, 2 late, 0 held, 0 LOST"), Kind::Trouble);
        assert_eq!(kind("subtitle stats: 30 on time, 0 late, 0 held, 1 LOST"), Kind::Trouble);
        assert_eq!(kind("Slow frame on home (woke by ui): 240ms x"), Kind::Written);
        assert_eq!(kind("[ffmpeg] [error]: http: gone"), Kind::Written);
    }

    #[test]
    fn memory_has_a_limit() {
        let (mut keeper, now) = (Keeper::new(), Instant::now());
        for at in 0..60_000 {
            give(&mut keeper, &format!("status: state PLAYING {at}"), now);
        }
        let shown = keeper.ring.take();
        assert!(shown.ends_with("PLAYING 59999\n") && shown.starts_with("[1.0] "));
        assert!((RING_BYTES - 200..RING_BYTES).contains(&shown.len()));
        assert_eq!(keeper.ring.take(), "");
    }
}
