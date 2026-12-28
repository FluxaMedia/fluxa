use std::ops::Range;

const WINDOW: usize = 16;
const MAX_AVERAGE_BITS: u32 = 8;
const MAX_THEME_BITS: f64 = 5.0;
const JOIN_SECONDS: f64 = 2.0;
const THEME_SECONDS: Range<f64> = 40.0..150.0;

pub struct ThemePrint {
    pub start: f64,
    pub item_seconds: f64,
    pub items: Vec<u32>,
}

struct Run {
    current: Range<usize>,
    previous: usize,
    bits: f64,
}

fn overlap(current: &[u32], previous: &[u32], shift: isize) -> (usize, usize, usize) {
    let from = shift.max(0) as usize;
    let other = (-shift).max(0) as usize;
    let length = current
        .len()
        .saturating_sub(from)
        .min(previous.len().saturating_sub(other));
    (from, other, length)
}

fn distances(current: &[u32], previous: &[u32], into: &mut Vec<u32>) {
    into.clear();
    into.extend(current.iter().zip(previous).map(|(a, b)| match (a, b) {
        (0, _) | (_, 0) => 16,
        (a, b) => (a ^ b).count_ones(),
    }));
}

fn alike(bits: &[u32], join: usize) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    let mut sum: u32 = bits.iter().take(WINDOW / 2).sum();
    for index in 0..bits.len() {
        sum += bits.get(index + WINDOW / 2).copied().unwrap_or(16);
        sum -= index
            .checked_sub(WINDOW / 2)
            .and_then(|gone| bits.get(gone))
            .copied()
            .unwrap_or(0);
        if index < WINDOW / 2 || sum > MAX_AVERAGE_BITS * WINDOW as u32 {
            continue;
        }
        match found.last_mut() {
            Some(last) if index - last.end <= join => last.end = index + 1,
            _ => found.push(index..index + 1),
        }
    }
    found
}

fn longest(current: &ThemePrint, previous: &ThemePrint) -> Option<Run> {
    let items = |seconds: f64| (seconds / current.item_seconds) as usize;
    let shortest = items(THEME_SECONDS.start);
    let (a, b) = (&current.items, &previous.items);
    let mut bits = Vec::new();
    let mut best: Option<Run> = None;
    for shift in -(b.len() as isize)..a.len() as isize {
        let (from, other, length) = overlap(a, b, shift);
        if length < shortest {
            continue;
        }
        distances(a.get(from..)?, b.get(other..)?, &mut bits);
        for run in alike(&bits, items(JOIN_SECONDS)) {
            let beaten = best.as_ref().is_some_and(|b| b.current.len() >= run.len());
            if run.len() < shortest || beaten {
                continue;
            }
            let total: u32 = bits.get(run.clone())?.iter().sum();
            best = Some(Run {
                current: run.start + from..run.end + from,
                previous: run.start + other,
                bits: f64::from(total) / run.len() as f64,
            });
        }
    }
    best
}

pub fn shared_theme(current: &ThemePrint, previous: &ThemePrint) -> Option<Range<f64>> {
    if current.item_seconds <= 0.0 {
        return None;
    }
    let run = longest(current, previous)?;
    let cut = |print: &ThemePrint, index: usize| print.start > 0.0 && index <= WINDOW;
    if run.bits > MAX_THEME_BITS
        || cut(current, run.current.start)
        || cut(previous, run.previous)
        || run.current.len() as f64 * current.item_seconds > THEME_SECONDS.end
    {
        return None;
    }
    let at = |index: usize| current.start + index as f64 * current.item_seconds;
    Some(at(run.current.start)..at(run.current.end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(seed: u32, length: usize) -> Vec<u32> {
        let mut state = seed;
        (0..length)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state | 1
            })
            .collect()
    }

    fn episode(seed: u32, before: usize, theme: &[u32], after: usize) -> ThemePrint {
        ThemePrint {
            start: 1000.0,
            item_seconds: 0.125,
            items: [noise(seed, before), theme.to_vec(), noise(seed + 7, after)].concat(),
        }
    }

    #[test]
    fn song_is_found_where_it_starts_in_this_episode() {
        let song = noise(99, 720);
        let current = episode(1, 800, &song, 300);
        let previous = episode(2, 560, &song, 500);
        let theme = shared_theme(&current, &previous).unwrap();
        assert!((theme.start - 1100.0).abs() < 1.5, "{theme:?}");
        assert!((theme.end - 1190.0).abs() < 1.5, "{theme:?}");
    }

    #[test]
    fn silence_and_different_songs_do_not_match() {
        let current = episode(1, 800, &[0; 720], 300);
        let previous = episode(2, 560, &[0; 720], 500);
        assert!(shared_theme(&current, &previous).is_none());
        let other = episode(3, 560, &noise(41, 720), 500);
        assert!(shared_theme(&episode(1, 800, &noise(99, 720), 300), &other).is_none());
    }

    #[test]
    fn song_already_playing_when_the_recording_starts_is_not_trusted() {
        let song = noise(99, 720);
        let previous = episode(2, 560, &song, 500);
        assert!(shared_theme(&episode(1, 0, &song, 900), &previous).is_none());
    }
}
