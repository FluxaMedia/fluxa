use crate::gfx::Id;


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
            Ease::Out => cubic_out(self.t),
            Ease::Token => bezier(self.t),
        };
        self.from + (self.to - self.from) * t
    }
}

pub(crate) fn cubic_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

thread_local! {
    static MOVING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn moving() {
    MOVING.set(true);
}

pub(crate) fn settling<R>(body: impl FnOnce() -> R) -> (R, bool) {
    let before = MOVING.replace(false);
    let result = body();
    let moved = MOVING.replace(before);
    MOVING.set(before || moved);
    (result, !moved)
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
        moving();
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

pub(crate) fn presence(context: &crate::gfx::Context, id: Id, shown: bool, seconds: f32) -> f32 {
    ease(
        context,
        id,
        if shown { 1.0 } else { 0.0 },
        seconds,
        Ease::Token,
    )
}

#[cfg(test)]
mod mount_tests {
    #[test]
    fn token_curve_runs_from_zero_to_one_and_decelerates() {
        super::set_curve([0.2, 0.0, 0.0, 1.0]);
        assert!(super::bezier(0.0).abs() < 0.01);
        assert!((super::bezier(1.0) - 1.0).abs() < 0.01);
        assert!(super::bezier(0.5) > 0.5);
    }
}
