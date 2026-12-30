#[derive(Clone, Copy)]
pub(super) struct Glide {
    from: f32,
    to: f32,
    start: f64,
    shown: f32,
    seconds: f64,
}

impl Glide {
    pub(super) fn at(to: f32) -> Self {
        Self {
            from: to,
            to,
            start: 0.0,
            shown: to,
            seconds: 0.0,
        }
    }

    pub(super) fn follow(&mut self, to: f32, now: f64, seconds: f64) -> f32 {
        if to != self.to {
            self.from = self.shown;
            self.to = to;
            self.start = now;
            self.seconds = seconds;
        }
        let progress = if self.seconds > 0.0 {
            ((now - self.start) / self.seconds).clamp(0.0, 1.0) as f32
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
    fn a_pointer_scroll_cuts_the_glide_but_a_mouse_twitch_does_not() {
        let mut glide = Glide::at(0.0);
        glide.follow(100.0, 1.0, 1.0);
        assert!(glide.follow(100.0, 1.5, 0.0) < 100.0);
        assert_eq!(glide.follow(130.0, 1.6, 0.0), 130.0);
    }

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
