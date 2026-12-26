use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Anim {
    pub(super) opacity: f32,
    pub(super) width: Option<f32>,
    pub(super) height: Option<f32>,
    pub(super) height_vh: Option<f32>,
    pub(super) min_width: Option<f32>,
    pub(super) max_width: Option<f32>,
}

impl Anim {
    pub(super) fn of(style: &Style) -> Self {
        Self {
            opacity: style.opacity,
            width: style.width,
            height: style.height,
            height_vh: style.height_vh,
            min_width: style.min_width,
            max_width: style.max_width,
        }
    }

    pub(super) fn mix(self, to: Self, t: f32) -> Self {
        let blend = |a: f32, b: f32| a + (b - a) * t;
        Self {
            opacity: blend(self.opacity, to.opacity),
            width: self.width.zip(to.width).map(|(a, b)| blend(a, b)).or(to.width),
            height: self.height.zip(to.height).map(|(a, b)| blend(a, b)).or(to.height),
            height_vh: self
                .height_vh
                .zip(to.height_vh)
                .map(|(a, b)| blend(a, b))
                .or(to.height_vh),
            min_width: self
                .min_width
                .zip(to.min_width)
                .map(|(a, b)| blend(a, b))
                .or(to.min_width),
            max_width: self
                .max_width
                .zip(to.max_width)
                .map(|(a, b)| blend(a, b))
                .or(to.max_width),
        }
    }
}

pub(super) struct Tween {
    pub(super) from: Anim,
    pub(super) start: web_time::Instant,
    pub(super) secs: f32,
}

pub(super) fn step(widgets: &mut [Widget]) -> (bool, bool) {
    let mut active = false;
    let mut moved = false;
    for widget in widgets {
        let (running, mut changed) = step(&mut widget.children);
        active |= running;
        if let Some(tween) = widget.tween.as_ref() {
            let t = (tween.start.elapsed().as_secs_f32() / tween.secs).clamp(0.0, 1.0);
            let shown = tween.from.mix(widget.target, t * t * (3.0 - 2.0 * t));
            changed |= t >= 1.0
                || shown.width != widget.style.width
                || shown.height != widget.style.height
                || shown.height_vh != widget.style.height_vh
                || shown.min_width != widget.style.min_width
                || shown.max_width != widget.style.max_width;
            widget.style.opacity = shown.opacity;
            widget.style.width = shown.width;
            widget.style.height = shown.height;
            widget.style.height_vh = shown.height_vh;
            widget.style.min_width = shown.min_width;
            widget.style.max_width = shown.max_width;
            if t >= 1.0 {
                widget.tween = None;
            } else {
                active = true;
            }
        }
        if changed {
            widget.spec.take();
        }
        moved |= changed;
    }
    (active, moved)
}
