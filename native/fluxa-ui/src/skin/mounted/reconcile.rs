use super::*;
use std::ops::Range;

pub(super) struct View<'a> {
    pub(super) scrolled: &'a HashMap<String, Vec2>,
    pub(super) fresh: HashMap<String, Vec2>,
    pub(super) placed: &'a Placed,
    pub(super) size: Vec2,
    pub(super) scroll_y: f32,
    pub(super) margin: usize,
}

impl View<'_> {
    pub(super) fn offset(&self, track: &Track) -> f32 {
        match &track.scroller {
            Some(Scroller::Strip(key)) => self.at(key).x,
            Some(Scroller::Pane(key)) => self.at(key).y,
            _ => self.scroll_y,
        }
    }

    pub(super) fn at(&self, key: &str) -> Vec2 {
        self.fresh
            .get(key)
            .or_else(|| self.scrolled.get(key))
            .copied()
            .unwrap_or(Vec2::ZERO)
    }

    fn extent(&self, track: &Track) -> f32 {
        let horizontal = track.axis == Some(Axis::X);
        let full = if horizontal { self.size.x } else { self.size.y };
        track
            .scroller_id
            .and_then(|id| self.placed.get(&id))
            .map(|rect| if horizontal { rect.width() } else { rect.height() })
            .filter(|extent| *extent > 0.0)
            .map_or(full, |extent| extent.min(full))
    }

    pub(super) fn covers(&self, track: &Track, pins: &[usize]) -> bool {
        if track.unfinished {
            return false;
        }
        let offset = self.offset(track);
        let extent = self.extent(track);
        let (over, margin) = self.reach(track, offset, extent);
        track.holds(&track.demand(offset, extent, over * 0.5, margin, pins))
    }

    fn reach(&self, track: &Track, offset: f32, extent: f32) -> (f32, usize) {
        let untouched = track.axis == Some(Axis::X) && offset <= 0.0;
        if untouched && self.margin < AHEAD {
            (0.0, 0)
        } else {
            (track.overscan(extent), self.margin)
        }
    }

    pub(super) fn fills(&self, track: &Track, pins: &[usize]) -> bool {
        track.hidden || track.holds(&track.demand(self.offset(track), self.extent(track), 0.0, 0, pins))
    }
}

pub(super) fn pinned(
    pins: &[(String, usize)],
    revealed: &[(String, usize)],
    key: &str,
    track: &Track,
) -> Vec<usize> {
    let mut lines: Vec<usize> = pins
        .iter()
        .filter(|(list, _)| list == key)
        .map(|(_, line)| *line)
        .collect();
    let per = track.per_line.max(1);
    let asked = match (&track.parent, revealed) {
        (None, [(source, index), ..]) if *source == track.source => Some(*index),
        (Some((owner, item)), [(outer, at), (source, index)])
            if owner == outer && item == at && *source == track.source =>
        {
            Some(*index)
        }
        _ => None,
    };
    lines.extend(asked.map(|index| index / per));
    lines
}

pub(super) struct Pass<'a> {
    pub(super) next_id: &'a mut usize,
    pub(super) ids: &'a mut HashMap<String, usize, crate::util::fast::Build>,
    pub(super) tracks: &'a mut HashMap<String, Track>,
    pub(super) members: &'a mut IdMap<(String, usize)>,
    pub(super) pins: &'a [(String, usize)],
    pub(super) revealed: &'a [(String, usize)],
    pub(super) view: View<'a>,
    pub(super) row_offsets: &'a [f32],
    pub(super) float: Option<usize>,
    pub(super) stale: &'a [usize],
    pub(super) restyle: bool,
    pub(super) containers: Vec<Container>,
    pub(super) queried: Vec<(usize, Vec2)>,
    pub(super) ordinal: usize,
    pub(super) scroller: (Scroller, Option<usize>),
    pub(super) item: Option<(String, usize)>,
    pub(super) seen: Vec<String>,
    pub(super) tweening: bool,
    pub(super) changed: bool,
    pub(super) lines: usize,
    pub(super) cards: usize,
    pub(super) hidden: bool,
    pub(super) short: bool,
    pub(super) drawn: u64,
    pub(super) ghosts: &'a mut Vec<Ghost>,
    pub(super) travel: &'a mut Travel,
}

#[derive(Clone, Copy)]
pub(super) struct Mark {
    index: usize,
    len: usize,
    item: Option<(usize, usize)>,
}

pub(super) struct Listed {
    key: String,
    source: String,
    items: Vec<Vec<usize>>,
    in_sight: Vec<Range<usize>>,
}

pub(super) fn proportional(skin: &Resolved, style: &Style) -> bool {
    !skin.fill
        && !style.fill_space
        && skin.width.or(style.width).is_none()
        && style.width_pct.is_some()
        && skin.height.or(style.height).or(style.height_pct).or(style.height_vh).is_none()
        && style.height_calc == 0
        && style.aspect.is_some_and(|ratio| ratio > 0.0)
}

pub(super) fn page_margins() -> [f32; 2] {
    [crate::geometry::metrics::gutter_start(), crate::vars::px("gutter")]
}

pub(super) fn grid_cells(skin: &Resolved, style: &Style, view: Vec2, room: f32) -> (f32, f32, [f32; 2], f32) {
    let own = skin
        .width
        .or(style.width_vw.map(|share| share * view.x));
    let margin = if own.is_some() || prop(skin, "gutter") == "none" {
        [0.0; 2]
    } else {
        page_margins()
    };
    let room = if room > 0.0 { room } else { view.x };
    let inner = own.unwrap_or(room - margin[0] - margin[1]);
    let columns = skin
        .props
        .get("columns")
        .and_then(|value| match value {
            serde_json::Value::String(text) => text.trim().parse::<u64>().ok(),
            other => other.as_u64(),
        })
        .filter(|columns| *columns > 0)
        .or(style.columns.map(u64::from));
    let gap = skin.gap.unwrap_or(if style.gap > 0.0 {
        style.gap
    } else {
        crate::vars::px("control-gap")
    });
    let cell = match (columns, style.column_width) {
        (Some(columns), _) => (inner - gap * (columns - 1) as f32) / columns as f32,
        (None, Some(target)) => {
            let count = ((inner + gap) / (target + gap)).floor().max(1.0);
            (inner - gap * (count - 1.0)) / count
        }
        (None, None) => inner,
    };
    (cell.floor().max(1.0), gap, margin, inner)
}

impl Pass<'_> {
    pub(super) fn expand(
        &mut self,
        skin: &Resolved,
        style: &Style,
        id: usize,
    ) -> (Vec<Resolved>, Vec<Mark>, Vec<Listed>) {
        let horizontal = skin.kind == "scroll" && prop(skin, "axis") != "y";
        let axis = if horizontal { Axis::X } else { Axis::Y };
        let (per_line, gap) = if skin.kind == "grid" {
            let room = self.view.placed.get(&id).map_or(0.0, |rect| rect.width());
            let (cell, gap, _, inner) = grid_cells(skin, style, self.view.size, room);
            ((((inner + gap) / (cell + gap)).floor() as usize).max(1), gap)
        } else {
            (1, skin.gap.unwrap_or(style.gap))
        };
        let len: usize = skin
            .children
            .iter()
            .map(|child| child.lazy.as_ref().map_or(1, |handle| handle.count()))
            .sum();
        let mut nodes = Vec::new();
        let mut marks = Vec::new();
        let mut listed = Vec::new();
        let mut base = 0;
        for child in skin.children.iter() {
            let Some(handle) = &child.lazy else {
                nodes.push(child.clone());
                marks.push(Mark { index: base, len, item: None });
                base += 1;
                continue;
            };
            let key = child.key.clone();
            let mut track = self.tracks.remove(&key).unwrap_or_else(|| Track {
                estimate: self.neighbour_size(axis),
                ..Track::default()
            });
            let count = handle.count();
            track.axis = Some(axis);
            track.count = count;
            track.per_line = per_line;
            track.gap = gap;
            track.source = window::source(handle);
            track.parent = self.item.clone();
            let (scroller, scroller_id) = if horizontal {
                (Scroller::Strip(skin.key.clone()), Some(id))
            } else {
                self.scroller.clone()
            };
            track.scroller = Some(scroller);
            track.scroller_id = scroller_id;
            let pins = pinned(self.pins, self.revealed, &key, &track);
            let offset = self.view.offset(&track);
            let extent = self.view.extent(&track);
            let over = track.overscan(extent);
            let ahead = track.demand(offset, extent, over, AHEAD, &pins);
            let (reach, margin) = self.view.reach(&track, offset, extent);
            let wanted = track.demand(offset, extent, reach, margin, &pins);
            let mut in_sight = track.demand(offset, extent, 0.0, 0, &pins);
            if horizontal && self.hidden {
                in_sight.truncate(1);
                in_sight.iter_mut().for_each(|range| range.end = range.end.min(range.start + 1));
            }
            let budget = if horizontal { &mut self.cards } else { &mut self.lines };
            let (spans, short) = track.grow(in_sight.clone(), wanted, &ahead, budget);
            self.short |= short;
            track.hidden = horizontal && self.hidden;
            track.unfinished = horizontal && short;
            let fallback = window::guess(axis, per_line, extent);
            let lines = track.lines();
            let mut lead = None;
            let mut done = 0;
            let slot = listed.len();
            let mut spaces = 0;
            let mut space = |nodes: &mut Vec<Resolved>, marks: &mut Vec<Mark>, from: usize, to: usize, track: &Track| {
                let skipped = (to * per_line).min(count) - (from * per_line).min(count);
                nodes.push(window::spacer(
                    format!("{key}.gap{spaces}"),
                    axis,
                    track.length(from..to, fallback),
                    skipped * track.strips,
                ));
                marks.push(Mark { index: base + from * per_line, len, item: None });
                spaces += 1;
            };
            for span in &spans {
                if span.start > done {
                    lead.get_or_insert(nodes.len());
                    space(&mut nodes, &mut marks, done, span.start, &track);
                }
                let range = (span.start * per_line).min(count)..(span.end * per_line).min(count);
                for (at, item) in crate::skin::lazy::realize_items(handle, range.clone()).into_iter().enumerate() {
                    for node in item {
                        lead.get_or_insert(nodes.len());
                        nodes.push(node);
                        marks.push(Mark {
                            index: base + range.start + at,
                            len,
                            item: Some((slot, range.start + at)),
                        });
                    }
                }
                done = span.end;
            }
            if done < lines {
                lead.get_or_insert(nodes.len());
                space(&mut nodes, &mut marks, done, lines, &track);
            }
            track.spans = spans;
            track.lead = lead;
            track.items.clear();
            listed.push(Listed {
                key: key.clone(),
                source: track.source.clone(),
                items: vec![Vec::new(); count],
                in_sight: if horizontal { vec![0..lines] } else { in_sight },
            });
            self.tracks.insert(key, track);
            base += count;
        }
        (nodes, marks, listed)
    }

    fn neighbour_size(&self, axis: Axis) -> Option<f32> {
        let (list, at) = self.item.as_ref()?;
        self.tracks
            .values()
            .filter(|track| track.axis == Some(axis) && !track.sizes.is_empty())
            .filter_map(|track| {
                let (owner, item) = track.parent.as_ref()?;
                (owner == list).then_some(((item.abs_diff(*at), *item), track))
            })
            .min_by_key(|(distance, _)| *distance)
            .map(|(_, track)| track.average(0.0))
    }

    fn covered(&self, key: &str) -> bool {
        self.tracks.get(key).is_some_and(|track| {
            self.view
                .covers(track, &pinned(self.pins, self.revealed, key, track))
        })
    }

    pub(super) fn id(&mut self, key: &str) -> usize {
        if let Some(&id) = self.ids.get(key) {
            return id;
        }
        *self.next_id += 1;
        self.ids.insert(key.to_owned(), *self.next_id);
        *self.next_id
    }
}

fn take_keyed(previous: &mut [Option<Widget>], cursor: &mut usize, key: &str) -> Option<Widget> {
    let from = (*cursor).min(previous.len());
    let found = (from..previous.len())
        .chain(0..from)
        .find(|&at| previous[at].as_ref().is_some_and(|widget| widget.skin.key == key))?;
    *cursor = found + 1;
    previous[found].take()
}

fn turn(mut old: Widget, skin: &Resolved, pass: &mut Pass<'_>) -> Vec<Widget> {
    let mut kept = Vec::new();
    for child in std::mem::take(&mut old.children) {
        let shared = child.skin.is_shared()
            && skin.children.iter().any(|next| next.key == child.skin.key);
        if shared {
            kept.push(child);
        } else {
            old.children.push(child);
        }
    }
    pass.travel.departed.clear();
    travel::depart(&old, pass.drawn, pass.travel.touched, &mut pass.travel.departed);
    Ghost::turn(&old, pass.drawn, pass.ghosts);
    kept
}

fn same_box(a: &Resolved, b: &Resolved) -> bool {
    let unsized_by = |name: &str| name == "item" || name == "urls";
    a.kind == b.kind
        && a.width == b.width
        && a.height == b.height
        && a.width_vw == b.width_vw
        && a.height_vh == b.height_vh
        && a.grow == b.grow
        && a.fill == b.fill
        && a.gap == b.gap
        && a.padding == b.padding
        && a.align == b.align
        && a.justify == b.justify
        && a.text == b.text
        && a.class == b.class
        && a.style == b.style
        && a.props
            .iter()
            .filter(|(name, _)| !unsized_by(name))
            .eq(b.props.iter().filter(|(name, _)| !unsized_by(name)))
}

impl Widget {
    pub(super) fn reconcile(
        previous: Vec<Self>,
        nodes: &[Resolved],
        marks: &[Mark],
        pass: &mut Pass<'_>,
        ancestors: &mut Vec<stylesheet::Frame>,
        links: &mut Vec<Shared<Link>>,
        signature: u64,
    ) -> Vec<Self> {
        let order: Vec<usize> = previous.iter().map(|widget| widget.id).collect();
        let mut previous: Vec<Option<Self>> = previous.into_iter().map(Some).collect();
        let mut cursor = 0;
        let mut built = Vec::with_capacity(nodes.len());
        for (position, skin) in nodes.iter().enumerate() {
            let (index, len) = marks
                .get(position)
                .map_or((position, nodes.len()), |mark| (mark.index, mark.len));
            let mut old = take_keyed(&mut previous, &mut cursor, &skin.key);
            let turned = old
                .as_ref()
                .is_some_and(|old| prop(&old.skin, "scene") != prop(skin, "scene"));
            let kept_children = old.take_if(|_| turned).map(|old| turn(old, skin, pass));
            let list: Option<Box<str>> = crate::skin::lazy::tag(skin).map(Box::from);
            if let Some(old) = old.as_mut()
                && old.list != list
            {
                old.children.clear();
            }
            let related = related_to(skin, &nodes[..position], &pass.containers);
            let context = crate::util::fast::hash((signature, index, index + 1 == len, &related));
            let natural = old.as_ref().map_or(0.0, |old| old.natural.get());
            let carried = old
                .as_ref()
                .map(|old| (old.target, old.tween, Anim::of(&old.style)));
            let unchanged = old.as_ref().is_some_and(|old| {
                !pass.restyle
                    && old.context == context
                    && old.skin == *skin
                    && !pass.stale.iter().any(|&id| holds(old, id))
                    && (old.tracks.is_empty()
                        || crate::skin::lazy::reusable(&old.skin)
                            && old.tracks.iter().all(|key| pass.covered(key)))
            });
            if unchanged && let Some(old) = old {
                pass.ordinal += old.strips;
                pass.seen.extend(old.tracks.iter().cloned());
                built.push(old);
                continue;
            }
            let was_laid = old
                .as_ref()
                .map(|old| (same_box(&old.skin, skin), old.style));
            let kept = old.as_ref().and_then(|old| old.spec.borrow_mut().take());
            let styled = old
                .as_ref()
                .filter(|old| {
                    !pass.restyle && old.context == context && old.tween.is_none() && old.skin.same_node(skin)
                })
                .map(|old| (old.parts, old.reveals, old.style));
            let id = pass.id(&skin.key);
            let (drawn, born) = old.as_ref().map_or((0, 0.0), |old| (old.drawn.get(), old.born.get()));
            let shown = old.as_ref().map(|old| (old.parts, old.shown(), old.shift.take(), old.style));
            let (children, painted, order, page) = old
                .map(|Self(old)| {
                    let old = *old;
                    let same_paint = old.skin.kind == skin.kind
                        && old.skin.props == skin.props
                        && old.skin.text == skin.text
                        && old.skin.class == skin.class;
                    let painted = if same_paint { old.painted } else { Default::default() };
                    (old.children, painted, old.order, old.page)
                })
                .unwrap_or_else(|| (kept_children.unwrap_or_default(), Default::default(), Default::default(), Default::default()));
            let chain = links.clone();
            let (parts, reveals, style) = styled.unwrap_or_else(|| {
                let parts = class_parts(skin, Some((index, len)), &related);
                let (reveals, style) = stylesheet::within(ancestors, || match parts {
                    Some((rule, modifiers)) => (
                        stylesheet::reveals(rule, modifiers),
                        stylesheet::base_with(rule, modifiers),
                    ),
                    None => {
                        let kind = format!("<{}>", skin.kind);
                        (false, stylesheet::base_with("", &[&kind]))
                    }
                });
                (parts, reveals, style)
            });
            let mut style = style;
            if skin.key.ends_with(".__before") || skin.key.ends_with(".__after") {
                style.hidden |= style.content.is_none();
            }
            let depth = ancestors.len();
            let link_depth = links.len();
            let names: Vec<Shared<str>> = skin
                .class
                .as_deref()
                .unwrap_or_default()
                .split_whitespace()
                .map(class_name)
                .collect();
            links.push(Shared::new(Link {
                id,
                classes: names,
                inherited: style,
            }));
            let mut inner = signature;
            for (index, class) in skin
                .class
                .as_deref()
                .unwrap_or_default()
                .split_whitespace()
                .enumerate()
            {
                let frame = stylesheet::Frame::plain(class_name(class), 0);
                let frame = if index == 0 {
                    frame.inheriting(&style)
                } else {
                    frame.beside()
                };
                inner = stylesheet::chain_signature(inner, &frame);
                ancestors.push(frame);
            }
            let tracks_before = pass.seen.len();
            let ordinal_before = pass.ordinal;
            pass.ordinal += number(skin, "strips").unwrap_or(0.0) as usize;
            let scroller = pass.scroller.clone();
            if skin.kind == "scroll" {
                if prop(skin, "axis") == "y" {
                    pass.scroller = (Scroller::Pane(skin.key.clone()), Some(id));
                } else {
                    if let Some(&offset) = pass.row_offsets.get(pass.ordinal) {
                        pass.view.fresh.insert(skin.key.clone(), Vec2::new(offset, 0.0));
                    }
                    pass.ordinal += 1;
                }
            } else if skin.kind == "fixed" {
                pass.scroller = (Scroller::Pane(String::new()), None);
            }
            let changed_before = std::mem::take(&mut pass.changed);
            let float = prop(skin, "float") == "true" && pass.float != Some(id);
            let shut = (style.hidden || float) && !children.is_empty();
            let around = pass.containers.len();
            if style.container == Some(true) {
                let size = pass.view.placed.get(&id).map_or(Vec2::ZERO, |rect| rect.size());
                pass.queried.push((id, size));
                pass.containers.push(Container {
                    name: style.container_name,
                    size,
                });
            }
            let children = if style.hidden || float {
                if shut {
                    Ghost::close(id, &style, &painted, &children, pass.drawn, pass.ghosts);
                }
                Vec::new()
            } else if list.is_some() {
                let (nodes, marks, mut listed) = pass.expand(skin, &style, id);
                let children = Self::reconcile_listed(
                    children, &nodes, &marks, &mut listed, pass, ancestors, links, inner,
                );
                for list in listed {
                    pass.seen.push(list.key.clone());
                    let Some(track) = pass.tracks.get_mut(&list.key) else {
                        continue;
                    };
                    track.lead = track.lead.and_then(|at| children.get(at)).map(|widget| widget.id);
                    for (item, ids) in list.items.into_iter().enumerate().filter(|(_, ids)| !ids.is_empty()) {
                        let line = item / track.per_line.max(1);
                        for &id in &ids {
                            pass.members.insert(id, (list.key.clone(), line));
                        }
                        track.items.push((line, ids));
                    }
                }
                children
            } else {
                Self::reconcile(children, &with_pseudo(skin), &[], pass, ancestors, links, inner)
            };
            pass.containers.truncate(around);
            pass.scroller = scroller;
            ancestors.truncate(depth);
            links.truncate(link_depth);
            let target = Anim::of(&style);
            let eased = style.transition > 0.0 && !crate::theme::motion::reduced();
            let tween = carried.and_then(|(was, running, from)| {
                if was == target {
                    running
                } else {
                    eased.then(|| Tween {
                        from,
                        start: web_time::Instant::now(),
                        secs: style.transition,
                        ease: style.easing,
                    })
                }
            });
            let shift = shown.and_then(|(was, from, running, rest)| {
                if was == parts {
                    running
                } else {
                    let passed = running.map_or(rest, |shift| shift.passed);
                    eased.then(|| Box::new(Shift {
                        from,
                        inherited: passed,
                        passed,
                        start: None,
                    }))
                }
            });
            if let Some(tween) = tween.as_ref() {
                tween.show(target, &mut style);
            }
            pass.tweening |= tween.is_some();
            pass.changed |= pass.restyle || was_laid.is_none_or(|(same, was)| !same || was != style);
            let spec = kept.filter(|_| !pass.changed);
            pass.changed |= changed_before;
            let room = pass.view.placed.get(&id).map_or(0.0, |rect| rect.width());
            let role = role(skin);
            let within = within(role, skin, &style, &children);
            built.push(Self(Box::new(Block {
                spec: RefCell::new(spec),
                room,
                id,
                skin: skin.clone(),
                style,
                target,
                tween,
                natural: Cell::new(natural),
                parts,
                chain,
                flight: Some(prop(skin, "flight"))
                    .filter(|name| !name.is_empty())
                    .map(|name| crate::util::fast::hash(name.as_ref())),
                keeps: keeps(within, pass.seen.len() > tracks_before, &children),
                children,
                painted,
                kept: Default::default(),
                order,
                page,
                context,
                tracks: pass.seen[tracks_before..].to_vec(),
                strips: pass.ordinal - ordinal_before,
                list,
                role,
                within,
                look: Default::default(),
                reveals,
                shift: RefCell::new(shift),
                drawn: Cell::new(if shut { 0 } else { drawn }),
                born: Cell::new(born),
            })));
        }
        for gone in previous.iter().flatten() {
            Ghost::leave(gone, pass.drawn, pass.ghosts);
        }
        pass.changed |= !order.iter().copied().eq(built.iter().map(|widget| widget.id));
        built
    }

    fn reconcile_listed(
        previous: Vec<Self>,
        nodes: &[Resolved],
        marks: &[Mark],
        listed: &mut [Listed],
        pass: &mut Pass<'_>,
        ancestors: &mut Vec<stylesheet::Frame>,
        links: &mut Vec<Shared<Link>>,
        signature: u64,
    ) -> Vec<Self> {
        let order: Vec<usize> = previous.iter().map(|widget| widget.id).collect();
        let mut previous: Vec<Option<Self>> = previous.into_iter().map(Some).collect();
        let mut cursor = 0;
        let outer = pass.item.clone();
        let hidden = pass.hidden;
        let mut built = Vec::with_capacity(nodes.len());
        let mut start = 0;
        while start < nodes.len() {
            let item = marks[start].item;
            let mut end = start + 1;
            while end < nodes.len() && item.is_some() && marks[end].item == item {
                end += 1;
            }
            let kept: Vec<Self> = nodes[start..end]
                .iter()
                .filter_map(|node| take_keyed(&mut previous, &mut cursor, &node.key))
                .collect();
            if let Some((slot, at)) = item {
                pass.item = Some((listed[slot].source.clone(), at));
                let line = at / pass.tracks.get(&listed[slot].key).map_or(1, |track| track.per_line.max(1));
                pass.hidden = hidden || !listed[slot].in_sight.iter().any(|range| range.contains(&line));
            }
            let ordinal = pass.ordinal;
            let widgets = Self::reconcile(kept, &nodes[start..end], &marks[start..end], pass, ancestors, links, signature);
            if let Some((slot, at)) = item {
                listed[slot].items[at] = widgets.iter().map(|widget| widget.id).collect();
                if let Some(track) = pass.tracks.get_mut(&listed[slot].key) {
                    track.strips = pass.ordinal - ordinal;
                }
            }
            pass.item = outer.clone();
            pass.hidden = hidden;
            built.extend(widgets);
            start = end;
        }
        for gone in previous.iter().flatten() {
            Ghost::leave(gone, pass.drawn, pass.ghosts);
        }
        pass.changed |= !order.iter().copied().eq(built.iter().map(|widget| widget.id));
        built
    }
}
