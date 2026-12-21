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

/// A new video picture on its way to the screen.
#[derive(Clone, Copy)]
pub(crate) struct Picture {
    pub(crate) due: Option<Instant>,
    /// It only carries subtitles over the TV's own video.
    pub(crate) on_tv_plane: bool,
    /// When mpv started drawing it, and was done.
    pub(crate) drawing_at: Instant,
    pub(crate) ready_at: Instant,
    /// When the UI thread took it, and handed over the frame showing it.
    pub(crate) taken_at: Instant,
    pub(crate) framed_at: Instant,
}

/// The new picture in the frame the UI thread is handing over, if it has one.
pub(crate) fn taken_picture() -> Option<Picture> {
    #[cfg(feature = "gl-video")]
    return crate::playback::gl_thread::TAKEN
        .lock()
        .ok()
        .and_then(|mut taken| taken.take())
        .map(|picture| Picture {
            framed_at: Instant::now(),
            ..picture
        });
    #[cfg(not(feature = "gl-video"))]
    None
}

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

/// Whether a frame lasts 2.5 refreshes on average (24 fps at 60 Hz). Single
/// steps vary by a millisecond or two, 25 fps is only 1.7 ms away: always ask
/// with an average.
fn is_three_two(refreshes: f64) -> bool {
    (refreshes - 2.5).abs() < 0.05
}

/// Steps between two pictures next to each other, none lost between them.
const ONE_FRAME: std::ops::RangeInclusive<f64> = 1.5..=3.5;

/// Assigns pictures to refreshes. For 24 fps, the due times fall on two points
/// of the refresh, half a refresh apart; `bias` moves both as far from the
/// edges as they go and then stays, so the pattern cannot flip.
#[derive(Default)]
struct Pacer {
    bias: f64,
    settled: bool,
    /// Refreshes a frame lasts, averaged.
    frame: Option<f64>,
}

impl Pacer {
    /// The refresh for a picture `at` refreshes after a known one and `step`
    /// refreshes after the picture before it.
    fn place(&mut self, at: f64, step: Option<f64>) -> f64 {
        match step {
            Some(step) if ONE_FRAME.contains(&step) => {
                self.frame = Some(self.frame.map_or(step, |frame| frame + (step - frame) / 16.0));
            }
            // A lost picture keeps the pattern.
            Some(step) if (0.0..=20.0).contains(&step) => {}
            // A start or a seek does not.
            _ => *self = Self::default(),
        }
        if !self.frame.is_some_and(is_three_two) {
            self.settled = false;
            self.bias = 0.0;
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
        frame: None,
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
    let step = state
        .1
        .replace(due)
        .map(|before| seconds_between(before, due) / period);
    let lead = if on_tv_plane {
        LEAD_ON_TV_PLANE
    } else {
        LEAD_DRAWN_WHOLE
    };
    let at = (seconds_between(refresh.last, due) - lead) / period;
    let slot = state.0.place(at, step);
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
        let frames: Vec<f64> = steps
            .iter()
            .map(|(_, ideal)| *ideal)
            .filter(|ideal| ONE_FRAME.contains(ideal))
            .collect();
        let three_two = is_three_two(frames.iter().sum::<f64>() / frames.len().max(1) as f64);
        for (index, (got, ideal)) in steps.iter().enumerate() {
            if (*got as f64 - ideal).abs() >= 1.0 {
                cadence.uneven += 1;
            } else if index > 0 && three_two && steps[index - 1].0 == *got {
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

/// Pictures this much later than usual are logged one by one.
const HITCH_MS: f32 = 14.0;

const STEPS: [&str; 6] = [
    "mpv drawing",
    "until the screen thread took it",
    "that thread's frame",
    "in the display queue",
    "getting a buffer",
    "drawing the screen",
];

/// Running averages of how late pictures are and where their time goes.
struct Usual {
    late: f32,
    steps: [f32; STEPS.len()],
    seen: u32,
    before: Option<Instant>,
}

impl Usual {
    /// The log line for a picture that is much later than usual.
    fn note(&mut self, late: f32, steps: [f32; STEPS.len()]) -> Option<String> {
        let settled = self.seen >= 48;
        let extra = late - self.late;
        let hitch = settled && extra > HITCH_MS;
        let line = hitch.then(|| {
            let mut line = format!("hitch: a picture came {extra:.0} ms late |");
            for ((name, now), usual) in STEPS.iter().zip(steps).zip(self.steps) {
                line += &format!(" {name} {now:.0} (usually {usual:.0}),");
            }
            line.pop();
            line + " ms"
        });
        if !hitch {
            let weight = if settled { 1.0 / 32.0 } else { 1.0 / (self.seen + 1) as f32 };
            self.late += extra * weight;
            for (usual, now) in self.steps.iter_mut().zip(steps) {
                *usual += (now - *usual) * weight;
            }
        }
        self.seen += 1;
        line
    }
}

fn note_hitch(picture: &Picture, due: Instant, started: Instant, buffer: Instant, now: Instant) {
    static USUAL: Mutex<Usual> = Mutex::new(Usual {
        late: 0.0,
        steps: [0.0; STEPS.len()],
        seen: 0,
        before: None,
    });
    let ms = |from: Instant, to: Instant| (seconds_between(from, to) * 1000.0) as f32;
    let mut usual = USUAL.lock().unwrap_or_else(PoisonError::into_inner);
    // After a start, a seek or a pause everything is new.
    let before = usual.before.replace(due);
    if !before.is_some_and(|before| (0.0..=0.5).contains(&seconds_between(before, due))) {
        usual.seen = 0;
    }
    let steps = [
        ms(picture.drawing_at, picture.ready_at),
        ms(picture.ready_at, picture.taken_at),
        ms(picture.taken_at, picture.framed_at),
        ms(picture.framed_at, started),
        ms(started, buffer),
        ms(buffer, now),
    ];
    if let Some(line) = usual.note(ms(due, now), steps) {
        eprintln!("{line}");
    }
}

/// Notes that a new picture was just handed to the display; `started` and
/// `buffer` are when the display thread got to it and had a buffer for it.
pub(crate) fn note_picture(picture: &Picture, started: Instant, buffer: Instant) {
    let Some(due) = picture.due else {
        return;
    };
    note_hitch(picture, due, started, buffer, Instant::now());
    note_cadence(due);
}

fn note_cadence(due: Instant) {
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
        let mut before = None;
        let placed: Vec<f64> = (0..200)
            .map(|n| {
                let noise = if n % 3 == 0 { jitter } else { -jitter };
                let at = 100.0 + phase + n as f64 * 2.5 + noise;
                let step = before.replace(at).map(|before| at - before);
                pacer.place(at, step)
            })
            .collect();
        // The first ones only teach it the frame rate.
        placed[24..].windows(2).map(|w| (w[1] - w[0]) as u64).collect()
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
        for frame in [2.0, 2.4] {
            let mut pacer = Pacer::default();
            for n in 0..50 {
                let at = 7.9 + n as f64 * frame;
                assert_eq!(pacer.place(at, (n > 0).then_some(frame)), at.floor());
            }
            assert_eq!(pacer.bias, 0.0);
        }
    }

    #[test]
    fn a_seek_starts_the_pattern_anew_and_a_lost_picture_does_not() {
        let mut pacer = Pacer::default();
        let mut at = 0.1;
        for _ in 0..40 {
            at += 2.5;
            pacer.place(at, Some(2.5));
        }
        let bias = pacer.bias;
        assert!(pacer.settled && bias != 0.0);
        pacer.place(at + 5.0, Some(5.0));
        assert!(pacer.settled && pacer.bias == bias);
        pacer.place(at + 500.0, Some(500.0));
        assert!(!pacer.settled);
    }

    #[test]
    fn a_late_picture_is_logged_with_the_step_that_took_long() {
        let mut usual = Usual {
            late: 0.0,
            steps: [0.0; STEPS.len()],
            seen: 0,
            before: None,
        };
        let steps = [10.0, 3.0, 8.0, 0.0, 1.0, 5.0];
        for n in 0..100 {
            assert_eq!(usual.note(-14.0 + (n % 5) as f32, steps), None);
        }
        let line = usual.note(18.0, [10.0, 33.0, 8.0, 0.0, 1.0, 5.0]).unwrap();
        assert!(line.starts_with("hitch: a picture came 30 ms late"), "{line}");
        assert!(line.contains("until the screen thread took it 33 (usually 3)"), "{line}");
        assert_eq!(usual.note(-12.0, steps), None);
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
