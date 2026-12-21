use super::*;
use crate::gfx::{Color32, Id, LayerId, Order, Pos2, Rect, Vec2};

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

pub fn launch_nodes(
    viewport: Viewport,
    frame: Option<crate::gfx::TextureId>,
    elapsed: f32,
) -> Vec<(u32, fluxa_scene::Node)> {
    use fluxa_scene::{Fill, Rgba};
    let Some(frame) = frame.filter(|_| elapsed < LAUNCH_SECONDS) else {
        return Vec::new();
    };
    let layer = 1 << 30;
    let veil = 1.0 - ((elapsed - FADE_AT) / (LAUNCH_SECONDS - FADE_AT)).clamp(0.0, 1.0);
    let screen = Vec2::new(viewport.width, viewport.height);
    let mut backdrop = Rect::from_min_max(Pos2::ZERO, screen.to_pos2());
    backdrop.min.x -= viewport.side_inset;
    let scale = (screen.x / CANVAS.x).min(screen.y / CANVAS.y);
    let canvas = (screen - CANVAS * scale) * 0.5;
    let clip = Rect::from_min_max(
        Pos2::new(backdrop.min.x, 0.0),
        Pos2::new(screen.x, screen.y),
    );
    vec![
        (
            0,
            crate::skin::scene_quad(
                layer,
                clip,
                backdrop,
                Fill::Solid(crate::skin::rgba(BACKDROP.gamma_multiply(veil))),
                None,
            ),
        ),
        (
            1,
            crate::skin::scene_quad(
                layer + 1,
                clip,
                Rect::from_min_size((canvas + CLIP_ORIGIN * scale).to_pos2(), CLIP_SIZE * scale),
                Fill::Solid(Rgba([255, 255, 255, (veil * 255.0) as u8])),
                Some((frame, fluxa_scene::Rect::new(0.0, 0.0, 1.0, 1.0))),
            ),
        ),
    ]
}

pub fn draw_launch(
    context: &crate::gfx::Context,
    viewport: Viewport,
    assets: &mut impl HomeAssets,
    elapsed: f32,
) -> bool {
    if elapsed >= LAUNCH_SECONDS {
        assets.release_launch();
        return false;
    }
    let Some(frame) = assets.launch_frame(elapsed) else {
        return false;
    };
    let painter = context.layer_painter(LayerId::new(Order::Tooltip, Id::new("fluxa-launch")));
    let veil = 1.0 - ((elapsed - FADE_AT) / (LAUNCH_SECONDS - FADE_AT)).clamp(0.0, 1.0);
    let screen = Vec2::new(viewport.width, viewport.height);
    let mut backdrop = Rect::from_min_max(Pos2::ZERO, screen.to_pos2());
    backdrop.min.x -= viewport.side_inset;
    painter.rect_filled(backdrop, 0.0, BACKDROP.gamma_multiply(veil));
    context.request_repaint();

    let scale = (screen.x / CANVAS.x).min(screen.y / CANVAS.y);
    let canvas = (screen - CANVAS * scale) * 0.5;
    painter.image(
        frame,
        Rect::from_min_size((canvas + CLIP_ORIGIN * scale).to_pos2(), CLIP_SIZE * scale),
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::from_white_alpha((veil * 255.0) as u8),
    );
    true
}
