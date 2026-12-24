use super::*;
use fluxa_skin::LazyList;
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Axis {
    X,
    Y,
}

#[derive(Clone, PartialEq)]
pub(super) enum Scroller {
    Screen,
    Pane(String),
    Strip(String),
}

#[derive(Default)]
pub(super) struct Track {
    pub axis: Option<Axis>,
    pub scroller: Option<Scroller>,
    pub scroller_id: Option<usize>,
    pub count: usize,
    pub per_line: usize,
    pub gap: f32,
    pub sizes: super::layout::IdMap<f32>,
    pub spans: Vec<Range<usize>>,
    pub lead: Option<usize>,
    pub origin: f32,
    pub items: Vec<(usize, Vec<usize>)>,
    pub strips: usize,
    pub source: String,
    pub parent: Option<(String, usize)>,
    pub estimate: Option<f32>,
    pub hidden: bool,
    pub unfinished: bool,
}

pub(super) fn guess(axis: Axis, per_line: usize, extent: f32) -> f32 {
    match axis {
        Axis::X => extent / 6.0,
        Axis::Y if per_line > 1 => extent / 2.0,
        Axis::Y => extent / 2.5,
    }
}

impl Track {
    pub fn lines(&self) -> usize {
        self.count.div_ceil(self.per_line.max(1))
    }

    pub fn average(&self, fallback: f32) -> f32 {
        if self.sizes.is_empty() {
            return self.estimate.unwrap_or(fallback);
        }
        self.sizes.values().sum::<f32>() / self.sizes.len() as f32
    }

    pub fn length(&self, lines: Range<usize>, fallback: f32) -> f32 {
        let average = self.average(fallback);
        let count = lines.len();
        if count == 0 {
            return 0.0;
        }
        lines
            .map(|line| self.sizes.get(&line).copied().unwrap_or(average))
            .sum::<f32>()
            + self.gap * (count - 1) as f32
    }

    fn visible(&self, from: f32, to: f32, fallback: f32) -> Range<usize> {
        let average = self.average(fallback);
        let lines = self.lines();
        let mut at = 0.0;
        let mut first = lines;
        for line in 0..lines {
            let size = self.sizes.get(&line).copied().unwrap_or(average);
            if first == lines && at + size > from {
                first = line;
            }
            if at >= to {
                return first.min(line)..line;
            }
            at += size + self.gap;
        }
        first.min(lines.saturating_sub(1))..lines
    }

    pub fn keeping(&self, needed: Vec<Range<usize>>, ahead: &[Range<usize>]) -> Vec<Range<usize>> {
        let mut ranges = needed;
        for span in &self.spans {
            for reach in ahead {
                let kept = span.start.max(reach.start)..span.end.min(reach.end);
                if !kept.is_empty() {
                    ranges.push(kept);
                }
            }
        }
        merge(ranges)
    }

    pub fn grow(
        &self,
        urgent: Vec<Range<usize>>,
        wanted: Vec<Range<usize>>,
        ahead: &[Range<usize>],
        budget: &mut usize,
    ) -> (Vec<Range<usize>>, bool) {
        if !self.holds(&urgent) {
            *budget = 0;
        }
        let near = urgent.first().map_or(0, |range| range.start);
        let spans = self.keeping(urgent, ahead);
        let mut missing: Vec<usize> = wanted
            .into_iter()
            .flatten()
            .filter(|line| !spans.iter().any(|span| span.contains(line)))
            .collect();
        missing.sort_by_key(|line| line.abs_diff(near));
        let taken = missing.len().min(*budget);
        *budget -= taken;
        let short = taken < missing.len();
        let grown = spans
            .into_iter()
            .chain(missing.into_iter().take(taken).map(|line| line..line + 1))
            .collect();
        (merge(grown), short)
    }

    pub fn demand(
        &self,
        offset: f32,
        extent: f32,
        over: f32,
        margin: usize,
        pins: &[usize],
    ) -> Vec<Range<usize>> {
        let lines = self.lines();
        if lines == 0 {
            return Vec::new();
        }
        let fallback = guess(self.axis.unwrap_or(Axis::Y), self.per_line, extent);
        let from = offset - self.origin;
        let seen = self.visible(from - over, from + extent + over, fallback);
        let mut ranges = vec![seen.start.saturating_sub(margin)..(seen.end + margin).min(lines)];
        ranges.extend(
            pins.iter()
                .filter(|line| **line < lines)
                .map(|line| line.saturating_sub(1)..(line + 2).min(lines)),
        );
        merge(ranges)
    }

    pub fn holds(&self, wanted: &[Range<usize>]) -> bool {
        wanted.iter().all(|range| {
            range.is_empty()
                || self
                    .spans
                    .iter()
                    .any(|span| span.start <= range.start && span.end >= range.end)
        })
    }

    pub fn overscan(&self, extent: f32) -> f32 {
        match self.axis {
            Some(Axis::X) => extent * 0.35,
            _ => extent * 0.5,
        }
    }
}

fn merge(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

pub(super) fn spacer(key: String, axis: Axis, length: f32, strips: usize) -> Resolved {
    let mut node = Resolved::far(key);
    let props = Arc::make_mut(&mut node.props);
    props.insert("spacer".to_owned(), Value::Bool(true));
    if strips > 0 {
        props.insert("strips".to_owned(), Value::from(strips));
    }
    match axis {
        Axis::X => node.width = Some(length.max(0.0)),
        Axis::Y => node.height = Some(length.max(0.0)),
    }
    node
}

pub(super) fn source(handle: &LazyList) -> String {
    handle.source().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(count: usize, per_line: usize, size: f32) -> Track {
        let mut track = Track {
            axis: Some(Axis::Y),
            count,
            per_line,
            gap: 10.0,
            ..Track::default()
        };
        track.sizes.insert(0, size);
        track
    }

    #[test]
    fn a_far_pin_adds_its_own_segment_instead_of_mounting_the_gap() {
        let track = track(100, 1, 90.0);
        assert_eq!(track.demand(0.0, 300.0, 0.0, 1, &[50]), vec![0..4, 49..52]);
    }

    #[test]
    fn lines_out_of_sight_mount_one_at_a_time() {
        let mut track = track(100, 1, 90.0);
        let mount = |track: &mut Track| {
            let (spans, short) = track.grow(vec![0..3], vec![0..5], &[0..6], &mut 1);
            track.spans = spans.clone();
            (spans, short)
        };
        assert_eq!(mount(&mut track), (vec![0..3], true));
        assert_eq!(mount(&mut track), (vec![0..4], true));
        assert_eq!(mount(&mut track), (vec![0..5], false));
    }

    #[test]
    fn grid_demand_counts_lines_and_stops_at_the_last() {
        let track = track(20, 6, 90.0);
        assert_eq!(track.demand(5000.0, 300.0, 0.0, 1, &[]), vec![2..4]);
    }
}
