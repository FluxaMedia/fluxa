use std::sync::Arc;

use egui::epaint::{ClippedShape, Mesh, Shape, TextureId, Vertex, WHITE_UV};
use egui::{Color32, Pos2, Rect};

const EDGE: f32 = 1.0;
const CELL: f32 = 64.0;
const TINT_SLACK: f32 = 3.0;

pub fn flatten(shapes: &mut [ClippedShape], screen: Rect) -> Option<Color32> {
    let first = shapes
        .iter()
        .position(|clipped| !matches!(clipped.shape, Shape::Noop))?;
    let backdrop = backdrop(&shapes[first], screen)?;
    shapes[first].shape = Shape::Noop;
    fold_scrims(&mut shapes[first + 1..], backdrop);
    Some(backdrop)
}

fn backdrop(clipped: &ClippedShape, screen: Rect) -> Option<Color32> {
    let Shape::Rect(rect) = &clipped.shape else {
        return None;
    };
    let covers = rect.rect.contains_rect(screen) && clipped.clip_rect.contains_rect(screen);
    let solid = rect.fill.a() == 255
        && rect.stroke.is_empty()
        && rect.corner_radius == Default::default()
        && rect.blur_width == 0.0
        && rect.brush.is_none();
    (covers && solid).then_some(rect.fill)
}

fn fold_scrims(shapes: &mut [ClippedShape], backdrop: Color32) {
    let mut painted: Vec<Rect> = Vec::new();
    let mut index = 0;
    while index < shapes.len() {
        let Some(area) = quad(&shapes[index].shape) else {
            let bounds = shapes[index]
                .shape
                .visual_bounding_rect()
                .intersect(shapes[index].clip_rect);
            if bounds.is_positive() {
                painted.push(bounds);
            }
            index += 1;
            continue;
        };
        let visible = area.intersect(shapes[index].clip_rect);
        let mut scrims = Vec::new();
        let mut end = index + 1;
        while let Some(next) = shapes.get(end) {
            match &next.shape {
                Shape::Noop => {}
                Shape::Mesh(mesh)
                    if next.clip_rect.expand(EDGE).contains_rect(visible)
                        && is_scrim(mesh, area, backdrop) =>
                {
                    scrims.push(mesh.clone());
                }
                _ => break,
            }
            end += 1;
        }
        let over_backdrop = !painted
            .iter()
            .any(|other| other.intersects(area.shrink(EDGE)));
        if over_backdrop && !scrims.is_empty() {
            let Shape::Mesh(image) = &shapes[index].shape else {
                unreachable!()
            };
            shapes[index].shape = Shape::Mesh(Arc::new(faded(image, area, &scrims)));
            for folded in &mut shapes[index + 1..end] {
                folded.shape = Shape::Noop;
            }
        }
        painted.push(area);
        index = end;
    }
}

fn quad(shape: &Shape) -> Option<Rect> {
    let Shape::Mesh(mesh) = shape else {
        return None;
    };
    if mesh.texture_id == TextureId::default() || mesh.vertices.len() != 4 {
        return None;
    }
    let area = mesh.calc_bounds();
    let color = mesh.vertices[0].color;
    let aligned = mesh.vertices.iter().all(|vertex| {
        vertex.color == color
            && (vertex.pos.x == area.left() || vertex.pos.x == area.right())
            && (vertex.pos.y == area.top() || vertex.pos.y == area.bottom())
    });
    (aligned && area.is_positive()).then_some(area)
}

fn is_scrim(mesh: &Mesh, area: Rect, backdrop: Color32) -> bool {
    mesh.texture_id == TextureId::default()
        && area.expand(EDGE).contains_rect(mesh.calc_bounds())
        && mesh.vertices.iter().all(|vertex| {
            let alpha = f32::from(vertex.color.a()) / 255.0;
            vertex.uv == WHITE_UV
                && (0..3).all(|channel| {
                    let expected = f32::from(backdrop[channel]) * alpha;
                    (f32::from(vertex.color[channel]) - expected).abs() <= TINT_SLACK
                })
        })
}

fn faded(image: &Mesh, area: Rect, scrims: &[Arc<Mesh>]) -> Mesh {
    let corner = |right: bool, bottom: bool| {
        let x = if right { area.right() } else { area.left() };
        let y = if bottom { area.bottom() } else { area.top() };
        image
            .vertices
            .iter()
            .find(|vertex| vertex.pos == Pos2::new(x, y))
            .map_or(WHITE_UV, |vertex| vertex.uv)
    };
    let (uv_min, uv_max) = (corner(false, false), corner(true, true));
    let tint = image.vertices[0].color;
    let stops = scrims.iter().flat_map(|mesh| &mesh.vertices);
    let xs = lines(area.left(), area.right(), stops.clone().map(|v| v.pos.x));
    let ys = lines(area.top(), area.bottom(), stops.map(|v| v.pos.y));
    let mut mesh = Mesh::with_texture(image.texture_id);
    for &y in &ys {
        for &x in &xs {
            let pos = Pos2::new(x, y);
            let inside = area.shrink(EDGE).clamp(pos);
            let kept: f32 = scrims
                .iter()
                .map(|scrim| 1.0 - alpha_at(scrim, inside))
                .product();
            let scale = |channel: usize| (f32::from(tint[channel]) * kept).round() as u8;
            mesh.vertices.push(Vertex {
                pos,
                uv: Pos2::new(
                    fluxa_geom::lerp(uv_min.x..=uv_max.x, (x - area.left()) / area.width()),
                    fluxa_geom::lerp(uv_min.y..=uv_max.y, (y - area.top()) / area.height()),
                ),
                color: Color32::from_rgba_premultiplied(scale(0), scale(1), scale(2), scale(3)),
            });
        }
    }
    let wide = xs.len() as u32;
    for row in 0..ys.len() as u32 - 1 {
        for column in 0..wide - 1 {
            let at = row * wide + column;
            mesh.add_triangle(at, at + 1, at + wide);
            mesh.add_triangle(at + 1, at + wide + 1, at + wide);
        }
    }
    mesh
}

fn lines(from: f32, to: f32, stops: impl Iterator<Item = f32>) -> Vec<f32> {
    let mut sorted: Vec<f32> = stops
        .filter(|at| *at > from + EDGE && *at < to - EDGE)
        .chain([to])
        .collect();
    sorted.sort_by(f32::total_cmp);
    let mut lines = vec![from];
    for stop in sorted {
        let last = lines[lines.len() - 1];
        if stop - last < EDGE {
            continue;
        }
        let steps = ((stop - last) / CELL).ceil().max(1.0);
        lines.extend((1..=steps as u32).map(|step| last + (stop - last) * step as f32 / steps));
    }
    lines
}

fn alpha_at(mesh: &Mesh, pos: Pos2) -> f32 {
    for triangle in mesh.indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[triangle[i] as usize]);
        let (u, v, w) = (b.pos - a.pos, c.pos - a.pos, pos - a.pos);
        let det = u.x * v.y - u.y * v.x;
        if det.abs() < 1e-3 {
            continue;
        }
        let s = (w.x * v.y - w.y * v.x) / det;
        let t = (u.x * w.y - u.y * w.x) / det;
        if s >= -1e-3 && t >= -1e-3 && s + t <= 1.0 + 1e-3 {
            let [a, b, c] = [a, b, c].map(|vertex| f32::from(vertex.color.a()) / 255.0);
            return a + (b - a) * s + (c - a) * t;
        }
    }
    0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(100.0, 100.0));
    const DARK: Color32 = Color32::from_rgb(9, 9, 11);

    fn clipped(shape: Shape) -> ClippedShape {
        ClippedShape {
            clip_rect: SCREEN,
            shape,
            transform_after_tessellation: Default::default(),
        }
    }

    fn image() -> Shape {
        let mut mesh = Mesh::with_texture(TextureId::User(1));
        mesh.add_rect_with_uv(
            SCREEN,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        Shape::mesh(mesh)
    }

    fn fade_down() -> Shape {
        let mut mesh = Mesh::default();
        mesh.colored_vertex(SCREEN.left_top(), Color32::TRANSPARENT);
        mesh.colored_vertex(SCREEN.right_top(), Color32::TRANSPARENT);
        mesh.colored_vertex(SCREEN.left_bottom(), DARK);
        mesh.colored_vertex(SCREEN.right_bottom(), DARK);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 3, 2);
        Shape::mesh(mesh)
    }

    #[test]
    fn scrim_over_an_image_becomes_image_alpha() {
        let mut shapes = [
            clipped(Shape::rect_filled(SCREEN, 0.0, DARK)),
            clipped(image()),
            clipped(fade_down()),
        ];
        assert_eq!(flatten(&mut shapes, SCREEN), Some(DARK));
        assert!(matches!(shapes[0].shape, Shape::Noop));
        assert!(matches!(shapes[2].shape, Shape::Noop));
        let Shape::Mesh(mesh) = &shapes[1].shape else {
            panic!("image lost");
        };
        for vertex in &mesh.vertices {
            let kept = 255.0 * (1.0 - vertex.pos.y.clamp(1.0, 99.0) / 100.0);
            assert!((f32::from(vertex.color.a()) - kept).abs() <= 1.0);
        }
    }

    #[test]
    fn feathered_scrim_edge_does_not_leave_a_line_under_the_image() {
        let mut mesh = Mesh::default();
        for (y, color) in [(0.0, DARK), (99.5, DARK), (100.5, Color32::TRANSPARENT)] {
            mesh.colored_vertex(Pos2::new(0.0, y), color);
            mesh.colored_vertex(Pos2::new(100.0, y), color);
        }
        for at in [0, 2] {
            mesh.add_triangle(at, at + 1, at + 2);
            mesh.add_triangle(at + 1, at + 3, at + 2);
        }
        let mut shapes = [
            clipped(Shape::rect_filled(SCREEN, 0.0, DARK)),
            clipped(image()),
            clipped(Shape::mesh(mesh)),
        ];
        flatten(&mut shapes, SCREEN);
        let Shape::Mesh(mesh) = &shapes[1].shape else {
            panic!("image lost");
        };
        assert!(mesh.vertices.iter().all(|vertex| vertex.color.a() == 0));
    }

    #[test]
    fn scrim_stays_when_something_else_shows_through_the_image() {
        let mut shapes = [
            clipped(Shape::rect_filled(SCREEN, 0.0, DARK)),
            clipped(image()),
            clipped(image()),
            clipped(fade_down()),
        ];
        flatten(&mut shapes, SCREEN);
        assert!(!matches!(shapes[3].shape, Shape::Noop));
    }

    #[test]
    fn scrim_with_a_wider_clip_than_its_image_still_folds() {
        let mut shapes = [
            clipped(Shape::rect_filled(SCREEN, 0.0, DARK)),
            clipped(image()),
            clipped(fade_down()),
        ];
        shapes[2].clip_rect = SCREEN.expand(8.0);
        flatten(&mut shapes, SCREEN);
        assert!(matches!(shapes[2].shape, Shape::Noop));
    }
}
