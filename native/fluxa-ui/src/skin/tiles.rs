use crate::gfx::{Pos2, Rect, Vec2};

const MOST: usize = 400;

#[derive(Clone, Copy)]
enum Span {
    Auto,
    Px(f32),
    Share(f32),
}

fn span(word: &str) -> Option<Span> {
    if word == "auto" {
        return Some(Span::Auto);
    }
    if let Some(share) = word.strip_suffix('%') {
        return share
            .parse::<f32>()
            .ok()
            .map(|share| Span::Share(share / 100.0));
    }
    word.strip_suffix("px")
        .unwrap_or(word)
        .parse()
        .ok()
        .map(Span::Px)
}

fn scaled(area: Vec2, natural: Vec2, size: &str) -> Option<Vec2> {
    let ratio = |pick: fn(f32, f32) -> f32| {
        natural * pick(area.x / natural.x.max(1.0), area.y / natural.y.max(1.0))
    };
    let words: Vec<&str> = size.split_whitespace().collect();
    let (width, height) = match words.as_slice() {
        ["cover"] => return Some(ratio(f32::max)),
        ["contain"] => return Some(ratio(f32::min)),
        [one] => (span(one)?, Span::Auto),
        [one, two] => (span(one)?, span(two)?),
        _ => return None,
    };
    let along = |span, full: f32| match span {
        Span::Auto => None,
        Span::Px(px) => Some(px),
        Span::Share(share) => Some(full * share),
    };
    Some(match (along(width, area.x), along(height, area.y)) {
        (Some(x), Some(y)) => Vec2::new(x, y),
        (Some(x), None) => Vec2::new(x, x * natural.y / natural.x.max(1.0)),
        (None, Some(y)) => Vec2::new(y * natural.x / natural.y.max(1.0), y),
        (None, None) => natural,
    })
}

fn offset(spare: Vec2, position: &str) -> Option<Vec2> {
    let named = |word: &str| match word {
        "left" | "top" => Some(Span::Share(0.0)),
        "center" => Some(Span::Share(0.5)),
        "right" | "bottom" => Some(Span::Share(1.0)),
        other => span(other),
    };
    let words: Vec<&str> = position.split_whitespace().collect();
    let (x, y) = match words.as_slice() {
        [one @ ("top" | "bottom")] => (Span::Share(0.5), named(one)?),
        [one] => (named(one)?, Span::Share(0.5)),
        [one @ ("top" | "bottom"), two] => (named(two)?, named(one)?),
        [one, two @ ("left" | "right")] => (named(two)?, named(one)?),
        [one, two] => (named(one)?, named(two)?),
        _ => return None,
    };
    let along = |span, spare: f32| match span {
        Span::Auto => 0.0,
        Span::Px(px) => px,
        Span::Share(share) => spare * share,
    };
    Some(Vec2::new(along(x, spare.x), along(y, spare.y)))
}

fn repeats(repeat: &str) -> Option<(bool, bool)> {
    match repeat {
        "repeat" => Some((true, true)),
        "repeat-x" => Some((true, false)),
        "repeat-y" => Some((false, true)),
        "no-repeat" => Some((false, false)),
        _ => None,
    }
}

pub(crate) fn known(property: &str, value: &str) -> bool {
    let unit = Vec2::splat(1.0);
    match property {
        "background-size" => scaled(unit, unit, value).is_some(),
        "background-position" => offset(unit, value).is_some(),
        _ => repeats(value).is_some(),
    }
}

pub(crate) fn tiles(
    area: Rect,
    natural: Vec2,
    size: Option<&str>,
    position: Option<&str>,
    repeat: Option<&str>,
) -> Vec<Rect> {
    let tile = size
        .and_then(|size| scaled(area.size(), natural, size))
        .unwrap_or(natural);
    if tile.x < 1.0 || tile.y < 1.0 {
        return Vec::new();
    }
    let shift = position
        .and_then(|position| offset(area.size() - tile, position))
        .unwrap_or(Vec2::ZERO);
    let (across, down) = repeat.and_then(repeats).unwrap_or((true, true));
    let starts = |repeats: bool, from: f32, step: f32, low: f32, high: f32| {
        if !repeats {
            return vec![from];
        }
        let first = from - ((from - low) / step).ceil() * step;
        (0..MOST)
            .map(|index| first + index as f32 * step)
            .take_while(|at| *at < high)
            .collect()
    };
    let columns = starts(across, area.min.x + shift.x, tile.x, area.min.x, area.max.x);
    let rows = starts(down, area.min.y + shift.y, tile.y, area.min.y, area.max.y);
    rows.iter()
        .flat_map(|&y| {
            columns
                .iter()
                .map(move |&x| Rect::from_min_size(Pos2::new(x, y), tile))
        })
        .take(MOST)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeating_picture_covers_the_box_from_its_position() {
        let area = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 40.0));
        let row = tiles(
            area,
            Vec2::new(40.0, 40.0),
            None,
            Some("center"),
            Some("repeat-x"),
        );
        let lefts: Vec<f32> = row.iter().map(|tile| tile.min.x).collect();
        assert_eq!(lefts, [-10.0, 30.0, 70.0]);
        let one = tiles(
            area,
            Vec2::new(40.0, 40.0),
            Some("50% 20px"),
            Some("right bottom"),
            Some("no-repeat"),
        );
        assert_eq!(
            one,
            [Rect::from_min_size(
                Pos2::new(50.0, 20.0),
                Vec2::new(50.0, 20.0)
            )]
        );
    }
}
