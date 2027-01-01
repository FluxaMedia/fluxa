use taffy::prelude::*;
use taffy::{GridTemplateComponent, GridTemplateRepetition, RepetitionCount};

const MOST_REPEATS: u16 = 100;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(crate) struct GridRules {
    pub display: Option<bool>,
    pub columns: Option<&'static str>,
    pub rows: Option<&'static str>,
    pub areas: Option<&'static str>,
    pub auto_columns: Option<&'static str>,
    pub auto_rows: Option<&'static str>,
    pub flow: Option<&'static str>,
    pub column: Option<&'static str>,
    pub row: Option<&'static str>,
    pub area: Option<&'static str>,
    pub justify_items: Option<&'static str>,
    pub justify_self: Option<&'static str>,
}

impl GridRules {
    pub fn over(self, base: Self) -> Self {
        Self {
            display: self.display.or(base.display),
            columns: self.columns.or(base.columns),
            rows: self.rows.or(base.rows),
            areas: self.areas.or(base.areas),
            auto_columns: self.auto_columns.or(base.auto_columns),
            auto_rows: self.auto_rows.or(base.auto_rows),
            flow: self.flow.or(base.flow),
            column: self.column.or(base.column),
            row: self.row.or(base.row),
            area: self.area.or(base.area),
            justify_items: self.justify_items.or(base.justify_items),
            justify_self: self.justify_self.or(base.justify_self),
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq)]
pub(crate) struct Tracks {
    pub columns: Vec<GridTemplateComponent<String>>,
    pub rows: Vec<GridTemplateComponent<String>>,
    pub auto_columns: Vec<TrackSizingFunction>,
    pub auto_rows: Vec<TrackSizingFunction>,
    pub flow: GridAutoFlow,
    pub justify_items: Option<AlignItems>,
}

impl Tracks {
    pub fn of(rules: &GridRules) -> Self {
        let template = |value: Option<&str>| value.and_then(template).unwrap_or_default();
        let implicit = |value: Option<&str>| value.and_then(plain_tracks).unwrap_or_default();
        Self {
            columns: template(rules.columns),
            rows: template(rules.rows),
            auto_columns: implicit(rules.auto_columns),
            auto_rows: implicit(rules.auto_rows),
            flow: rules.flow.and_then(flow).unwrap_or_default(),
            justify_items: rules.justify_items.and_then(alignment),
        }
    }
}

pub(crate) type Cell = (Line<GridPlacement>, Line<GridPlacement>);

pub(crate) fn cell(rules: &GridRules, areas: Option<&str>) -> Cell {
    let open = Line {
        start: GridPlacement::Auto,
        end: GridPlacement::Auto,
    };
    let (mut column, mut row) = (open.clone(), open.clone());
    if let Some(area) = rules.area {
        if area.contains('/') {
            let mut sides = area
                .split('/')
                .map(|side| placement(side).unwrap_or(GridPlacement::Auto));
            let mut side = || sides.next().unwrap_or(GridPlacement::Auto);
            let (top, left, bottom, right) = (side(), side(), side(), side());
            (column, row) = (
                Line {
                    start: left,
                    end: right,
                },
                Line {
                    start: top,
                    end: bottom,
                },
            );
        } else if let Some([top, left, bottom, right]) = areas.and_then(|areas| named(areas, area))
        {
            (column, row) = (
                Line {
                    start: line(left),
                    end: line(right),
                },
                Line {
                    start: line(top),
                    end: line(bottom),
                },
            );
        }
    }
    if let Some(value) = rules.column.and_then(placed) {
        column = value;
    }
    if let Some(value) = rules.row.and_then(placed) {
        row = value;
    }
    (column, row)
}

pub(crate) fn alignment(value: &str) -> Option<AlignItems> {
    match value {
        "start" | "flex-start" => Some(AlignItems::START),
        "center" => Some(AlignItems::CENTER),
        "end" | "flex-end" => Some(AlignItems::END),
        "stretch" => Some(AlignItems::STRETCH),
        _ => None,
    }
}

pub(crate) fn known(property: &str, value: &str) -> bool {
    match property {
        "grid-template-columns" | "grid-template-rows" => template(value).is_some(),
        "grid-auto-columns" | "grid-auto-rows" => plain_tracks(value).is_some(),
        "grid-template-areas" => rows_of(value).is_some(),
        "grid-auto-flow" => flow(value).is_some(),
        "grid-column" | "grid-row" => placed(value).is_some(),
        "grid-area" if value.contains('/') => {
            value.split('/').count() <= 4 && value.split('/').all(|side| placement(side).is_some())
        }
        "grid-area" => value.split_whitespace().count() == 1,
        "justify-items" | "justify-self" => alignment(value).is_some(),
        _ => false,
    }
}

fn flow(value: &str) -> Option<GridAutoFlow> {
    match value.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["row"] => Some(GridAutoFlow::Row),
        ["column"] => Some(GridAutoFlow::Column),
        ["dense"] | ["row", "dense"] => Some(GridAutoFlow::RowDense),
        ["column", "dense"] => Some(GridAutoFlow::ColumnDense),
        _ => None,
    }
}

fn placement(side: &str) -> Option<GridPlacement> {
    let words: Vec<&str> = side.split_whitespace().collect();
    match words.as_slice() {
        ["auto"] => Some(GridPlacement::Auto),
        ["span", count] => count
            .parse()
            .ok()
            .filter(|count| *count > 0)
            .map(GridPlacement::Span),
        [number] => number
            .parse::<i16>()
            .ok()
            .filter(|number| *number != 0)
            .map(line),
        _ => None,
    }
}

fn placed(value: &str) -> Option<Line<GridPlacement>> {
    let mut sides = value.split('/');
    let start = placement(sides.next()?)?;
    let end = match sides.next() {
        Some(side) => placement(side)?,
        None => GridPlacement::Auto,
    };
    sides.next().is_none().then_some(Line { start, end })
}

fn rows_of(areas: &str) -> Option<Vec<Vec<&str>>> {
    let parts: Vec<&str> = areas.split(['"', '\'']).collect();
    if parts.len() % 2 == 0 || parts.iter().step_by(2).any(|gap| !gap.trim().is_empty()) {
        return None;
    }
    let rows: Vec<Vec<&str>> = parts
        .iter()
        .skip(1)
        .step_by(2)
        .map(|row| row.split_whitespace().collect())
        .collect();
    let width = rows.first()?.len();
    (width > 0 && rows.iter().all(|row| row.len() == width)).then_some(rows)
}

fn named(areas: &str, name: &str) -> Option<[i16; 4]> {
    let rows = rows_of(areas)?;
    let mut bounds: Option<[usize; 4]> = None;
    for (y, row) in rows.iter().enumerate() {
        for (x, _) in row.iter().enumerate().filter(|(_, cell)| **cell == name) {
            let [top, left, bottom, right] = bounds.unwrap_or([y, x, y, x]);
            bounds = Some([top.min(y), left.min(x), bottom.max(y), right.max(x)]);
        }
    }
    let [top, left, bottom, right] = bounds?;
    Some([top, left, bottom + 1, right + 1].map(|edge| edge as i16 + 1))
}

fn words(value: &str, by: char) -> Vec<&str> {
    let mut depth = 0;
    value
        .split(|ch: char| {
            depth += match ch {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            depth == 0 && (ch == by || by == ' ' && ch.is_whitespace())
        })
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .collect()
}

fn call<'a>(word: &'a str, name: &str) -> Option<&'a str> {
    word.strip_prefix(name)?
        .strip_prefix('(')?
        .strip_suffix(')')
}

fn breadth(word: &str) -> Option<LengthPercentage> {
    if let Some(share) = word.strip_suffix('%') {
        return share
            .parse::<f32>()
            .ok()
            .map(|share| LengthPercentage::percent(share / 100.0));
    }
    word.strip_suffix("px")
        .unwrap_or(word)
        .parse()
        .ok()
        .map(LengthPercentage::length)
}

fn track(word: &str) -> Option<TrackSizingFunction> {
    if let Some(inner) = call(word, "minmax") {
        let [low, high] = words(inner, ',')[..] else {
            return None;
        };
        let low = match low {
            "auto" => MinTrackSizingFunction::auto(),
            "min-content" => MinTrackSizingFunction::min_content(),
            "max-content" => MinTrackSizingFunction::max_content(),
            other => breadth(other)?.into(),
        };
        let high = match high {
            "auto" => MaxTrackSizingFunction::auto(),
            "min-content" => MaxTrackSizingFunction::min_content(),
            "max-content" => MaxTrackSizingFunction::max_content(),
            other => match other.strip_suffix("fr") {
                Some(share) => fr(share.parse::<f32>().ok()?),
                None => breadth(other)?.into(),
            },
        };
        return Some(minmax(low, high));
    }
    if let Some(inner) = call(word, "fit-content") {
        return breadth(inner).map(fit_content);
    }
    Some(match word {
        "auto" => auto(),
        "min-content" => min_content(),
        "max-content" => max_content(),
        other => match other.strip_suffix("fr") {
            Some(share) => minmax(length(0.0), fr(share.parse::<f32>().ok()?)),
            None => {
                let size = breadth(other)?;
                minmax(size.into(), size.into())
            }
        },
    })
}

fn plain_tracks(value: &str) -> Option<Vec<TrackSizingFunction>> {
    let tracks: Option<Vec<_>> = words(value, ' ').into_iter().map(track).collect();
    tracks.filter(|tracks| !tracks.is_empty())
}

fn template(value: &str) -> Option<Vec<GridTemplateComponent<String>>> {
    let mut template = Vec::new();
    for word in words(value, ' ') {
        let Some(inner) = call(word, "repeat") else {
            template.push(GridTemplateComponent::Single(track(word)?));
            continue;
        };
        let (count, tracks) = inner.split_once(',')?;
        let count = match count.trim() {
            "auto-fill" => RepetitionCount::AutoFill,
            "auto-fit" => RepetitionCount::AutoFit,
            other => RepetitionCount::Count(
                other
                    .parse()
                    .ok()
                    .filter(|count| (1..=MOST_REPEATS).contains(count))?,
            ),
        };
        let tracks = plain_tracks(tracks)?;
        template.push(GridTemplateComponent::Repeat(GridTemplateRepetition {
            count,
            line_names: vec![Vec::new(); tracks.len() + 1],
            tracks,
        }));
    }
    (!template.is_empty()).then_some(template)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_place_a_box_across_the_cells_that_carry_its_name() {
        let areas = "\"head head\" \"nav main\"";
        assert_eq!(named(areas, "head"), Some([1, 1, 2, 3]));
        assert_eq!(named(areas, "main"), Some([2, 2, 3, 3]));
        assert!(!known("grid-template-areas", "\"a b\" \"c\""));
    }
}
