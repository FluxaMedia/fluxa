//! The screen's refreshes: measures how many of them each video picture gets,
//! and can hand every picture over at a safe point of its refresh.
//!
//! A 24 fps video on a 60 Hz screen shows its pictures for 3, 2, 3, 2, ...
//! refreshes. The frame loop runs on a timer, so where a handover falls within
//! a refresh is chance, fixed when playback starts. Close to the edge, a few
//! ms of jitter turn 3-2 into 4-1 or 2-2: uneven motion with no picture
//! dropped and no frame slow.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use web_time::Instant;

/// The latest refresh of the screen.
#[derive(Clone, Copy, Debug)]
pub struct Refresh {
    pub last: Instant,
    pub count: u64,
    pub period: Duration,
}

static READER: OnceLock<fn() -> Option<Refresh>> = OnceLock::new();

/// "Picture timing: Follow the screen refresh".
pub(crate) static FOLLOW: AtomicBool = AtomicBool::new(false);

/// The platform's way to read the latest refresh, where it has one.
pub fn set_reader(reader: fn() -> Option<Refresh>) {
    let _ = READER.set(reader);
}

fn read() -> Option<Refresh> {
    READER.get().and_then(|reader| reader())
}

/// How long before they are due pictures go out: subtitles over the TV's own
/// video as with the usual Picture timing, ...
const LEAD_ON_TV_PLANE: f64 = 0.005;
/// ... and pictures mpv draws whole (Hi10P), shown at once otherwise (58 to
/// 84 ms early on an S95C), at the late end of that, so they keep their timing
/// against the sound within about a refresh.
const LEAD_DRAWN_WHOLE: f64 = 0.055;
/// How far into its refresh a held picture is handed over.
const INTO_REFRESH: f64 = 0.003;
/// Never hold a picture longer than this.
const LONGEST_HOLD: Duration = Duration::from_millis(24);

fn seconds_between(from: Instant, to: Instant) -> f64 {
    if to >= from {
        (to - from).as_secs_f64()
    } else {
        -(from - to).as_secs_f64()
    }
}

/// Whether pictures `refreshes` apart are 2.5 refreshes a frame (24 fps at
/// 60 Hz), possibly with some dropped between them.
fn is_three_two(refreshes: f64) -> bool {
    let frames = refreshes / 2.5;
    (1.0..=8.0).contains(&frames.round()) && (frames - frames.round()).abs() < 0.06
}

/// Assigns pictures to refreshes. For 24 fps, the due times fall on two points
/// of the refresh, half a refresh apart; `bias` moves both as far from the
/// edges as they go and then stays, so the pattern cannot flip.
#[derive(Default)]
struct Pacer {
    bias: f64,
    settled: bool,
}

impl Pacer {
    /// The refresh for a picture `at` refreshes after a known one.
    fn place(&mut self, at: f64, three_two: bool) -> f64 {
        if !three_two {
            *self = Self::default();
            return at.floor();
        }
        let room = (at + self.bias).rem_euclid(0.5);
        if !self.settled || (room - 0.25).abs() > 0.2 {
            self.bias = 0.25 - at.rem_euclid(0.5);
            self.settled = true;
        }
        (at + self.bias).floor()
    }
}

static PACER: Mutex<(Pacer, Option<Instant>)> = Mutex::new((
    Pacer {
        bias: 0.0,
        settled: false,
    },
    None,
));

/// Waits until the safe point of the refresh this picture belongs to.
pub(crate) fn hold(due: Instant, on_tv_plane: bool) {
    if !FOLLOW.load(Ordering::Relaxed) {
        return;
    }
    let Some(refresh) = read() else {
        return;
    };
    let period = refresh.period.as_secs_f64();
    let mut state = PACER.lock().unwrap_or_else(PoisonError::into_inner);
    let three_two = state
        .1
        .is_some_and(|before| is_three_two(seconds_between(before, due) / period));
    state.1 = Some(due);
    let lead = if on_tv_plane {
        LEAD_ON_TV_PLANE
    } else {
        LEAD_DRAWN_WHOLE
    };
    let at = (seconds_between(refresh.last, due) - lead) / period;
    let slot = state.0.place(at, three_two);
    drop(state);
    let wait = slot * period + INTO_REFRESH - seconds_between(refresh.last, Instant::now());
    if wait > 0.0 {
        std::thread::sleep(Duration::from_secs_f64(wait).min(LONGEST_HOLD));
    }
}

/// What ten seconds of pictures looked like on the screen.
#[derive(Default, Debug, PartialEq)]
struct Cadence {
    pictures: usize,
    /// Two refreshes twice in a row, or three: motion slips by one refresh.
    repeated: usize,
    /// A whole refresh or more too long or too short.
    uneven: usize,
}

impl Cadence {
    /// `steps`: refreshes each picture got, and refreshes it should have got.
    fn of(steps: &[(u64, f64)]) -> Self {
        let mut cadence = Self {
            pictures: steps.len(),
            ..Self::default()
        };
        for (index, (got, ideal)) in steps.iter().enumerate() {
            if (*got as f64 - ideal).abs() >= 1.0 {
                cadence.uneven += 1;
            } else if index > 0 && is_three_two(*ideal) && steps[index - 1].0 == *got {
                cadence.repeated += 1;
            }
        }
        cadence
    }
}

#[derive(Default)]
struct Log {
    before: Option<(u64, Instant)>,
    steps: Vec<(u64, f64)>,
    phases: Vec<f64>,
    since: Option<Instant>,
}

/// Notes that a new picture, due at `due`, was just handed to the display.
pub(crate) fn note_picture(due: Instant) {
    static LOG: Mutex<Option<Log>> = Mutex::new(None);
    let Some(refresh) = read() else {
        return;
    };
    let now = Instant::now();
    let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    let log = log.get_or_insert_with(Log::default);
    let period = refresh.period.as_secs_f64();
    if let Some((count, before)) = log.before {
        let ideal = seconds_between(before, due) / period;
        // Starts, seeks and pauses are not part of steady playback.
        if (0.5..=20.0).contains(&ideal) && refresh.count >= count {
            log.steps.push((refresh.count - count, ideal));
            log.phases
                .push(seconds_between(refresh.last, now).max(0.0) * 1000.0);
        }
    }
    log.before = Some((refresh.count, due));
    let since = *log.since.get_or_insert(now);
    if (now - since).as_secs() < 10 {
        return;
    }
    log.since = Some(now);
    if !log.steps.is_empty() {
        let cadence = Cadence::of(&log.steps);
        log.phases.sort_by(f64::total_cmp);
        let at = |tenths: usize| log.phases[(log.phases.len() - 1) * tenths / 10];
        eprintln!(
            "cadence 10s: {} pictures, {} uneven, {} repeated | handed over {:.1}/{:.1}/{:.1} ms (p10/p50/p90) into a {:.2} ms refresh | follow {}",
            cadence.pictures,
            cadence.uneven,
            cadence.repeated,
            at(1),
            at(5),
            at(9),
            period * 1000.0,
            if FOLLOW.load(Ordering::Relaxed) { "on" } else { "off" },
        );
    }
    log.steps.clear();
    log.phases.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Refreshes between 24 fps pictures starting at `phase`, each due time
    /// off by up to `jitter` refreshes.
    fn slots(phase: f64, jitter: f64) -> Vec<u64> {
        let mut pacer = Pacer::default();
        let placed: Vec<f64> = (0..200)
            .map(|n| {
                let noise = if n % 3 == 0 { jitter } else { -jitter };
                pacer.place(100.0 + phase + n as f64 * 2.5 + noise, true)
            })
            .collect();
        placed.windows(2).map(|w| (w[1] - w[0]) as u64).collect()
    }

    #[test]
    fn every_phase_keeps_three_two() {
        for tenth in 0..20 {
            let steps = slots(tenth as f64 / 20.0, 0.08);
            assert!(
                steps.windows(2).all(|w| w[0] + w[1] == 5 && w[0] != w[1]),
                "phase {tenth}: {steps:?}"
            );
        }
    }

    #[test]
    fn other_frame_rates_are_left_alone() {
        let mut pacer = Pacer::default();
        assert_eq!(pacer.place(7.9, false), 7.0);
        assert_eq!(pacer.bias, 0.0);
        assert!(is_three_two(2.5) && is_three_two(5.0));
        assert!(!is_three_two(2.0) && !is_three_two(2.4));
    }

    #[test]
    fn uneven_and_repeated_pictures_are_counted() {
        let steady = [(3, 2.5), (2, 2.5), (3, 2.5), (2, 2.5)];
        assert_eq!(
            Cadence::of(&steady),
            Cadence {
                pictures: 4,
                repeated: 0,
                uneven: 0
            }
        );
        let rough = [(3, 2.5), (3, 2.5), (1, 2.5), (4, 2.5), (2, 2.5)];
        assert_eq!(
            Cadence::of(&rough),
            Cadence {
                pictures: 5,
                repeated: 1,
                uneven: 2
            }
        );
    }
}
