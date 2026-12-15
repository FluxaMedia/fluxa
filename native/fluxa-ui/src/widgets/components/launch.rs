use super::*;
use crate::background;
use crate::gfx::{Color32, Id, LayerId, Mesh, Order, Painter, Pos2, Rect, Shape, TextureId, Vec2};

pub const LAUNCH_SECONDS: f32 = 2.8;

const RISE: f32 = 0.7;
const STAGGER: f32 = 0.14;
const TYPE_AT: f32 = 1.0;
const FADE_AT: f32 = 2.3;

fn unit(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

fn out_cubic(x: f32) -> f32 {
    1.0 - (1.0 - unit(x)).powi(3)
}

fn textured(painter: &Painter, texture: TextureId, rect: Rect, alpha: f32) {
    let tint = Color32::from_white_alpha((unit(alpha) * 255.0) as u8);
    let mut mesh = Mesh::with_texture(texture);
    let corners = [
        (rect.left_top(), (0.0, 0.0)),
        (rect.right_top(), (1.0, 0.0)),
        (rect.right_bottom(), (1.0, 1.0)),
        (rect.left_bottom(), (0.0, 1.0)),
    ];
    for (pos, (u, v)) in corners {
        mesh.vertices.push(crate::gfx::epaint::Vertex {
            pos,
            uv: Pos2::new(u, v),
            color: tint,
        });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    painter.add(Shape::mesh(mesh));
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

    let side = viewport.width.min(viewport.height) * 0.4;
    let center = Pos2::new(viewport.width * 0.5, viewport.height * 0.44);

    for (index, logo) in stripes.into_iter().enumerate() {
        let Some((texture, _)) = logo else { continue };
        let progress = (elapsed - STAGGER * index as f32) / RISE;
        let rise = (1.0 - out_cubic(progress)) * side * 0.18;
        let rect = Rect::from_center_size(center + Vec2::new(0.0, rise), Vec2::splat(side));
        textured(&painter, texture, rect, unit(progress * 2.0) * veil);
    }

    let word_t = out_cubic((elapsed - TYPE_AT) / 0.6);
    if word_t > 0.0 {
        let height = side * 0.2;
        let mid = center + Vec2::new(0.0, side * (0.58 + 0.06 * (1.0 - word_t)));
        let rect = Rect::from_center_size(mid, Vec2::new(height * aspect.x, height));
        textured(&painter, word, rect, word_t * veil);
    }
    true
}
