use super::*;
use crate::badge_fill;

pub(super) fn watched_mark(painter: &Painter, rect: Rect) {
    painter.circle_filled(rect.center(), rect.width() * 0.5, badge_fill());
    let at = |x: f32, y: f32| rect.min + rect.size() * Vec2::new(x, y);
    painter.line(
        vec![at(0.28, 0.52), at(0.44, 0.67), at(0.73, 0.36)],
        Stroke::new(rect.width() * 0.11, text_primary()),
    );
}

pub(super) fn saved_mark(painter: &Painter, rect: Rect) {
    painter.circle_filled(rect.center(), rect.width() * 0.5, badge_fill());
    let at = |x: f32, y: f32| rect.min + rect.size() * Vec2::new(x, y);
    painter.add(Shape::convex_polygon(
        vec![
            at(0.34, 0.26),
            at(0.66, 0.26),
            at(0.66, 0.74),
            at(0.5, 0.62),
        ],
        text_primary(),
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![at(0.34, 0.26), at(0.5, 0.62), at(0.34, 0.74)],
        text_primary(),
        Stroke::NONE,
    ));
}
