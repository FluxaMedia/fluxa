use crate::*;

pub const BACKDROP_IN: f32 = 0.9;
pub const OVERLAY_IN: f32 = 0.9;
pub const OVERLAY_OUT: f32 = 0.4;
const TITLE_DELAY: f32 = 0.25;
const TITLE_IN: f32 = 0.5;
const GENRES_DELAY: f32 = 0.1;
const GENRES_IN: f32 = 0.45;
const HOLD: f32 = 10.0;
const GENRES_OUT: f32 = 0.25;
const TITLE_OUT: f32 = 0.35;
const BACKDROP_OUT: f32 = 0.7;
const BLACK_HOLD: f32 = 0.3;
const TITLE_RISE: f32 = 18.0;
const GENRES_RISE: f32 = 12.0;
const MAX_SCALE: f32 = 1.08;
const MAX_PAN_X: f32 = 0.025;
const MAX_PAN_Y: f32 = 0.02;
const GENRE_ROWS: usize = 2;

pub const MOTION_COUNT: usize = 7;

const TITLE_AT: f32 = TITLE_DELAY;
const GENRES_AT: f32 = TITLE_AT + GENRES_DELAY;
const SETTLED: f32 = GENRES_AT + GENRES_IN;
const GENRES_OUT_AT: f32 = SETTLED + HOLD;
const TITLE_OUT_AT: f32 = GENRES_OUT_AT + GENRES_OUT;
const BACKDROP_OUT_AT: f32 = TITLE_OUT_AT + TITLE_OUT;
pub const SLIDE_SECONDS: f32 = BACKDROP_OUT_AT + BACKDROP_OUT + BLACK_HOLD;
pub const HOLD_AT: f32 = GENRES_OUT_AT;

#[derive(Clone, Debug, Default)]
pub struct AmbientView {
    pub backdrop: String,
    pub title: String,
    pub logo: Option<String>,
    pub genres: Vec<String>,
    pub elapsed: f32,
    pub motion: usize,
    pub overlay: f32,
    pub video: Option<crate::gfx::TextureId>}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timeline {
    pub backdrop: f32,
    pub title: f32,
    pub genres: f32,
}

fn ramp(elapsed: f32, start: f32, length: f32) -> f32 {
    ((elapsed - start) / length).clamp(0.0, 1.0)
}

pub fn timeline(elapsed: f32) -> Timeline {
    let backdrop = ramp(elapsed, 0.0, BACKDROP_IN) - ramp(elapsed, BACKDROP_OUT_AT, BACKDROP_OUT);
    let title = ramp(elapsed, TITLE_AT, TITLE_IN) - ramp(elapsed, TITLE_OUT_AT, TITLE_OUT);
    let genres = ramp(elapsed, GENRES_AT, GENRES_IN) - ramp(elapsed, GENRES_OUT_AT, GENRES_OUT);
    Timeline {
        backdrop: backdrop.clamp(0.0, 1.0),
        title: title.clamp(0.0, 1.0),
        genres: genres.clamp(0.0, 1.0),
    }
}

pub fn next_motion(previous: Option<usize>, roll: u64) -> usize {
    let pool = MOTION_COUNT - usize::from(previous.is_some());
    let pick = (roll % pool as u64) as usize;
    match previous {
        Some(previous) if pick >= previous => pick + 1,
        _ => pick,
    }
}

fn motion_path(index: usize) -> ([f32; 3], [f32; 3]) {
    let rest = [1.0, 0.0, 0.0];
    let full = |x: f32, y: f32| [MAX_SCALE, x, y];
    match index % MOTION_COUNT {
        0 => (rest, full(0.0, 0.0)),
        1 => (rest, full(-MAX_PAN_X, 0.0)),
        2 => (rest, full(MAX_PAN_X, 0.0)),
        3 => (rest, full(0.0, -MAX_PAN_Y)),
        4 => (full(0.0, 0.0), rest),
        5 => (rest, full(-MAX_PAN_X, -MAX_PAN_Y)),
        _ => (full(MAX_PAN_X, MAX_PAN_Y), rest),
    }
}

fn ease(value: f32) -> f32 {
    value * value * (3.0 - 2.0 * value)
}

fn ease_out(value: f32) -> f32 {
    1.0 - (1.0 - value).powi(3)
}

pub fn ken_burns(motion: usize, elapsed: f32) -> [f32; 3] {
    if crate::theme::motion::reduced() {
        return [1.0, 0.0, 0.0];
    }
    let (from, to) = motion_path(motion);
    let progress = ease((elapsed / SLIDE_SECONDS).clamp(0.0, 1.0));
    let mix = |index: usize| from[index] + (to[index] - from[index]) * progress;
    let scale = mix(0);
    let slack = (scale - 1.0) * 0.5;
    [
        scale,
        mix(1).clamp(-slack, slack),
        mix(2).clamp(-slack, slack),
    ]
}

fn crop(uv: Rect, motion: [f32; 3]) -> Rect {
    let [scale, pan_x, pan_y] = motion;
    let size = uv.size() / scale;
    let center = uv.center() + Vec2::new(pan_x * uv.width(), pan_y * uv.height());
    crate::gfx::rect_around(center, size)
}

struct Sizes {
    genres: f32,
    title: f32,
    logo: Vec2,
}

/// Text follows the short side, so it does not outgrow the width of a phone held upright. The logo
/// gets more of that width.
fn sizes(width: f32, height: f32) -> Sizes {
    let short = width.min(height);
    let logo_width = if height > width { 0.62 } else { 0.36 };
    Sizes {
        genres: (short * 0.034).clamp(14.0, 34.0),
        title: (short * 0.085).clamp(24.0, 84.0),
        logo: Vec2::new(width * logo_width, height * 0.2),
    }
}

/// Breaks the genres between words into at most `GENRE_ROWS` rows and leaves out what is left.
fn genre_rows(genres: &[String], width: f32, mut measure: impl FnMut(&str) -> f32) -> Vec<String> {
    let mut rows: Vec<String> = Vec::new();
    for genre in genres {
        if let Some(row) = rows.last_mut() {
            let longer = format!("{row}  •  {genre}");
            if measure(&longer) <= width {
                *row = longer;
                continue;
            }
        }
        if rows.len() == GENRE_ROWS {
            break;
        }
        rows.push(genre.clone());
    }
    rows
}

pub fn ambient_nodes(
    context: &crate::gfx::Context,
    viewport: Viewport,
    view: &AmbientView,
    assets: &mut impl HomeAssets,
    shaper: &crate::skin::SharedShaper,
) -> Vec<(u32, fluxa_scene::Node)> {
    use fluxa_scene::{Fill, Node, Primitive, Rgba};
    use fluxa_text::{Align, Style};
    let layer = 1 << 29;
    let screen = crate::gfx::rect_at(Pos2::ZERO, Vec2::new(viewport.width + viewport.side_inset, viewport.height));
    let overlay = view.overlay.clamp(0.0, 1.0);
    let stage = timeline(view.elapsed);
    let fade = ease(stage.backdrop) * overlay;
    let white = |alpha: f32| Rgba([255, 255, 255, (alpha.clamp(0.0, 1.0) * 255.0) as u8]);
    let mut nodes = Vec::new();
    let mut add = |slot: u32, node: Node| nodes.push((slot, node));
    add(
        0,
        crate::skin::scene_quad(
            layer,
            screen,
            screen,
            Fill::Solid(Rgba([0, 0, 0, (overlay * 255.0) as u8])),
            None,
        ),
    );
    let size = assets.texture_size(Some(&view.backdrop));
    let picture = match (view.video, assets.cached_texture(Some(&view.backdrop)), size) {
        (Some(video), _, _) if video != crate::DOM_TRAILER => {
            let uv = crate::render::paint::cover_uv([1920, 1080], screen);
            Some((video, uv))
        }
        (None, Some(texture), Some(size)) => Some((
            texture,
            crop(crate::cover_uv(size, screen), ken_burns(view.motion, view.elapsed)),
        )),
        _ => None};
    if let Some((texture, uv)) = picture {
        add(
            1,
            crate::skin::scene_quad(
                layer + 1,
                screen,
                screen,
                Fill::Solid(white(fade)),
                Some((texture, fluxa_scene::Rect::new(uv.min.x, uv.min.y, uv.width(), uv.height()))),
            ),
        );
        let shade = |alpha: f32| Rgba([0, 0, 0, (alpha * fade) as u8]);
        add(
            2,
            crate::skin::scene_quad(
                layer + 2,
                screen,
                screen,
                Fill::linear(&[(0.0, shade(70.0)), (1.0, shade(225.0))], 180.0),
                None,
            ),
        );
    }
    let margin = (viewport.width * 0.06).max(32.0);
    let width = viewport.width - margin * 2.0;
    let sizes = sizes(viewport.width, viewport.height);
    let genres_size = sizes.genres;
    let title_size = sizes.title;
    let genres_y = screen.bottom() - viewport.height * 0.1;
    let title_bottom = genres_y - genres_size * 1.6;
    let title_alpha = ease(stage.title) * overlay;
    let title_rise = (1.0 - ease_out(stage.title)) * TITLE_RISE;
    let logo = view.logo.as_deref().filter(|url| !url.trim().is_empty());
    let logo_bounds = sizes.logo;
    let logo_target = crate::artwork_target_size(logo_bounds, context.pixels_per_point());
    let logo_texture = assets.texture_for(logo, logo_target, ArtworkPriority::Hero);
    if let Some((texture, [width, height])) = logo_texture.zip(assets.texture_size(logo)) {
        let aspect = width as f32 / height.max(1) as f32;
        let size = if logo_bounds.y * aspect > logo_bounds.x {
            Vec2::new(logo_bounds.x, logo_bounds.x / aspect)
        } else {
            Vec2::new(logo_bounds.y * aspect, logo_bounds.y)
        };
        let rect = crate::gfx::rect_at(Pos2::new(margin, title_bottom + title_rise - size.y), size);
        add(
            3,
            crate::skin::scene_quad(
                layer + 3,
                screen,
                rect,
                Fill::Solid(white(title_alpha)),
                Some((texture, fluxa_scene::Rect::new(0.0, 0.0, 1.0, 1.0))),
            ),
        );
    }
    let titled = logo.is_none_or(|url| assets.artwork_failed(Some(url), logo_target));
    let line = |size: f32, weight: f32| Style {
        size,
        weight,
        line_height: None,
        italic: false,
        tracking: 0.0,
        family: None,
        align: Align::Start,
        lines: 1,
    };
    let mut text = |slot: u32, content: &str, size: f32, weight: f32, bottom: f32, color: Rgba| {
        let shaped = shaper.lock().unwrap().shape(
            content,
            line(size, weight),
            Some(width),
        );
        add(
            slot,
            Node {
                layer: layer + 3,
                clip: crate::skin::scene_rect(screen),
                rounded: None,
                primitive: Primitive::Text {
                    origin: [margin, bottom - shaped.height],
                    shaped,
                    color,
                    scale: 1.0,
                }},
        );
    };
    if titled && !view.title.is_empty() {
        text(3, &view.title, title_size, 700.0, title_bottom + title_rise, white(title_alpha));
    }
    let rows = genre_rows(&view.genres, width, |joined| {
        shaper.lock().unwrap().measure(joined, line(genres_size, 500.0), None).0
    });
    let alpha = ease(stage.genres) * overlay;
    let rise = (1.0 - ease_out(stage.genres)) * GENRES_RISE;
    let mut ink = crate::skin::rgba(crate::vars::paint("ambient-subtitle"));
    ink.0[3] = (f32::from(ink.0[3]) * alpha) as u8;
    for (slot, row) in (4..).zip(&rows) {
        let below = (slot - 4) as f32 * genres_size * 1.5;
        text(slot, row, genres_size, 500.0, genres_y + rise + genres_size * 0.6 + below, ink);
    }
    context.request_repaint();
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upright_phones_get_phone_sized_text() {
        let phone = sizes(411.0, 918.0);
        assert!(phone.genres < 18.0, "{}", phone.genres);
        assert!(phone.title < 40.0, "{}", phone.title);
        assert!(phone.logo.x > 411.0 * 0.5);
        let tv = sizes(960.0, 540.0);
        assert_eq!(tv.genres, 540.0 * 0.034);
        assert_eq!(tv.title, 540.0 * 0.085);
        assert_eq!(tv.logo, Vec2::new(960.0 * 0.36, 540.0 * 0.2));
    }

    #[test]
    fn genres_wrap_between_words() {
        let genres = ["Animation", "Action", "Drama", "Comedy", "Crime"].map(str::to_owned);
        let rows = |width| genre_rows(&genres, width, |text| text.chars().count() as f32);
        assert_eq!(rows(100.0), ["Animation  •  Action  •  Drama  •  Comedy  •  Crime"]);
        assert_eq!(rows(31.0), ["Animation  •  Action  •  Drama", "Comedy  •  Crime"]);
        assert_eq!(rows(22.0), ["Animation  •  Action", "Drama  •  Comedy"]);
        assert!(genre_rows(&[], 100.0, |_| 0.0).is_empty());
    }

    #[test]
    fn text_arrives_after_the_backdrop_starts() {
        let early = timeline(0.2);
        assert!(early.backdrop > 0.0);
        assert_eq!(early.title, 0.0);
        let later = timeline(1.0);
        assert_eq!(later.title, 1.0);
        assert_eq!(later.genres, 1.0);
    }

    #[test]
    fn everything_is_dark_before_the_next_slide() {
        let end = timeline(SLIDE_SECONDS - 0.01);
        assert_eq!(end.backdrop, 0.0);
        assert_eq!(end.title, 0.0);
        assert_eq!(end.genres, 0.0);
    }

    #[test]
    fn motion_never_repeats() {
        for previous in 0..MOTION_COUNT {
            for roll in 0..50 {
                let next = next_motion(Some(previous), roll);
                assert_ne!(next, previous);
                assert!(next < MOTION_COUNT);
            }
        }
    }

    #[test]
    fn pan_stays_inside_the_zoomed_image() {
        for motion in 0..MOTION_COUNT {
            for step in 0..=20 {
                let [scale, x, y] = ken_burns(motion, SLIDE_SECONDS * step as f32 / 20.0);
                assert!(scale >= 1.0 && scale <= MAX_SCALE);
                assert!(x.abs() <= (scale - 1.0) * 0.5 + f32::EPSILON);
                assert!(y.abs() <= (scale - 1.0) * 0.5 + f32::EPSILON);
            }
        }
    }
}
