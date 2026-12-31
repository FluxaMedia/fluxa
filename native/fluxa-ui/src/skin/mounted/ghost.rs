use super::painted::Zoom;
use super::*;

const GHOST_IDS: u64 = 1 << 36;

pub(super) struct Ghost {
    id: usize,
    exit: u32,
    behind: bool,
    dust: bool,
    rect: Rect,
    parts: Vec<Node>,
    start: Option<f64>,
    opacity: f32,
}

impl Ghost {
    pub(super) fn leave(widget: &Widget, drawn: u64, into: &mut Vec<Self>) {
        if widget.style.exit == 0 {
            for child in &widget.children {
                Self::leave(child, drawn, into);
            }
            return;
        }
        Self::close(widget.id, &widget.style, &widget.painted, &widget.children, drawn, into);
    }

    pub(super) fn turn(widget: &Widget, drawn: u64, into: &mut Vec<Self>) {
        into.retain(|ghost| !ghost.behind);
        let from = into.len();
        Self::leave(widget, drawn, into);
        for ghost in &mut into[from..] {
            ghost.behind = true;
        }
    }

    pub(super) fn close(
        id: usize,
        style: &Style,
        painted: &RefCell<Option<Box<Painted>>>,
        children: &[Widget],
        drawn: u64,
        into: &mut Vec<Self>,
    ) {
        if stylesheet::leave(style.exit, 0.0).is_none() {
            return;
        }
        let Some(rect) = painted
            .borrow()
            .as_ref()
            .filter(|painted| painted.frame == drawn)
            .map(|painted| painted.pose.zoom.rect(painted.pose.rect))
        else {
            return;
        };
        let parts = Self::parts(painted, children, drawn);
        into.retain(|ghost| ghost.behind || ghost.id != id);
        into.push(Self {
            id,
            exit: style.exit,
            behind: false,
            dust: false,
            rect,
            parts,
            start: None,
            opacity: 1.0,
        });
    }

    pub(super) fn parts(
        painted: &RefCell<Option<Box<Painted>>>,
        children: &[Widget],
        drawn: u64,
    ) -> Vec<Node> {
        fn gather(painted: &RefCell<Option<Box<Painted>>>, children: &[Widget], drawn: u64, into: &mut Vec<Node>) {
            if let Some(painted) = painted.borrow().as_ref().filter(|painted| painted.frame == drawn) {
                into.extend(
                    painted
                        .posed()
                        .into_iter()
                        .map(|(_, node)| node)
                        .filter(|node| !matches!(node.primitive, Primitive::Hole { .. })),
                );
            }
            for child in children {
                gather(&child.painted, &child.children, drawn, into);
            }
        }
        let mut parts = Vec::new();
        gather(painted, children, drawn, &mut parts);
        parts.sort_by_key(|node| node.layer);
        parts
    }

    pub(super) fn dust(id: usize, parts: Vec<Node>) -> Self {
        Self {
            id,
            exit: 0,
            behind: false,
            dust: true,
            rect: crumble::extent(&parts),
            parts,
            start: None,
            opacity: 1.0,
        }
    }

    pub(super) fn crumbled_by(ghosts: &[Self], now: f64) -> f64 {
        ghosts
            .iter()
            .filter(|ghost| ghost.dust)
            .map(|ghost| ghost.start.unwrap_or(now) + f64::from(crumble::SECONDS))
            .fold(now, f64::max)
    }

    pub(super) fn resume(ghosts: &mut Vec<Self>, id: usize) -> f32 {
        let found = ghosts.iter().position(|ghost| ghost.id == id && !ghost.behind);
        found.map_or(0.0, |at| ghosts.swap_remove(at).opacity)
    }

    pub(super) fn paint(
        ghosts: &mut Vec<Self>,
        now: f64,
        base: i32,
        opacity: f32,
        submit: &mut impl FnMut(u64, Option<Vec<(u32, Node)>>),
    ) {
        ghosts.retain_mut(|ghost| {
            let start = *ghost.start.get_or_insert(now);
            if ghost.dust {
                let elapsed = (now - start) as f32;
                if elapsed >= crumble::SECONDS {
                    return false;
                }
                let parts = crumble::scatter(ghost.rect, &ghost.parts, elapsed, opacity);
                submit(GHOST_IDS | (ghost.id as u64) << 1, Some(parts));
                return true;
            }
            let Some(pose) = stylesheet::leave(ghost.exit, (now - start) as f32) else {
                return false;
            };
            ghost.opacity = pose.opacity;
            let zoom = Zoom::NONE.around(ghost.rect, pose.scale, pose.translate);
            let shift = [zoom.shift.x, zoom.shift.y];
            let parts = ghost
                .parts
                .iter()
                .zip(0..)
                .map(|(node, slot)| {
                    let node = Node {
                        layer: if ghost.behind { base } else { node.layer },
                        clip: node.clip.moved(zoom.scale, shift),
                        rounded: node.rounded.as_deref().map(|shapes| zoom.shapes(shapes).collect()),
                        primitive: zoom.primitive(&node.primitive).faded(pose.opacity * opacity),
                    };
                    (slot, node)
                })
                .collect();
            submit(GHOST_IDS | (ghost.id as u64) << 1 | u64::from(ghost.behind), Some(parts));
            true
        });
    }
}
