use super::painted::Zoom;
use super::*;

const SWEEP: f32 = 0.5;
const GRAIN: f32 = 0.4;
pub(super) const SECONDS: f32 = 1.0;
const TILE: f32 = 10.0;
const MOST_TILES: f32 = 360.0;
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(6);

thread_local! {
    static MARKED: RefCell<Vec<(u64, web_time::Instant)>> = const { RefCell::new(Vec::new()) };
}

pub fn crumble(id: &str) {
    let name = crate::util::fast::hash(id);
    MARKED.with_borrow_mut(|marked| {
        marked.retain(|mark| mark.0 != name);
        marked.push((name, web_time::Instant::now()));
    });
}

pub(super) struct Doomed {
    parent: usize,
    name: u64,
    widget: usize,
    parts: Vec<Node>,
}

fn marked() -> Vec<u64> {
    MARKED.with_borrow_mut(|marked| {
        marked.retain(|mark| mark.1.elapsed() < PATIENCE);
        marked.iter().map(|mark| mark.0).collect()
    })
}

fn find<'a>(
    widgets: &'a [Widget],
    parent: usize,
    names: &[u64],
    found: &mut Vec<(usize, u64, &'a Widget)>,
) {
    for widget in widgets {
        match widget.flight.filter(|name| names.contains(name)) {
            Some(name) => found.push((parent, name, widget)),
            None => find(&widget.children, widget.id, names, found),
        }
    }
}

pub(super) fn doomed(roots: &[Widget], drawn: u64) -> Vec<Doomed> {
    let names = marked();
    if names.is_empty() || crate::theme::motion::reduced() {
        return Vec::new();
    }
    let mut found = Vec::new();
    find(roots, 0, &names, &mut found);
    found
        .into_iter()
        .filter_map(|(parent, name, widget)| {
            let parts = Ghost::parts(&widget.painted, &widget.children, drawn);
            (!parts.is_empty()).then_some(Doomed {
                parent,
                name,
                widget: widget.id,
                parts,
            })
        })
        .collect()
}

pub(super) fn settle(roots: &[Widget], doomed: Vec<Doomed>, ghosts: &mut Vec<Ghost>) {
    if doomed.is_empty() {
        return;
    }
    let names: Vec<u64> = doomed.iter().map(|card| card.name).collect();
    let mut left = Vec::new();
    find(roots, 0, &names, &mut left);
    for card in doomed {
        if left
            .iter()
            .any(|&(parent, name, _)| parent == card.parent && name == card.name)
        {
            continue;
        }
        MARKED.with_borrow_mut(|marked| marked.retain(|mark| mark.0 != card.name));
        ghosts.push(Ghost::dust(card.widget, card.parts));
    }
}

fn noise(column: u32, row: u32, salt: u32) -> f32 {
    let mut seed = column.wrapping_mul(0x9E37_79B1)
        ^ row.wrapping_mul(0x85EB_CA77)
        ^ salt.wrapping_mul(0xC2B2_AE3D);
    seed ^= seed >> 15;
    seed = seed.wrapping_mul(0x2C1B_3C6D);
    seed ^= seed >> 13;
    (seed & 0xFFFF) as f32 / 65535.0
}

pub(super) fn extent(parts: &[Node]) -> Rect {
    parts
        .iter()
        .filter_map(|node| match &node.primitive {
            Primitive::Quad { rect, .. } => {
                let shown = Rect::from_min_max(
                    Pos2::new(rect.x.max(node.clip.x), rect.y.max(node.clip.y)),
                    Pos2::new(
                        rect.right().min(node.clip.right()),
                        rect.bottom().min(node.clip.bottom()),
                    ),
                );
                shown.is_positive().then_some(shown)
            }
            _ => None,
        })
        .reduce(Rect::union)
        .unwrap_or(Rect::NOTHING)
}

pub(super) fn scatter(rect: Rect, parts: &[Node], elapsed: f32, opacity: f32) -> Vec<(u32, Node)> {
    if !rect.is_positive() {
        return Vec::new();
    }
    let side = TILE.max((rect.area() / MOST_TILES).sqrt());
    let columns = (rect.width() / side).ceil().max(1.0) as u32;
    let rows = (rect.height() / side).ceil().max(1.0) as u32;
    let size = Vec2::new(rect.width() / columns as f32, rect.height() / rows as f32);
    let mut nodes = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            let start = SWEEP * column as f32 / columns as f32
                + (1.0 - SWEEP - GRAIN) * noise(column, row, 1);
            let t = ((elapsed / SECONDS - start) / GRAIN).clamp(0.0, 1.0);
            if t >= 1.0 {
                continue;
            }
            let min = rect.min + Vec2::new(size.x * column as f32, size.y * row as f32);
            let tile = Rect::from_min_size(min, size);
            let drift = Vec2::new(
                18.0 + 60.0 * noise(column, row, 2),
                20.0 - 70.0 * noise(column, row, 3),
            ) * t
                * t;
            let zoom = Zoom::NONE.around(tile, 1.0 - 0.85 * t, [drift.x, drift.y, 0.0, 0.0]);
            let shift = [zoom.shift.x, zoom.shift.y];
            let tile_at = (row * columns + column) as usize;
            for (part, node) in parts.iter().enumerate() {
                let x = node.clip.x.max(tile.left());
                let y = node.clip.y.max(tile.top());
                let w = node.clip.right().min(tile.right()) - x;
                let h = node.clip.bottom().min(tile.bottom()) - y;
                if w <= 0.0 || h <= 0.0 {
                    continue;
                }
                let mut clip = node.clip;
                (clip.x, clip.y, clip.w, clip.h) = (x, y, w, h);
                nodes.push((
                    (tile_at * parts.len() + part) as u32,
                    Node {
                        layer: node.layer,
                        clip: clip.moved(zoom.scale, shift),
                        rounded: node
                            .rounded
                            .as_deref()
                            .map(|shapes| zoom.shapes(shapes).collect()),
                        primitive: zoom.primitive(&node.primitive).faded((1.0 - t) * opacity),
                    },
                ));
            }
        }
    }
    nodes
}
