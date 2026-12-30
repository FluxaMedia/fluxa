use super::*;

pub(super) fn parse_paint(text: &str) -> Option<Paint> {
    if let Some(hex) = text.strip_prefix('#') {
        let doubled: String;
        let hex = if matches!(hex.len(), 3 | 4) {
            doubled = hex.chars().flat_map(|digit| [digit; 2]).collect();
            &doubled
        } else {
            hex
        };
        let value = u32::from_str_radix(hex, 16).ok()?;
        return match hex.len() {
            6 => Some(Paint::Rgba(Color32::from_rgb(
                (value >> 16) as u8,
                (value >> 8) as u8,
                value as u8,
            ))),
            8 => Some(Paint::Rgba(Color32::from_rgba_unmultiplied(
                (value >> 24) as u8,
                (value >> 16) as u8,
                (value >> 8) as u8,
                value as u8,
            ))),
            _ => None,
        };
    }
    if let Some(color) = parse_function_color(text) {
        return Some(Paint::Rgba(color));
    }
    match text {
        "transparent" => return Some(Paint::Rgba(Color32::TRANSPARENT)),
        "white" => return Some(Paint::Rgba(Color32::WHITE)),
        "black" => return Some(Paint::Rgba(Color32::BLACK)),
        _ => {}
    }
    if let Some(alpha) = text.strip_prefix("ink/") {
        let level = match alpha {
            "faint" => tone::faint(),
            "soft" => tone::soft(),
            "raised" => tone::raised(),
            "strong" => tone::strong(),
            "dim" => tone::dim(),
            "muted" => tone::muted(),
            "subtle" => tone::subtle(),
            "body" => tone::body(),
            "text" => tone::text(),
            "full" => tone::full(),
            number => number.parse().ok()?,
        };
        return Some(Paint::Ink(level));
    }
    if let Some(name) = text
        .strip_prefix("var(--")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return Some(Paint::Var(name.trim().to_owned()));
    }
    if let Some(inner) = text
        .strip_prefix("color-mix(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return parse_mix(inner);
    }
    let (name, factor) = match text.split_once('*') {
        Some((name, factor)) => (name, factor.parse().ok()?),
        None => (text, 1.0),
    };
    Some(Paint::Named(name.to_owned(), factor))
}

const NAMED: &[&str] = &[
    "accent",
    "accent.foreground",
    "background",
    "danger",
    "surface.raised",
    "text.muted",
    "text.primary",
    "text.secondary",
    "theme.border",
    "theme.button.border",
    "theme.button.primary",
    "theme.button.primary.text",
    "theme.input.background",
    "theme.input.border",
    "theme.input.border.focus",
    "theme.settings.description",
    "theme.settings.description.compact",
    "theme.surface",
    "theme.toggle.knob.on",
];

pub(super) fn known_paint(paint: &Paint) -> bool {
    match paint {
        Paint::Named(name, _) => NAMED.contains(&name.as_str()),
        Paint::Mix(first, _, second) => known_paint(first) && known_paint(second),
        _ => true,
    }
}

pub(super) fn split_commas(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim());
    parts
}

pub(super) fn mix_stop(text: &str) -> Option<(Paint, Option<f32>)> {
    match text.rsplit_once(' ') {
        Some((color, percent)) if percent.ends_with('%') => Some((
            parse_paint(color.trim())?,
            Some(percent.trim_end_matches('%').parse::<f32>().ok()? / 100.0),
        )),
        _ => Some((parse_paint(text)?, None)),
    }
}

pub(super) fn parse_mix(inner: &str) -> Option<Paint> {
    let parts = split_commas(inner);
    let [method, first, second] = parts.as_slice() else {
        return None;
    };
    if !method.starts_with("in ") {
        return None;
    }
    let (first, first_share) = mix_stop(first)?;
    let (second, second_share) = mix_stop(second)?;
    let share = first_share.or(second_share.map(|share| 1.0 - share))?;
    Some(Paint::Mix(Box::new(first), share, Box::new(second)))
}

pub(super) fn mix_colors(a: Color32, share: f32, b: Color32) -> Color32 {
    let a = a.to_array().map(|c| c as f32);
    let b = b.to_array().map(|c| c as f32);
    let blended = [0, 1, 2, 3].map(|i| a[i] * share + b[i] * (1.0 - share));
    Color32::from_rgba_premultiplied(
        blended[0].round() as u8,
        blended[1].round() as u8,
        blended[2].round() as u8,
        blended[3].round() as u8,
    )
}

pub(super) fn parse_function_color(text: &str) -> Option<Color32> {
    let inner = text
        .strip_prefix("rgba(")
        .or_else(|| text.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<f32> = inner
        .split([',', ' ', '/'])
        .filter(|part| !part.is_empty())
        .map(|part| match part.strip_suffix('%') {
            Some(percent) => percent.parse::<f32>().map(|v| v / 100.0),
            None => part.parse(),
        })
        .collect::<Result<_, _>>()
        .ok()?;
    let [r, g, b] =
        [*parts.first()?, *parts.get(1)?, *parts.get(2)?].map(|c| c.clamp(0.0, 255.0) as u8);
    let alpha = (parts.get(3).copied().unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(Color32::from_rgba_unmultiplied(r, g, b, alpha))
}

pub(super) fn resolve_paint(paint: &Paint) -> Color32 {
    resolve_paint_at(paint, 0)
}

pub(super) fn resolve_paint_at(paint: &Paint, depth: u8) -> Color32 {
    match paint {
        Paint::Var(name) => scoped::lookup(name)
            .or_else(|| crate::vars::raw(name))
            .filter(|_| depth < 4)
            .and_then(|value| parse_paint(value.trim()))
            .map_or(Color32::MAGENTA, |inner| {
                resolve_paint_at(&inner, depth + 1)
            }),
        Paint::Mix(first, share, second) => mix_colors(
            resolve_paint_at(first, depth),
            *share,
            resolve_paint_at(second, depth),
        ),
        Paint::Rgba(color) => *color,
        Paint::Ink(level) => ink(*level),
        Paint::Named(name, factor) => {
            let color = match name.as_str() {
                "background" => background(),
                "theme.settings.description" => ink(crate::vars::byte("settings-swatch-alpha")),
                "theme.settings.description.compact" => {
                    ink(crate::vars::byte("settings-swatch-alpha-compact"))
                }
                "theme.surface" => crate::geometry::metrics::theme().surface,
                "theme.border" => crate::geometry::metrics::theme().border,
                "theme.input.background" => crate::geometry::metrics::theme().input_background,
                "theme.input.border" => crate::geometry::metrics::theme().input_border,
                "theme.input.border.focus" => crate::geometry::metrics::theme()
                    .input_border_focus
                    .unwrap_or_else(accent),
                "theme.toggle.knob.on" => {
                    if crate::geometry::metrics::theme().accent_foreground
                        == crate::geometry::metrics::theme().text_primary
                    {
                        crate::geometry::metrics::theme().text_primary
                    } else {
                        crate::geometry::metrics::theme().background
                    }
                }
                "theme.button.primary" => crate::geometry::metrics::theme().button_primary,
                "theme.button.primary.text" => {
                    crate::geometry::metrics::theme().button_primary_text
                }
                "theme.button.border" => {
                    Color32::from_white_alpha(crate::vars::byte("button-border"))
                }
                "text.primary" => text_primary(),
                "accent" => accent(),
                "danger" => danger_color(),
                "accent.foreground" => crate::geometry::metrics::theme().accent_foreground,
                "surface.raised" => crate::geometry::metrics::theme().surface_raised,
                "text.secondary" => crate::geometry::metrics::theme().text_secondary,
                "text.muted" => crate::geometry::metrics::theme().text_muted,
                _ => Color32::MAGENTA,
            };
            if *factor == 1.0 {
                color
            } else {
                color.gamma_multiply(*factor)
            }
        }
    }
}
