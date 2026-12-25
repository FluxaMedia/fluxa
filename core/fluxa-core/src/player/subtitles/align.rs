use super::subtitle_sync::Interval;
use serde::Serialize;

const MAX_OFFSET: f64 = 180.0;
const BIN: f64 = 0.1;
const COVERAGE_GAP: f64 = 90.0;
const COVERAGE_PAD: f64 = 10.0;
const CHUNK: usize = 40;
const MAX_CANDIDATES: usize = 48;
const SWITCH_PENALTY: f64 = 6.0;
const MIN_SEGMENT: usize = 8;
const FULL_COVERAGE: f64 = 0.8;
const MIN_CONFIDENCE: f64 = 0.35;
const COLLISION: f64 = 1.0;
const REGION_SHARE: f64 = 0.6;

const FRAMERATE_SCALES: [f64; 9] = [
    1.0,
    25.0 / 23.976,
    23.976 / 25.0,
    24.0 / 23.976,
    23.976 / 24.0,
    25.0 / 24.0,
    24.0 / 25.0,
    30.0 / 29.97,
    29.97 / 30.0,
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub(crate) struct Segment {
    pub(crate) from: f64,
    pub(crate) delay: f64,
}

pub(crate) struct Alignment {
    pub(crate) delay_seconds: f64,
    pub(crate) scale: f64,
    pub(crate) confidence: f64,
    pub(crate) matched: usize,
    pub(crate) segments: Vec<Segment>,
}

struct Reference {
    spans: Vec<Interval>,
    onsets: Vec<f64>,
    coverage: Vec<Interval>,
}

impl Reference {
    fn new(mut intervals: Vec<Interval>) -> Self {
        intervals.sort_by(|a, b| a.start.total_cmp(&b.start));
        let onsets = intervals.iter().map(|item| item.start).collect();
        let spans = merge(&intervals, 0.0);
        let coverage = merge(&intervals, COVERAGE_GAP)
            .into_iter()
            .map(|region| Interval {
                start: region.start - COVERAGE_PAD,
                end: region.end + COVERAGE_PAD,
            })
            .collect();
        Self {
            spans,
            onsets,
            coverage,
        }
    }

    fn agrees_everywhere(&self, cues: &[Interval], delay: f64, floor: f64) -> bool {
        self.coverage.iter().all(|region| {
            let scores = cues
                .iter()
                .filter(|cue| (region.start..=region.end).contains(&(cue.start + delay)))
                .filter_map(|cue| self.score(*cue, delay))
                .collect::<Vec<_>>();
            scores.len() < MIN_SEGMENT || scores.iter().sum::<f64>() / scores.len() as f64 >= floor
        })
    }

    fn covers(&self, time: f64) -> bool {
        let index = self.coverage.partition_point(|region| region.end < time);
        self.coverage
            .get(index)
            .is_some_and(|region| region.start <= time)
    }

    fn nearest_onset(&self, time: f64) -> Option<f64> {
        let index = self.onsets.partition_point(|onset| *onset < time);
        [index.checked_sub(1), Some(index)]
            .into_iter()
            .flatten()
            .filter_map(|i| self.onsets.get(i).copied())
            .min_by(|a, b| (a - time).abs().total_cmp(&(b - time).abs()))
    }

    fn score(&self, cue: Interval, delay: f64) -> Option<f64> {
        let (start, end) = (cue.start + delay, cue.end + delay);
        if !self.covers(start) {
            return None;
        }
        let first = self.spans.partition_point(|span| span.end <= start);
        let overlap = self
            .spans
            .iter()
            .skip(first)
            .take_while(|span| span.start < end)
            .map(|span| (end.min(span.end) - start.max(span.start)).max(0.0))
            .sum::<f64>();
        let onset = self
            .nearest_onset(start)
            .map_or(0.0, |onset| (-(onset - start).abs() / 0.4).exp());
        Some(overlap / (end - start) * 0.6 + onset * 0.4)
    }
}

fn merge(sorted: &[Interval], gap: f64) -> Vec<Interval> {
    let mut merged: Vec<Interval> = Vec::new();
    for item in sorted {
        match merged.last_mut() {
            Some(last) if item.start - last.end <= gap => last.end = last.end.max(item.end),
            _ => merged.push(*item),
        }
    }
    merged
}

fn peaks(cues: &[Interval], reference: &Reference, count: usize) -> Vec<f64> {
    let bins = (MAX_OFFSET / BIN) as i64;
    let mut histogram = vec![0.0_f64; (bins * 2 + 1) as usize];
    for cue in cues {
        let first = reference
            .onsets
            .partition_point(|onset| *onset < cue.start - MAX_OFFSET);
        for onset in reference
            .onsets
            .iter()
            .skip(first)
            .take_while(|onset| **onset <= cue.start + MAX_OFFSET)
        {
            let center = ((onset - cue.start) / BIN).round() as i64 + bins;
            for spread in -3_i64..=3 {
                if let Some(slot) = usize::try_from(center + spread)
                    .ok()
                    .and_then(|index| histogram.get_mut(index))
                {
                    *slot += 1.0 - spread.abs() as f64 / 4.0;
                }
            }
        }
    }
    let mut ranked = histogram
        .iter()
        .enumerate()
        .filter(|(_, votes)| **votes >= 2.0)
        .collect::<Vec<_>>();
    ranked.sort_by(|a, b| b.1.total_cmp(a.1));
    let mut found: Vec<f64> = Vec::new();
    for (index, _) in ranked {
        let offset = (index as i64 - bins) as f64 * BIN;
        if found.iter().all(|other| (other - offset).abs() >= 1.0) {
            found.push(offset);
            if found.len() == count {
                break;
            }
        }
    }
    found
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied()
}

fn refine(cues: &[Interval], reference: &Reference, delay: f64) -> f64 {
    let residuals = cues
        .iter()
        .filter_map(|cue| {
            let target = cue.start + delay;
            let residual = reference.nearest_onset(target)? - target;
            (residual.abs() <= 0.5).then_some(residual)
        })
        .collect();
    delay + median(residuals).unwrap_or(0.0)
}

fn candidates(cues: &[Interval], reference: &Reference) -> Vec<f64> {
    let mut found = peaks(cues, reference, 12);
    for start in (0..cues.len()).step_by(CHUNK / 2) {
        let chunk = cues.iter().skip(start).take(CHUNK).copied();
        for offset in peaks(&chunk.collect::<Vec<_>>(), reference, 2) {
            if found.len() < MAX_CANDIDATES
                && found.iter().all(|other| (other - offset).abs() >= 0.5)
            {
                found.push(offset);
            }
        }
    }
    found
        .into_iter()
        .map(|offset| refine(cues, reference, offset))
        .collect()
}

fn chance(cues: &[Interval], reference: &Reference, around: f64) -> f64 {
    let scores = [-97.3, -41.7, -13.9, 17.3, 53.1, 89.7]
        .iter()
        .flat_map(|shift| {
            cues.iter()
                .filter_map(move |cue| reference.score(*cue, around + shift))
        })
        .collect::<Vec<_>>();
    scores.iter().sum::<f64>() / scores.len().max(1) as f64
}

fn path(cues: &[Interval], reference: &Reference, delays: &[f64], baseline: f64) -> Vec<usize> {
    let mut totals = vec![0.0_f64; delays.len()];
    let mut back = Vec::with_capacity(cues.len());
    for cue in cues {
        let (best, best_total) = totals
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map_or((0, 0.0), |(index, total)| (index, *total));
        let mut from = Vec::with_capacity(delays.len());
        for (state, (total, delay)) in totals.iter_mut().zip(delays).enumerate() {
            if *total < best_total - SWITCH_PENALTY {
                *total = best_total - SWITCH_PENALTY;
                from.push(best);
            } else {
                from.push(state);
            }
            *total += reference
                .score(*cue, *delay)
                .map_or(0.0, |score| score - baseline);
        }
        back.push(from);
    }
    let mut state = totals
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map_or(0, |(index, _)| index);
    let mut chosen = vec![0; cues.len()];
    for (slot, from) in chosen.iter_mut().zip(&back).rev() {
        *slot = state;
        state = from.get(state).copied().unwrap_or(state);
    }
    chosen
}

struct Run {
    first: usize,
    len: usize,
    delay: f64,
}

fn runs(cues: &[Interval], reference: &Reference, delays: &[f64], chosen: &[usize]) -> Vec<Run> {
    let mut found: Vec<Run> = Vec::new();
    for (index, state) in chosen.iter().enumerate() {
        let Some(delay) = delays.get(*state).copied() else {
            continue;
        };
        match found.last_mut() {
            Some(run) if (run.delay - delay).abs() < 0.4 => run.len += 1,
            _ => found.push(Run {
                first: index,
                len: 1,
                delay,
            }),
        }
    }
    let mut merged: Vec<Run> = Vec::new();
    for run in found {
        match merged.last_mut() {
            Some(last) if run.len < MIN_SEGMENT || (last.delay - run.delay).abs() < 0.4 => {
                last.len += run.len;
            }
            Some(last) if last.len < MIN_SEGMENT => {
                last.len += run.len;
                last.delay = run.delay;
            }
            _ => merged.push(run),
        }
    }
    let mut index = 1;
    while let (Some(prev), Some(next)) = (merged.get(index - 1), merged.get(index)) {
        let collides = cues
            .get(next.first)
            .map(|cue| cue.start + next.delay + COLLISION)
            .is_some_and(|first| {
                cues.iter()
                    .skip(prev.first)
                    .take(prev.len)
                    .filter(|cue| cue.start + prev.delay > first)
                    .count()
                    >= MIN_SEGMENT / 2
            });
        if !collides {
            index += 1;
            continue;
        }
        let (len, delay) = (next.len, next.delay);
        if let Some(prev) = merged.get_mut(index - 1) {
            if len > prev.len {
                prev.delay = delay;
            }
            prev.len += len;
        }
        merged.remove(index);
        index = 1;
    }
    for run in &mut merged {
        let members = cues.iter().skip(run.first).take(run.len).copied();
        run.delay = refine(&members.collect::<Vec<_>>(), reference, run.delay);
    }
    merged
}

struct Fit {
    alignment: Alignment,
    gain: f64,
}

fn fit(cues: &[Interval], reference: &Reference, scale: f64) -> Option<Fit> {
    let scaled = cues
        .iter()
        .map(|cue| Interval {
            start: cue.start * scale,
            end: cue.end * scale,
        })
        .collect::<Vec<_>>();
    let delays = candidates(&scaled, reference);
    let strongest = *delays.first()?;
    let baseline = chance(&scaled, reference, strongest);
    let covered = scaled
        .iter()
        .filter(|cue| reference.covers(cue.start + strongest))
        .count();
    let full = covered as f64 >= scaled.len() as f64 * FULL_COVERAGE;
    let found = if full {
        let chosen = path(&scaled, reference, &delays, baseline);
        runs(&scaled, reference, &delays, &chosen)
    } else {
        let total = |delay: f64| {
            scaled
                .iter()
                .filter_map(|cue| reference.score(*cue, delay))
                .map(|score| score - baseline)
                .sum::<f64>()
        };
        let delay = delays
            .iter()
            .copied()
            .max_by(|a, b| total(*a).total_cmp(&total(*b)))?;
        vec![Run {
            first: 0,
            len: scaled.len(),
            delay,
        }]
    };
    let mut scores = Vec::new();
    for run in &found {
        scores.extend(
            scaled
                .iter()
                .skip(run.first)
                .take(run.len)
                .filter_map(|cue| reference.score(*cue, run.delay)),
        );
    }
    let matched = scores.iter().filter(|score| **score >= 0.5).count();
    if scores.len() < 5 || matched < 3 {
        return None;
    }
    let mean = scores.iter().sum::<f64>() / scores.len() as f64;
    let floor = baseline + (mean - baseline) * REGION_SHARE;
    if !full
        && !found
            .first()
            .is_some_and(|run| reference.agrees_everywhere(&scaled, run.delay, floor))
    {
        return None;
    }
    let cuts = found.len().saturating_sub(1) as f64;
    let gain = (mean - baseline) * scores.len() as f64 - cuts * SWITCH_PENALTY;
    let segments = found
        .iter()
        .map(|run| Segment {
            from: cues.get(run.first).map_or(0.0, |cue| cue.start),
            delay: (run.delay * 10.0).round() / 10.0,
        })
        .collect::<Vec<_>>();
    let delay_seconds = segments.first()?.delay;
    Some(Fit {
        alignment: Alignment {
            delay_seconds,
            scale,
            confidence: ((mean - baseline) / (1.0 - baseline).max(0.001)).clamp(0.0, 1.0),
            matched,
            segments,
        },
        gain,
    })
}

pub(crate) fn align(cues: Vec<Interval>, reference: Vec<Interval>) -> Option<Alignment> {
    let valid =
        |item: &Interval| item.start.is_finite() && item.end.is_finite() && item.end > item.start;
    let mut cues = cues.into_iter().filter(valid).collect::<Vec<_>>();
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    let reference = reference.into_iter().filter(valid).collect::<Vec<_>>();
    if cues.len() < 5 || reference.len() < 5 {
        return None;
    }
    let reference = Reference::new(reference);
    let mut best: Option<Fit> = None;
    for scale in FRAMERATE_SCALES {
        let Some(found) = fit(&cues, &reference, scale) else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|best| found.gain > best.gain * 1.03)
        {
            best = Some(found);
        }
    }
    best.map(|best| best.alignment)
        .filter(|alignment| alignment.confidence >= MIN_CONFIDENCE)
}
