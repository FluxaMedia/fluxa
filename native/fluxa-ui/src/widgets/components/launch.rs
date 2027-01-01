use super::*;
use crate::gfx::{Color32, Pos2, Rect, Vec2};

const FADE_AT: f32 = 2.8;
pub const LAUNCH_SECONDS: f32 = FADE_AT + 0.3;
const MAX_HOLD: f32 = 7.0;

const CANVAS: Vec2 = Vec2::new(1280.0, 720.0);
const CLIP_ORIGIN: Vec2 = Vec2::new(332.0, 202.0);
const CLIP_SIZE: Vec2 = Vec2::new(602.0, 256.0);
const BACKDROP: Color32 = Color32::from_rgb(6, 6, 6);

thread_local! {
    static STARTED: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
    static RELEASED: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

pub fn skip_launch() {
    let long_ago = Some(-1.0e6);
    STARTED.with(|started| started.set(long_ago));
    RELEASED.with(|released| released.set(long_ago));
}

pub fn launch_elapsed(now: f32, picking: bool, ready: bool) -> f32 {
    if picking {
        STARTED.with(|started| started.set(None));
        RELEASED.with(|released| released.set(None));
        return f32::INFINITY;
    }
    STARTED.with(|started| {
        let at = started.get().unwrap_or(now);
        started.set(Some(at));
        let age = now - at;
        if age < FADE_AT {
            return age;
        }
        RELEASED.with(|released| match released.get() {
            Some(since) => FADE_AT + (now - since),
            None if ready || age >= MAX_HOLD => {
                released.set(Some(now));
                FADE_AT
            }
            None => FADE_AT.next_down(),
        })
    })
}

pub fn launch_waiting(elapsed: f32) -> bool {
    elapsed == FADE_AT.next_down()
}

pub fn launch_holds(elapsed: f32) -> bool {
    elapsed < FADE_AT
}

pub fn launch_veil(elapsed: f32) -> f32 {
    1.0 - ((elapsed - FADE_AT) / (LAUNCH_SECONDS - FADE_AT)).clamp(0.0, 1.0)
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
    elapsed: f32,
) -> Vec<(u32, fluxa_scene::Node)> {
    use fluxa_scene::{Fill, Rgba};
    if elapsed >= LAUNCH_SECONDS {
        return Vec::new();
    }
    let layer = 1 << 30;
    let veil = launch_veil(elapsed);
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
