use crate::theme::stylesheet::Round;
use crate::theme::stylesheet::LAYERS;
use fluxa_scene::{Effect, Filter, Sweep, Tone};
use super::draw::{Brush, Field, Subject, contains, seek_marks};
use super::dissolve::{self, Dissolve};
use super::painted::{OPEN, Pose, Zoom};
use super::slide::SliderRange;
use super::*;

const PILL_IDS: u64 = 1 << 37;

const RING_GAP: f32 = 3.0;
const FILL_SECONDS: f32 = 0.24;

fn topmost(widget: &Widget) -> i32 {
    widget.children.iter().map(topmost).fold(widget.order.get(), i32::max)
}


fn first_image(widget: &Widget) -> Option<usize> {
    widget
        .children
        .iter()
        .find_map(|child| {
            if child.skin.kind == "image" {
                Some(child.id)
            } else {
                first_image(child)
            }
        })
}

pub(super) fn holds(widget: &Widget, id: usize) -> bool {
    widget.id == id || widget.children.iter().any(|child| holds(child, id))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditView {
    pub node: u64,
    pub selection: [usize; 2],
    pub composing: Option<[usize; 2]>,
}

static EDIT_VIEW: Mutex<Option<EditView>> = Mutex::new(None);

pub fn set_edit_view(view: Option<EditView>) {
    if let Ok(mut slot) = EDIT_VIEW.lock() {
        *slot = view;
    }
}

pub struct PaintInput<'a> {
    pub context: &'a crate::gfx::Context,
    pub pointer: Option<Pos2>,
    pub down: bool,
    pub opacity: f32,
}

fn focus_target(node: &Resolved) -> Option<SkinTarget> {
    if node.kind == "input" {
        Some(SkinTarget::Field(
            prop(node, "key").into_owned(),
            node.action.clone(),
        ))
    } else {
        node.action.clone().map(SkinTarget::Action)
    }
}

fn wash_texture(
    node: &Resolved,
    context: &crate::gfx::Context,
    assets: &mut impl HomeAssets,
) -> Option<TextureId> {
    let source = prop(node, "wash");
    if source.is_empty() {
        return None;
    }
    let target = backdrop_size(context).unwrap_or_default();
    let missing = source == crate::model::NO_ARTWORK || assets.artwork_failed(Some(&source), target);
    assets.wash_texture((!missing).then_some(source.as_ref()), dissolve::seconds())
}

fn whole_pixels(start: f32, span: f32, pixels: f32) -> (f32, f32) {
    if pixels < 1.0 || span <= 0.0 {
        return (start, span);
    }
    let edge = |share: f32| (share * pixels).round();
    let from = edge(start);
    (from / pixels, (edge(start + span) - from).max(1.0) / pixels)
}

pub(super) fn part_of(rect: Rect, [start, span]: [f32; 2]) -> Rect {
    Rect::from_min_size(
        Pos2::new(rect.min.x + rect.width() * start, rect.min.y),
        Vec2::new(rect.width() * span, rect.height()),
    )
}

fn stencil(fill: Fill) -> Fill {
    let white = |Rgba([.., alpha]): Rgba| Rgba([255, 255, 255, alpha]);
    match fill {
        Fill::Solid(color) => Fill::Solid(white(color)),
        Fill::Swept { stops, sweep } => Fill::Swept {
            stops: stops.map(|(at, color)| (at, white(color))),
            sweep,
        },
        Fill::Linear { stops, dir } => Fill::Linear {
            stops: stops.map(|(at, color)| (at, white(color))),
            dir,
        },
    }
}

impl MountedSkin {
    fn frames(&self, widget: &Widget, pointer: Option<Pos2>) -> Vec<stylesheet::Frame> {
        let states = self.states.borrow();
        let mut frames = Vec::new();
        for link in &widget.chain {
            let recorded = states.get(&link.id).copied();
            let mut flags = recorded.map_or(0, |(_, flags)| flags);
            if let Some((rect, _)) = recorded
                && pointer.is_some_and(|at| rect.contains(at))
            {
                flags |= stylesheet::HOVERED;
            }
            for (at, class) in link.classes.iter().enumerate() {
                let frame = stylesheet::Frame::plain(Shared::clone(class), flags);
                frames.push(if at == 0 {
                    frame.inheriting(
                        self.focused_styles
                            .borrow()
                            .get(&link.id)
                            .unwrap_or(&link.inherited),
                    )
                } else {
                    frame.beside()
                });
            }
        }
        frames
    }

    fn scope_key(&self, chain: &[Shared<Link>], pointer: Option<Pos2>, memo: &mut IdMap<u64>) -> u64 {
        use std::hash::{Hash, Hasher};
        let Some((link, above)) = chain.split_last() else {
            return 0;
        };
        if let Some(&kept) = memo.get(&link.id) {
            return kept;
        }
        let parent = self.scope_key(above, pointer, memo);
        let recorded = self.states.borrow().get(&link.id).copied();
        let mut flags = recorded.map_or(0, |(_, flags)| flags);
        if let Some((rect, _)) = recorded
            && pointer.is_some_and(|at| rect.contains(at))
        {
            flags |= stylesheet::HOVERED;
        }
        let focused = self.focused_styles.borrow();
        let style = focused.get(&link.id).unwrap_or(&link.inherited);
        let mut hasher = crate::util::fast::Fx::default();
        parent.hash(&mut hasher);
        flags.hash(&mut hasher);
        for class in &link.classes {
            (Shared::as_ptr(class) as *const u8 as usize).hash(&mut hasher);
        }
        link.classes.len().hash(&mut hasher);
        style.text_declared.then(|| style.text.to_array()).hash(&mut hasher);
        style.font_size.map(f32::to_bits).hash(&mut hasher);
        style.weight.map(f32::to_bits).hash(&mut hasher);
        style.letter.hash(&mut hasher);
        style.vars.hash(&mut hasher);
        let key = hasher.finish();
        memo.insert(link.id, key);
        key
    }

    fn open_float<'a>(
        &self,
        widget: &'a Widget,
        rect: Rect,
        hovered: bool,
        viewport: Viewport,
        shaper: &SharedShaper,
        scale: f32,
        input_state: &PaintInput<'_>,
    ) -> Option<(&'a Widget, Vec2, Placed)> {
        let node = &widget.skin;
        if !hovered && self.float.get().is_none() {
            let state = self.hover.borrow();
            if state.open.is_none() && !state.since.contains_key(&widget.id) {
                return None;
            }
        }
        if !prop(node, "hoverOff").is_empty() {
            return None;
        }
        let delay = prop(node, "hover").parse::<f64>().ok()?;
        let float = widget
            .children
            .iter()
            .find(|child| prop(&child.skin, "float") == "true")?;
        let mut opened = None;
        let view = Vec2::new(viewport.width + viewport.side_inset, viewport.height);
        let mut state = self.hover.borrow_mut();
        let inside = state.open.as_ref().is_some_and(|open| {
            open.card == widget.id && input_state.pointer.is_some_and(|at| open.rect.contains(at))
        });
        if (hovered || inside)
            && float.children.is_empty()
            && !float.skin.children.is_empty()
            && !float.style.hidden
        {
            let since = *state.since.entry(widget.id).or_insert_with(web_time::Instant::now);
            let wait = delay - since.elapsed().as_secs_f64();
            if wait > 0.0 {
                input_state
                    .context
                    .request_repaint_after(std::time::Duration::from_secs_f64(wait));
            } else {
                self.float.set(Some(float.id));
                self.invalid.borrow_mut().push(float.id);
            }
        } else if hovered || inside {
            let now = web_time::Instant::now();
            let since = *state.since.entry(widget.id).or_insert(now);
            let wait = delay - now.duration_since(since).as_secs_f64();
            if wait > 0.0 {
                input_state
                    .context
                    .request_repaint_after(std::time::Duration::from_secs_f64(wait));
            } else {
                if state.open.as_ref().is_none_or(|open| open.card != widget.id) {
                    let name = if node.props.get("hoverCompact").is_some_and(truthy) {
                        "card-popover-min"
                    } else {
                        "card-popover-max"
                    };
                    let width = crate::vars::scaled(name, rect.width());
                    if let Some(spec) =
                        float.lay(view, shaper, scale, self.wordmark_aspect, Insets::default(), Some(width))
                    {
                        let placed = self.float_solver.solve(
                            spec,
                            Rect::from_min_size(Pos2::ZERO, Vec2::new(width, view.y)),
                        );
                        if let Some(&root) = placed.get(&float.id) {
                            state.open = Some(OpenFloat {
                                card: widget.id,
                                size: root.size(),
                                rect,
                                placed,
                            });
                        }
                    }
                }
                if let Some(open) = state.open.as_mut().filter(|open| open.card == widget.id) {
                    let min = Pos2::new(
                        (rect.center().x - open.size.x * 0.5)
                            .clamp(0.0, (view.x - open.size.x).max(0.0)),
                        (rect.center().y - open.size.y * 0.5)
                            .clamp(0.0, (view.y - open.size.y).max(0.0)),
                    );
                    open.rect = Rect::from_min_size(min, open.size);
                    if let Some(&root) = open.placed.get(&float.id) {
                        opened = Some((float, min - root.min, open.placed.clone()));
                    }
                }
            }
        } else {
            state.since.remove(&widget.id);
            if self.float.get() == Some(float.id) {
                self.float.set(None);
                self.invalid.borrow_mut().push(float.id);
            }
            if state.open.as_ref().is_some_and(|open| open.card == widget.id) {
                state.open = None;
                forget(float);
            }
        }
        opened
    }

    fn look(
        &self,
        widget: &Widget,
        state: stylesheet::State,
        (flags, metrics): (u8, Option<crate::geometry::metrics::MetricsKey>),
        pointer: Option<Pos2>,
        scopes: &mut IdMap<u64>,
        mount: crate::theme::motion::Mount,
        input_state: &PaintInput<'_>,
    ) -> Style {
        match widget.parts {
            Some((rule, modifiers)) => {
                let key = crate::util::fast::hash((
                    self.scope_key(&widget.chain, pointer, scopes),
                    stylesheet::generation(),
                    metrics,
                    flags,
                    state.enabled,
                    !state.passive,
                ));
                let known = widget.look.borrow().as_ref().filter(|look| look.0 == key).map(|look| look.1);
                match known {
                    Some(style) => style,
                    None => {
                        let frames = self.frames(widget, input_state.pointer);
                        let (style, settled) = crate::theme::motion::settling(|| {
                            crate::theme::motion::mounting(mount, || {
                                stylesheet::within(&frames, || {
                                    stylesheet::resolve_with(
                                        input_state.context,
                                        rule,
                                        Id::new(("mounted", widget.id)),
                                        state,
                                        modifiers,
                                    )
                                })
                            })
                        });
                        *widget.look.borrow_mut() = settled.then(|| Box::new((key, style)));
                        style
                    }
                }
            }
            None if widget
                .chain
                .iter()
                .any(|link| self.focused_styles.borrow().contains_key(&link.id)) =>
            {
                let frames = self.frames(widget, input_state.pointer);
                let kind = format!("<{}>", widget.skin.kind);
                stylesheet::within(&frames, || stylesheet::base_with("", &[&kind]))
            }
            None => widget.style,
        }
    }

    fn mounts(&self, widget: &Widget, now: f64, drawn: u64) -> crate::theme::motion::Mount {
        let fresh = widget.drawn.replace(drawn) == 0;
        let mut resume = 0.0;
        if fresh {
            widget.born.set(now);
            widget.shift.take();
            resume = Ghost::resume(&mut self.ghosts.borrow_mut(), widget.id);
        }
        crate::theme::motion::Mount {
            born: widget.born.get(),
            fresh,
            resume,
        }
    }

    fn shifted(&self, widget: &Widget, look: Style, now: f64) -> (Style, Option<Style>) {
        let mut running = widget.shift.borrow_mut();
        let Some(shift) = running.as_mut() else {
            return (look, None);
        };
        let start = shift.start.unwrap_or(now);
        let t = ((now - start) as f32 / widget.style.transition.max(0.001)).clamp(0.0, 1.0);
        if t >= 1.0 || crate::theme::motion::reduced() {
            *running = None;
            return (look, None);
        }
        let eased = widget.style.easing.at(t);
        let passed = stylesheet::mix(shift.inherited, widget.style, eased);
        shift.passed = passed;
        shift.start = Some(start);
        (stylesheet::mix(shift.from, look, eased), Some(passed))
    }

    pub fn paint(
        &self,
        shaper: &SharedShaper,
        scale: f32,
        focus: Option<u64>,
        wordmark: Option<TextureKey>,
        assets: &mut impl HomeAssets,
        input_state: PaintInput<'_>,
        mut submit: impl FnMut(u64, Option<Vec<(u32, Node)>>),
    ) -> SkinFrame {
        let viewport = self
            .viewport
            .expect("arrange the mounted skin before painting");
        let clip = Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(viewport.width + viewport.side_inset, viewport.height),
        );
        let mut frame = SkinFrame {
            layout: HomeLayout::default(),
            targets: Vec::new(),
        };
        let mut fields = Vec::new();
        let inspecting = !self.unseen && crate::skin::inspect::inspecting();
        let edit = EDIT_VIEW.lock().ok().and_then(|slot| *slot);
        let drawn = self.frame.get() + 1;
        self.frame.set(drawn);
        let now = input_state.context.input(|input| input.time());
        let glide_seconds = if crate::theme::motion::reduced() || !self.glide_scroll {
            0.0
        } else {
            f64::from(crate::vars::px("scroll-glide"))
        };
        let scroll_y = self.glide("", viewport.scroll_y, now, glide_seconds);
        let screen_pending = viewport.scroll_y - scroll_y;
        crate::geometry::layout::set_screen_scroll_pending(input_state.context, screen_pending);
        let row_keys: HashMap<&str, usize> = self
            .rows()
            .into_iter()
            .map(|(ordinal, widget)| (widget.skin.key.as_str(), ordinal))
            .collect();
        let mut gliding = screen_pending != 0.0;
        let mut drifts: IdMap<Vec2> = IdMap::with_capacity_and_hasher(self.placed.len(), Default::default());
        let past_opacity = crate::vars::px("scrolled-past-opacity");
        let mut dimmed: IdMap<f32> = IdMap::default();
        let page = Vec2::new(0.0, -scroll_y);
        let mut stack: Vec<(&Widget, Vec2, Rect, Option<usize>)> = self
            .roots
            .iter()
            .rev()
            .map(|root| (root, page, clip, None))
            .collect();
        let mut deferred: Vec<(&Widget, Vec2, Rect, Option<usize>)> = Vec::new();
        let mut alphas: IdMap<f32> = IdMap::default();
        let mut rounds: IdMap<Shared<[Rounded]>> = IdMap::default();
        let mut softened: IdMap<Shared<[Effect]>> = IdMap::default();
        let mut zooms: IdMap<Zoom> = IdMap::default();
        let mut plain: IdMap<()> = IdMap::default();
        let mut ring: Option<(u64, Rect, f32)> = None;
        let mut ring_art: Option<(usize, u64)> = None;
        let mut overlay = false;
        let mut floating = false;
        let mut floats: Option<(&Widget, Vec2, Placed)> = None;
        let mut rail_hot: Option<bool> = None;
        let mut rail_surface: Option<Rect> = None;
        let mut beneath: Vec<usize> = Vec::new();
        let mut railed: IdMap<()> = IdMap::default();
        let mut scopes: IdMap<u64> = IdMap::default();
        let metrics = crate::geometry::metrics::active_key();
        let mut paned: IdMap<()> = IdMap::default();
        let mut listed: IdMap<usize> = IdMap::default();
        let mut groups: IdMap<(usize, i32, Style)> = IdMap::default();
        self.travel.borrow_mut().resized(viewport, scale);
        let climate = self.climate(input_state.context, viewport, scale);
        let soon = Rect::from_min_max(
            Pos2::new(-viewport.width * 0.25, -viewport.height * 0.5),
            Pos2::new(viewport.width * 1.25, viewport.height * 1.5),
        );
        let mut recorder: Option<Recorder<'_>> = None;
        let crumbled_by = Ghost::crumbled_by(&self.ghosts.borrow(), now);
        loop {
            if let Some(done) = recorder.take_if(|recorder| recorder.over(stack.len())) {
                done.finish();
            }
            let Some((widget, offset, inherited, parent)) = stack.pop() else {
                if overlay || deferred.is_empty() {
                    if !floating && let Some((root, at, _)) = &floats {
                        floating = true;
                        stack.push((*root, *at, clip, None));
                        continue;
                    }
                    break;
                }
                overlay = true;
                stack = std::mem::take(&mut deferred);
                stack.reverse();
                continue;
            };
            if widget.role & FIXED != 0 && !overlay {
                deferred.push((widget, Vec2::ZERO, clip, parent));
                continue;
            }
            let Some(&laid) = self.placed.get(&widget.id).or_else(|| {
                floats
                    .as_ref()
                    .filter(|_| floating)
                    .and_then(|(_, _, placed)| placed.get(&widget.id))
            }) else {
                if let Some(recorder) = &mut recorder {
                    recorder.absent(widget);
                }
                continue;
            };
            let resting_rect = laid.translate(offset);
            let mount = self.mounts(widget, now, drawn);
            let drift = match parent.and_then(|owner| Some((owner, self.placed.get(&owner)?))) {
                Some((owner, around)) if widget.style.reflow > 0.0 => {
                    let at = laid.min - around.min;
                    self.travel.borrow_mut().drifted(widget, (owner, at), self.animating, crumbled_by, now, drawn)
                }
                _ => Vec2::ZERO,
            };
            gliding |= drift != Vec2::ZERO;
            let shared = widget.skin.is_shared();
            let owner = parent.filter(|_| !shared);
            let outer = owner
                .and_then(|owner| zooms.get(&owner).copied())
                .unwrap_or(Zoom::NONE);
            if widget.keeps
                && recorder.is_none()
                && !floating
                && drift == Vec2::ZERO
                && outer.is_none()
                && parent.is_none_or(|parent| {
                    !railed.contains_key(&parent)
                        && !paned.contains_key(&parent)
                        && !rounds.contains_key(&parent)
                        && !groups.contains_key(&parent)
                })
            {
                let beneath_rail = !overlay;
                let pointer = input_state.pointer.filter(|at| {
                    !beneath_rail || self.rail_surface.get().is_none_or(|rail| !rail.contains(*at))
                });
                let mut moment = Moment {
                    climate,
                    scope: self.scope_key(&widget.chain, pointer, &mut scopes),
                    offset,
                    clip: inherited,
                    fade: input_state.opacity
                        * owner.and_then(|id| alphas.get(&id).copied()).unwrap_or(1.0)
                        * dimmed.get(&widget.id).copied().unwrap_or(1.0),
                    drawn,
                    soon,
                    list: parent.and_then(|parent| listed.get(&parent).copied()),
                    beneath_rail,
                    focus,
                    pointer: input_state.pointer,
                    beneath: &mut beneath,
                };
                if self.replay(widget, &mut moment, assets, &mut frame, &mut submit) {
                    continue;
                }
                recorder = Some(Recorder::new(widget, stack.len(), &moment, self.arranged));
            }
            if !outer.is_none() {
                zooms.insert(widget.id, outer);
            }
            let rect = outer.rect(resting_rect);
            let mut child_offset = offset;
            let mut child_clip = inherited;
            let lag = match parent.and_then(|owner| drifts.get(&owner)) {
                Some(&lag) => lag,
                None if widget.skin.kind == "fixed" => Vec2::ZERO,
                None => Vec2::new(0.0, screen_pending),
            };
            let mut child_lag = lag;
            if widget.skin.kind == "scroll" {
                let mut shift = self
                    .scrolled
                    .get(&widget.skin.key)
                    .copied()
                    .unwrap_or(Vec2::ZERO);
                if prop(&widget.skin, "axis") != "y" {
                    let shown = self.glide(&widget.skin.key, shift.x, now, glide_seconds);
                    let pending = shift.x - shown;
                    if let Some(&row) = row_keys.get(widget.skin.key.as_str()) {
                        crate::geometry::layout::set_row_scroll_pending(
                            input_state.context,
                            row,
                            pending,
                        );
                    }
                    gliding |= pending != 0.0;
                    child_lag.x += pending;
                    shift.x = shown;
                    if past_opacity < 1.0 && row_keys.contains_key(widget.skin.key.as_str()) {
                        let slot = widget
                            .children
                            .iter()
                            .filter_map(|child| self.placed.get(&child.id))
                            .map(|placed| placed.left())
                            .fold(f32::INFINITY, f32::min);
                        for child in &widget.children {
                            let Some(placed) = self.placed.get(&child.id) else {
                                continue;
                            };
                            let past = (slot - placed.left() + shown) / placed.width().max(1.0);
                            if past > 0.0 {
                                dimmed.insert(child.id, 1.0 - (1.0 - past_opacity) * past.min(1.0));
                            }
                        }
                    }
                }
                child_offset -= shift;
                if prop(&widget.skin, "axis") == "y" {
                    child_clip = inherited.intersect(rect);
                }
            }
            if widget.style.clips_children {
                child_clip = child_clip.intersect(rect);
            }
            drifts.insert(widget.id, child_lag);
            let clipping = widget.style.clips_children
                || widget.skin.kind == "scroll" && prop(&widget.skin, "axis") == "y";
            for (index, child) in widget.children.iter().enumerate().rev() {
                let slid = if widget.skin.kind == "pager" {
                    child_offset + self.page_offset(widget, index)
                } else {
                    child_offset
                };
                stack.push((child, slid, child_clip, Some(widget.id)));
            }
            let node = &widget.skin;
            let id = NODE_SKIN_BASE + widget.id as u64;
            let input = node.kind == "input";
            if node.kind == "grid" {
                let left = rect.bottom() - inherited.bottom();
                frame.layout.load_more.extend(self.next_page(node, left < viewport.height * PAGE_AHEAD));
            }
            let in_rail = widget.role & RAIL != 0
                || parent.is_some_and(|parent| railed.contains_key(&parent));
            if widget.role & CHOSEN != 0 && focus_target(node).is_some() {
                frame.layout.chosen.push(id);
            }
            if widget.role & PANE != 0
                || parent.is_some_and(|parent| paned.contains_key(&parent))
            {
                paned.insert(widget.id, ());
                if focus_target(node).is_some() {
                    frame.layout.pane.push(id);
                }
            }
            let list = if node.kind == "scroll" && prop(node, "axis") == "y" {
                Some(widget.id)
            } else {
                parent.and_then(|parent| listed.get(&parent).copied())
            };
            if let Some(list) = list {
                listed.insert(widget.id, list);
                if focus_target(node).is_some() {
                    frame.layout.scrolled.push((id, list as u64));
                }
            }
            if in_rail {
                railed.insert(widget.id, ());
                if focus_target(node).is_some() {
                    frame.layout.rail.push(id);
                }
            }
            if focus == Some(id) {
                let pins: Vec<(String, usize)> = widget
                    .chain
                    .iter()
                    .map(|link| link.id)
                    .chain([widget.id])
                    .filter_map(|id| self.members.get(&id).cloned())
                    .collect();
                if *self.pins.borrow() != pins {
                    *self.pins.borrow_mut() = pins;
                    if !self.settled(viewport) {
                        input_state.context.request_repaint();
                    }
                }
            }
            let beneath_rail = !in_rail && !overlay && !floating;
            let pointer = input_state.pointer.filter(|at| {
                !beneath_rail || self.rail_surface.get().is_none_or(|rail| !rail.contains(*at))
            });
            if !rect.intersects(inherited) && node.kind != "fixed" {
                let wanted = (node.kind == "image" && (recorder.is_some() || soon.intersects(rect)))
                    .then(|| art_request(node, laid.size(), viewport.width, scale))
                    .filter(|(_, priority)| *priority != ArtworkPriority::Hero)
                    .and_then(|(target, _)| {
                        let source = card_art(input_state.context, node).or_else(|| node.src.clone())?;
                        Some((source, target, None))
                    });
                if let Some((source, target, _)) = &wanted
                    && soon.intersects(rect)
                {
                    assets.prefetch_for(Some(source), *target, ArtworkPriority::Prefetch);
                }
                let target = focus_target(node).filter(|_| widget.style.letter.invisible != Some(true));
                if let Some(recorder) = &mut recorder {
                    recorder.piece(widget, parent, laid, target.clone(), wanted, None);
                }
                if let Some(target) = target {
                    frame.layout.focusable.push((id, resting_rect));
                    frame.layout.clipped.push((id, resting_rect.intersect(inherited)));
                    frame.targets.push((id, target));
                }
                continue;
            }
            let slides = widget.role & SEEKS != 0 && prop(node, "drag") == "setting";
            if slides {
                let shown = rect.intersect(inherited);
                frame.layout.sliders.push(shown);
                if let Some(at) = input_state.pointer.filter(|_| input_state.down) {
                    if !self.was_down.get() && pointer.is_some() && shown.contains(at) {
                        self.held.set(Some(widget.id));
                        self.slid.set(None);
                    }
                    if self.held.get() == Some(widget.id) {
                        let share = ((at.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
                        let range = SliderRange::of(node);
                        if let Some(value) = range.value_at(f64::from(share))
                            && self.slid.replace(Some(value)) != Some(value)
                        {
                            frame.layout.setting_change = Some(range.change(value));
                        }
                    }
                }
            } else if widget.role & SEEKS != 0 && prop(node, "drag") == "volume" {
                if let Some(at) = input_state.pointer.filter(|_| input_state.down) {
                    if !self.was_down.get() && rect.contains(at) {
                        self.held.set(Some(widget.id));
                    }
                    if self.held.get() == Some(widget.id) {
                        let share = ((at.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
                        let max = prop(node, "max").parse::<f32>().unwrap_or(100.0);
                        frame.layout.player_gesture = Some(crate::PlayerGesture::VolumeSlide(share * max));
                    }
                }
            } else if widget.role & SEEKS != 0
                && let Some(at) = input_state.pointer.filter(|at| rect.contains(*at))
            {
                let duration = prop(node, "max").parse::<f64>().unwrap_or(0.0);
                if duration > 0.0 {
                    let fraction = ((at.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
                    let time = duration * f64::from(fraction);
                    frame.layout.seek_hover = Some(time);
                    if input_state.down {
                        frame.layout.seek_to = Some(time);
                    }
                }
            }
            let search = input && prop(node, "kind") == "search";
            let kind = if prop(node, "kind") == "password" && prop(node, "reveal") != "true" {
                InputKind::Password
            } else {
                InputKind::Text
            };
            if widget.role & MODAL != 0 {
                frame.layout.focusable.clear();
            }
            if widget.role & SURFACE != 0 {
                frame.layout.focusable.push((crate::NODE_SURFACE, rect));
            }
            if input {
                fields.push((id, kind));
            }
            let target = focus_target(node).filter(|_| widget.style.letter.invisible != Some(true));
            let kept_target = target.clone().filter(|_| recorder.is_some());
            let focused = target.is_some() && focus == Some(id);
            let seek = (widget.role & SEEKS != 0 && !slides)
                .then(|| seek_marks(node, rect, input_state.pointer, focused))
                .flatten()
                .map(|mut marks| {
                    marks.dot = marks.dot.map(|x| (x * scale).round() / scale);
                    marks
                });
            let rise = if seek.is_some() { topmost(widget) + 1 - widget.order.get() } else { 0 };
            let video = (node.kind == "video").then(|| video_texture(node, input_state.context));
            if let Some(target) = target {
                if beneath_rail {
                    beneath.push(frame.layout.focusable.len());
                }
                frame.layout.focusable.push((id, resting_rect));
                if !inherited.contains_rect(rect) {
                    frame.layout.clipped.push((id, resting_rect.intersect(inherited)));
                }
                frame.targets.push((id, target));
            }
            let paint_clip = inherited.intersect(if input { rect } else { inherited });
            let interactive = node.action.is_some() || input;
            let hovered = pointer.is_some_and(|at| paint_clip.contains(at) && rect.contains(at));
            if node.kind == "pager" && widget.children.len() > 1 {
                self.turn_page(widget, rect, input_state.context);
                warm_pages(widget, laid.size(), viewport.width, scale, input_state.context, assets);
            }
            if widget.role & RAIL != 0 {
                rail_surface = Some(rect);
                let inside = input_state
                    .pointer
                    .is_some_and(|at| rect.expand(6.0).contains(at));
                let focus_in = focus
                    .and_then(|node| node.checked_sub(NODE_SKIN_BASE))
                    .is_some_and(|id| holds(widget, id as usize));
                rail_hot = Some(inside || focus_in);
            }
            if widget.role & HOVERS != 0
                && let Some(open) = self.open_float(widget, rect, hovered, viewport, shaper, scale, &input_state)
            {
                floats = Some(open);
            }
            let selected = widget.role & CHOSEN != 0;
            let pressed = hovered && input_state.down;
            if pressed && widget.within & MARKS != 0 {
                self.travel.borrow_mut().touched = Some(widget.id);
            }
            let group = if widget.within & INDICATES != 0 {
                let pace = stylesheet::base_with(&prop(node, "indicator"), &[]);
                if let Some(member) = travel::chosen(widget)
                    && let Some(at) = self.placed.get(&member.id)
                {
                    let at = at.translate(Vec2::ZERO - laid.min.to_vec2());
                    self.travel.borrow_mut().slide(widget.id, member.id, at, &pace, now, drawn);
                }
                Some((widget.id, widget.order.get() + 1, pace))
            } else {
                parent.and_then(|owner| groups.get(&owner).copied())
            };
            if let Some(group) = group {
                groups.insert(widget.id, group);
            }
            let flags = u8::from(hovered) * stylesheet::HOVERED
                | u8::from(focused) * stylesheet::FOCUSED
                | u8::from(pressed) * stylesheet::PRESSED
                | u8::from(selected) * stylesheet::SELECTED;
            self.states.borrow_mut().insert(widget.id, (rect, flags));
            let state = stylesheet::State {
                hovered,
                pressed,
                focused,
                enabled: widget.role & DISABLED == 0,
                selected,
                passive: !interactive,
            };
            let look = self.look(widget, state, (flags, metrics), pointer, &mut scopes, mount, &input_state);
            let (mut resolved, passed) = self.shifted(widget, look, now);
            let pill = group.filter(|(group, ..)| *group != widget.id).and_then(|(group, _, pace)| {
                let mut travel = self.travel.borrow_mut();
                if travel.vacated(group, widget.id) && flags & (stylesheet::HOVERED | stylesheet::FOCUSED) == 0 {
                    resolved.fill = Color32::TRANSPARENT;
                }
                if !selected || resolved.gradient.is_some() {
                    return None;
                }
                travel.pill(group, widget.id, resting_rect, resolved.fill, &pace, now)
            });
            if pill.is_some() {
                resolved.fill = Color32::TRANSPARENT;
                gliding = true;
            }
            gliding |= passed.is_some();
            if inspecting
                && (hovered || focused && input_state.pointer.is_none())
                && let Some(parts) = widget.parts
            {
                let frames = self.frames(widget, pointer);
                crate::skin::inspect::record(parts, state, &frames, rect, viewport.width);
            }
            if let Some(passed) = if focused { Some(resolved) } else { passed } {
                self.focused_styles.borrow_mut().insert(widget.id, passed);
            } else {
                self.focused_styles.borrow_mut().remove(&widget.id);
            }
            let style = &resolved;
            let flown = self.travel.borrow_mut().flown(widget, mount.fresh, now, drawn);
            gliding |= flown.is_some_and(|(_, _, progress)| progress < 1.0);
            let free = flown.filter(|(_, _, progress)| {
                *progress < 1.0 && widget.children.is_empty()
            });
            let resting_rect = free.map_or(resting_rect, |(from, _, progress)| {
                travel::between(from, resting_rect, progress)
            });
            let outer = if drift == Vec2::ZERO { outer } else { outer.after(drift) };
            let zoom = if free.is_some() {
                Zoom::NONE
            } else if let Some((from, _, progress)) = flown {
                Zoom::flight(from, resting_rect, progress)
            } else if style.scale == 1.0 && style.translate == [0.0; 4] {
                outer
            } else {
                outer.around(resting_rect, style.scale, style.translate)
            };
            let paint_clip = if free.is_some() { clip } else { paint_clip };
            if !zoom.is_none() {
                zooms.insert(widget.id, zoom);
            }
            let rect = zoom.rect(resting_rect);
            if clipping && zoom != outer {
                let clip = inherited.intersect(rect);
                let first = stack.len() - widget.children.len();
                for child in &mut stack[first..] {
                    child.2 = clip;
                }
            }
            if focused && !input {
                let resting = widget.parts.map_or(widget.style, |(rule, modifiers)| {
                    let frames = self.frames(widget, None);
                    stylesheet::within(&frames, || stylesheet::base_with(rule, modifiers))
                });
                let solid = resting.fill.a() > 0 || resting.gradient.is_some();
                let filled = style.fill.a() > 0 || style.gradient.is_some();
                let ringless = style.ringless || widget.skin.props.get("modal").is_some_and(truthy);
                if !ringless && solid {
                    let radius = style.radius.of(rect.height()).min(rect.height() * 0.5);
                    let resting = rect.translate(-lag);
                    ring = Some((id, resting.expand(RING_GAP), radius + RING_GAP));
                } else if !ringless {
                    ring_art = first_image(widget).map(|art| (art, id));
                }
                if (style.ringless || !filled) && style.scale <= 1.0 {
                    plain.insert(widget.id, ());
                }
            }
            if let Some((art, owner)) = ring_art
                && art == widget.id
            {
                ring = Some((owner, rect.translate(-lag), style.radius.of(rect.height())));
            }
            let alpha = owner.and_then(|id| alphas.get(&id).copied()).unwrap_or(1.0)
                * style.opacity.clamp(0.0, 1.0)
                * dimmed.get(&widget.id).copied().unwrap_or(1.0);
            if alpha != 1.0 {
                alphas.insert(widget.id, alpha);
            }
            let rounded = parent
                .filter(|_| node.kind != "fixed")
                .and_then(|id| rounds.get(&id).cloned());
            let rounded = match free {
                Some((_, radius, progress)) => Some(Shared::from(vec![Rounded {
                    rect: scene_rect(resting_rect),
                    radii: [radius * (1.0 - progress); 4],
                }])),
                None => rounded,
            };
            let corner = style.radius.of(resting_rect.height());
            let corner_now = corner * zoom.scale;
            let corners = style.radii(resting_rect.height());
            let inner = if style.clips_children && (corner > 0.0 || style.corners != [None; 4]) {
                let mut shapes = rounded.as_deref().map_or_else(Vec::new, <[_]>::to_vec);
                shapes.push(Rounded {
                    rect: scene_rect(rect),
                    radii: match style.corners {
                        [None, None, None, None] => [corner_now; 4],
                        _ => corners.map(|corner| corner * zoom.scale),
                    },
                });
                Some(Shared::from(shapes))
            } else {
                rounded.clone()
            };
            if let Some(inner) = inner {
                rounds.insert(widget.id, inner);
            }
            let inherited = parent.and_then(|id| softened.get(&id).cloned());
            let effects = if style.layers.iter().any(Option::is_some) {
                let mut path = inherited.as_deref().map_or_else(Vec::new, <[_]>::to_vec);
                path.extend(style.layers.iter().enumerate().rev().filter_map(|(at, filter)| {
                    Some(Effect {
                        key: widget.id as u64 * LAYERS as u64 + at as u64,
                        filter: (*filter)?,
                    })
                }));
                Some(Shared::from(path))
            } else {
                inherited
            };
            if let Some(effects) = &effects {
                softened.insert(widget.id, effects.clone());
            }
            let fade = input_state.opacity * alpha;
            let art = if node.kind == "image" {
                let (target, priority) = art_request(node, laid.size(), viewport.width, scale);
                if priority == ArtworkPriority::Hero {
                    input_state.context.data_mut(|data| data.insert_temp(backdrop_id(), target));
                }
                if prop(node, "warm") == "episode" {
                    input_state.context.data_mut(|data| data.insert_temp(episode_still_id(), target));
                }
                let mut source = card_art(input_state.context, node).or_else(|| node.src.clone());
                let mut texture = assets.texture_for(source.as_deref(), target, priority);
                if let Some(recorder) = &mut recorder
                    && (priority == ArtworkPriority::Hero || texture.is_none() && source.is_some())
                {
                    recorder.spoil();
                }
                if texture.is_none() {
                    texture = assets.cached_texture(source.as_deref());
                }
                let fallback = prop(node, "fallback").into_owned();
                if texture.is_none() && !fallback.is_empty() {
                    texture = assets.texture_for(Some(&fallback), target, ArtworkPriority::Visible);
                    if texture.is_some() {
                        source = Some(fallback);
                    }
                }
                if texture.is_none() && source != node.src {
                    texture = assets.texture_for(node.src.as_deref(), target, priority);
                    if texture.is_some() {
                        source = node.src.clone();
                    }
                }
                (texture, source, target)
            } else if let Some(url) = style.picture {
                let fitted = matches!(style.picture_size, Some("cover" | "contain"));
                let target = if fitted {
                    crate::artwork_target_size(laid.size(), scale)
                } else {
                    [2048, 2048]
                };
                let texture = assets.texture_for(Some(url), target, ArtworkPriority::Visible);
                (texture, Some(url.into()), target)
            } else {
                (None, None, [0, 0])
            };
            if node.kind == "image" {
                ready_logo(input_state.context, node, art.2, assets);
            }
            let motion = (node.kind == "image" && !prop(node, "motion").is_empty())
                .then(|| {
                    let on_screen = {
                        let view = Rect::from_min_size(
                            Pos2::ZERO,
                            Vec2::new(viewport.width, viewport.height),
                        );
                        let visible = rect.intersect(view);
                        visible.is_positive() && visible.area() >= rect.area() * 0.6
                    };
                    let playing = prop(node, "autoplay") != "false"
                        && on_screen
                        && (!fluxa_artwork::low_memory() || focused);
                    if !(playing || hovered) {
                        return None;
                    }
                    let target = fluxa_artwork::animation_target_size(
                        crate::artwork_target_size(rect.size(), scale),
                    );
                    assets.animated_texture_for(
                        Some(&prop(node, "motion")),
                        target,
                        ArtworkPriority::Visible,
                    )
                })
                .flatten();
            let motion_key = motion.as_ref().map(|frame| {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                (
                    frame.uv.min.x.to_bits(),
                    frame.uv.min.y.to_bits(),
                    frame.uv.max.x.to_bits(),
                    frame.uv.max.y.to_bits(),
                )
                    .hash(&mut hasher);
                (3u8, hasher.finish())
            });
            let art_key = art.0.map(|texture| match texture {
                TextureId::Managed(id) => (0u8, id),
                TextureId::User(id) => (1u8, id),
            });
            let edit_key = if input {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                prop(node, "value").hash(&mut hasher);
                if focused && let Some(view) = edit.filter(|view| view.node == id) {
                    view.selection.hash(&mut hasher);
                    view.composing.hash(&mut hasher);
                }
                hasher.finish()
            } else {
                0
            };
            let filled = (node.kind == "icon" && node.props.contains_key("fill")).then(|| {
                crate::theme::motion::ease(
                    input_state.context,
                    Id::new(("icon-fill", widget.id)),
                    f32::from(prop(node, "fill") == "true"),
                    FILL_SECONDS,
                    crate::theme::motion::Ease::Out,
                )
            });
            let plane = art
                .1
                .clone()
                .filter(|url| {
                    art.0.is_none()
                        && !url.trim().is_empty()
                        && assets.dom_images()
                        && assets.artwork_failed(Some(url), art.2)
                });
            let art_key = art_key
                .or(plane.as_ref().map(|_| (4u8, 0)))
                .or(video.flatten().map(|texture| match texture {
                    TextureId::Managed(id) => (0u8, id),
                    TextureId::User(id) => (1u8, id),
                }))
                .or(motion_key)
                .or(filled.map(|filled| (5u8, u64::from(filled.to_bits()))))
                .or(seek.map(|marks| {
                    (
                        2u8,
                        (u64::from(marks.hover.map_or(0, |(x, _)| x.to_bits()))
                            | u64::from(marks.dot.map_or(0, f32::to_bits)) << 32)
                            ^ marks
                                .hover
                                .and_then(|(_, time)| {
                                    seek_preview(input_state.context)
                                        .thumbnail_near(time, marks.duration)
                                })
                                .map_or(0, |(at, _)| at.to_bits().rotate_left(17))
                            ^ (rise as u64).rotate_left(40)
                            ^ u64::from(marks.grown).rotate_left(63),
                    )
                }));
            let share = |key: &str, fallback: f32| {
                prop(node, key)
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .map_or(fallback, |share| share.clamp(0.0, 1.0))
            };
            let (start, span) = if widget.role & SPLIT != 0 {
                whole_pixels(share("start", 0.0), share("span", 1.0), rect.width() * scale)
            } else {
                (0.0, 1.0)
            };
            let split = |rect: Rect| part_of(rect, [start, span]);
            let rect = split(rect);
            let [tint, ink, edge] = ["tint", "color", "border"].map(|key| {
                (widget.role & TINTED != 0)
                    .then(|| crate::skin::typography::hex_color(&prop(node, key)))
                    .flatten()
            });
            let dressing = (node.kind == "image")
                .then(|| {
                    let card = crate::widgets::card_registry::card(&prop(node, "overlayCard"));
                    let rank = prop(node, "rank").parse::<usize>().ok();
                    (card.is_some() || rank.is_some()).then_some((card, rank))
                })
                .flatten();
            let dressing_key = dressing.as_ref().map_or(0, |(card, rank)| {
                crate::widgets::poster_overlay::revision(
                    input_state.context,
                    assets,
                    rect,
                    scale,
                    card.as_deref(),
                    *rank,
                )
            });
            let cue = (node.kind == "video" && node.props.get("subtitles").is_some_and(truthy))
                .then(|| playing_video(input_state.context))
                .flatten()
                .filter(|playing| playing.item == prop(node, "item"))
                .and_then(|playing| playing.subtitle);
            let growth = (node.kind == "video" && prop(node, "source") == "expanded")
                .then(|| expanded_trailer(input_state.context))
                .flatten()
                .and_then(|state| state["progress"].as_f64())
                .map(f64::to_bits);
            let dissolve = (node.kind == "image" && !prop(node, "dissolve").is_empty()).then(|| {
                dissolve::dissolve(
                    input_state.context,
                    widget.id,
                    (art.0, art.1.as_deref(), art.2),
                    assets,
                )
            });
            let arrived = if style.arrival > 0.0 && dissolve.is_none() && art.1.is_some() {
                crate::theme::motion::arrival_over(
                    input_state.context,
                    Id::new(("arrival", widget.id)),
                    art.0.is_some(),
                    style.arrival,
                    crate::theme::motion::Ease::Token,
                )
            } else {
                1.0
            };
            let wash = wash_texture(node, input_state.context, assets);
            let video_key = crate::util::fast::hash((
                &cue,
                growth,
                dissolve.as_ref().map(Dissolve::key),
                wash.map(texture_key),
                arrived.to_bits(),
            ));
            let layer = self.layer_base + widget.order.get();
            let paint_key: PaintKey = (
                focused,
                self.style_generation,
                scale.to_bits(),
                Style {
                    opacity: 1.0,
                    scale: 1.0,
                    translate: [0.0; 4],
                    ..resolved
                },
                flags,
                art_key,
                edit_key,
                (dressing_key, [tint, ink, edge], video_key),
                effect_key(effects.as_deref()),
            );
            if let Some(pill) = pill {
                let under = group.map_or(widget.order.get(), |(_, under, _)| under);
                submit(
                    PILL_IDS | widget.id as u64,
                    Some(vec![(
                        0,
                        Node {
                            layer: self.layer_base + under,
                            clip: scene_rect(paint_clip),
                            rounded: rounded.clone(),
                            primitive: Primitive::Quad {
                                rect: scene_rect(zoom.rect(pill.rect)),
                                radii: [corner_now.min(pill.rect.height() * 0.5); 4],
                                fill: Fill::Solid(rgba(pill.fill)),
                                border: None,
                                picture: None,
                                backdrop: 0.0,
                            }
                            .faded(fade),
                        },
                    )]),
                );
            }
            let absolute = node.kind == "video" || wash.is_some() || seek.is_some();
            let pose = if absolute {
                Pose {
                    rect,
                    zoom: Zoom::NONE,
                    fade,
                    clip: paint_clip,
                    rounded: rounded.clone(),
                }
            } else {
                Pose {
                    rect: split(resting_rect),
                    zoom,
                    fade,
                    clip: paint_clip,
                    rounded: rounded.clone(),
                }
            };
            if let Some(recorder) = &mut recorder {
                let logo = dressing.as_ref().and_then(|(card, _)| card.as_deref()).and_then(|card| {
                    let (source, target) =
                        crate::widgets::poster_overlay::logo_art(input_state.context, card, rect.size(), scale)?;
                    let texture = assets.texture_for(Some(&source), target, ArtworkPriority::Visible);
                    Some((source, target, texture))
                });
                let busy = flags & !stylesheet::SELECTED != 0
                    || widget.tween.is_some()
                    || widget.shift.borrow().is_some()
                    || widget.parts.is_some() && widget.look.borrow().is_none()
                    || arrived < 1.0
                    || art.0.is_none() && art.1.is_some()
                    || logo.as_ref().is_some_and(|(.., texture)| texture.is_none());
                if busy {
                    recorder.spoil();
                }
                let held = art.0.and_then(|texture| Some((art.1.clone()?, art.2, Some(texture))));
                recorder.piece(
                    widget,
                    parent,
                    laid,
                    kept_target,
                    None,
                    Some(Shown {
                        pose: &pose,
                        alpha: fade,
                        part: [start, span],
                        art: held,
                        logo,
                    }),
                );
            }
            if let Some(was) = widget.painted.borrow_mut().as_mut()
                && was.key == paint_key
                && if absolute { was.pose.rect == rect && was.pose.clip == paint_clip } else { was.fits(pose.rect) }
            {
                was.style = resolved;
                submit(id, was.reposed(pose, layer, drawn));
                continue;
            }
            let rect = pose.rect;
            let mut brush = Brush {
                layer,
                clip: OPEN,
                rounded: None,
                fade: 1.0,
                parts: Vec::new(),
            };
            let mut look = if input {
                let mut look = stylesheet::base_with("input", &[]);
                if style.fill != Color32::TRANSPARENT {
                    look.fill = style.fill;
                }
                look
            } else {
                style.clone()
            };
            if let Some(tint) = tint {
                look.fill = tint;
                look.gradient = None;
            }
            if let Some(ink) = ink {
                look.text = ink;
                look.text_declared = true;
            }
            if let Some(edge) = edge {
                look.border = edge;
                look.stroke = look.stroke.max(1.0);
            }
            let radius = if search {
                rect.height() * crate::vars::px("pill-ratio")
            } else if input {
                crate::control_radius()
            } else {
                look.radius.of(rect.height())
            };
            let radii = if input {
                [radius; 4]
            } else {
                look.radii(rect.height())
            };
            let sides = look.sides().filter(|_| !focused || !input);
            let border = if focused && input {
                Some(Border {
                    width: crate::vars::px("focus-ring-width").max(1.0),
                    color: rgba(crate::text_primary()),
                })
            } else if look.stroke > 0.0 && sides.is_none() {
                Some(Border {
                    width: look.stroke,
                    color: rgba(look.border),
                })
            } else {
                None
            };
            let fill = if search && style.fill == Color32::TRANSPARENT {
                Fill::Solid(rgba(crate::geometry::metrics::ink(crate::theme::style::tone::faint())))
            } else if let Some(gradient) = look.gradient {
                let stops: Vec<_> = gradient.stops[..gradient.len]
                    .iter()
                    .map(|(at, color)| (*at, rgba(*color)))
                    .collect();
                match gradient.sweep {
                    None => Fill::linear(&stops, gradient.angle),
                    Some(Round::Ellipse) => Fill::swept(&stops, Sweep::Ellipse),
                    Some(Round::Circle) => Fill::swept(&stops, Sweep::Circle),
                    Some(Round::Conic) => Fill::swept(&stops, Sweep::Conic(gradient.angle)),
                }
            } else {
                Fill::Solid(rgba(look.fill))
            };
            let hidden = node.kind == "image"
                && arrived >= 1.0
                && border.is_none()
                && look.backdrop <= 0.0
                && !contains(node)
                && look.fit.is_none()
                && art.0.is_some()
                && assets.texture_opaque(art.1.as_deref());
            let screen = Vec2::new(viewport.width + viewport.side_inset, viewport.height);
            let picture = wash.map(|texture| Picture {
                texture: texture_key(texture),
                uv: fluxa_scene::Rect::new(
                    rect.min.x / screen.x,
                    rect.min.y / screen.y,
                    rect.width() / screen.x,
                    rect.height() / screen.y,
                ),
            });
            let fill = if picture.is_some() { stencil(fill) } else { fill };
            let framed = art.0.is_some() || dissolve.is_some();
            let under = border.filter(|_| !framed);
            if !hidden && (fill != Fill::NONE || under.is_some() || picture.is_some() || look.backdrop > 0.0) {
                brush.push(
                    0,
                    Primitive::Quad {
                        rect: scene_rect(rect),
                        radii,
                        fill,
                        border: under,
                        picture,
                        backdrop: look.backdrop,
                    },
                );
            }
            let subject = Subject {
                node,
                look: &look,
                rect,
                radius,
                context: input_state.context,
                shaper,
                scale,
            };
            if search {
                brush.search_glyph(rect);
            }
            if input || node.kind == "text" {
                let padding = node.padding.or(style.padding_box).unwrap_or([style.padding; 4]);
                let field = input.then(|| Field {
                    search,
                    secret: kind.secret(),
                    focused,
                    edit: edit.filter(|view| view.node == id),
                });
                subject.text(&mut brush, widget.text_style(style), padding, field);
            } else if prop(node, "logo") == "wordmark"
                && let Some(texture) = wordmark
            {
                subject.logo(&mut brush, texture);
            }
            if node.kind == "icon" {
                let logo = prop(node, "logo");
                if logo.is_empty() {
                    let grown = parent.is_some_and(|owner| plain.contains_key(&owner));
                    subject.icon(&mut brush, assets, filled.unwrap_or(0.0), grown);
                } else if logo != "wordmark"
                    && let Some((texture, _)) = assets.logo(&logo)
                {
                    subject.logo(&mut brush, texture_key(texture));
                }
            }
            if let Some(dissolve) = &dissolve {
                for (slot, (texture, source, alpha)) in (2..).zip(&dissolve.layers) {
                    brush.fade = *alpha;
                    subject.image(&mut brush, assets, slot, *texture, source.as_deref(), art.2);
                }
                brush.fade = 1.0;
            } else if let (Some(texture), source, target) = &art {
                brush.fade = arrived;
                if node.kind != "image" && look.picture.is_some() {
                    subject.tiled(&mut brush, assets, radii, *texture, source.as_deref());
                } else {
                    subject.image(&mut brush, assets, 3, *texture, source.as_deref(), *target);
                }
                brush.fade = 1.0;
            } else if let Some(url) = plane {
                subject.plane(&mut brush, url);
            }
            if let Some(motion) = &motion {
                brush.motion(motion, rect, radius);
            }
            if framed && !hidden && border.is_some() {
                brush.push(
                    9,
                    Primitive::Quad {
                        rect: scene_rect(rect),
                        radii,
                        fill: Fill::NONE,
                        border,
                        picture: None,
                        backdrop: 0.0,
                    },
                );
            }
            if let Some(sides) = sides {
                brush.edges(rect, radii, sides, look.dash);
            }
            if node.kind == "qr" {
                brush.qr(node, rect);
            }
            if let Some(Some(texture)) = video {
                subject.video(&mut brush, texture, viewport, paint_clip);
            }
            if let Some(marks) = seek {
                brush.layer = layer + rise;
                subject.seek(&mut brush, marks);
                brush.layer = layer;
            }
            if let Some((card, rank)) = &dressing {
                subject.dressing(&mut brush, assets, card.as_deref(), *rank);
            }
            brush.shadow(rect, radius, &look);
            brush.inset_shadow(rect, radii, &look);
            if let Some(tone) = look.letter.tone.filter(|tone| *tone != Tone::IDENTITY) {
                for (_, node) in &mut brush.parts {
                    if !matches!(node.primitive, Primitive::Hole { .. }) {
                        let inner = Box::new(node.primitive.clone());
                        node.primitive = Primitive::Toned { tone, inner };
                    }
                }
            }
            if let Some(effects) = &effects {
                for (_, node) in &mut brush.parts {
                    if !matches!(node.primitive, Primitive::Hole { .. }) {
                        let inner = Box::new(node.primitive.clone());
                        node.primitive = Primitive::Layered {
                            effects: effects.to_vec().into(),
                            inner,
                        };
                    }
                }
            }
            if look.letter.invisible == Some(true) {
                brush.parts.clear();
            }
            let painted = Painted {
                key: paint_key,
                style: resolved,
                order: layer,
                drawn_at: rect,
                pose,
                parts: brush.parts,
                frame: drawn,
            };
            let mut parts = painted.posed();
            *widget.painted.borrow_mut() = Some(Box::new(painted));
            if let Some(text) = &cue {
                let size = (rect.width() / 56.0).clamp(14.0, 30.0);
                let beside = if rect.width() > rect.height() { rect.width() * 0.42 } else { 0.0 };
                let area = Rect::from_min_max(Pos2::new(rect.min.x + beside, rect.min.y), rect.max);
                let mut line = crate::screens::player::cue_node(
                    shaper,
                    text,
                    area,
                    size,
                    rect.height() * 0.11,
                    self.layer_base + LAYER_STRIDE - 4,
                );
                line.clip = scene_rect(paint_clip);
                parts.push((30, line));
            }
            submit(id, Some(parts));
        }
        if let Some((node, rect, radius)) = ring
            && !viewport.is_compact()
        {
            let scope = self.layer_base as u64;
            let (rect, radius, width, color) = crate::widgets::components::ring_look(
                input_state.context,
                node,
                scope,
                rect,
                radius,
            );
            submit(
                NODE_SKIN_BASE - 1 - (self.layer_base + LAYER_STRIDE) as u64,
                Some(vec![(
                    0,
                    Node {
                        layer: self.layer_base + LAYER_STRIDE - 2,
                        clip: scene_rect(clip),
                        rounded: None,
                        primitive: Primitive::Quad {
                            rect: scene_rect(rect),
                            radii: [radius; 4],
                            fill: Fill::NONE,
                            border: Some(Border {
                                width,
                                color: rgba(color),
                            }),
                            picture: None,
                            backdrop: 0.0,
                        },
                    },
                )]),
            );
        } else {
            crate::widgets::components::drop_ring(input_state.context, self.layer_base as u64);
        }
        {
            let mut ghosts = self.ghosts.borrow_mut();
            Ghost::paint(&mut ghosts, now, self.layer_base, input_state.opacity, &mut submit);
            gliding |= !ghosts.is_empty();
        }
        self.rail_surface.set(rail_surface);
        if let Some(rail) = rail_surface
            && input_state.pointer.is_some_and(|at| rail.contains(at))
        {
            for &index in &beneath {
                if let Some((_, bounds)) = frame.layout.focusable.get_mut(index)
                    && bounds.intersects(rail)
                {
                    bounds.min.x = rail.right();
                    bounds.max.x = bounds.max.x.max(rail.right() + 1.0);
                }
            }
        }
        if let Ok(mut slot) = FIELD_KINDS.lock() {
            *slot = fields;
        }
        if !input_state.down {
            self.held.set(None);
        }
        self.was_down.set(input_state.down);
        self.gliding.set(gliding);
        if gliding || self.animating || self.behind || !self.invalid.borrow().is_empty() {
            input_state.context.request_repaint();
        }
        if let Some(hot) = rail_hot {
            crate::widgets::sidebar::set_nav_hot(hot);
        }
        if crate::widgets::sidebar::nav_hot() != self.rail_open.replace(crate::widgets::sidebar::nav_hot()) {
            input_state.context.request_repaint();
        }
        frame
    }
}

fn effect_key(effects: Option<&[Effect]>) -> u64 {
    use std::hash::{Hash, Hasher};
    let Some(effects) = effects else {
        return 0;
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for effect in effects {
        effect.key.hash(&mut hasher);
        match effect.filter {
            Filter::Blur(blur) => blur.to_bits().hash(&mut hasher),
            Filter::Shadow {
                offset,
                blur,
                color,
            } => (offset.map(f32::to_bits), blur.to_bits(), color.0).hash(&mut hasher),
        }
    }
    hasher.finish()
}
