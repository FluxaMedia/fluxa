use super::paint::part_of;
use super::painted::{Pose, Zoom};
use super::*;

const MOST_NODES: usize = 64;
const UNKEPT: u32 = UNSTILL
    | GRID
    | INDICATES
    | (FIXED | RAIL | PANE | MODAL | SEEKS | ROW | COLUMN | SURFACE) as u32;

type Art = (String, [u32; 2], Option<TextureId>);

pub(super) struct Kept {
    climate: u64,
    scope: u64,
    arranged: u64,
    pieces: Vec<Piece>,
    rounds: Vec<Shared<[Rounded]>>,
    posed: (Vec2, Vec<Shared<[Rounded]>>),
    bounds: Option<Rect>,
    unseen: Option<Rect>,
    hovers: Vec<usize>,
}

struct Piece {
    id: usize,
    laid: Option<Rect>,
    clip: Option<Rect>,
    zoom: Zoom,
    alpha: f32,
    rounded: Option<usize>,
    part: [f32; 2],
    target: Option<SkinTarget>,
    art: Option<Art>,
    logo: Option<Art>,
}

pub(super) struct Shown<'a> {
    pub(super) pose: &'a Pose,
    pub(super) alpha: f32,
    pub(super) part: [f32; 2],
    pub(super) art: Option<Art>,
    pub(super) logo: Option<Art>,
}

pub(super) struct Moment<'a> {
    pub(super) climate: u64,
    pub(super) scope: u64,
    pub(super) offset: Vec2,
    pub(super) clip: Rect,
    pub(super) fade: f32,
    pub(super) drawn: u64,
    pub(super) soon: Rect,
    pub(super) list: Option<usize>,
    pub(super) beneath_rail: bool,
    pub(super) focus: Option<u64>,
    pub(super) pointer: Option<Pos2>,
    pub(super) beneath: &'a mut Vec<usize>,
}

pub(super) struct Recorder<'a> {
    root: &'a Widget,
    base: usize,
    offset: Vec2,
    fade: f32,
    clips: Vec<(usize, Rect)>,
    kept: Option<Kept>,
    moving: bool,
}

fn grow(into: &mut Option<Rect>, by: Rect) {
    *into = Some(into.map_or(by, |held| held.union(by)));
}

fn slid(shapes: &[Rounded], by: Vec2) -> Shared<[Rounded]> {
    shapes
        .iter()
        .map(|shape| Rounded {
            rect: shape.rect.moved(1.0, [by.x, by.y]),
            radii: shape.radii,
        })
        .collect()
}

pub(super) fn unstill(skin: &Resolved) -> bool {
    matches!(skin.kind.as_str(), "input" | "video" | "pager" | "fixed" | "scroll" | "grid")
        || skin.is_shared()
        || ["wash", "motion", "dissolve", "flyFrom", "indicator"]
            .iter()
            .any(|key| !prop(skin, key).is_empty())
}

pub(super) fn keeps(within: u32, listed: bool, children: &[Widget]) -> bool {
    fn count(widgets: &[Widget]) -> usize {
        widgets.iter().map(|widget| 1 + count(&widget.children)).sum()
    }
    within & UNKEPT == 0
        && !listed
        && !children.is_empty()
        && children.iter().all(|child| child.within & REFLOWS == 0)
        && count(children) < MOST_NODES
}

impl Zoom {
    fn carried(self, by: Vec2) -> Self {
        Self {
            scale: self.scale,
            shift: self.shift + by * (1.0 - self.scale),
        }
    }
}

impl Kept {
    fn follow(&mut self, placed: &Placed, arranged: u64) -> bool {
        let mut by = None;
        for piece in &mut self.pieces {
            let now = placed.get(&piece.id).copied();
            let (Some(was), Some(now)) = (piece.laid, now) else {
                if piece.laid.is_some() || now.is_some() {
                    return false;
                }
                continue;
            };
            let step = now.min - was.min;
            let by = *by.get_or_insert(step);
            let (slip, grown) = (step - by, now.size() - was.size());
            if [slip.x, slip.y, grown.x, grown.y].iter().any(|off| off.abs() > 0.01) {
                return false;
            }
            piece.laid = Some(now);
            piece.clip = piece.clip.map(|clip| clip.translate(by));
            piece.zoom = piece.zoom.carried(by);
        }
        self.arranged = arranged;
        let by = by.unwrap_or(Vec2::ZERO);
        if by != Vec2::ZERO {
            self.bounds = self.bounds.map(|rect| rect.translate(by));
            self.unseen = self.unseen.map(|rect| rect.translate(by));
            self.rounds = self.rounds.iter().map(|shapes| slid(shapes, by)).collect();
            self.posed.1.clear();
        }
        true
    }
}

impl<'a> Recorder<'a> {
    pub(super) fn new(root: &'a Widget, base: usize, moment: &Moment<'_>, arranged: u64) -> Self {
        Self {
            root,
            base,
            offset: moment.offset,
            fade: moment.fade,
            clips: Vec::new(),
            kept: (moment.fade > 0.0).then(|| Kept {
                climate: moment.climate,
                scope: moment.scope,
                arranged,
                pieces: Vec::new(),
                rounds: Vec::new(),
                posed: (Vec2::ZERO, Vec::new()),
                bounds: None,
                unseen: None,
                hovers: Vec::new(),
            }),
            moving: crate::theme::motion::watch(),
        }
    }

    pub(super) fn over(&self, left: usize) -> bool {
        left <= self.base
    }

    pub(super) fn spoil(&mut self) {
        self.kept = None;
    }

    pub(super) fn finish(self) {
        let moved = crate::theme::motion::unwatch(self.moving);
        *self.root.kept.borrow_mut() = self.kept.filter(|_| !moved).map(Box::new);
    }

    pub(super) fn absent(&mut self, widget: &Widget) {
        if let Some(kept) = &mut self.kept {
            kept.pieces.push(Piece {
                id: widget.id,
                laid: None,
                clip: None,
                zoom: Zoom::NONE,
                alpha: 1.0,
                rounded: None,
                part: [0.0, 1.0],
                target: None,
                art: None,
                logo: None,
            });
        }
    }

    pub(super) fn piece(
        &mut self,
        widget: &Widget,
        parent: Option<usize>,
        laid: Rect,
        target: Option<SkinTarget>,
        wanted: Option<Art>,
        shown: Option<Shown<'_>>,
    ) {
        let Some(kept) = &mut self.kept else {
            return;
        };
        let clip = parent
            .filter(|_| widget.id != self.root.id)
            .and_then(|parent| self.clips.iter().rev().find(|(id, _)| *id == parent))
            .map(|(_, clip)| *clip);
        let zoom = shown
            .as_ref()
            .map_or(Zoom::NONE, |shown| shown.pose.zoom.carried(-self.offset));
        let rect = zoom.rect(laid);
        let inner = if widget.style.clips_children {
            Some(clip.map_or(rect, |clip| clip.intersect(rect)))
        } else {
            clip
        };
        if let Some(inner) = inner {
            self.clips.push((widget.id, inner));
        }
        grow(&mut kept.bounds, rect);
        if shown.is_none() {
            let reach = clip.map_or(rect, |clip| clip.intersect(rect));
            if reach.width() >= 0.0 && reach.height() >= 0.0 {
                grow(&mut kept.unseen, reach);
            }
        }
        if widget.role & HOVERS != 0 {
            kept.hovers.push(widget.id);
        }
        let rounded = shown.as_ref().and_then(|shown| shown.pose.rounded.as_deref()).map(|shapes| {
            let shapes = slid(shapes, -self.offset);
            kept.rounds.iter().position(|held| *held == shapes).unwrap_or_else(|| {
                kept.rounds.push(shapes);
                kept.rounds.len() - 1
            })
        });
        let (alpha, part, art, logo) = match shown {
            Some(shown) => (shown.alpha / self.fade, shown.part, shown.art, shown.logo),
            None => (1.0, [0.0, 1.0], wanted, None),
        };
        kept.pieces.push(Piece {
            id: widget.id,
            laid: Some(laid),
            clip,
            zoom,
            alpha,
            rounded,
            part,
            target,
            art,
            logo,
        });
    }
}

impl MountedSkin {
    pub(super) fn climate(&self, context: &crate::gfx::Context, viewport: Viewport, scale: f32) -> u64 {
        crate::util::fast::hash((
            (self.style_generation, stylesheet::generation(), stylesheet::vars::generation()),
            crate::geometry::metrics::active_key(),
            [viewport.width, viewport.height, viewport.side_inset, scale].map(f32::to_bits),
            crate::theme::motion::reduced(),
            crate::widgets::card_registry::revision(),
            crate::widgets::card_logos::revision(),
            crate::widgets::poster_overlay::ambience(context),
            art::logo_lane(context),
        ))
    }

    pub(super) fn replay(
        &self,
        widget: &Widget,
        moment: &mut Moment<'_>,
        assets: &mut impl HomeAssets,
        frame: &mut SkinFrame,
        submit: &mut impl FnMut(u64, Option<Vec<(u32, Node)>>),
    ) -> bool {
        let mut slot = widget.kept.borrow_mut();
        let Some(kept) = slot.as_deref_mut() else {
            return false;
        };
        let (offset, outer) = (moment.offset, moment.clip);
        let current = kept.climate == moment.climate
            && kept.scope == moment.scope
            && (kept.arranged == self.arranged || kept.follow(&self.placed, self.arranged));
        if !current
            || kept.unseen.is_some_and(|rect| rect.translate(offset).intersects(outer))
            || moment.pointer.is_some_and(|at| {
                kept.bounds.is_some_and(|rect| rect.translate(offset).contains(at))
            })
            || self.lingers(&kept.hovers)
        {
            return false;
        }
        let place = |piece: &Piece| {
            let laid = piece.laid?;
            let resting = laid.translate(offset);
            let zoom = piece.zoom.carried(offset);
            let clip = piece.clip.map_or(outer, |clip| outer.intersect(clip.translate(offset)));
            Some((resting, zoom, zoom.rect(resting), clip))
        };
        for piece in &kept.pieces {
            if piece.target.is_some() && moment.focus == Some(NODE_SKIN_BASE + piece.id as u64) {
                return false;
            }
            if piece.art.is_none() && piece.logo.is_none() {
                continue;
            }
            let Some((.., rect, clip)) = place(piece) else {
                continue;
            };
            if !rect.intersects(clip) {
                continue;
            }
            for (source, target, texture) in piece.art.iter().chain(&piece.logo) {
                if !texture.is_some_and(|texture| assets.keep_texture(texture))
                    && assets.texture_for(Some(source), *target, ArtworkPriority::Visible) != *texture
                {
                    return false;
                }
            }
        }
        if kept.posed.0 != offset || kept.posed.1.len() != kept.rounds.len() {
            kept.posed = (offset, kept.rounds.iter().map(|shapes| slid(shapes, offset)).collect());
        }
        let mut pieces = kept.pieces.iter();
        let mut stack = vec![widget];
        while let Some(widget) = stack.pop() {
            let Some(piece) = pieces.next() else {
                break;
            };
            let Some((resting, zoom, rect, clip)) = place(piece) else {
                continue;
            };
            stack.extend(widget.children.iter().rev());
            let id = NODE_SKIN_BASE + widget.id as u64;
            let seen = rect.intersects(clip);
            if let Some(target) = &piece.target {
                if widget.role & CHOSEN != 0 {
                    frame.layout.chosen.push(id);
                }
                if let Some(list) = moment.list {
                    frame.layout.scrolled.push((id, list as u64));
                }
                if seen && moment.beneath_rail {
                    moment.beneath.push(frame.layout.focusable.len());
                }
                frame.layout.focusable.push((id, resting));
                if !seen || !clip.contains_rect(rect) {
                    frame.layout.clipped.push((id, resting.intersect(clip)));
                }
                frame.targets.push((id, target.clone()));
            }
            if !seen {
                if let Some((source, target, _)) = &piece.art
                    && moment.soon.intersects(rect)
                {
                    assets.prefetch_for(Some(source), *target, ArtworkPriority::Prefetch);
                }
                continue;
            }
            let mut painted = widget.painted.borrow_mut();
            let Some(was) = painted.as_mut() else {
                continue;
            };
            let pose = Pose {
                rect: part_of(resting, piece.part),
                zoom,
                fade: moment.fade * piece.alpha,
                clip,
                rounded: piece.rounded.map(|at| kept.posed.1[at].clone()),
            };
            let layer = self.layer_base + widget.order.get();
            submit(id, was.reposed(pose, layer, moment.drawn));
        }
        true
    }

    fn lingers(&self, cards: &[usize]) -> bool {
        if cards.is_empty() {
            return false;
        }
        let state = self.hover.borrow();
        cards.iter().any(|id| {
            state.since.contains_key(id) || state.open.as_ref().is_some_and(|open| open.card == *id)
        })
    }
}
