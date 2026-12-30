use super::*;
use crate::{Shade, shade, stroke};

pub(super) fn bottom_vignette(canvas: &mut Canvas, rect: Rect, fade: Fade, [r, g, b]: [u8; 3]) {
    const STEPS: usize = 7;
    let area = Rect::from_min_max(
        Pos2::new(rect.left(), rect.bottom() - rect.height() * fade.reach),
        rect.max,
    );
    let stops: Vec<_> = (0..=STEPS)
        .map(|step| {
            let t = step as f32 / STEPS as f32;
            let alpha = (fade.alpha * t.powf(1.5)) as u8;
            (t, Color32::from_rgba_unmultiplied(r, g, b, alpha))
        })
        .collect();
    canvas.gradient(area, 0.0, 180.0, &stops);
}

pub(super) fn score_colors(score: f32) -> (Color32, Color32) {
    let (left, right) = match score {
        s if s < 5.0 => ([255, 80, 80], [160, 40, 40]),
        s if s < 7.0 => ([255, 210, 90], [200, 150, 40]),
        s if s < 8.5 => ([120, 255, 160], [40, 170, 90]),
        _ => ([190, 140, 255], [186, 85, 211]),
    };
    let soft = |[r, g, b]: [u8; 3]| {
        let mix = |c: u8| (c as f32 * 0.9 + 255.0 * 0.1) as u8;
        Color32::from_rgba_unmultiplied(mix(r), mix(g), mix(b), 220)
    };
    (soft(left), soft(right))
}

fn medal(score: f32) -> Color32 {
    crate::vars::paint(match score {
        s if s >= 8.0 => "medal-gold",
        s if s >= 7.0 => "medal-silver",
        _ => "medal-bronze",
    })
}

pub(super) fn score_divider(
    canvas: &mut Canvas,
    rect: Rect,
    rating: Option<f32>,
    facts: &PosterFacts,
    overlays: &PosterOverlays,
) -> f32 {
    let size = crate::vars::scaled("poster-sizes-score-caption", rect.width() * overlays.scale);
    let (first, second) = match overlays.meta_order {
        MetaOrder::YearGenreScore => (&facts.year, &facts.genre),
        MetaOrder::GenreYearScore => (&facts.genre, &facts.year),
    };
    let max = rect.width() * 0.56;
    let labels: Vec<_> = [first, second]
        .into_iter()
        .filter(|text| !text.is_empty())
        .map(|text| canvas.bold_within(text, size, max))
        .collect();
    let Some(height) = labels.first().map(|label| label.size().y) else {
        return 0.0;
    };
    let gap = size * 0.5;
    let line = (size * 0.18).max(2.0);
    let joints = (labels.len() - 1).max(1) as f32;
    let width =
        labels.iter().map(|label| label.size().x).sum::<f32>() + joints * (gap * 2.0 + line);
    let center_y = rect.bottom() - rect.height() * 0.04 - height * 0.5;
    let mut x = rect.right() - rect.width() * 0.05 - width.min(rect.width() * 0.9);
    let bar = |canvas: &mut Canvas, x: f32| {
        let body = Rect::from_min_size(
            Pos2::new(x, center_y - height * 0.38),
            Vec2::new(line, height * 0.76),
        );
        canvas.fill(body, line * 0.5, rating.map_or(Color32::WHITE, medal));
    };
    let single = labels.len() == 1;
    for (index, label) in labels.into_iter().enumerate() {
        if index > 0 || single {
            x += gap;
            bar(canvas, x);
            x += line + gap;
        }
        canvas.text(
            &label,
            Pos2::new(x, center_y - height * 0.5),
            text_primary(),
        );
        x += label.size().x;
    }
    (rect.bottom() - center_y + height) / rect.height()
}

pub(super) fn score_bar(
    canvas: &mut Canvas,
    rect: Rect,
    rating: Option<f32>,
    caption: &str,
    scale: f32,
) {
    let width = rect.width();
    let bar_height = (rect.height() * 0.012 * scale).max(3.0);
    let side = width * 0.14;
    let lane = crate::screens::home::lane(
        rect,
        crate::geometry::flex::Insets {
            left: side,
            top: 0.0,
            right: side,
            bottom: rect.height() * 0.04,
        },
    );
    let track = crate::geometry::flex::anchored(
        lane,
        Align2::LEFT_BOTTOM,
        Vec2::new(lane.width(), bar_height),
        0.0,
    );
    if !caption.is_empty() {
        let size = crate::vars::scaled("poster-sizes-score-bar", width * scale);
        let label = canvas.bold(caption, size);
        let center = Pos2::new(rect.center().x, track.top() - size * 0.95);
        canvas.centered(&label, center, crate::vars::paint("score-ink-soft"));
    }
    let Some(score) = rating else {
        return;
    };
    let pill = bar_height * 0.5;
    canvas.fill(track, pill, crate::theme::stylesheet::color("strong"));
    let fill = crate::geometry::flex::anchored(
        track,
        Align2::LEFT_CENTER,
        Vec2::new(track.width() * score / 10.0, bar_height),
        0.0,
    );
    let (left, right) = score_colors(score);
    canvas.gradient(fill, pill, 90.0, &[(0.0, left), (1.0, right)]);
    canvas.fill(
        Rect::from_min_max(
            Pos2::new(
                fill.left() + pill,
                fill.top() + 1.0 - stroke::hairline() * 0.5,
            ),
            Pos2::new(fill.right(), fill.top() + 1.0 + stroke::hairline() * 0.5),
        ),
        0.0,
        crate::theme::stylesheet::color("strong"),
    );
}

pub(super) fn score_number(
    canvas: &mut Canvas,
    rect: Rect,
    rating: Option<f32>,
    caption: &str,
    scale: f32,
) -> f32 {
    let width = rect.width();
    let left = rect.left() + width * 0.07;
    let mut bottom = rect.bottom() - rect.height() * 0.04;
    if !caption.is_empty() {
        let size = crate::vars::scaled("poster-sizes-score-minimal", width * scale);
        let label = canvas.bold(caption, size);
        bottom -= label.size().y;
        canvas.text(
            &label,
            Pos2::new(left, bottom),
            crate::vars::paint("score-ink-soft"),
        );
    }
    if let Some(score) = rating {
        let size = crate::vars::scaled("poster-sizes-score-number", width * scale);
        let label = canvas.bold(&format!("{score:.1}"), size);
        bottom -= label.size().y * 0.9;
        canvas.text(&label, Pos2::new(left, bottom), score_colors(score).0);
    }
    (rect.bottom() - bottom) / rect.height() + 0.02
}

pub(super) fn score_minimal(
    canvas: &mut Canvas,
    assets: &impl HomeAssets,
    rect: Rect,
    mut meta: meta::Meta,
    scale: f32,
) -> f32 {
    if meta.prefix.is_empty() && meta.score.is_none() {
        return 0.0;
    }
    let size = meta::fit(
        canvas,
        &mut meta,
        crate::vars::scaled("poster-sizes-score-caption", rect.width() * scale),
        rect.width() * 0.88,
    );
    let center_y = rect.bottom() - rect.height() * 0.05 - size * 0.5;
    meta::meta_row(
        canvas,
        assets,
        rect.left() + rect.width() * 0.06,
        center_y,
        size,
        &meta,
        crate::vars::paint("score-ink"),
    );
    (rect.bottom() - center_y + size) / rect.height()
}

pub(super) fn score_frosted(
    canvas: &mut Canvas,
    assets: &impl HomeAssets,
    rect: Rect,
    rating: Option<f32>,
    caption: &str,
    scale: f32,
    frost: Option<TextureId>,
) -> f32 {
    let height = (rect.height() * 0.09 * scale).max(18.0);
    let bar = crate::geometry::flex::anchored(
        rect,
        Align2::LEFT_BOTTOM,
        Vec2::new(rect.width(), height),
        0.0,
    );
    if let Some(texture) = frost {
        canvas.frosted(texture, rect, bar, [0.0; 4]);
        canvas.fill(bar, 0.0, crate::vars::paint("sash-frost-tint"));
    } else {
        canvas.fill(bar, 0.0, shade(Shade::Scrim));
    }
    canvas.fill(
        crate::geometry::flex::anchored(
            bar,
            Align2::LEFT_TOP,
            Vec2::new(bar.width(), stroke::hairline()),
            0.0,
        ),
        0.0,
        crate::theme::stylesheet::color("raised"),
    );
    let size = height * 0.45;
    let pad = rect.width() * 0.05;
    if let Some(score) = rating {
        meta::star(
            canvas,
            assets,
            Pos2::new(bar.left() + pad + size * 0.45, bar.center().y),
            size * 0.47,
            score_colors(score).0,
        );
        let label = canvas.bold(&format!("{score:.1}"), size);
        let pos = Pos2::new(
            bar.left() + pad + size * 1.25,
            bar.center().y - label.size().y * 0.5,
        );
        canvas.text(&label, pos, text_primary());
    }
    if !caption.is_empty() {
        let label = canvas.bold(caption, size * 0.8);
        let pos = Pos2::new(
            bar.right() - pad - label.size().x,
            bar.center().y - label.size().y * 0.5,
        );
        canvas.text(&label, pos, crate::vars::paint("score-ink-dim"));
    }
    height / rect.height()
}

pub(super) fn sash_colors(status: PosterStatus) -> (Color32, Color32) {
    let ([r, g, b], [br, bg, bb]) = match status {
        PosterStatus::NewSeason => ([30, 130, 120], [100, 220, 210]),
        PosterStatus::NewEpisode => ([50, 110, 190], [160, 220, 255]),
        PosterStatus::InCinemas => ([170, 45, 50], [255, 130, 130]),
        PosterStatus::Upcoming => ([170, 100, 20], [255, 190, 90]),
        PosterStatus::NewRelease => ([160, 130, 40], [212, 175, 55]),
        PosterStatus::Premiere => ([120, 60, 170], [200, 150, 255]),
        PosterStatus::Finale => ([150, 50, 90], [240, 130, 180]),
        PosterStatus::Ended => ([70, 70, 75], [190, 190, 195]),
        PosterStatus::Cancelled => ([110, 40, 40], [210, 110, 110]),
        PosterStatus::MiniSeries => ([40, 100, 140], [130, 200, 240]),
    };
    (Color32::from_rgb(r, g, b), Color32::from_rgb(br, bg, bb))
}

pub(super) fn trending_colors() -> (Color32, Color32) {
    (
        crate::vars::paint("trending-fill"),
        crate::vars::paint("trending-text"),
    )
}

pub(super) fn award_colors(won: bool) -> (Color32, Color32) {
    if won {
        (
            crate::vars::paint("award-won-fill"),
            crate::vars::paint("award-won-text"),
        )
    } else {
        (
            crate::vars::paint("award-nominee-fill"),
            crate::vars::paint("award-nominee-text"),
        )
    }
}

pub(super) fn sash(
    canvas: &mut Canvas,
    rect: Rect,
    (inner, border): (Color32, Color32),
    label: &str,
    left: bool,
) {
    let width = rect.width();
    let length = width * 1.15;
    let height = width * 0.15;
    let (x, angle) = if left {
        (rect.left() + width * 0.2, -std::f32::consts::FRAC_PI_4)
    } else {
        (rect.right() - width * 0.2, std::f32::consts::FRAC_PI_4)
    };
    let center = Pos2::new(x, rect.top() + width * 0.2);
    let band = |inset: f32| Rect::from_center_size(center, Vec2::new(length, height - inset * 2.0));
    canvas.turned(center, angle, |canvas| {
        canvas.fill(
            band(0.0).translate(Vec2::new(height * 0.11, 0.0)),
            0.0,
            shade(Shade::Faint),
        );
        canvas.fill(band(0.0), 0.0, border);
        canvas.fill(band((height / 18.0).max(1.0)), 0.0, inner);
        canvas.fill(band(height * 0.12), 0.0, crate::vars::paint("sash-band"));
    });
    let size = (height * 0.44).min(height * 0.95 / (label.chars().count() as f32).powf(0.35));
    let text = canvas.bold(&label.to_uppercase(), size);
    for (offset, color) in [
        (Vec2::splat(size * 0.08), shade(Shade::Scrim)),
        (Vec2::ZERO, crate::vars::paint("score-shadow-ink")),
    ] {
        canvas.turned(center + offset, angle, |canvas| {
            canvas.centered(&text, center + offset, color);
        });
    }
}
