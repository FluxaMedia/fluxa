use super::*;
use crate::background;
use crate::gfx::{Color32, Id, LayerId, Mesh, Order, Painter, Pos2, Rect, Shape, TextureId, Vec2};

pub const LAUNCH_SECONDS: f32 = 3.3;

const LAND: f32 = 0.72;
const STAGGER: f32 = 0.13;
const IMPACT: f32 = LAND + STAGGER * 2.0;
const TYPE_AT: f32 = 1.45;
const ZOOM_AT: f32 = 2.5;
const ORANGE: [u8; 3] = [255, 122, 47];
const PINK: [u8; 3] = [255, 46, 99];

fn unit(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

fn out_cubic(x: f32) -> f32 {
    1.0 - (1.0 - unit(x)).powi(3)
}

fn out_expo(x: f32) -> f32 {
    let x = unit(x);
    if x >= 1.0 {
        1.0
    } else {
        1.0 - 2f32.powf(-10.0 * x)
    }
}

fn out_back(x: f32) -> f32 {
    let x = unit(x) - 1.0;
    1.0 + 2.2 * x.powi(3) + 1.2 * x.powi(2)
}

fn rgba(rgb: [u8; 3], alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], (unit(alpha) * 255.0) as u8)
}

fn rotated(center: Pos2, half: Vec2, angle: f32) -> [Pos2; 4] {
    let (sin, cos) = angle.sin_cos();
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| {
        let corner = Vec2::new(x * half.x, y * half.y);
        center
            + Vec2::new(
                corner.x * cos - corner.y * sin,
                corner.x * sin + corner.y * cos,
            )
    })
}

fn textured(painter: &Painter, texture: TextureId, corners: [Pos2; 4], tint: Color32) {
    let mut mesh = Mesh::with_texture(texture);
    let uvs = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    for (pos, (u, v)) in corners.into_iter().zip(uvs) {
        mesh.vertices.push(crate::gfx::epaint::Vertex {
            pos,
            uv: Pos2::new(u, v),
            color: tint,
        });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    painter.add(Shape::mesh(mesh));
}

fn streak(painter: &Painter, center: Pos2, half: Vec2, color: Color32) {
    let mut mesh = Mesh::default();
    let clear = Color32::TRANSPARENT;
    for row in 0..3 {
        for column in 0..3 {
            let core = row == 1 && column == 1;
            let edge_row = row == 1;
            let pos =
                center + Vec2::new((column as f32 - 1.0) * half.x, (row as f32 - 1.0) * half.y);
            let tint = if core {
                color
            } else if edge_row {
                color.gamma_multiply(0.18)
            } else {
                clear
            };
            mesh.vertices.push(crate::gfx::epaint::Vertex {
                pos,
                uv: crate::gfx::epaint::WHITE_UV,
                color: tint,
            });
        }
    }
    for row in 0..2u32 {
        for column in 0..2u32 {
            let at = row * 3 + column;
            mesh.indices
                .extend([at, at + 1, at + 4, at, at + 4, at + 3]);
        }
    }
    painter.add(Shape::mesh(mesh));
}

fn ray(painter: &Painter, from: Pos2, angle: f32, length: f32, width: f32, color: Color32) {
    let direction = Vec2::new(angle.cos(), angle.sin());
    let side = Vec2::new(-direction.y, direction.x) * width;
    let mut mesh = Mesh::default();
    let tip = from + direction * length;
    for (pos, tint) in [
        (from - side, color.gamma_multiply(0.0)),
        (from + side, color.gamma_multiply(0.0)),
        (from + direction * length * 0.18, color),
        (tip, Color32::TRANSPARENT),
    ] {
        mesh.vertices.push(crate::gfx::epaint::Vertex {
            pos,
            uv: crate::gfx::epaint::WHITE_UV,
            color: tint,
        });
    }
    mesh.indices.extend([0, 2, 1, 0, 3, 2]);
    painter.add(Shape::mesh(mesh));
}

pub fn launch_holds(elapsed: f32) -> bool {
    elapsed < ZOOM_AT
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
    let Some(word) = assets.logo("launch-type") else {
        return false;
    };
    if stripes.iter().any(Option::is_none) {
        return false;
    }
    let painter = context.layer_painter(LayerId::new(Order::Tooltip, Id::new("fluxa-launch")));
    let screen = Rect::from_min_max(Pos2::ZERO, Pos2::new(viewport.width, viewport.height));
    let zoom_phase = unit((elapsed - ZOOM_AT) / (LAUNCH_SECONDS - ZOOM_AT));
    let veil = 1.0 - unit((zoom_phase - 0.55) / 0.45);
    let mut backdrop = screen;
    backdrop.min.x -= viewport.side_inset;
    painter.rect_filled(backdrop, 0.0, background().gamma_multiply(veil));
    context.request_repaint();

    let side = viewport.width.min(viewport.height) * 0.62;
    let zoom = 1.0 + 26.0 * zoom_phase.powi(3);
    let center = Pos2::new(viewport.width * 0.5, viewport.height * 0.46);
    let at = |offset: Vec2| center + offset * zoom;
    let size = side * zoom;

    let rays_t = (elapsed - IMPACT) / 0.9;
    if (0.0..1.0).contains(&rays_t) {
        let fade = (1.0 - rays_t).powi(2) * veil;
        let reach = viewport.width.max(viewport.height) * (0.25 + 0.9 * out_expo(rays_t));
        for index in 0..22 {
            let turn = index as f32 / 22.0 * std::f32::consts::TAU + rays_t * 0.35;
            let hue = if index % 2 == 0 { ORANGE } else { PINK };
            let length = reach * (0.55 + 0.45 * ((index * 7 % 5) as f32 / 4.0));
            ray(
                &painter,
                at(Vec2::new(size * 0.02, 0.0)),
                turn,
                length,
                size * 0.03 * (1.0 - rays_t),
                rgba(hue, 0.9 * fade),
            );
        }
    }

    let flares = [
        (0.0, 1.0, ORANGE, 0.05),
        (0.08, 0.7, PINK, 0.03),
        (0.14, 0.5, [255, 255, 255], 0.018),
    ];
    for (delay, span, hue, thickness) in flares {
        let t = (elapsed - IMPACT - delay) / 0.85;
        if !(0.0..1.0).contains(&t) {
            continue;
        }
        let spread = viewport.width * span * out_expo(t);
        let fade = (1.0 - t).powi(2) * veil;
        streak(
            &painter,
            at(Vec2::new(size * 0.02, 0.0)),
            Vec2::new(spread, size * thickness),
            rgba(hue, 0.95 * fade),
        );
    }

    let origins = [
        Vec2::new(-1.25, 0.55),
        Vec2::new(0.05, -1.35),
        Vec2::new(1.25, 0.55),
    ];
    let spins = [-1.1f32, 0.35, 1.1];
    for (index, logo) in stripes.into_iter().enumerate() {
        let Some((texture, _)) = logo else { continue };
        let progress = (elapsed - STAGGER * index as f32) / LAND;
        let travel = 1.0 - out_cubic(progress);
        let grow = 1.0 + travel * 1.4 + (out_back(progress) - 1.0) * 0.5;
        let landing = (elapsed - STAGGER * index as f32 - LAND).max(0.0);
        let thump = 1.0 + 0.045 * (-landing * 9.0).exp() * (landing * 24.0).cos();
        let offset = origins[index] * side * travel;
        let angle = spins[index] * travel;
        let half = Vec2::splat(size * 0.5 * grow * thump);
        let alpha = unit(progress * 2.5) * veil;
        textured(
            &painter,
            texture,
            rotated(at(offset), half, angle),
            rgba([255, 255, 255], alpha),
        );
    }

    let word_t = out_cubic((elapsed - TYPE_AT) / 0.6);
    if word_t > 0.0 {
        let (texture, aspect) = word;
        let height = side * 0.2 * zoom;
        let width = height * aspect.x;
        let drop = side * (0.64 + 0.1 * (1.0 - word_t)) * zoom;
        let mid = Pos2::new(center.x, center.y + drop);
        let rect = Rect::from_center_size(mid, Vec2::new(width, height));
        textured(
            &painter,
            texture,
            [
                rect.left_top(),
                rect.right_top(),
                rect.right_bottom(),
                rect.left_bottom(),
            ],
            rgba([255, 255, 255], word_t * veil),
        );
    }
    true
}
