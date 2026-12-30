use crate::Rect;

const MAX_RECTS: usize = 8;
const MERGE_WASTE: f32 = 256.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Damage {
    full: bool,
    rects: Vec<Rect>,
}

impl Damage {
    pub fn everything() -> Self {
        Self {
            full: true,
            rects: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.full && self.rects.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.full
    }

    pub fn add(&mut self, rect: Rect) {
        if self.full || rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let rect = snap(rect);
        if self.rects.iter().any(|known| holds(*known, rect)) {
            return;
        }
        self.absorb(rect);
        while self.rects.len() > MAX_RECTS {
            let (first, second) = cheapest_pair(&self.rects);
            let b = self.rects.swap_remove(second);
            let a = self.rects.swap_remove(first);
            self.absorb(union(a, b));
        }
    }

    fn absorb(&mut self, mut merged: Rect) {
        let mut index = 0;
        while index < self.rects.len() {
            let other = self.rects[index];
            if overlaps(other, merged) || waste(other, merged) <= MERGE_WASTE {
                merged = union(self.rects.swap_remove(index), merged);
                index = 0;
            } else {
                index += 1;
            }
        }
        self.rects.push(merged);
    }

    pub fn add_all(&mut self) {
        self.full = true;
        self.rects.clear();
    }

    pub fn settle(&mut self, size: [u32; 2]) {
        let screen = u64::from(size[0]) * u64::from(size[1]);
        if !self.full && area(&self.scissors(size)) * 4 >= screen * 3 {
            self.add_all();
        }
    }

    pub fn scissors(&self, size: [u32; 2]) -> Vec<[u32; 4]> {
        if self.full {
            return vec![[0, 0, size[0], size[1]]];
        }
        let mut out = Vec::new();
        for rect in &self.rects {
            let x0 = rect.x.floor().clamp(0.0, size[0] as f32) as u32;
            let y0 = rect.y.floor().clamp(0.0, size[1] as f32) as u32;
            let x1 = rect.right().ceil().clamp(0.0, size[0] as f32) as u32;
            let y1 = rect.bottom().ceil().clamp(0.0, size[1] as f32) as u32;
            if x1 > x0 && y1 > y0 {
                out.push([x0, y0, x1 - x0, y1 - y0]);
            }
        }
        out
    }
}

pub fn area(scissors: &[[u32; 4]]) -> u64 {
    scissors.iter().map(|s| s[2] as u64 * s[3] as u64).sum()
}

fn snap(rect: Rect) -> Rect {
    let x = rect.x.floor();
    let y = rect.y.floor();
    Rect::new(x, y, rect.right().ceil() - x, rect.bottom().ceil() - y)
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

fn holds(outer: Rect, inner: Rect) -> bool {
    outer.x <= inner.x
        && outer.y <= inner.y
        && outer.right() >= inner.right()
        && outer.bottom() >= inner.bottom()
}

fn waste(a: Rect, b: Rect) -> f32 {
    let both = union(a, b);
    both.w * both.h - a.w * a.h - b.w * b.h
}

fn cheapest_pair(rects: &[Rect]) -> (usize, usize) {
    let mut best = (0, 1);
    let mut least = f32::INFINITY;
    for first in 0..rects.len() {
        for second in first + 1..rects.len() {
            let cost = waste(rects[first], rects[second]);
            if cost < least {
                least = cost;
                best = (first, second);
            }
        }
    }
    best
}

fn union(a: Rect, b: Rect) -> Rect {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    Rect::new(
        x,
        y,
        a.right().max(b.right()) - x,
        a.bottom().max(b.bottom()) - y,
    )
}

pub(crate) fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = a.right().min(b.right());
    let bottom = a.bottom().min(b.bottom());
    (right > x && bottom > y).then(|| Rect::new(x, y, right - x, bottom - y))
}

pub(crate) fn merge(a: Option<Rect>, b: Rect) -> Rect {
    a.map_or(b, |a| union(a, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_rects_merge_into_one() {
        let mut damage = Damage::default();
        damage.add(Rect::new(0.0, 0.0, 10.0, 10.0));
        damage.add(Rect::new(5.0, 5.0, 10.0, 10.0));
        assert_eq!(damage.scissors([100, 100]), vec![[0, 0, 15, 15]]);
    }

    #[test]
    fn distant_rects_stay_separate() {
        let mut damage = Damage::default();
        damage.add(Rect::new(0.0, 0.0, 10.0, 10.0));
        damage.add(Rect::new(50.0, 50.0, 10.0, 10.0));
        assert_eq!(damage.scissors([100, 100]).len(), 2);
    }

    #[test]
    fn scissors_round_outward_and_clamp() {
        let mut damage = Damage::default();
        damage.add(Rect::new(-5.0, 9.5, 20.0, 10.2));
        assert_eq!(damage.scissors([12, 100]), vec![[0, 9, 12, 11]]);
    }

    #[test]
    fn mostly_dirty_screen_is_redrawn_in_one_pass() {
        let mut damage = Damage::default();
        for i in 0..4 {
            damage.add(Rect::new(i as f32 * 25.0, 0.0, 15.0, 100.0));
        }
        damage.settle([100, 100]);
        assert!(!damage.is_full());
        for i in 0..4 {
            damage.add(Rect::new(i as f32 * 25.0, 0.0, 20.0, 100.0));
        }
        damage.settle([100, 100]);
        assert!(damage.is_full());
    }

    #[test]
    fn overflow_merges_only_the_closest_pair() {
        let mut damage = Damage::default();
        for i in 0..8 {
            damage.add(Rect::new(i as f32 * 100.0, 0.0, 5.0, 5.0));
        }
        damage.add(Rect::new(0.0, 60.0, 5.0, 5.0));
        let scissors = damage.scissors([1000, 100]);
        assert_eq!(scissors.len(), 8);
        assert_eq!(area(&scissors), 7 * 25 + 5 * 65);
    }
}
