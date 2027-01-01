use super::*;

pub(super) const AHEAD: usize = 2;
const CARDS_PER_FRAME: usize = 2;

pub(super) fn shift(widget: &Widget, by: Vec2, placed: &mut Placed) {
    if let Some(rect) = placed.get_mut(&widget.id) {
        *rect = rect.translate(by);
    }
    for child in &widget.children {
        shift(child, by, placed);
    }
}

pub(super) fn modal(widget: &Widget) -> bool {
    widget.within & u32::from(MODAL) != 0
}

pub(super) struct SolverSlot(usize);

thread_local! {
    static SOLVERS: RefCell<HashMap<usize, Solver>> = RefCell::new(HashMap::new());
}

static NEXT_SOLVER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);

impl Default for SolverSlot {
    fn default() -> Self {
        Self(NEXT_SOLVER.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

impl SolverSlot {
    pub(super) fn solve(&self, spec: Spec, bounds: Rect) -> Placed {
        SOLVERS.with(|solvers| {
            solvers
                .borrow_mut()
                .entry(self.0)
                .or_default()
                .solve(spec, bounds)
        })
    }
}

impl Drop for SolverSlot {
    fn drop(&mut self) {
        let _ = SOLVERS.try_with(|solvers| solvers.borrow_mut().remove(&self.0));
    }
}

fn in_paint_order<'a>(widgets: &'a [Widget], into: &mut Vec<&'a Widget>, fixed: &mut Vec<&'a Widget>, floats: &mut Vec<&'a Widget>) {
    for widget in stacked(widgets) {
        if widget.role & FIXED != 0 {
            fixed.push(widget);
        } else if widget.role & FLOATS != 0 {
            floats.push(widget);
        } else {
            into.push(widget);
            in_paint_order(&widget.children, into, fixed, floats);
        }
    }
}

fn subtree<'a>(widget: &'a Widget, into: &mut Vec<&'a Widget>) {
    into.push(widget);
    for child in stacked(&widget.children) {
        subtree(child, into);
    }
}

fn stacked(widgets: &[Widget]) -> Vec<&Widget> {
    let mut sorted: Vec<&Widget> = widgets.iter().collect();
    if sorted.iter().any(|widget| widget.style.z.is_some()) {
        sorted.sort_by_key(|widget| widget.style.z.unwrap_or(0));
    }
    sorted
}

fn misfit_grids(widgets: &[Widget], placed: &Placed, into: &mut Vec<usize>) {
    for widget in widgets.iter().filter(|widget| widget.within & GRID != 0) {
        if widget.skin.kind == "grid"
            && let Some(rect) = placed.get(&widget.id)
            && (rect.width() - widget.room).abs() > 0.5
        {
            into.push(widget.id);
        }
        misfit_grids(&widget.children, placed, into);
    }
}

fn invalidate(widgets: &[Widget], id: usize) -> bool {
    widgets.iter().any(|widget| {
        let found = widget.id == id || invalidate(&widget.children, id);
        if found {
            widget.spec.take();
        }
        found
    })
}

fn measure_tracks(
    tracks: &mut HashMap<String, Track>,
    seen: &[String],
    placed: &Placed,
) {
    for key in seen {
        let Some(track) = tracks.get_mut(key) else {
            continue;
        };
        let horizontal = track.axis == Some(Axis::X);
        let near = |rect: &Rect| if horizontal { rect.min.x } else { rect.min.y };
        let base = track
            .scroller_id
            .and_then(|id| placed.get(&id))
            .map_or(0.0, near);
        if let Some(lead) = track.lead.and_then(|id| placed.get(&id)) {
            track.origin = near(lead) - base;
        }
        let mut lines = IdMap::<Rect>::default();
        for (line, ids) in &track.items {
            for rect in ids.iter().filter_map(|id| placed.get(id)) {
                lines
                    .entry(*line)
                    .and_modify(|all| *all = all.union(*rect))
                    .or_insert(*rect);
            }
        }
        for (line, rect) in lines {
            let size = if horizontal { rect.width() } else { rect.height() };
            track.sizes.insert(line, size);
        }
    }
}

const SETTLE_PASSES: usize = 4;

pub fn prime() {
    let mut node = Resolved::far("prime".to_owned());
    node.class = Some("prime".to_owned());
    let source = Arc::new(vec![node]);
    let shaper: SharedShaper = Shared::new(Mutex::new(Shaper::new()));
    let mut skin = MountedSkin::default();
    skin.arrange(
        &source,
        Viewport::new(1, 1, crate::UiFormFactor::Desktop),
        &shaper,
        1.0,
        1.0,
    );
    LOGOS.with(|logos| logos.borrow_mut().clear());
    stylesheet::resolve_with(
        &crate::gfx::Context::default(),
        "prime",
        crate::gfx::Id::new("prime"),
        Default::default(),
        &[],
    );
    crate::util::capture::mark_dirty();
}

impl MountedSkin {
    pub(super) fn view(&self, viewport: Viewport) -> View<'_> {
        View {
            scrolled: &self.scrolled,
            fresh: HashMap::new(),
            placed: &self.placed,
            size: Vec2::new(viewport.width, viewport.height),
            scroll_y: viewport.scroll_y,
            margin: 1,
        }
    }

    fn requeried(&self) -> bool {
        self.queried.iter().any(|(id, size)| {
            self.placed.get(id).map_or(Vec2::ZERO, |rect| rect.size()) != *size
        })
    }

    pub(super) fn settled(&self, viewport: Viewport) -> bool {
        self.every_track(viewport, |view, track, pins| view.covers(track, pins))
    }

    fn filled(&self, viewport: Viewport) -> bool {
        self.every_track(viewport, |view, track, pins| view.fills(track, pins))
    }

    fn every_track(&self, viewport: Viewport, held: fn(&View<'_>, &Track, &[usize]) -> bool) -> bool {
        let view = self.view(viewport);
        let pins = self.pins.borrow();
        self.roots.iter().flat_map(|root| &root.tracks).all(|key| {
            self.tracks.get(key).is_some_and(|track| {
                held(&view, track, &pinned(&pins, &self.revealed, key, track))
            })
        })
    }

    pub fn moving(&self) -> bool {
        self.animating || self.gliding.get()
    }

    pub fn leaving(&self) -> bool {
        !self.ghosts.borrow().is_empty()
    }

    pub fn is_bare(&self) -> bool {
        self.roots.is_empty() && !self.leaving()
    }

    pub fn arrange(
        &mut self,
        source: &Arc<Vec<Resolved>>,
        viewport: Viewport,
        shaper: &SharedShaper,
        scale: f32,
        wordmark_aspect: f32,
    ) -> bool {
        crate::geometry::metrics::enter(viewport);
        if self.layer_base == 0
            && let Some(asked) = crate::skin::reveal::take()
        {
            self.revealed = asked;
        }
        let style_generation = stylesheet::generation();
        let same_layout = self
            .viewport
            .is_some_and(|old| Viewport { scroll_y: viewport.scroll_y, ..old } == viewport);
        let mut restyle = self.style_generation != style_generation
            || !same_layout
            || self.scale != scale
            || self.wordmark_aspect != wordmark_aspect;
        let source_changed = self
            .source
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, source));
        let (animating, reshaped) = if self.animating {
            step(&mut self.roots)
        } else {
            (false, false)
        };
        self.animating = animating;
        let mut invalid = std::mem::take(&mut *self.invalid.borrow_mut());
        for &id in &invalid {
            invalidate(&self.roots, id);
        }
        let prepare = self.behind
            && !self.animating
            && !self.gliding.get()
            && !source_changed
            && self.viewport == Some(viewport);
        let mut rebuild = prepare
            || self.requeried()
            || source_changed
            || restyle
            || !invalid.is_empty()
            || !self.settled(viewport);
        if !rebuild && !reshaped {
            self.viewport = Some(viewport);
            return false;
        }
        self.dock.set(None);
        self.arranged += 1;
        if restyle {
            self.tracks.clear();
        }
        let mut moved = reshaped || !invalid.is_empty() || restyle;
        let mut unsolved = moved;
        let mut rebuilt = false;
        let unfinished = self
            .roots
            .iter()
            .flat_map(|root| &root.tracks)
            .any(|key| self.tracks.get(key).is_some_and(|track| track.unfinished));
        let mut lines = usize::from(!unfinished);
        let mut cards = CARDS_PER_FRAME;
        let mut short = false;
        for _ in 0..SETTLE_PASSES {
            let requery = self.requeried();
            rebuild |= requery;
            let seen = if rebuild {
                rebuilt = true;
                let pins = self.pins.borrow().clone();
                let doomed = crumble::doomed(&self.roots, self.frame.get());
                let mut pass = Pass {
                    next_id: &mut self.next_id,
                    ids: &mut self.ids,
                    tracks: &mut self.tracks,
                    members: &mut self.members,
                    pins: &pins,
                    revealed: &self.revealed,
                    view: View {
                        scrolled: &self.scrolled,
                        fresh: HashMap::new(),
                        placed: &self.placed,
                        size: Vec2::new(viewport.width, viewport.height),
                        scroll_y: viewport.scroll_y,
                        margin: if prepare { AHEAD } else { 1 },
                    },
                    row_offsets: &self.row_offsets,
                    float: self.float.get(),
                    stale: &invalid,
                    restyle: restyle || requery,
                    containers: Vec::new(),
                    queried: Vec::new(),
                    ordinal: 0,
                    scroller: (Scroller::Screen, None),
                    item: None,
                    seen: Vec::new(),
                    tweening: false,
                    changed: false,
                    lines,
                    cards,
                    hidden: false,
                    short: false,
                    drawn: self.frame.get(),
                    ghosts: self.ghosts.get_mut(),
                    travel: self.travel.get_mut(),
                };
                self.roots = Widget::reconcile(
                    std::mem::take(&mut self.roots),
                    source,
                    &[],
                    &mut pass,
                    &mut Vec::new(),
                    &mut Vec::new(),
                    0,
                );
                let changed = pass.changed;
                lines = pass.lines;
                cards = pass.cards;
                short = pass.short;
                let seen = std::mem::take(&mut pass.seen);
                let queried = std::mem::take(&mut pass.queried);
                if pass.restyle {
                    self.queried = queried;
                } else {
                    for (id, width) in queried {
                        self.queried.retain(|(known, _)| *known != id);
                        self.queried.push((id, width));
                    }
                }
                self.animating |= pass.tweening;
                crumble::settle(&self.roots, doomed, self.ghosts.get_mut());
                restyle = false;
                moved |= changed;
                if changed || unsolved || self.viewport.is_none() {
                    unsolved = true;
                    self.catalog = Catalog::of(&self.roots);
                    self.apply_row_offsets();
                }
                seen
            } else {
                self.roots.iter().flat_map(|root| root.tracks.iter().cloned()).collect()
            };
            if std::mem::take(&mut unsolved) {
                self.solve(viewport, shaper, scale, wordmark_aspect);
            }
            measure_tracks(&mut self.tracks, &seen, &self.placed);
            self.viewport = Some(viewport);
            invalid.clear();
            misfit_grids(&self.roots, &self.placed, &mut invalid);
            for &id in &invalid {
                invalidate(&self.roots, id);
            }
            unsolved = !invalid.is_empty();
            if !unsolved && self.filled(viewport) && !self.requeried() {
                break;
            }
            rebuild = prepare || source_changed || unsolved || !self.settled(viewport);
        }
        self.behind = short || rebuilt && !prepare || self.requeried();
        self.source = Some(source.clone());
        self.viewport = Some(viewport);
        self.style_generation = style_generation;
        self.scale = scale;
        self.wordmark_aspect = wordmark_aspect;
        if rebuilt && moved {
            self.label();
        }
        moved
    }

    fn label(&self) {
        const STEP: i32 = 64;
        let (mut ordered, mut fixed, mut floats) = (Vec::new(), Vec::new(), Vec::new());
        in_paint_order(&self.roots, &mut ordered, &mut fixed, &mut floats);
        let (beneath, above): (Vec<_>, Vec<_>) = fixed
            .into_iter()
            .partition(|widget| prop(&widget.skin, "beneath") == "true");
        let flowing = std::mem::take(&mut ordered);
        for widget in beneath {
            subtree(widget, &mut ordered);
        }
        ordered.extend(flowing);
        for widget in above.into_iter().chain(floats) {
            subtree(widget, &mut ordered);
        }
        let count = ordered.len();
        let mut last = 0;
        let mut at = 0;
        while at < count {
            let kept = ordered[at].order.get();
            if kept > last + 1 {
                last = kept;
                at += 1;
                continue;
            }
            let mut end = at + 1;
            while end < count && ordered[end].order.get() <= last + 2 * (end - at + 1) as i32 {
                end += 1;
            }
            let slots = (end - at + 1) as i32;
            let room = ordered.get(end).map_or(last + slots * STEP, |next| next.order.get());
            let step = (room - last) / slots;
            for widget in &ordered[at..end] {
                last += step;
                widget.order.set(last);
            }
            at = end;
        }
        if last >= LAYER_STRIDE - 8 {
            let step = ((LAYER_STRIDE - 8) / (count as i32 + 1)).clamp(2, STEP);
            for (index, widget) in ordered.iter().enumerate() {
                widget.order.set((index as i32 + 1) * step);
            }
        }
    }

    pub(super) fn solve(&mut self, viewport: Viewport, shaper: &SharedShaper, scale: f32, wordmark_aspect: f32) {
        let view = Vec2::new(viewport.width, viewport.height);
        let safe = viewport.safe_area();
        let side = viewport.side_inset;
        let total = Vec2::new(view.x + side, view.y);
        fn collect<'a>(nodes: &'a [Widget], into: &mut Vec<&'a Widget>) {
            for node in nodes
                .iter()
                .filter(|node| node.within & u32::from(FIXED) != 0 && !node.style.hidden)
            {
                if node.skin.kind == "fixed" {
                    into.push(node);
                } else {
                    collect(&node.children, into);
                }
            }
        }
        let mut pinned = Vec::new();
        collect(&self.roots, &mut pinned);
        let flowing = Spec::column(
            self.roots
                .iter()
                .filter_map(|node| node.layout(view, shaper, scale, wordmark_aspect, safe))
                .map(|node| node.shrink(0.0)),
        )
        .padding(Insets {
            left: safe.left + side,
            ..safe
        })
        .width(total.x)
        .height(view.y);
        let mut layers = vec![flowing];
        let mut anchored = Vec::new();
        for node in &pinned {
            let mut rail = false;
            let children = node
                .children
                .iter()
                .filter_map(|child| {
                    let spec = child.layout(view, shaper, scale, wordmark_aspect, safe)?;
                    rail |= prop(&child.skin, "group") == "sidebar";
                    Some(spec)
                })
                .collect::<Vec<_>>();
            let point = number(&node.skin, "x").zip(number(&node.skin, "y"));
            let layer = if point.is_some() {
                Spec::column(children.into_iter().map(|child| child.min_height(0.0)))
                    .width(total.x)
                    .height(view.y - FIXED_INSET * 2.0)
            } else {
                Spec::column(children).width(total.x).height(view.y)
            };
            layers.push(if prop(&node.skin, "anchor") == "bottom" {
                layer.justify(JustifyContent::END).padding(Insets {
                    bottom: safe.bottom,
                    ..Insets::default()
                })
            } else if let Some((x, y)) = point {
                let lead = if self.layer_base == 0 { side } else { 0.0 };
                anchored.push((*node, Pos2::new(x + lead, y), None));
                layer.align(AlignItems::START)
            } else if prop(&node.skin, "snap") == "corners" {
                anchored.push((
                    *node,
                    Pos2::ZERO,
                    Some((margins(&prop(&node.skin, "margin")), corner(&prop(&node.skin, "corner")))),
                ));
                layer.align(AlignItems::START)
            } else if rail {
                layer.align(AlignItems::START)
            } else {
                let gap = if modal(node) { 0.0 } else { FIXED_INSET };
                let top = if prop(&node.skin, "overlay") == "true" {
                    0.0
                } else {
                    gap
                };
                layer
                    .padding(Insets {
                        top: safe.top + top,
                        right: safe.right + gap,
                        bottom: safe.bottom + gap,
                        left: safe.left + gap,
                    })
                    .align(AlignItems::CENTER)
            });
        }
        self.placed = self.solver.solve(
            Spec::stack(layers).width(total.x).height(view.y),
            Rect::from_min_size(Pos2::ZERO, total),
        );
        for (node, point, snap) in anchored {
            let Some(bounds) = node
                .children
                .iter()
                .filter_map(|child| self.placed.get(&child.id).copied())
                .reduce(|a, b| a.union(b))
            else {
                continue;
            };
            let limit = Pos2::new(total.x - bounds.width(), total.y - bounds.height());
            let target = match snap {
                Some(([top, right, bottom, left], corner)) => Pos2::new(
                    if corner % 2 == 0 { left } else { limit.x - right },
                    if corner < 2 { top } else { limit.y - bottom },
                ),
                None => {
                    let above = number(&node.skin, "above").filter(|_| point.y > limit.y);
                    let x = if number(&node.skin, "above").is_some() {
                        point.x - bounds.width() / 2.0
                    } else {
                        point.x
                    };
                    let y = above.map_or(point.y, |edge| edge - bounds.height());
                    let full = limit.y <= FIXED_INSET * 2.0 + 0.5;
                    let y = if full { limit.y / 2.0 } else { y.min(limit.y) };
                    Pos2::new(x.min(limit.x).max(0.0), y.max(0.0))
                }
            };
            for child in &node.children {
                shift(child, target - bounds.min, &mut self.placed);
            }
        }
        for node in pinned.iter().filter(|node| prop(&node.skin, "keyboard") == "over") {
            for child in &node.children {
                shift(child, Vec2::new(0.0, viewport.keyboard), &mut self.placed);
            }
        }
        for node in pinned {
            self.placed
                .insert(node.id, Rect::from_min_size(Pos2::ZERO, total));
        }
        self.place_turning_pages(view, shaper, scale, wordmark_aspect, safe);
        fn measure(nodes: &[Widget], placed: &Placed) {
            for node in nodes.iter().filter(|node| node.within & EASES != 0) {
                if node.style.transition > 0.0
                    && node.style.opacity >= 1.0
                    && node.tween.is_none()
                    && let Some(rect) = placed.get(&node.id)
                {
                    node.natural.set(rect.height());
                }
                measure(&node.children, placed);
            }
        }
        measure(&self.roots, &self.placed);
    }
}
