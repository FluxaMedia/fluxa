use super::*;
use crate::gfx::{Color32, Pos2, Rect, Vec2};

const FADE_SECONDS: f32 = 0.3;
const MAX_HOLD: f32 = 7.0;

const CANVAS: Vec2 = Vec2::new(1280.0, 720.0);
const CLIP_ORIGIN: Vec2 = Vec2::new(332.0, 202.0);
const CLIP_SIZE: Vec2 = Vec2::new(602.0, 256.0);
const BACKDROP: Color32 = Color32::from_rgb(6, 6, 6);

#[derive(Clone, Copy, Default)]
struct Timeline {
    started: Option<f32>,
    released: Option<f32>,
    settled: bool,
}

thread_local! {
    static TIMELINE: std::cell::Cell<Timeline> = std::cell::Cell::default();
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Launch {
    pub age: f32,
    pub veil: f32,
}

impl Launch {
    pub fn holds(self) -> bool {
        self.veil >= 1.0
    }
}

pub fn skip_launch() {
    let long_ago = Some(-1.0e6);
    TIMELINE.set(Timeline {
        started: long_ago,
        released: long_ago,
        settled: true,
    });
}

pub fn launch_state(now: f32, picking: bool, ready: bool) -> Option<Launch> {
    if picking {
        TIMELINE.take();
        return None;
    }
    let mut timeline = TIMELINE.get();
    let age = now - *timeline.started.get_or_insert(now);
    if timeline.released.is_none() && (ready && timeline.settled || age >= MAX_HOLD) {
        timeline.released = Some(now);
    }
    timeline.settled = ready;
    TIMELINE.set(timeline);
    let veil = timeline
        .released
        .map_or(1.0, |since| 1.0 - (now - since) / FADE_SECONDS);
    (veil > 0.0).then(|| Launch {
        age,
        veil: veil.min(1.0),
    })
}

fn launch_screen(viewport: Viewport) -> Vec2 {
    Vec2::new(viewport.width + viewport.side_inset, viewport.height)
}

pub fn launch_clip_rect(viewport: Viewport) -> Rect {
    let screen = launch_screen(viewport);
    let scale = (screen.x / CANVAS.x).min(screen.y / CANVAS.y);
    let canvas = (screen - CANVAS * scale) * 0.5;
    Rect::from_min_size((canvas + CLIP_ORIGIN * scale).to_pos2(), CLIP_SIZE * scale)
}

pub fn launch_nodes(
    viewport: Viewport,
    frame: Option<crate::gfx::TextureId>,
    veil: f32,
) -> Vec<(u32, fluxa_scene::Node)> {
    use fluxa_scene::{Fill, Rgba};
    let layer = 1 << 30;
    let backdrop = Rect::from_min_max(Pos2::ZERO, launch_screen(viewport).to_pos2());
    let mut nodes = vec![(
        0,
        crate::skin::scene_quad(
            layer,
            backdrop,
            backdrop,
            Fill::Solid(crate::skin::rgba(BACKDROP.gamma_multiply(veil))),
            None,
        ),
    )];
    if let Some(frame) = frame {
        nodes.push((
            1,
            crate::skin::scene_quad(
                layer + 1,
                backdrop,
                launch_clip_rect(viewport),
                Fill::Solid(Rgba([255, 255, 255, (veil * 255.0) as u8])),
                Some((frame, fluxa_scene::Rect::new(0.0, 0.0, 1.0, 1.0))),
            ),
        ));
    }
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fades_once_ready_holds_for_two_frames() {
        assert!(launch_state(0.0, false, true).is_some_and(Launch::holds));
        assert!(launch_state(0.1, false, false).is_some_and(Launch::holds));
        assert!(launch_state(0.2, false, true).is_some_and(Launch::holds));
        assert!(launch_state(0.3, false, true).is_some_and(Launch::holds));
        assert!(launch_state(0.45, false, false).is_some_and(|launch| !launch.holds()));
        assert_eq!(launch_state(0.7, false, false), None);
    }
}
