use super::*;
use crate::{Shade, badge_fill, shade};

pub(super) fn watched_mark(canvas: &mut Canvas, assets: &impl HomeAssets, rect: Rect) {
    canvas.circle(rect.center(), rect.width() * 0.5, badge_fill());
    canvas.icon(assets, "Check", rect.shrink(rect.width() * 0.2), text_primary());
}

pub(super) fn saved_mark(canvas: &mut Canvas, assets: &impl HomeAssets, rect: Rect) {
    canvas.circle(rect.center(), rect.width() * 0.5, badge_fill());
    canvas.icon(assets, "BookmarkFill", rect.shrink(rect.width() * 0.2), text_primary());
}

pub(crate) fn landscape_band(canvas: &mut Canvas, assets: &impl HomeAssets, rect: Rect, card: &HomeCard) {
    let Some(overlays) = current(canvas.context) else {
        return;
    };
    let facts = &card.overlay;
    let size = crate::vars::scaled("poster-sizes-landscape-text", rect.height()) * overlays.scale;
    let enrichment = canvas
        .context
        .data(|data| data.get_temp::<Arc<Enrichment>>(enrichment_id()));
    let graded = enrichment
        .as_deref()
        .and_then(|enrichment| enrichment.graded(facts));
    let rating = overlays
        .rating
        .and(meta::resolve_rating(&overlays, facts, graded).0);
    let line = meta::meta(facts, rating, &overlays, graded);
    if line.prefix.is_empty() && line.score.is_none() {
        return;
    }
    let band = crate::geometry::flex::anchored(
        rect,
        Align2::LEFT_BOTTOM,
        Vec2::new(rect.width(), size * 2.4),
        0.0,
    );
    canvas.gradient(
        Rect::from_min_max(Pos2::new(rect.left(), band.top() - size * 2.0), rect.max),
        0.0,
        180.0,
        &[(0.0, Color32::TRANSPARENT), (1.0, shade(Shade::Strong))],
    );
    meta::meta_row(
        canvas,
        assets,
        band.left() + size * 0.8,
        band.center().y,
        size,
        &line,
        text_primary(),
    );
}
