use super::*;
use crate::background;
use crate::gfx::{Color32, Id, LayerId, Mesh, Order, Painter, Pos2, Rect, Shape, TextureId, Vec2};

pub const LAUNCH_SECONDS: f32 = 3.5;

const RISE: f32 = 0.6;
const STAGGER: f32 = 0.12;
const SLIDE_AT: f32 = 0.95;
const SLIDE: f32 = 0.7;
const LETTERS_AT: f32 = 1.5;
const LETTER_STAGGER: f32 = 0.085;
const LETTER: f32 = 0.55;
const FADE_AT: f32 = 3.0;

const MARK_LEFT: f32 = 52.0 / 256.0;
const MARK_WIDTH: f32 = 168.0 / 256.0;
const TEXT_LEFT: f32 = 172.0;
const TEXT_SPAN: f32 = 256.0;
const TEXT_INK: (f32, f32) = (177.5, 421.0);
const LETTER_CUTS: [f32; 6] = [172.0, 232.0, 253.0, 308.0, 366.0, 428.0];

fn unit(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

fn out_cubic(x: f32) -> f32 {
    1.0 - (1.0 - unit(x)).powi(3)
}

fn in_out(x: f32) -> f32 {
    let x = unit(x);
    x * x * (3.0 - 2.0 * x)
}

fn textured(painter: &Painter, texture: TextureId, rect: Rect, uv: Rect, alpha: f32) {
    let tint = Color32::from_white_alpha((unit(alpha) * 255.0) as u8);
    let mut mesh = Mesh::with_texture(texture);
    let corners = [
        (rect.left_top(), uv.left_top()),
        (rect.right_top(), uv.right_top()),
        (rect.right_bottom(), uv.right_bottom()),
        (rect.left_bottom(), uv.left_bottom()),
    ];
    for (pos, uv) in corners {
        mesh.vertices.push(crate::gfx::epaint::Vertex {
            pos,
            uv,
            color: tint,
        });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    painter.add(Shape::mesh(mesh));
}

thread_local! {
    static STARTED: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

pub fn launch_elapsed(now: f32, picking: bool) -> f32 {
    if picking {
        STARTED.with(|started| started.set(None));
        return f32::INFINITY;
    }
    STARTED.with(|started| {
        let at = started.get().unwrap_or(now);
        started.set(Some(at));
        now - at
    })
}

pub fn launch_holds(elapsed: f32) -> bool {
    elapsed < FADE_AT
}

pub fn draw_launch(
    context: &crate::gfx::Context,
    viewport: Viewport,
    assets: &impl HomeAssets,
    elapsed: f32,
) -> bool {
    if elapsed >= LAUNCH_SECONDS {
        return false;
    }
    let stripes = ["launch-a", "launch-b", "launch-c"].map(|name| assets.logo(name));
    let Some((word, aspect)) = assets.logo("launch-type") else {
        return false;
    };
    if stripes.iter().any(Option::is_none) {
        return false;
    }
    let painter = context.layer_painter(LayerId::new(Order::Tooltip, Id::new("fluxa-launch")));
    let veil = 1.0 - unit((elapsed - FADE_AT) / (LAUNCH_SECONDS - FADE_AT));
    let mut backdrop = Rect::from_min_max(Pos2::ZERO, Pos2::new(viewport.width, viewport.height));
    backdrop.min.x -= viewport.side_inset;
    painter.rect_filled(backdrop, 0.0, background().gamma_multiply(veil));
    context.request_repaint();

    let side = viewport
        .width
        .min(viewport.height)
        .min(viewport.width * 0.42)
        * 0.25;
    let text_height = side * 0.74;
    let text_width = text_height * aspect.x;
    let unit_x = text_width / TEXT_SPAN;
    let gap = side * 0.1;
    let mark_visible = side * MARK_WIDTH;
    let text_visible = (TEXT_INK.1 - TEXT_INK.0) * unit_x;
    let total = mark_visible + gap + text_visible;

    let middle = Pos2::new(viewport.width * 0.5, viewport.height * 0.5);
    let left = middle.x - total * 0.5;
    let rested = left - side * MARK_LEFT + side * 0.5;
    let centered = middle.x;
    let glide = in_out((elapsed - SLIDE_AT) / SLIDE);
    let mark_center = Pos2::new(centered + (rested - centered) * glide, middle.y);

    for (index, logo) in stripes.into_iter().enumerate() {
        let Some((texture, _)) = logo else { continue };
        let progress = (elapsed - STAGGER * index as f32) / RISE;
        let slide = (1.0 - out_cubic(progress)) * side * 0.4;
        let rect = Rect::from_center_size(mark_center - Vec2::new(slide, 0.0), Vec2::splat(side));
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        textured(&painter, texture, rect, uv, unit(progress * 2.0) * veil);
    }

    let text_left = left + mark_visible + gap - (TEXT_INK.0 - TEXT_LEFT) * unit_x;
    for (index, cuts) in LETTER_CUTS.windows(2).enumerate() {
        let progress = (elapsed - LETTERS_AT - LETTER_STAGGER * index as f32) / LETTER;
        if progress <= 0.0 {
            continue;
        }
        let (from, to) = (
            (cuts[0] - TEXT_LEFT) / TEXT_SPAN,
            (cuts[1] - TEXT_LEFT) / TEXT_SPAN,
        );
        let rise = (1.0 - out_cubic(progress)) * text_height * 0.35;
        let rect = Rect::from_min_max(
            Pos2::new(
                text_left + from * text_width,
                middle.y - text_height * 0.5 + rise,
            ),
            Pos2::new(
                text_left + to * text_width,
                middle.y + text_height * 0.5 + rise,
            ),
        );
        let uv = Rect::from_min_max(Pos2::new(from, 0.0), Pos2::new(to, 1.0));
        textured(&painter, word, rect, uv, unit(progress * 1.6) * veil);
    }
    true
}
