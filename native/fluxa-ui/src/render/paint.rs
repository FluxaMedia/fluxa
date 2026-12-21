use crate::*;

pub(crate) fn full_uv() -> Rect {
    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
}

pub(crate) fn today_iso() -> String {
    let days = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() / 86_400)
        .unwrap_or(0) as i64;
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

pub(crate) fn draw_text(
    painter: &crate::gfx::Painter,
    pos: Pos2,
    align: Align2,
    text: impl AsRef<str>,
    font: FontId,
    color: Color32,
    max_width: Option<f32>,
) -> Rect {
    let text = text.as_ref();
    let text = match max_width {
        Some(width) => truncate_to_width(painter, text, &font, width),
        None => text.to_owned(),
    };
    painter.text(pos, align, text, font, color)
}

const TRUNCATION_CACHE_LIMIT: usize = 4096;

thread_local! {
    static TRUNCATIONS: std::cell::RefCell<std::collections::HashMap<u64, String>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

pub(crate) fn truncate_to_width(
    painter: &crate::gfx::Painter,
    text: &str,
    font: &FontId,
    max_width: f32,
) -> String {
    use std::hash::{Hash, Hasher};
    if text.is_empty() || max_width <= 0.0 {
        return String::new();
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    font.size.to_bits().hash(&mut hasher);
    font.family.hash(&mut hasher);
    max_width.to_bits().hash(&mut hasher);
    painter.ctx().pixels_per_point().to_bits().hash(&mut hasher);
    crate::render::fonts::epoch().hash(&mut hasher);
    let key = hasher.finish();
    if let Some(cached) = TRUNCATIONS.with(|cache| cache.borrow().get(&key).cloned()) {
        return cached;
    }
    let truncated = truncate_uncached(painter, text, font, max_width);
    TRUNCATIONS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= TRUNCATION_CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(key, truncated.clone());
    });
    truncated
}

fn truncate_uncached(
    painter: &crate::gfx::Painter,
    text: &str,
    font: &FontId,
    max_width: f32,
) -> String {
    let full_width = painter
        .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
        .size()
        .x;
    if full_width <= max_width {
        return text.to_owned();
    }
    let ellipsis = "…";
    let boundaries = text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
        .collect::<Vec<_>>();
    let mut lower = 0usize;
    let mut upper = boundaries.len();
    while lower < upper {
        let middle = lower + (upper - lower) / 2;
        let prefix = &text[..boundaries[middle]];
        let candidate = format!("{prefix}{ellipsis}");
        let width = painter
            .layout_no_wrap(candidate, font.clone(), Color32::WHITE)
            .size()
            .x;
        if width <= max_width {
            lower = middle + 1;
        } else {
            upper = middle;
        }
    }
    let prefix_len = lower.saturating_sub(1);
    if prefix_len == 0 {
        ellipsis.to_owned()
    } else {
        format!("{}{ellipsis}", &text[..boundaries[prefix_len]])
    }
}

pub(crate) fn paint_vertical_gradient(
    painter: &crate::gfx::Painter,
    rect: Rect,
    top: Color32,
    bottom: Color32,
) {
    paint_gradient(painter, rect, [top, top, bottom, bottom]);
}

pub(crate) fn paint_gradient(painter: &crate::gfx::Painter, rect: Rect, colors: [Color32; 4]) {
    let mut mesh = crate::gfx::epaint::Mesh::default();
    for (position, color) in [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ]
    .into_iter()
    .zip(colors)
    {
        mesh.vertices.push(crate::gfx::epaint::Vertex {
            pos: position,
            uv: Pos2::ZERO,
            color,
        });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    painter.add(crate::gfx::Shape::mesh(mesh));
}

pub(crate) fn cover_uv(size: [u32; 2], destination: Rect) -> Rect {
    cover_uv_focus(size, destination, [0.5, 0.5])
}

pub(crate) fn framed_focus(size: [u32; 2], destination: Rect, profile: Option<&[f32]>) -> [f32; 2] {
    let image_aspect = size[0] as f32 / size[1].max(1) as f32;
    let destination_aspect = destination.width() / destination.height().max(1.0);
    match profile {
        Some(profile) if image_aspect > destination_aspect => [
            fluxa_artwork::framing_center(profile, destination_aspect / image_aspect),
            0.5,
        ],
        _ => [0.5, 0.5],
    }
}

pub(crate) fn cover_uv_focus(size: [u32; 2], destination: Rect, focus: [f32; 2]) -> Rect {
    let image_aspect = size[0] as f32 / size[1].max(1) as f32;
    let destination_aspect = destination.width() / destination.height().max(1.0);
    if image_aspect > destination_aspect {
        let visible_width = destination_aspect / image_aspect;
        let left = (focus[0] - visible_width * 0.5).clamp(0.0, 1.0 - visible_width);
        Rect::from_min_max(Pos2::new(left, 0.0), Pos2::new(left + visible_width, 1.0))
    } else {
        let visible_height = image_aspect / destination_aspect.max(f32::EPSILON);
        let top = (focus[1] - visible_height * 0.5).clamp(0.0, 1.0 - visible_height);
        Rect::from_min_max(Pos2::new(0.0, top), Pos2::new(1.0, top + visible_height))
    }
}

pub(crate) fn rating_logo(source: &str, score: &str) -> Option<&'static str> {
    let percent = score.trim_end_matches('%').trim().parse::<f32>().ok();
    Some(match source {
        "IMDb" => "imdb",
        "TMDB" => "tmdb",
        "Trakt" => "trakt",
        "Letterboxd" => "letterboxd",
        "MyAnimeList" => "mal",
        "MDBList" => "mdblist",
        "Metacritic" | "Metacritic Users" => "metacritic",
        "Rotten Tomatoes" => match percent {
            Some(value) if value >= 60.0 => "rt-tomato-fresh",
            Some(_) => "rt-tomato-rotten",
            None => "rt-tomato-empty",
        },
        "Audience" => match percent {
            Some(value) if value < 60.0 => "rt-popcorn-spilled",
            _ => "rt-popcorn-full",
        },
        _ => return None,
    })
}
