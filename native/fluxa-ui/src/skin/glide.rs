#[derive(Clone, Copy, Default)]
pub(super) struct Track {
    to: f32,
    delta: f32,
    start: f64,
    seconds: f64,
}

impl Track {
    pub(super) fn offset(&self) -> f32 {
        -self.to
    }

    fn pending(&self, now: f64) -> Option<f32> {
        let progress = (now - self.start) / self.seconds;
        (self.seconds > 0.0 && progress < 1.0)
            .then(|| self.delta * (1.0 - crate::theme::motion::cubic_out(progress.max(0.0) as f32)))
    }
}

pub struct Motion {
    pub(super) groups: Vec<(usize, [Track; 2])>,
}

impl Motion {
    pub fn at(&self, now: f64) -> (Vec<(usize, [f32; 2])>, bool) {
        let mut moving = false;
        let offsets = self
            .groups
            .iter()
            .map(|(group, tracks)| {
                let offset = tracks.map(|track| {
                    let pending = track.pending(now);
                    moving |= pending.is_some();
                    pending.unwrap_or(0.0) + track.offset()
                });
                (*group, offset)
            })
            .collect();
        (offsets, moving)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Glide {
    from: f32,
    to: f32,
    start: f64,
    shown: f32,
}

impl Glide {
    pub(super) fn at(to: f32) -> Self {
        Self {
            from: to,
            to,
            start: 0.0,
            shown: to,
        }
    }

    pub(super) fn pending(&self) -> f32 {
        self.to - self.shown
    }

    pub(super) fn shown(&self) -> f32 {
        self.shown
    }

    pub(super) fn track(&self, seconds: f64) -> Track {
        Track {
            to: self.to,
            delta: self.to - self.from,
            start: self.start,
            seconds: if self.shown == self.to { 0.0 } else { seconds },
        }
    }

    pub(super) fn follow(&mut self, to: f32, now: f64, seconds: f64) -> f32 {
        if to != self.to {
            self.from = self.shown;
            self.to = to;
            self.start = now;
        }
        let progress = if seconds > 0.0 {
            ((now - self.start) / seconds).clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
        self.shown = if progress < 1.0 {
            self.from + (to - self.from) * crate::theme::motion::cubic_out(progress)
        } else {
            to
        };
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_press_mid_glide_continues_from_where_it_is() {
        let mut glide = Glide::at(0.0);
        glide.follow(100.0, 1.0, 1.0);
        let midway = glide.follow(100.0, 1.5, 1.0);
        assert!(midway > 0.0 && midway < 100.0);
        assert_eq!(glide.follow(200.0, 1.5, 1.0), midway);
        assert_eq!(glide.follow(200.0, 3.0, 1.0), 200.0);
    }
}
