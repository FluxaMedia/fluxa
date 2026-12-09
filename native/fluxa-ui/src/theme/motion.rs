use crate::gfx::{Id, Vec2, emath::TSTransform};

const PAGE_SECONDS: f32 = 0.26;

pub(crate) const HALF_FRAME_RATE: std::time::Duration = std::time::Duration::from_millis(33);

static REDUCED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_reduce_motion(reduced: bool) {
    REDUCED.store(reduced, std::sync::atomic::Ordering::Relaxed);
}

pub fn reduce_motion() -> bool {
    reduced()
}

pub(crate) fn reduced() -> bool {
    REDUCED.load(std::sync::atomic::Ordering::Relaxed)
}

static CURVE: [std::sync::atomic::AtomicU32; 4] = [
    std::sync::atomic::AtomicU32::new(0x3E4C_CCCD),
    std::sync::atomic::AtomicU32::new(0),
    std::sync::atomic::AtomicU32::new(0),
    std::sync::atomic::AtomicU32::new(0x3F80_0000),
];

pub(crate) fn set_curve(points: [f32; 4]) {
    for (cell, value) in CURVE.iter().zip(points) {
        cell.store(value.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }
}

fn curve() -> [f32; 4] {
    std::array::from_fn(|i| f32::from_bits(CURVE[i].load(std::sync::atomic::Ordering::Relaxed)))
}

fn bezier(t: f32) -> f32 {
    let [x1, y1, x2, y2] = curve();
    let at = |a: f32, b: f32, u: f32| {
        3.0 * a * u * (1.0 - u).powi(2) + 3.0 * b * u.powi(2) * (1.0 - u) + u.powi(3)
    };
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..24 {
        let mid = (low + high) * 0.5;
        if at(x1, x2, mid) < t {
            low = mid;
        } else {
            high = mid;
        }
    }
    at(y1, y2, (low + high) * 0.5)
}

static STYLED: [std::sync::atomic::AtomicU32; 3] = [
    std::sync::atomic::AtomicU32::new(0),
    std::sync::atomic::AtomicU32::new(0),
    std::sync::atomic::AtomicU32::new(0),
];

pub(crate) fn set_styled(seconds: [Option<f32>; 3]) {
    for (cell, value) in STYLED.iter().zip(seconds) {
        cell.store(
            value.unwrap_or(0.0).to_bits(),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

fn pace(index: usize) -> f32 {
    let styled = f32::from_bits(STYLED[index].load(std::sync::atomic::Ordering::Relaxed));
    if styled > 0.0 {
        styled
    } else {
        crate::geometry::metrics::motion_seconds(index)
    }
}

pub(crate) fn fast() -> f32 {
    pace(0)
}

pub(crate) fn normal() -> f32 {
    pace(1)
}

pub(crate) fn slow() -> f32 {
    pace(2)
}

#[derive(Clone, Copy)]
pub(crate) enum Ease {
    Linear,
    Out,
    Token,
}

#[derive(Clone, Copy)]
struct Tween {
    from: f32,
    to: f32,
    t: f32,
    frame: u64,
}

impl Tween {
    fn value(&self, ease: Ease) -> f32 {
        let t = match ease {
            Ease::Linear => self.t,
            Ease::Out => crate::gfx::emath::easing::cubic_out(self.t),
            Ease::Token => bezier(self.t),
        };
        self.from + (self.to - self.from) * t
    }
}

pub(crate) fn ease(
    context: &crate::gfx::Context,
    id: Id,
    target: f32,
    seconds: f32,
    ease: Ease,
) -> f32 {
    let frame = context.cumulative_frame_nr();
    if reduced() {
        context.data_mut(|data| data.remove::<Tween>(id));
        return target;
    }
    let stored = context.data(|data| data.get_temp::<Tween>(id));
    let mut tween = stored.unwrap_or(Tween {
        from: target,
        to: target,
        t: 1.0,
        frame,
    });
    if stored.is_some() && tween.to == target && tween.t >= 1.0 {
        return target;
    }
    if tween.to != target {
        tween.from = tween.value(ease);
        tween.to = target;
        tween.t = 0.0;
        tween.frame = frame;
    } else if tween.t < 1.0 && tween.frame != frame {
        let dt = context.input(|input| input.stable_dt()).min(1.0 / 30.0);
        tween.t = (tween.t + dt / seconds.max(0.001)).min(1.0);
        tween.frame = frame;
    }
    if tween.t < 1.0 {
        crate::util::capture::mark_dirty();
        context.request_repaint();
    }
    context.data_mut(|data| data.insert_temp(id, tween));
    tween.value(ease)
}

pub(crate) fn appear(context: &crate::gfx::Context, id: Id, seconds: f32, curve: Ease) -> f32 {
    if context.data(|data| data.get_temp::<Tween>(id)).is_none() {
        let tween = Tween {
            from: 0.0,
            to: 1.0,
            t: 0.0,
            frame: context.cumulative_frame_nr(),
        };
        context.data_mut(|data| data.insert_temp(id, tween));
    }
    ease(context, id, 1.0, seconds, curve)
}

pub(crate) fn arrival(context: &crate::gfx::Context, id: Id, ready: bool) -> f32 {
    arrival_over(context, id, ready, normal(), Ease::Out)
}

pub(crate) fn arrival_over(
    context: &crate::gfx::Context,
    id: Id,
    ready: bool,
    seconds: f32,
    curve: Ease,
) -> f32 {
    let tween = id.with("arrival");
    if !ready {
        context.data_mut(|data| data.insert_temp(id, true));
        reset(context, tween);
        return 0.0;
    }
    if reduced() || context.data(|data| data.get_temp::<bool>(id)).is_none() {
        return 1.0;
    }
    let alpha = appear(context, tween, seconds, curve);
    if alpha >= 1.0 {
        context.data_mut(|data| data.remove::<bool>(id));
    }
    alpha
}

pub(crate) fn reset(context: &crate::gfx::Context, id: Id) {
    context.data_mut(|data| data.remove::<Tween>(id));
}

pub(crate) fn hover(context: &crate::gfx::Context, response: &crate::gfx::Response) -> f32 {
    let target = if response.is_pointer_button_down_on() {
        1.0
    } else if response.hovered() {
        0.6
    } else {
        0.0
    };
    ease(
        context,
        response.id.with("hover"),
        target,
        fast(),
        Ease::Token,
    )
}

pub(crate) fn toggle(context: &crate::gfx::Context, id: Id, on: bool, seconds: f32) -> f32 {
    ease(
        context,
        id,
        if on { 1.0 } else { 0.0 },
        seconds,
        Ease::Linear,
    )
}

pub(crate) fn presence(context: &crate::gfx::Context, id: Id, shown: bool, seconds: f32) -> f32 {
    ease(
        context,
        id,
        if shown { 1.0 } else { 0.0 },
        seconds,
        Ease::Token,
    )
}

pub fn page_transition(context: &crate::gfx::Context, key: u64, keep: &[Id]) -> f32 {
    if reduced() {
        return 1.0;
    }
    let state = Id::new("fluxa-page-transition");
    let dt = context.input(|input| input.stable_dt()).min(1.0 / 30.0);
    let (last, progress) = context
        .data(|data| data.get_temp::<(u64, f32)>(state))
        .unwrap_or((key, 1.0));
    let linear = if last == key {
        (progress + dt / PAGE_SECONDS).min(1.0)
    } else {
        dt / PAGE_SECONDS
    };
    context.data_mut(|data| data.insert_temp(state, (key, linear)));
    if linear >= 1.0 {
        return linear;
    }
    let t = crate::gfx::emath::easing::cubic_out(linear);
    let alpha = t;
    let shift = TSTransform::from_translation(Vec2::new(0.0, (1.0 - t) * 14.0));
    context.fade_and_shift_layers(keep, alpha, shift);
    linear
}

pub(crate) fn press_scale(
    painter: &crate::gfx::Painter,
    rect: crate::gfx::Rect,
    draw: impl FnOnce(),
) {
    let context = painter.ctx();
    let layer = painter.layer_id();
    let start = context.layer_cursor(layer);
    draw();
    let held = context.input(|input| {
        input.pointer().primary_down()
            && input.pointer().press_origin().is_some_and(|origin| {
                rect.contains(origin)
                    && input
                        .pointer()
                        .interact_pos()
                        .is_some_and(|pos| pos.distance(origin) < 12.0)
            })
    });
    let id = Id::new((
        "fluxa-press",
        rect.min.x as i32,
        rect.min.y as i32,
        layer.id,
    ));
    let t = presence(context, id, held, fast());
    if t <= 0.0 {
        return;
    }
    let center = rect.center().to_vec2();
    let scale = TSTransform::from_translation(center)
        * TSTransform::from_scaling(1.0 - 0.045 * t)
        * TSTransform::from_translation(-center);
    context.transform_layer_since(layer, start, scale);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    SlideUp,
    SlideLeft,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Transition {
    pub enter: Effect,
    pub exit: Effect,
}

impl Transition {
    pub const fn same(effect: Effect) -> Self {
        Self {
            enter: effect,
            exit: effect,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub shown: f32,
    pub closing: bool,
    pub offset: Vec2,
    pub alpha: f32,
}

impl Frame {
    fn new(shown: f32, closing: bool, effect: Effect, extent: Vec2) -> Self {
        let hidden = 1.0 - shown;
        let (offset, alpha) = match effect {
            Effect::SlideUp => (Vec2::new(0.0, hidden * extent.y), 1.0),
            Effect::SlideLeft => (Vec2::new(hidden * extent.x, 0.0), 1.0),
        };
        Self {
            shown,
            closing,
            offset,
            alpha,
        }
    }
}

pub(crate) fn mount(
    context: &crate::gfx::Context,
    id: Id,
    open: bool,
    transition: Transition,
    extent: Vec2,
) -> Option<Frame> {
    let live = context.data(|data| data.get_temp::<Tween>(id)).is_some();
    if !live {
        if !open {
            return None;
        }
        let tween = Tween {
            from: 0.0,
            to: 1.0,
            t: 0.0,
            frame: context.cumulative_frame_nr(),
        };
        context.data_mut(|data| data.insert_temp(id, tween));
    }
    let shown = ease(
        context,
        id,
        if open { 1.0 } else { 0.0 },
        normal(),
        Ease::Token,
    );
    if !open && shown <= 0.001 {
        reset(context, id);
        return None;
    }
    let effect = if open {
        transition.enter
    } else {
        transition.exit
    };
    Some(Frame::new(shown, !open, effect, extent))
}

#[cfg(test)]
mod mount_tests {
    use super::*;

    fn frame(context: &crate::gfx::Context, tick: usize, run: impl FnOnce(&crate::gfx::Context)) {
        let input = crate::gfx::RawInput {
            time: Some(tick as f64 / 60.0),
            predicted_dt: 1.0 / 60.0,
            ..Default::default()
        };
        let mut run = Some(run);
        context
            .run_pass(input, |context| (run.take().unwrap())(context))
            .drop_without_applying_deltas();
    }

    #[test]
    fn panel_stays_mounted_until_the_exit_finishes() {
        let context = crate::gfx::Context::default();
        let id = Id::new("panel");
        let transition = Transition::same(Effect::SlideUp);
        let extent = Vec2::new(300.0, 200.0);
        let mut tick = 0;
        let mut shown = Vec::new();
        for open in std::iter::repeat_n(true, 40).chain(std::iter::repeat_n(false, 60)) {
            tick += 1;
            frame(&context, tick, |context| {
                shown.push((open, mount(context, id, open, transition, extent)));
            });
        }
        let (_, first) = shown[0];
        assert!(first.unwrap().shown < 0.2);
        assert!(shown[39].1.unwrap().shown > 0.99);
        let closing = shown[41].1.expect("still drawn right after close");
        assert!(closing.closing && closing.offset.y > 0.0);
        assert!(shown.last().unwrap().1.is_none());
    }

    #[test]
    fn token_curve_runs_from_zero_to_one_and_decelerates() {
        super::set_curve([0.2, 0.0, 0.0, 1.0]);
        assert!(super::bezier(0.0).abs() < 0.01);
        assert!((super::bezier(1.0) - 1.0).abs() < 0.01);
        assert!(super::bezier(0.5) > 0.5);
    }

    #[test]
    fn only_art_that_arrived_late_fades_in() {
        let context = crate::gfx::Context::default();
        let (cached, late) = (Id::new("cached"), Id::new("late"));
        frame(&context, 1, |context| {
            assert_eq!(super::arrival(context, cached, true), 1.0);
            assert_eq!(super::arrival(context, late, false), 0.0);
        });
        frame(&context, 2, |context| {
            assert!(super::arrival(context, late, true) < 1.0);
        });
    }

    #[test]
    fn closed_panel_never_mounts() {
        let context = crate::gfx::Context::default();
        frame(&context, 1, |context| {
            assert!(
                mount(
                    context,
                    Id::new("never"),
                    false,
                    Transition::same(Effect::SlideUp),
                    Vec2::ZERO
                )
                .is_none()
            );
        });
    }
}

pub(crate) fn state_sig(hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    REDUCED
        .load(std::sync::atomic::Ordering::Relaxed)
        .hash(hasher);
}
