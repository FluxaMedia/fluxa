use super::*;
use crate::theme::motion::Ease;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Anim {
    pub(super) opacity: f32,
    width: Option<f32>,
    pub(super) height: Option<f32>,
    pub(super) height_vh: Option<f32>,
    min_width: Option<f32>,
    max_width: Option<f32>,
    padding: f32,
    padding_box: Option<[f32; 4]>,
    gap: f32,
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
            padding: style.padding,
            padding_box: style.padding_box,
            gap: style.gap,
        }
    }

    fn mix(self, to: Self, t: f32) -> Self {
        let blend = |a: f32, b: f32| a + (b - a) * t;
        let both = |a: Option<f32>, b: Option<f32>| a.zip(b).map(|(a, b)| blend(a, b)).or(b);
        Self {
            opacity: blend(self.opacity, to.opacity),
            width: both(self.width, to.width),
            height: both(self.height, to.height),
            height_vh: both(self.height_vh, to.height_vh),
            min_width: both(self.min_width, to.min_width),
            max_width: both(self.max_width, to.max_width),
            padding: blend(self.padding, to.padding),
            padding_box: self
                .padding_box
                .zip(to.padding_box)
                .map(|(a, b)| std::array::from_fn(|side| blend(a[side], b[side])))
                .or(to.padding_box),
            gap: blend(self.gap, to.gap),
        }
    }

    fn put(self, style: &mut Style) {
        style.opacity = self.opacity;
        style.width = self.width;
        style.height = self.height;
        style.height_vh = self.height_vh;
        style.min_width = self.min_width;
        style.max_width = self.max_width;
        style.padding = self.padding;
        style.padding_box = self.padding_box;
        style.gap = self.gap;
    }
}

#[derive(Clone, Copy)]
pub(super) struct Tween {
    pub(super) from: Anim,
    pub(super) start: web_time::Instant,
    pub(super) secs: f32,
    pub(super) ease: Ease,
}

impl Tween {
    pub(super) fn show(&self, target: Anim, style: &mut Style) -> bool {
        let t = (self.start.elapsed().as_secs_f32() / self.secs).clamp(0.0, 1.0);
        self.from.mix(target, self.ease.at(t)).put(style);
        t >= 1.0
    }
}

pub(super) fn step(widgets: &mut [Widget]) -> (bool, bool) {
    let mut active = false;
    let mut moved = false;
    for widget in widgets {
        let (running, mut changed) = step(&mut widget.children);
        active |= running;
        if let Some(tween) = widget.tween {
            let was = Anim::of(&widget.style);
            let done = tween.show(widget.target, &mut widget.style);
            let opacity = widget.style.opacity;
            changed |= done || Anim { opacity, ..was } != Anim::of(&widget.style);
            if done {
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
