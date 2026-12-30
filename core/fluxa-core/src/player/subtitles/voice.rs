use super::subtitle_sync::Interval;

const MAX_STEPS: i32 = 1800;
const STEP: f64 = 0.1;
const ONSET: f64 = 0.3;
const RIVAL_DELAY: f64 = 3.0;
const RIVAL_SCALE: f64 = 0.02;
const MIN_MARGIN: f64 = 1.0;
const MIN_PEAK: f64 = 4.0;
const IN_SYNC_WITHIN: f64 = 0.5;
const SECTION_SHARE: f64 = 0.5;

const SCALES: [f64; 7] = [
    1.0,
    25.0 / 23.976,
    23.976 / 25.0,
    24.0 / 23.976,
    23.976 / 24.0,
    25.0 / 24.0,
    24.0 / 25.0,
];

pub(crate) struct Window {
    pub(crate) start: f64,
    pub(crate) frame_seconds: f64,
    pub(crate) probabilities: Vec<f64>,
}

pub(crate) struct Voice {
    windows: Vec<(f64, f64, Vec<f64>)>,
}

#[derive(Clone, Copy)]
pub(crate) struct Lock {
    pub(crate) delay: f64,
    pub(crate) scale: f64,
    pub(crate) margin: f64,
}

impl Voice {
    pub(crate) fn new(windows: &[Window]) -> Option<Self> {
        let valid = |window: &&Window| {
            window.start.is_finite()
                && window.frame_seconds.is_finite()
                && window.frame_seconds > 0.0
                && !window.probabilities.is_empty()
        };
        let frames = windows.iter().filter(valid).flat_map(|w| &w.probabilities);
        let (total, count) =
            frames.fold((0.0, 0_usize), |(total, count), p| (total + p, count + 1));
        if count == 0 {
            return None;
        }
        let mean = total / count as f64;
        let windows = windows
            .iter()
            .filter(valid)
            .map(|window| {
                let mut prefix = Vec::with_capacity(window.probabilities.len() + 1);
                let mut sum = 0.0;
                prefix.push(sum);
                for probability in &window.probabilities {
                    sum += probability - mean;
                    prefix.push(sum);
                }
                (window.start, window.frame_seconds, prefix)
            })
            .collect();
        Some(Self { windows })
    }

    fn sum(&self, from: f64, to: f64) -> f64 {
        self.windows
            .iter()
            .map(|window| Self::within(window, from, to))
            .sum()
    }

    fn within((start, frame, prefix): &(f64, f64, Vec<f64>), from: f64, to: f64) -> f64 {
        let at = |time: f64| {
            let index = ((time - start) / frame).max(0.0) as usize;
            prefix.get(index).or(prefix.last()).copied().unwrap_or(0.0)
        };
        at(to) - at(from)
    }

    fn worsens_a_section(&self, cues: &[Interval], scale: f64, delay: f64) -> bool {
        self.windows.iter().any(|window| {
            let score = |scale: f64, delay: f64| {
                cues.iter()
                    .map(|cue| {
                        Self::within(window, cue.start * scale + delay, cue.end * scale + delay)
                    })
                    .sum::<f64>()
            };
            let untouched = score(1.0, 0.0);
            untouched > 0.0 && score(scale, delay) < untouched * SECTION_SHARE
        })
    }

    fn score(&self, cues: &[Interval], scale: f64, delay: f64) -> f64 {
        cues.iter()
            .map(|cue| {
                let (start, end) = (cue.start * scale + delay, cue.end * scale + delay);
                self.sum(start, end) + self.sum(start, start + ONSET)
                    - self.sum(start - ONSET, start)
            })
            .sum()
    }

    pub(crate) fn lock(&self, cues: &[Interval]) -> Option<Lock> {
        if cues.len() < 5 {
            return None;
        }
        let all = SCALES
            .iter()
            .flat_map(|&scale| {
                (-MAX_STEPS..=MAX_STEPS).map(move |step| (scale, f64::from(step) * STEP))
            })
            .map(|(scale, delay)| (self.score(cues, scale, delay), scale, delay))
            .collect::<Vec<_>>();
        let count = all.len() as f64;
        let mean = all.iter().map(|item| item.0).sum::<f64>() / count;
        let deviation =
            (all.iter().map(|item| (item.0 - mean).powi(2)).sum::<f64>() / count).sqrt();
        let (score, scale, delay) = all.iter().copied().max_by(|a, b| a.0.total_cmp(&b.0))?;
        let rival = all
            .iter()
            .filter(|item| {
                (item.2 - delay).abs() > RIVAL_DELAY || (item.1 - scale).abs() > RIVAL_SCALE
            })
            .map(|item| item.0)
            .fold(f64::MIN, f64::max);
        let margin = (score - rival) / deviation;
        if (score - mean) / deviation < MIN_PEAK || margin < MIN_MARGIN {
            return None;
        }
        let in_sync = scale == 1.0 && delay.abs() < IN_SYNC_WITHIN;
        if !in_sync && self.worsens_a_section(cues, scale, delay) {
            return None;
        }
        Some(Lock {
            delay: if in_sync {
                0.0
            } else {
                (delay * 10.0).round() / 10.0
            },
            scale,
            margin,
        })
    }
}
