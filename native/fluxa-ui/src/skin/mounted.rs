use super::layout::{IdMap, Placed, Solver, Spec};
use super::*;
use crate::theme::stylesheet::{self, Style};
use crate::widgets::poster_overlay::Canvas;
use fluxa_scene::{Plane, Border, Fill, Node, Picture, Primitive, Rgba, Rounded, TextureKey};
use fluxa_text::{Align, Shaper, Style as TextStyle};
use std::sync::{Arc as Shared, Mutex};
use taffy::{AlignItems, AlignSelf, JustifyContent};

pub type SharedShaper = Shared<Mutex<Shaper>>;

#[derive(Clone)]
struct Link {
    id: usize,
    classes: Vec<Shared<str>>,
    inherited: Style,
}

struct Widget {
    id: usize,
    skin: Resolved,
    style: Style,
    parts: Option<ClassParts>,
    chain: Vec<Link>,
    children: Vec<Widget>,
    stamp: u64,
    target: Anim,
    tween: Option<Tween>,
    natural: Cell<f32>,
    painted: Cell<
        Option<(
            Rect,
            Rect,
            bool,
            i32,
            u64,
            u32,
            Style,
            u8,
            Option<(u8, u64)>,
            u32,
            u64,
            ((u64, u64), Option<Color32>),
        )>,
    >,
    page: Cell<usize>,
    context: u64,
    hosts: Vec<Host>,
    list: Option<Box<str>>,
    growing: bool,
    stale: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Anim {
    opacity: f32,
    width: Option<f32>,
    height: Option<f32>,
}

impl Anim {
    fn of(style: &Style) -> Self {
        Self {
            opacity: style.opacity,
            width: style.width,
            height: style.height,
        }
    }

    fn mix(self, to: Self, t: f32) -> Self {
        let blend = |a: f32, b: f32| a + (b - a) * t;
        Self {
            opacity: blend(self.opacity, to.opacity),
            width: self.width.zip(to.width).map(|(a, b)| blend(a, b)).or(to.width),
            height: self.height.zip(to.height).map(|(a, b)| blend(a, b)).or(to.height),
        }
    }
}

struct Tween {
    from: Anim,
    start: web_time::Instant,
    secs: f32,
}

#[derive(Default)]
pub struct MountedSkin {
    animating: bool,
    source: Option<Arc<Vec<Resolved>>>,
    roots: Vec<Widget>,
    viewport: Option<Viewport>,
    style_generation: u64,
    next_id: usize,
    layer_base: i32,
    scale: f32,
    wordmark_aspect: f32,
    placed: Placed,
    solver: SolverSlot,
    catalog: Catalog,
    hosts: Vec<Host>,
    scrolled: HashMap<String, Vec2>,
    states: std::cell::RefCell<IdMap<(Rect, u8)>>,
    focused_styles: std::cell::RefCell<IdMap<Style>>,
    hover: RefCell<Hovers>,
    float_solver: SolverSlot,
    rail_open: Cell<bool>,
    pagers: RefCell<HashMap<usize, web_time::Instant>>,
    relayout: Cell<bool>,
    epoch: Epoch,
}

#[derive(Default)]
struct Hovers {
    since: HashMap<usize, web_time::Instant>,
    open: Option<OpenFloat>,
}

struct OpenFloat {
    card: usize,
    size: Vec2,
    rect: Rect,
    placed: Placed,
}

fn forget(widget: &Widget) {
    widget.painted.set(None);
    for child in &widget.children {
        forget(child);
    }
}

#[derive(Default)]
struct Catalog {
    logos: Vec<String>,
    rows: Vec<Vec<usize>>,
    panes: Vec<Vec<usize>>,
}

impl Catalog {
    fn of(roots: &[Widget]) -> Self {
        fn walk(nodes: &[Widget], path: &mut Vec<usize>, into: &mut Catalog) {
            for (index, widget) in nodes.iter().enumerate() {
                path.push(index);
                let name = prop(&widget.skin, "logo");
                if widget.skin.kind == "icon"
                    && !name.is_empty()
                    && name != "wordmark"
                    && !into.logos.iter().any(|known| known == name.as_ref())
                {
                    into.logos.push(name.into_owned());
                }
                if widget.skin.kind == "scroll" {
                    if prop(&widget.skin, "axis") != "y" {
                        into.rows.push(path.clone());
                    } else {
                        into.panes.push(path.clone());
                    }
                }
                walk(&widget.children, path, into);
                path.pop();
            }
        }
        let mut catalog = Self::default();
        walk(roots, &mut Vec::new(), &mut catalog);
        catalog
    }
}

const FIXED_INSET: f32 = 12.0;
const DRESSING_SLOT: u32 = 1 << 16;
const RING_GAP: f32 = 3.0;
const PLAIN_FOCUS_SCALE: f32 = 1.25;
const SHADOW_SLOT: u32 = 63;
const ID_STRIDE: usize = 1 << 20;
const LAYER_STRIDE: i32 = 1 << 20;

fn bled(mask: u8, safe: Insets) -> Insets {
    let side = |bit: u8, inset: f32| if mask & bit != 0 { inset } else { 0.0 };
    Insets {
        top: side(0b0001, safe.top),
        right: side(0b0010, safe.right),
        bottom: side(0b0100, safe.bottom),
        left: side(0b1000, safe.left),
    }
}

fn number(node: &Resolved, key: &str) -> Option<f32> {
    node.props.get(key).and_then(|value| match value {
        serde_json::Value::Number(number) => number.as_f64().map(|number| number as f32),
        serde_json::Value::String(text) => text.parse().ok(),
        _ => None,
    })
}

fn margins(text: &str) -> [f32; 4] {
    let values: Vec<f32> = text
        .split_whitespace()
        .filter_map(|part| part.parse().ok())
        .collect();
    match values.as_slice() {
        [all] => [*all; 4],
        [top, right, bottom, left] => [*top, *right, *bottom, *left],
        _ => [24.0; 4],
    }
}

fn corner(name: &str) -> usize {
    match name {
        "top-left" => 0,
        "top-right" => 1,
        "bottom-left" => 2,
        _ => 3,
    }
}

fn shift(widget: &Widget, by: Vec2, placed: &mut Placed) {
    if let Some(rect) = placed.get_mut(&widget.id) {
        *rect = rect.translate(by);
    }
    for child in &widget.children {
        shift(child, by, placed);
    }
}

#[derive(Clone, Copy)]
struct Zoom {
    scale: f32,
    shift: Vec2,
}

impl Zoom {
    const NONE: Self = Self {
        scale: 1.0,
        shift: Vec2::ZERO,
    };

    fn rect(self, rect: Rect) -> Rect {
        Rect::from_min_size(
            Pos2::new(
                rect.min.x * self.scale + self.shift.x,
                rect.min.y * self.scale + self.shift.y,
            ),
            rect.size() * self.scale,
        )
    }

    fn around(self, rect: Rect, scale: f32) -> Self {
        let center = rect.center();
        Self {
            scale: self.scale * scale,
            shift: Vec2::new(center.x, center.y) * ((1.0 - scale) * self.scale) + self.shift,
        }
    }
}

fn modal(widget: &Widget) -> bool {
    widget.skin.props.get("modal").is_some_and(truthy) || widget.children.iter().any(modal)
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

fn items(align: Alignment) -> AlignItems {
    match align {
        Alignment::Start => AlignItems::START,
        Alignment::Center => AlignItems::CENTER,
        Alignment::End => AlignItems::END,
        Alignment::Stretch => AlignItems::STRETCH,
    }
}

thread_local! {
    static LOGOS: std::cell::RefCell<HashMap<String, Vec2>> = Default::default();
}

struct SolverSlot(usize);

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
    fn solve(&self, spec: Spec, bounds: Rect) -> Placed {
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

struct Cached {
    stamp: u64,
    frame: [u32; 6],
    spec: Option<Spec>,
}

thread_local! {
    static EPOCH: Cell<u64> = const { Cell::new(0) };
    static SPECS: RefCell<HashMap<u64, HashMap<usize, Cached>>> = RefCell::new(HashMap::new());
}

static NEXT_STAMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn stamp() -> u64 {
    NEXT_STAMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[derive(Default)]
struct Epoch(u64);

impl Epoch {
    fn renew(&mut self) {
        self.forget();
        self.0 = stamp();
    }

    fn forget(&self) {
        let _ = SPECS.try_with(|specs| specs.borrow_mut().remove(&self.0));
    }
}

impl Drop for Epoch {
    fn drop(&mut self) {
        self.forget();
    }
}

#[derive(Clone)]
struct Host {
    scroll: String,
    count: usize,
    pitch: f32,
    range: std::ops::Range<usize>,
}

impl Host {
    fn covers(&self, scrolled: &HashMap<String, Vec2>, view_width: f32) -> bool {
        let offset = scrolled.get(&self.scroll).map_or(0.0, |at| at.x);
        let need = demand(offset, view_width, self.pitch, self.count);
        let need = need.start.saturating_sub(WINDOW_SLACK)..(need.end + WINDOW_SLACK).min(self.count);
        need.is_empty() || (need.start >= self.range.start && need.end <= self.range.end)
    }
}

struct Pass<'a> {
    next_id: &'a mut usize,
    scrolled: &'a HashMap<String, Vec2>,
    view_width: f32,
    deadline: Option<web_time::Instant>,
    restoring: bool,
    sliced: bool,
    deferred: usize,
    restyle: bool,
    hosts: &'a mut Vec<Host>,
    tweening: bool,
    changed: bool,
}

const WINDOW_MIN: usize = 24;
const LIST_BUDGET: std::time::Duration = std::time::Duration::from_millis(6);
const CARDS_PER_FRAME: usize = 24;
const WINDOW_REACH: usize = 6;
const WINDOW_SLACK: usize = 2;

fn demand(offset: f32, view_width: f32, pitch: f32, count: usize) -> std::ops::Range<usize> {
    let first = (offset / pitch).floor().max(0.0) as usize;
    let last = ((offset + view_width) / pitch).ceil().max(0.0) as usize;
    first.min(count)..last.min(count)
}

impl Widget {
    fn window(
        pass: &mut Pass<'_>,
        skin: &Resolved,
        scroll: &str,
        style: &Style,
        ancestors: &mut Vec<stylesheet::Frame>,
        links: &mut Vec<Link>,
    ) -> Option<Resolved> {
        let handle = super::lazy::windowable(skin)?;
        let count = handle.count();
        if count < WINDOW_MIN {
            return None;
        }
        let probe = super::lazy::realize_range(handle, 0..1);
        let mut scratch = usize::MAX / 2;
        let mut spare = Vec::new();
        let mut scratch_pass = Pass {
            next_id: &mut scratch,
            scrolled: pass.scrolled,
            view_width: pass.view_width,
            deadline: None,
            restoring: false,
            sliced: false,
            deferred: 0,
            restyle: true,
            hosts: &mut spare,
            tweening: false,
            changed: false,
        };
        let built = Self::reconcile(Vec::new(), &probe, &mut scratch_pass, ancestors, links, 0, None);
        let first = built.first()?;
        let width = first.skin.width.or(first.style.width)?;
        let gap = skin.gap.unwrap_or(style.gap);
        let pitch = width + rank_lead(&first.skin, width) + gap;
        if pitch <= 0.0 {
            return None;
        }
        let offset = pass.scrolled.get(scroll).map_or(0.0, |at| at.x);
        let wanted = demand(offset, pass.view_width, pitch, count);
        let range = wanted.start.saturating_sub(WINDOW_REACH)..(wanted.end + WINDOW_REACH).min(count);
        let mut children = Vec::new();
        if range.start > 0 {
            let mut far = Resolved::far_run(format!("{}.lo", skin.key), range.start);
            far.width = Some((range.start as f32 * pitch - gap).max(0.0));
            children.push(far);
        }
        children.extend(super::lazy::realize_range(handle, range.clone()));
        if range.end < count {
            let mut far = Resolved::far_run(format!("{}.hi", skin.key), count - range.end);
            far.width = Some(((count - range.end) as f32 * pitch - gap).max(0.0));
            children.push(far);
        }
        pass.hosts.push(Host {
            scroll: scroll.to_owned(),
            count,
            pitch,
            range,
        });
        Some(super::lazy::windowed(skin, children))
    }

    fn reconcile(
        previous: Vec<Self>,
        nodes: &[Resolved],
        pass: &mut Pass<'_>,
        ancestors: &mut Vec<stylesheet::Frame>,
        links: &mut Vec<Link>,
        signature: u64,
        scroll: Option<&str>,
    ) -> Vec<Self> {
        let order: Vec<usize> = previous.iter().map(|widget| widget.id).collect();
        let mut previous: HashMap<_, _> = previous
            .into_iter()
            .map(|widget| (widget.skin.key.clone(), widget))
            .collect();
        let len = nodes.len();
        let mut built = Vec::with_capacity(len);
        let sliced = std::mem::take(&mut pass.sliced);
        let mut worked = false;
        let restore = pass.restoring && previous.is_empty();
        for (index, skin) in nodes.iter().enumerate() {
            let windowable = super::lazy::windowable(skin).is_some();
            let mut old = previous.remove(&skin.key);
            let deferred_before = pass.deferred;
            let mut list = None;
            let realized;
            let skin = if !windowable && skin.children.iter().any(|child| child.lazy.is_some()) {
                list = super::lazy::sliced_tag(skin).map(Box::from);
                if let Some(old) = old.as_mut()
                    && old.list != list
                {
                    old.children.clear();
                }
                realized = super::lazy::realize_all(skin);
                &realized
            } else {
                skin
            };
            let context = crate::util::fast::hash((signature, index, index + 1 == len));
            let natural = old.as_ref().map_or(0.0, |old| old.natural.get());
            let carried = old
                .as_ref()
                .map(|old| (old.target, old.tween.as_ref().map(|t| (t.from, t.start, t.secs)), Anim::of(&old.style)));
            let unchanged = old.as_ref().is_some_and(|old| {
                !pass.restyle
                    && !old.growing
                    && !old.stale
                    && old.list == list
                    && !windowable
                    && old.context == context
                    && old.skin == *skin
                    && (old.hosts.is_empty()
                        || super::lazy::reusable(&old.skin)
                            && old.hosts.iter().all(|host| host.covers(pass.scrolled, pass.view_width)))
            });
            if unchanged && let Some(old) = old {
                pass.hosts.extend(old.hosts.iter().cloned());
                built.push(old);
                continue;
            }
            if sliced
                && worked
                && !restore
                && pass.deadline.is_some_and(|deadline| web_time::Instant::now() >= deadline)
            {
                pass.deferred += 1;
                if let Some(mut old) = old {
                    old.stale = true;
                    pass.hosts.extend(old.hosts.iter().cloned());
                    built.push(old);
                }
                continue;
            }
            worked = true;
            let was_laid = old
                .as_ref()
                .map(|old| (same_box(&old.skin, skin) && !old.stale, old.style));
            let kept = old.as_ref().map(|old| old.stamp);
            let (id, children, painted) = old
                .map(|old| {
                    let painted = if old.skin.kind == skin.kind
                        && old.skin.props == skin.props
                        && old.skin.text == skin.text
                        && old.skin.class == skin.class
                    {
                        old.painted
                    } else {
                        Cell::new(None)
                    };
                    (old.id, old.children, painted)
                })
                .unwrap_or_else(|| {
                    *pass.next_id += 1;
                    (*pass.next_id, Vec::new(), Cell::new(None))
                });
            let parts = class_parts(skin, Some((index, len)));
            let chain = links.clone();
            let style = stylesheet::within(ancestors, || {
                parts
                    .map(|(rule, modifiers)| stylesheet::base_with(rule, modifiers))
                    .unwrap_or_else(|| {
                        let kind = format!("<{}>", skin.kind);
                        stylesheet::base_with("", &[&kind])
                    })
            });
            let depth = ancestors.len();
            let link_depth = links.len();
            let names: Vec<Shared<str>> = skin
                .class
                .as_deref()
                .unwrap_or_default()
                .split_whitespace()
                .map(class_name)
                .collect();
            links.push(Link {
                id,
                classes: names,
                inherited: style,
            });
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
                    frame
                };
                inner = stylesheet::chain_signature(inner, &frame);
                ancestors.push(frame);
            }
            let here = if skin.kind == "scroll" && prop(skin, "axis") != "y" {
                Some(skin.key.as_str())
            } else {
                scroll
            };
            let windowed = match (windowable, here) {
                (true, Some(here)) => Self::window(pass, skin, here, &style, ancestors, links),
                _ => None,
            };
            let windowed_here = windowed.is_some();
            let grown;
            let skin = match windowed {
                Some(ref node) => node,
                None => match super::lazy::windowable(skin).filter(|_| !style.hidden) {
                    Some(handle) => {
                        let count = if pass.restoring && children.is_empty() {
                            handle.count()
                        } else {
                            handle.count().min(children.len() + CARDS_PER_FRAME)
                        };
                        pass.deferred += usize::from(count < handle.count());
                        grown = super::lazy::windowed(skin, super::lazy::realize_range(handle, 0..count));
                        &grown
                    }
                    None => skin,
                },
            };
            let hosts_before = pass.hosts.len();
            let changed_before = std::mem::take(&mut pass.changed);
            pass.sliced = list.is_some();
            let children = if style.hidden {
                Vec::new()
            } else {
                Self::reconcile(children, &skin.children, pass, ancestors, links, inner, here)
            };
            let hosts = pass.hosts[hosts_before - usize::from(windowed_here)..].to_vec();
            ancestors.truncate(depth);
            links.truncate(link_depth);
            let mut style = style;
            let target = Anim::of(&style);
            let mut tween = None;
            if let Some((was, running, shown)) = carried {
                if was != target && style.transition > 0.0 {
                    tween = Some(Tween {
                        from: shown,
                        start: web_time::Instant::now(),
                        secs: style.transition,
                    });
                } else if was == target
                    && let Some((from, start, secs)) = running
                {
                    tween = Some(Tween { from, start, secs });
                }
            }
            if let Some(tween) = tween.as_ref() {
                let t = (tween.start.elapsed().as_secs_f32() / tween.secs).clamp(0.0, 1.0);
                let shown = tween.from.mix(target, t * t * (3.0 - 2.0 * t));
                style.opacity = shown.opacity;
                style.width = shown.width;
                style.height = shown.height;
            }
            pass.tweening |= tween.is_some();
            pass.changed |= was_laid.is_none_or(|(same, was)| !same || was != style);
            let stamp = kept.filter(|_| !pass.changed).unwrap_or_else(stamp);
            pass.changed |= changed_before;
            built.push(Self {
                stamp,
                id,
                skin: skin.clone(),
                style,
                target,
                tween,
                natural: Cell::new(natural),
                parts,
                chain,
                children,
                painted,
                page: Cell::new(0),
                context,
                hosts,
                list,
                growing: pass.deferred > deferred_before,
                stale: false,
            });
        }
        pass.changed |= !order.iter().copied().eq(built.iter().map(|widget| widget.id));
        built
    }

    fn layout(
        &self,
        view: Vec2,
        shaper: &SharedShaper,
        scale: f32,
        wordmark_aspect: f32,
        safe: Insets,
    ) -> Option<Spec> {
        let epoch = EPOCH.get();
        let frame = [view.x, view.y, safe.top, safe.right, safe.bottom, safe.left].map(f32::to_bits);
        let kept = SPECS.with(|specs| {
            specs
                .borrow()
                .get(&epoch)
                .and_then(|specs| specs.get(&self.id))
                .filter(|cached| cached.stamp == self.stamp && cached.frame == frame)
                .map(|cached| cached.spec.clone())
        });
        if let Some(spec) = kept {
            return spec;
        }
        let spec = self.lay(view, shaper, scale, wordmark_aspect, safe, None);
        SPECS.with(|specs| {
            specs.borrow_mut().entry(epoch).or_default().insert(
                self.id,
                Cached {
                    stamp: self.stamp,
                    frame,
                    spec: spec.clone(),
                },
            )
        });
        spec
    }

    fn lay(
        &self,
        view: Vec2,
        shaper: &SharedShaper,
        scale: f32,
        wordmark_aspect: f32,
        safe: Insets,
        float_width: Option<f32>,
    ) -> Option<Spec> {
        let style = &self.style;
        let skin = &self.skin;
        if style.hidden
            || skin.kind == "fixed"
            || (style.opacity <= 0.0
                && self.tween.is_none()
                && !skin.props.get("selected").is_some_and(truthy))
            || style.max_width.is_some_and(|width| width <= 0.0)
            || prop(skin, "expandedOnly") == "true"
            || (prop(skin, "float") == "true" && float_width.is_none())
        {
            return None;
        }
        let size = match skin.kind.as_str() {
            "input" => Vec2::new(
                0.0,
                crate::vars::px("screen-control-height")
                    + if prop(skin, "kind") == "search" { 4.0 } else { 0.0 },
            ),
            "image" => match skin.width.or(style.width).zip(skin.height.or(style.height)) {
                Some((width, height)) => Vec2::new(width, height),
                None if skin.width.or(style.width).is_some()
                    && style.aspect.is_some_and(|ratio| ratio > 0.0) =>
                {
                    let width = skin.width.or(style.width).unwrap_or_default();
                    Vec2::new(width, width / style.aspect.unwrap_or(1.0))
                }
                None if skin.fill || style.fill_space || prop(skin, "fit") == "cover" => Vec2::ZERO,
                None => {
                    let width = skin
                        .width
                        .or(style.width)
                        .unwrap_or(crate::geometry::metrics::theme().poster_width);
                    let ratio = style.aspect.filter(|ratio| *ratio > 0.0).unwrap_or(2.0 / 3.0);
                    Vec2::new(width, skin.height.or(style.height).unwrap_or(width / ratio))
                }
            },
            "icon" if !prop(skin, "logo").is_empty() && prop(skin, "logo") != "wordmark" => {
                let height: f32 = prop(skin, "size")
                    .parse()
                    .unwrap_or_else(|_| crate::vars::px("icon-button-size") * 0.5);
                LOGOS
                    .with(|logos| logos.borrow().get(prop(skin, "logo").as_ref()).copied())
                    .unwrap_or(Vec2::ZERO)
                    * height
            }
            "icon" | "qr" => Vec2::splat(prop(skin, "size").parse().unwrap_or_else(|_| {
                let full = crate::vars::px("icon-button-size");
                if skin.kind == "icon" {
                    full * 0.5
                } else {
                    full
                }
            })),
            _ => Vec2::ZERO,
        };
        let size = if prop(skin, "logo") == "wordmark" {
            Vec2::new(size.x * wordmark_aspect, size.y)
        } else {
            size
        };
        let _ = &shaper;
        let shown = if skin.kind == "pager" {
            self.children
                .get(self.page.get().min(self.children.len().saturating_sub(1)))
        } else {
            None
        };
        let children = self
            .children
            .iter()
            .filter(|child| shown.is_none_or(|page| std::ptr::eq(*child, page)))
            .filter_map(|child| child.layout(view, shaper, scale, wordmark_aspect, safe));
        let mut layout = match skin.kind.as_str() {
            "pager" => Spec::column(children),
            "row" => Spec::row(children),
            "column" | "page" => Spec::column(children),
            "grid" => {
                let (cell, gap, _) = self.grid_cells(view);
                Spec::row(
                    self.children
                        .iter()
                        .filter_map(|child| child.layout(view, shaper, scale, wordmark_aspect, safe))
                        .map(|child| child.width(cell)),
                )
                .wrap()
                .gap(gap)
            }
            "spacer" => match skin.width.or(skin.height) {
                Some(px) if skin.grow.is_none() => Spec::leaf(Vec2::splat(px)),
                _ => Spec::leaf(Vec2::ZERO).grow(1.0),
            },
            "scroll" => {
                let kept = children.map(|child| child.shrink(0.0));
                if prop(skin, "axis") == "y" {
                    Spec::column(kept).min_height(0.0)
                } else {
                    Spec::row(kept).min_width(0.0)
                }
            }
            "stack" => {
                let nodes: Vec<_> = self
                    .children
                    .iter()
                    .filter(|child| shown.is_none_or(|page| std::ptr::eq(*child, page)))
                    .filter_map(|child| {
                        let node = child.layout(view, shaper, scale, wordmark_aspect, safe)?;
                        let cover = child.skin.kind == "image"
                            && prop(&child.skin, "fit") == "cover"
                            && child.skin.width.or(child.style.width).is_none();
                        let video = child.skin.kind == "video"
                            && child.skin.width.or(child.style.width).is_none();
                        let stretch = child.style.fill_space || child.skin.fill || cover || video;
                        Some(if stretch && child.style.bleed != 0 {
                            node.grow(1.0)
                        } else if stretch {
                            node.width_pct(1.0).height_pct(1.0)
                        } else {
                            node
                        })
                    })
                    .collect();
                Spec::stack(nodes)
            }
            "text" => {
                let shaper = shaper.clone();
                let text = skin.text.clone().unwrap_or_default();
                let text_style = self.text_style(&self.style);
                let wordmark = wordmark_aspect;
                let logo = prop(skin, "logo") == "wordmark";
                let key = {
                    use std::hash::{Hash, Hasher};
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    text.hash(&mut hasher);
                    text_style.size.to_bits().hash(&mut hasher);
                    text_style.weight.to_bits().hash(&mut hasher);
                    text_style.line_height.to_bits().hash(&mut hasher);
                    (text_style.align as u8).hash(&mut hasher);
                    text_style.lines.hash(&mut hasher);
                    logo.hash(&mut hasher);
                    wordmark.to_bits().hash(&mut hasher);
                    hasher.finish()
                };
                let clamped = text_style.lines > 0;
                let spec = Spec::measured(key, move |width| {
                    let (shaped_width, shaped_height) = shaper.lock().unwrap().measure(
                        &text,
                        text_style,
                        width.filter(|w| w.is_finite()),
                    );
                    let size = Vec2::new(shaped_width.ceil(), shaped_height);
                    if logo {
                        Vec2::new(size.x * wordmark, size.y)
                    } else {
                        size
                    }
                });
                if clamped { spec.min_width(0.0) } else { spec }
            }
            _ => Spec::leaf(size),
        }
        .id(self.id);
        let fluid = float_width.or(skin.width).or(style.width).is_none()
            && calc_size(style.width_calc, view, None).is_none()
            && style.width_vw.is_none();
        if fluid && matches!(skin.kind.as_str(), "column" | "page") {
            layout = layout.min_width(0.0);
        }
        let bleed = bled(style.bleed, safe);
        let spread = bleed.left + bleed.right;
        let rise = bleed.top + bleed.bottom;
        let fixed = float_width
            .or(skin.width)
            .or(style.width)
            .or_else(|| calc_size(style.width_calc, view, None))
            .or_else(|| style.width_vw.map(|share| share * view.x));
        let lead = fixed.map_or(0.0, |width| rank_lead(skin, width));
        if let Some(width) = float_width
            .or(skin.width)
            .or(style.width)
            .or_else(|| calc_size(style.width_calc, view, None))
        {
            layout = layout.width(width + spread + lead);
        } else if let Some(share) = style.width_vw {
            layout = layout.width(share * view.x + spread + lead);
        } else if let Some(width) = style.width_pct.filter(|width| spread == 0.0 || *width < 1.0) {
            layout = layout.width_pct(width);
        } else if skin.kind == "input" {
            layout = layout.width_pct(1.0);
        }
        if let Some(height) = skin
            .height
            .or(style.height)
            .or_else(|| calc_size(style.height_calc, view, None))
        {
            layout = layout.height(height + rise);
        } else if let Some(height) = style.height_pct.filter(|height| rise == 0.0 || *height < 1.0) {
            layout = layout.height_pct(height);
        } else if let Some(share) = style.height_vh {
            layout = layout.height(share * view.y + rise);
        }
        if let Some(width) = style.max_width {
            layout = layout.max_width(width);
        }
        let padding = skin
            .padding
            .or(style.padding_box)
            .unwrap_or([style.padding; 4]);
        let gutter = match skin.kind.as_str() {
            "page" => crate::vars::px("gutter"),
            "grid" => self.grid_cells(view).2,
            _ => 0.0,
        };
        let inset = bled(style.inset, safe);
        layout = layout
            .padding(Insets {
                top: padding[0] + inset.top,
                right: padding[1] + inset.right + gutter,
                bottom: padding[2] + inset.bottom,
                left: padding[3] + inset.left + gutter + lead,
            })
            .gap(if skin.kind == "grid" {
                self.grid_cells(view).1
            } else {
                skin.gap.unwrap_or(style.gap)
            });
        if matches!(skin.kind.as_str(), "page" | "grid") {
            layout = layout.align_self(AlignSelf::STRETCH);
        }
        if let Some(place) = style.place {
            let map = |align: Alignment| match align {
                Alignment::Start => AlignSelf::START,
                Alignment::Center => AlignSelf::CENTER,
                Alignment::End => AlignSelf::END,
                Alignment::Stretch => AlignSelf::STRETCH,
            };
            layout = layout.placed(place.horizontal.map(map), place.vertical.map(map));
        }
        let overlap = style.overlap_vh.max(0.0) * view.y;
        if overlap > 0.0 || bleed != Insets::default() {
            layout = layout.margin(Insets {
                left: -bleed.left,
                right: -bleed.right,
                top: -bleed.top - overlap,
                bottom: -bleed.bottom,
            });
        }
        if matches!(skin.kind.as_str(), "icon" | "qr") {
            layout = layout.align_self(AlignSelf::CENTER);
        }
        if let Some(grow) = skin.grow.or(style.grow) {
            layout = layout.grow(grow);
        }
        let bleeds_whole = bleed != Insets::default()
            && style.width_pct.is_some_and(|width| width >= 1.0)
            && style.height_pct.is_some_and(|height| height >= 1.0);
        if skin.fill || style.fill_space || bleeds_whole {
            layout = layout.grow(1.0).align_self(AlignSelf::STRETCH);
        } else if let Some(tween) = self.tween.as_ref()
            && (self.target.opacity <= 0.0 || tween.from.opacity <= 0.0)
            && self.natural.get() > 0.0
        {
            layout = layout.height(self.natural.get() * style.opacity.clamp(0.0, 1.0));
        }
        if let Some(place) = style.place {
            let row = skin.kind == "row";
            let (cross, main) = if row {
                (place.vertical, place.horizontal)
            } else {
                (place.horizontal, place.vertical)
            };
            if style.align.is_none()
                && let Some(cross) = cross
            {
                layout = layout.align(items(cross));
            }
            if style.justify.is_none()
                && let Some(main) = main
            {
                layout = layout.justify(match main {
                    Alignment::Center => JustifyContent::CENTER,
                    Alignment::End => JustifyContent::END,
                    _ => JustifyContent::START,
                });
            }
        }
        if let Some(align) = style.align {
            layout = layout.align(items(align));
        }
        if let Some(justify) = style.justify {
            layout = layout.justify(match justify {
                StyleJustify::Start => JustifyContent::START,
                StyleJustify::Center => JustifyContent::CENTER,
                StyleJustify::End => JustifyContent::END,
                StyleJustify::SpaceBetween => JustifyContent::SPACE_BETWEEN,
                StyleJustify::SpaceAround => JustifyContent::SPACE_AROUND,
                StyleJustify::SpaceEvenly => JustifyContent::SPACE_EVENLY,
            });
        }
        if prop(skin, "lift") == "true" {
            layout = Spec::column([layout]).padding(Insets {
                left: 0.0,
                top: crate::vars::px("card-lift"),
                right: 0.0,
                bottom: 0.0,
            });
        }
        Some(layout)
    }

    fn grid_cells(&self, view: Vec2) -> (f32, f32, f32) {
        let skin = &self.skin;
        let own = skin
            .width
            .or(self.style.width_vw.map(|share| share * view.x));
        let margin = if own.is_some() {
            0.0
        } else {
            crate::vars::px("gutter")
        };
        let inner = own.unwrap_or(view.x - margin * 2.0);
        let columns = skin
            .props
            .get("columns")
            .and_then(|value| match value {
                serde_json::Value::String(text) => text.trim().parse::<u64>().ok(),
                other => other.as_u64(),
            })
            .filter(|columns| *columns > 0)
            .or(self.style.columns.map(u64::from));
        let gap = skin.gap.unwrap_or(if self.style.gap > 0.0 {
            self.style.gap
        } else {
            crate::vars::px("control-gap")
        });
        let cell = match (columns, self.style.column_width) {
            (Some(columns), _) => (inner - gap * (columns - 1) as f32) / columns as f32,
            (None, Some(target)) => {
                let count = ((inner + gap) / (target + gap)).floor().max(1.0);
                (inner - gap * (count - 1.0)) / count
            }
            (None, None) => inner,
        };
        (cell.floor().max(1.0), gap, margin)
    }

    fn text_style(&self, style: &Style) -> TextStyle {
        let (kind, _) = super::typography::text_style(self.skin.style.as_deref());
        let section = self
            .skin
            .style
            .as_deref()
            .is_some_and(|style| style.split_whitespace().any(|word| word == "section"));
        TextStyle {
            size: style.font_size.unwrap_or_else(|| {
                if section {
                    crate::vars::px("screen-section-title-size")
                } else {
                    kind.size()
                }
            }),
            weight: style.weight.unwrap_or(
                if section || matches!(kind, Type::Headline | Type::Title | Type::Label) {
                    700.0
                } else {
                    400.0
                },
            ),
            line_height: 1.2,
            align: Align::Start,
            lines: prop(&self.skin, "lines").parse().unwrap_or(0),
        }
    }
}

impl MountedSkin {
    /// Returns true when the mounted layout changed.
    fn step(widgets: &mut [Widget]) -> bool {
        let mut active = false;
        for widget in widgets {
            if let Some(tween) = widget.tween.as_ref() {
                let t = (tween.start.elapsed().as_secs_f32() / tween.secs).clamp(0.0, 1.0);
                let shown = tween.from.mix(widget.target, t * t * (3.0 - 2.0 * t));
                widget.style.opacity = shown.opacity;
                widget.style.width = shown.width;
                widget.style.height = shown.height;
                if t >= 1.0 {
                    widget.tween = None;
                } else {
                    active = true;
                }
            }
            active |= Self::step(&mut widget.children);
        }
        active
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
        let style_generation = stylesheet::generation();
        let same_layout = self
            .viewport
            .is_some_and(|old| Viewport { scroll_y: viewport.scroll_y, ..old } == viewport);
        let restyle = self.style_generation != style_generation
            || !same_layout
            || self.scale != scale;
        let windows_stale = self
            .hosts
            .iter()
            .any(|host| !host.covers(&self.scrolled, viewport.width));
        let source_changed = self
            .source
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, source));
        let animating = self.animating && Self::step(&mut self.roots);
        self.animating = animating;
        let relayout = self.relayout.replace(false);
        if !source_changed
            && !animating
            && !relayout
            && same_layout
            && self.style_generation == style_generation
            && self.scale == scale
            && self.wordmark_aspect == wordmark_aspect
            && !windows_stale
        {
            self.viewport = Some(viewport);
            return false;
        }
        let reuse = !restyle && !animating && !relayout && self.wordmark_aspect == wordmark_aspect;
        if !reuse {
            self.epoch.renew();
        }
        EPOCH.set(self.epoch.0);
        self.scale = scale;
        self.wordmark_aspect = wordmark_aspect;
        let mut hosts = Vec::new();
        let mut pass = Pass {
            next_id: &mut self.next_id,
            scrolled: &self.scrolled,
            view_width: viewport.width,
            deadline: Some(web_time::Instant::now() + LIST_BUDGET),
            restoring: viewport.scroll_y > 0.0,
            sliced: false,
            deferred: 0,
            restyle,
            hosts: &mut hosts,
            tweening: false,
            changed: false,
        };
        self.roots = Widget::reconcile(
            std::mem::take(&mut self.roots),
            source,
            &mut pass,
            &mut Vec::new(),
            &mut Vec::new(),
            0,
            None,
        );
        let changed = pass.changed;
        self.animating |= pass.tweening;
        if pass.deferred > 0 {
            self.relayout.set(true);
        }
        self.hosts = hosts;
        self.source = Some(source.clone());
        self.viewport = Some(viewport);
        self.style_generation = style_generation;
        if reuse && !changed {
            return false;
        }
        self.catalog = Catalog::of(&self.roots);
        let view = Vec2::new(viewport.width, viewport.height);
        let safe = viewport.safe_area();
        let side = viewport.side_inset;
        let total = Vec2::new(view.x + side, view.y);
        fn collect<'a>(nodes: &'a [Widget], into: &mut Vec<&'a Widget>) {
            for node in nodes.iter().filter(|node| !node.style.hidden) {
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
            let layer = Spec::column(children).width(total.x).height(view.y);
            let point = number(&node.skin, "x").zip(number(&node.skin, "y"));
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
                None => Pos2::new(
                    point.x.min(limit.x).max(0.0),
                    point.y.min(limit.y).max(0.0),
                ),
            };
            for child in &node.children {
                shift(child, target - bounds.min, &mut self.placed);
            }
        }
        for node in pinned {
            self.placed
                .insert(node.id, Rect::from_min_size(Pos2::ZERO, total));
        }
        fn measure(nodes: &[Widget], placed: &Placed) {
            for node in nodes {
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
        true
    }
}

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

fn card_art(context: &crate::gfx::Context, node: &Resolved) -> Option<String> {
    let logo_of = prop(node, "logoOf");
    if !logo_of.is_empty() {
        let card = crate::widgets::card_registry::card(&logo_of)?;
        crate::widgets::card_logos::want(&card);
        return crate::widgets::card_logos::logo_of(&card);
    }
    let card = crate::widgets::card_registry::card(&prop(node, "overlayCard"))?;
    crate::widgets::poster_overlay::custom_url(context, &card).or_else(|| {
        card.is_landscape()
            .then(|| card.poster_art().map(str::to_owned))
            .flatten()
    })
}

fn rank_lead(skin: &Resolved, width: f32) -> f32 {
    if skin.kind == "image" {
        return 0.0;
    }
    prop(skin, "rank").parse().map_or(0.0, |rank| {
        crate::widgets::poster_overlay::lead_width(width * 1.5, rank)
    })
}

pub(crate) fn texture_key(texture: TextureId) -> TextureKey {
    match texture {
        TextureId::Managed(id) => fluxa_scene::external(true, id),
        TextureId::User(id) => fluxa_scene::external(false, id),
    }
}

pub(crate) fn rgba(color: Color32) -> Rgba {
    Rgba(color.to_srgba_unmultiplied())
}

pub(crate) fn scene_quad(
    layer: i32,
    clip: Rect,
    rect: Rect,
    fill: Fill,
    picture: Option<(TextureId, fluxa_scene::Rect)>,
) -> Node {
    Node {
        layer,
        clip: scene_rect(clip),
        rounded: None,
        primitive: Primitive::Quad {
            rect: scene_rect(rect),
            radii: [0.0; 4],
            fill,
            border: None,
            picture: picture.map(|(texture, uv)| Picture {
                texture: texture_key(texture),
                uv,
            }),
            backdrop: 0.0,
        },
    }
}

fn clip_key(shapes: Option<&[Rounded]>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for shape in shapes.unwrap_or_default() {
        let rect = shape.rect;
        [rect.x, rect.y, rect.w, rect.h]
            .iter()
            .chain(&shape.radii)
            .for_each(|value| value.to_bits().hash(&mut hasher));
    }
    hasher.finish()
}

pub(crate) fn scene_rect(rect: Rect) -> fluxa_scene::Rect {
    fluxa_scene::Rect::new(rect.min.x, rect.min.y, rect.width(), rect.height())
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

#[derive(Clone, Copy)]
struct SeekMarks {
    hover: Option<(f32, f64)>,
    dot: Option<f32>,
}

fn focus_target(node: &Resolved) -> Option<SkinTarget> {
    if node.kind == "input" {
        Some(SkinTarget::Field(prop(node, "key").into_owned()))
    } else {
        node.action.clone().map(SkinTarget::Action)
    }
}

fn seek_marks(node: &Resolved, rect: Rect, pointer: Option<Pos2>, focused: bool) -> Option<SeekMarks> {
    if prop(node, "drag") != "seek" {
        return None;
    }
    let duration = prop(node, "max").parse::<f64>().ok().filter(|max| *max > 0.0)?;
    let scrub = prop(node, "scrub").parse::<f64>().ok();
    let position = prop(node, "position").parse::<f64>().ok();
    let x_of = |time: f64| rect.left() + rect.width() * (time / duration).clamp(0.0, 1.0) as f32;
    let hover = pointer
        .filter(|at| rect.contains(*at))
        .map(|at| {
            let fraction = ((at.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
            (at.x, duration * f64::from(fraction))
        })
        .or_else(|| {
            let time = scrub.filter(|_| focused)?.clamp(0.0, duration);
            Some((x_of(time), time))
        });
    let dot = focused
        .then(|| scrub.or(position))
        .flatten()
        .map(x_of);
    Some(SeekMarks { hover, dot })
}

fn video_texture(node: &Resolved, context: &crate::gfx::Context) -> Option<TextureId> {
    match prop(node, "source").as_ref() {
        "player" => player_video(context),
        "expanded" => expanded_trailer(context)
            .and(playing_video(context))
            .map(|playing| playing.texture),
        _ => {
            let item = prop(node, "item");
            if item.is_empty() {
                return None;
            }
            let urls = node
                .props
                .get("urls")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|url| url.as_str().map(str::to_owned))
                .collect();
            let delay = node
                .props
                .get("delay")
                .and_then(Value::as_f64)
                .unwrap_or(2.0)
                .max(0.0);
            request_video(
                context,
                VideoRequest {
                    item: item.to_string(),
                    urls,
                    delay,
                },
            );
            playing_video(context)
                .filter(|playing| playing.item == item)
                .map(|playing| playing.texture)
        }
    }
}

fn expanded_target(context: &crate::gfx::Context, rect: Rect) -> Rect {
    let progress = expanded_trailer(context)
        .and_then(|state| state["progress"].as_f64())
        .unwrap_or(1.0) as f32;
    let origin = context
        .data(|data| data.get_temp::<Rect>(Id::new("skin-video-origin")))
        .map_or(rect, |part| {
            let at = |x: f32, y: f32| rect.min + Vec2::new(x * rect.width(), y * rect.height());
            Rect::from_min_max(at(part.min.x, part.min.y), at(part.max.x, part.max.y))
        });
    let scale = (rect.width() / 16.0).min(rect.height() / 9.0);
    let full = Rect::from_center_size(rect.center(), Vec2::new(16.0, 9.0) * scale);
    Rect::from_min_max(
        origin.min + (full.min - origin.min) * progress,
        origin.max + (full.max - origin.max) * progress,
    )
}

impl MountedSkin {
    pub fn stacked(index: usize) -> Self {
        Self {
            next_id: index * ID_STRIDE,
            layer_base: index as i32 * LAYER_STRIDE,
            ..Self::default()
        }
    }

    pub fn beneath() -> Self {
        Self {
            next_id: 63 * ID_STRIDE,
            layer_base: -LAYER_STRIDE,
            ..Self::default()
        }
    }

    pub fn refresh_logos(&mut self, assets: &impl HomeAssets) {
        let wanted = &self.catalog.logos;
        let mut changed = false;
        LOGOS.with(|logos| {
            let mut logos = logos.borrow_mut();
            for name in wanted {
                let aspect = assets.logo(name).map_or(Vec2::ZERO, |(_, aspect)| aspect);
                if logos.insert(name.clone(), aspect) != Some(aspect) {
                    changed = true;
                }
            }
        });
        if changed {
            self.viewport = None;
        }
    }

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
                    frame
                });
            }
        }
        frames
    }

    fn panes<'a>(&'a self) -> Vec<&'a Widget> {
        self.widgets_at(&self.catalog.panes)
    }

    fn rows<'a>(&'a self) -> Vec<&'a Widget> {
        self.widgets_at(&self.catalog.rows)
    }

    fn widgets_at<'a>(&'a self, paths: &[Vec<usize>]) -> Vec<&'a Widget> {
        paths
            .iter()
            .filter_map(|path| {
                let mut level = &self.roots;
                let mut found = None;
                for &index in path {
                    let widget = level.get(index)?;
                    level = &widget.children;
                    found = Some(widget);
                }
                found
            })
            .collect()
    }

    pub fn set_pane_offsets(&mut self, offsets: &[f32]) {
        let keys: Vec<String> = self
            .panes()
            .iter()
            .map(|widget| widget.skin.key.clone())
            .collect();
        for (index, key) in keys.into_iter().enumerate() {
            let offset = offsets.get(index).copied().unwrap_or(0.0);
            self.scrolled.insert(key, Vec2::new(0.0, offset));
        }
    }

    pub fn set_row_offsets(&mut self, offsets: &[f32]) {
        let keys: Vec<String> = self
            .rows()
            .iter()
            .map(|widget| widget.skin.key.clone())
            .collect();
        for (index, key) in keys.into_iter().enumerate() {
            let offset = offsets.get(index).copied().unwrap_or(0.0);
            self.scrolled.insert(key, Vec2::new(offset, 0.0));
        }
    }

    pub fn reveal(&mut self, node: u64) {
        fn find<'a>(
            widgets: &'a [Widget],
            id: usize,
            pane: Option<&'a Widget>,
        ) -> Option<(&'a Widget, &'a Widget)> {
            widgets.iter().find_map(|widget| {
                if widget.id == id {
                    return pane.map(|pane| (pane, widget));
                }
                let scrolls = widget.skin.kind == "scroll" && prop(&widget.skin, "axis") == "y";
                find(
                    &widget.children,
                    id,
                    if scrolls { Some(widget) } else { pane },
                )
            })
        }
        let Some(id) = node.checked_sub(NODE_SKIN_BASE) else {
            return;
        };
        let Some((pane, target)) = find(&self.roots, id as usize, None) else {
            return;
        };
        let (Some(&view), Some(&at)) = (self.placed.get(&pane.id), self.placed.get(&target.id))
        else {
            return;
        };
        let offset = self
            .scrolled
            .get(&pane.skin.key)
            .map_or(0.0, |shift| shift.y);
        let next = offset
            .max(at.bottom() - view.bottom())
            .min(at.top() - view.top());
        if next != offset {
            let key = pane.skin.key.clone();
            self.scrolled.insert(key, Vec2::new(0.0, next));
        }
    }

    pub fn scroll_regions(&self) -> Vec<crate::ScrollRegion> {
        let Some(viewport) = self.viewport else {
            return Vec::new();
        };
        let page = Vec2::new(0.0, -viewport.scroll_y);
        let mut regions = vec![crate::ScrollRegion {
            id: crate::ScrollId::Screen,
            axis: crate::ScrollAxis::Vertical,
            rect: Rect::from_min_size(Pos2::ZERO, Vec2::new(viewport.width, viewport.height)),
            max: (self.content_height() - viewport.height).max(0.0),
        }];
        for (index, widget) in self.panes().into_iter().enumerate() {
            let Some(&laid) = self.placed.get(&widget.id) else {
                continue;
            };
            let content = widget
                .children
                .iter()
                .filter_map(|child| self.placed.get(&child.id))
                .map(|rect| rect.bottom())
                .fold(laid.top(), f32::max);
            regions.push(crate::ScrollRegion {
                id: crate::ScrollId::Pane(index),
                axis: crate::ScrollAxis::Vertical,
                rect: laid.translate(page),
                max: (content - laid.bottom()).max(0.0),
            });
        }
        for (index, widget) in self.rows().into_iter().enumerate() {
            let Some(&laid) = self.placed.get(&widget.id) else {
                continue;
            };
            let content = widget
                .children
                .iter()
                .filter_map(|child| self.placed.get(&child.id))
                .map(|rect| rect.right())
                .fold(laid.left(), f32::max);
            regions.push(crate::ScrollRegion {
                id: crate::ScrollId::Row(index),
                axis: crate::ScrollAxis::Horizontal,
                rect: laid.translate(page),
                max: (content - laid.right()).max(0.0),
            });
        }
        regions
    }

    pub fn content_height(&self) -> f32 {
        self.roots
            .iter()
            .filter(|root| root.skin.kind != "fixed")
            .filter_map(|root| self.placed.get(&root.id))
            .map(|rect| rect.bottom())
            .fold(0.0, f32::max)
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
        let edit = EDIT_VIEW.lock().ok().and_then(|slot| *slot);
        let mut layer = self.layer_base;
        let page = Vec2::new(0.0, -viewport.scroll_y);
        let mut stack: Vec<(&Widget, Vec2, Rect, Option<usize>)> = self
            .roots
            .iter()
            .rev()
            .map(|root| (root, page, clip, None))
            .collect();
        let mut deferred: Vec<(&Widget, Vec2, Rect, Option<usize>)> = Vec::new();
        let mut alphas: IdMap<f32> = IdMap::default();
        let mut rounds: IdMap<Shared<[Rounded]>> = IdMap::default();
        let mut zooms: IdMap<Zoom> = IdMap::default();
        let mut plain: IdMap<()> = IdMap::default();
        let mut ring: Option<(u64, Rect, f32)> = None;
        let mut ring_art: Option<(usize, u64)> = None;
        let mut overlay = false;
        let mut floating = false;
        let mut floats: Option<(&Widget, Vec2, Placed)> = None;
        let mut rail_hot: Option<bool> = None;
        let mut railed: IdMap<()> = IdMap::default();
        let mut paned: IdMap<()> = IdMap::default();
        loop {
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
            if widget.skin.kind == "fixed" && !overlay {
                deferred.push((widget, Vec2::ZERO, clip, parent));
                continue;
            }
            let Some(&laid) = self.placed.get(&widget.id).or_else(|| {
                floats
                    .as_ref()
                    .filter(|_| floating)
                    .and_then(|(_, _, placed)| placed.get(&widget.id))
            }) else {
                continue;
            };
            let resting_rect = laid.translate(offset);
            let outer = parent
                .and_then(|owner| zooms.get(&owner).copied())
                .unwrap_or(Zoom::NONE);
            zooms.insert(widget.id, outer);
            let rect = outer.rect(resting_rect);
            let mut child_offset = offset;
            let mut child_clip = inherited;
            if widget.skin.kind == "scroll" {
                let shift = self
                    .scrolled
                    .get(&widget.skin.key)
                    .copied()
                    .unwrap_or(Vec2::ZERO);
                child_offset -= shift;
                if prop(&widget.skin, "axis") == "y" {
                    child_clip = inherited.intersect(rect);
                }
            }
            if widget.style.clips_children {
                child_clip = child_clip.intersect(rect);
            }
            for child in widget.children.iter().rev() {
                stack.push((child, child_offset, child_clip, Some(widget.id)));
            }
            let node = &widget.skin;
            let id = NODE_SKIN_BASE + widget.id as u64;
            let input = node.kind == "input";
            let in_rail = prop(node, "group") == "sidebar"
                || parent.is_some_and(|parent| railed.contains_key(&parent));
            if node.props.get("selected").is_some_and(truthy) && focus_target(node).is_some() {
                frame.layout.chosen.push(id);
            }
            if prop(node, "group") == "pane"
                || parent.is_some_and(|parent| paned.contains_key(&parent))
            {
                paned.insert(widget.id, ());
                if focus_target(node).is_some() {
                    frame.layout.pane.push(id);
                }
            }
            if in_rail {
                railed.insert(widget.id, ());
                if focus_target(node).is_some() {
                    frame.layout.rail.push(id);
                }
            }
            if !rect.intersects(inherited) && node.kind != "fixed" {
                widget.painted.set(None);
                if let Some(target) = focus_target(node) {
                    frame.layout.focusable.push((id, rect));
                    frame.targets.push((id, target));
                }
                continue;
            }
            if prop(node, "drag") == "seek"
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
            let kind = if prop(node, "kind") == "password" {
                InputKind::Password
            } else {
                InputKind::Text
            };
            if node.props.get("modal").is_some_and(truthy) {
                frame.layout.focusable.clear();
            }
            if input {
                fields.push((id, kind));
            }
            let target = focus_target(node);
            let focused = target.is_some() && focus == Some(id);
            let seek = seek_marks(node, rect, input_state.pointer, focused);
            let video = (node.kind == "video").then(|| video_texture(node, input_state.context));
            if let Some(target) = target {
                frame.layout.focusable.push((id, rect));
                frame.targets.push((id, target));
            }
            let paint_clip = inherited.intersect(if input { rect } else { inherited });
            let interactive = node.action.is_some() || input;
            let hovered = input_state
                .pointer
                .is_some_and(|at| paint_clip.contains(at) && rect.contains(at));
            if node.kind == "pager" && widget.children.len() > 1 {
                fn plays_video(node: &Resolved, item: &str) -> bool {
                    (node.kind == "video" && prop(node, "item") == item)
                        || node.children.iter().any(|child| plays_video(child, item))
                }
                let interval = prop(node, "interval").parse::<f64>().unwrap_or(8.0).max(1.0);
                let now = web_time::Instant::now();
                let count = widget.children.len();
                let current = &widget.children[widget.page.get().min(count - 1)];
                let trailer = crate::skin::playing_video(input_state.context)
                    .filter(|playing| plays_video(&current.skin, &playing.item));
                let mut pagers = self.pagers.borrow_mut();
                let since = pagers.entry(widget.id).or_insert(now);
                let advance = match trailer {
                    Some(playing) if !playing.finished => {
                        *since = now;
                        false
                    }
                    Some(_) => true,
                    None => now.duration_since(*since).as_secs_f64() >= interval,
                };
                if advance {
                    *since = now;
                    widget.page.set((widget.page.get() + 1) % count);
                    self.relayout.set(true);
                    input_state.context.request_repaint();
                } else {
                    input_state
                        .context
                        .request_repaint_after(std::time::Duration::from_secs_f64(interval));
                }
            }
            if prop(node, "group") == "sidebar" {
                fn holds(widget: &Widget, id: usize) -> bool {
                    widget.id == id || widget.children.iter().any(|child| holds(child, id))
                }
                let inside = input_state
                    .pointer
                    .is_some_and(|at| rect.expand(6.0).contains(at));
                let focus_in = focus
                    .and_then(|node| node.checked_sub(NODE_SKIN_BASE))
                    .is_some_and(|id| holds(widget, id as usize));
                rail_hot = Some(inside || focus_in);
            }
            if let Some(delay) = prop(node, "hover").parse::<f64>().ok().filter(|_| prop(node, "hoverOff").is_empty())
                && let Some(float) = widget
                    .children
                    .iter()
                    .find(|child| prop(&child.skin, "float") == "true")
            {
                let view = Vec2::new(viewport.width + viewport.side_inset, viewport.height);
                let mut state = self.hover.borrow_mut();
                let inside = state.open.as_ref().is_some_and(|open| {
                    open.card == widget.id && input_state.pointer.is_some_and(|at| open.rect.contains(at))
                });
                if hovered || inside {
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
                                floats = Some((float, min - root.min, open.placed.clone()));
                            }
                        }
                    }
                } else {
                    state.since.remove(&widget.id);
                    if state.open.as_ref().is_some_and(|open| open.card == widget.id) {
                        state.open = None;
                        forget(float);
                    }
                }
            }
            let selected = node.props.get("selected").is_some_and(truthy);
            let pressed = hovered && input_state.down;
            let flags = u8::from(hovered) * stylesheet::HOVERED
                | u8::from(focused) * stylesheet::FOCUSED
                | u8::from(pressed) * stylesheet::PRESSED
                | u8::from(selected) * stylesheet::SELECTED;
            self.states.borrow_mut().insert(widget.id, (rect, flags));
            let resolved = match widget.parts {
                Some((rule, modifiers)) => {
                    let frames = self.frames(widget, input_state.pointer);
                    stylesheet::within(&frames, || {
                        stylesheet::resolve_with(
                            input_state.context,
                            rule,
                            Id::new(("mounted", widget.id)),
                            stylesheet::State {
                                hovered,
                                pressed,
                                focused,
                                enabled: !node.props.get("disabled").is_some_and(truthy),
                                selected,
                                passive: !interactive,
                            },
                            modifiers,
                        )
                    })
                }
                None if widget
                    .chain
                    .iter()
                    .any(|link| self.focused_styles.borrow().contains_key(&link.id)) =>
                {
                    let frames = self.frames(widget, input_state.pointer);
                    let kind = format!("<{}>", node.kind);
                    stylesheet::within(&frames, || stylesheet::base_with("", &[&kind]))
                }
                None => widget.style,
            };
            if focused {
                self.focused_styles.borrow_mut().insert(widget.id, resolved);
            } else {
                self.focused_styles.borrow_mut().remove(&widget.id);
            }
            let style = &resolved;
            let zoom = if style.scale == 1.0 {
                outer
            } else {
                outer.around(resting_rect, style.scale)
            };
            zooms.insert(widget.id, zoom);
            let rect = zoom.rect(resting_rect);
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
                    ring = Some((id, rect.expand(RING_GAP), radius + RING_GAP));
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
                ring = Some((owner, rect, style.radius.of(rect.height())));
            }
            let alpha = parent.and_then(|id| alphas.get(&id).copied()).unwrap_or(1.0)
                * style.opacity.clamp(0.0, 1.0);
            alphas.insert(widget.id, alpha);
            let rounded = parent
                .filter(|_| node.kind != "fixed")
                .and_then(|id| rounds.get(&id).cloned());
            let corner = style.radius.of(rect.height());
            let inner = if style.clips_children && corner > 0.0 {
                let mut shapes = rounded.as_deref().map_or_else(Vec::new, <[_]>::to_vec);
                shapes.push(Rounded {
                    rect: scene_rect(rect),
                    radii: [corner; 4],
                });
                Some(Shared::from(shapes))
            } else {
                rounded.clone()
            };
            if let Some(inner) = inner {
                rounds.insert(widget.id, inner);
            }
            let fade = input_state.opacity * alpha;
            let art = if node.kind == "image" {
                let cover = prop(node, "fit") == "cover";
                let target = if cover {
                    crate::backdrop_target_size(viewport.width, scale)
                } else {
                    crate::artwork_target_size(rect.size(), scale)
                };
                let priority = if cover {
                    ArtworkPriority::Hero
                } else {
                    ArtworkPriority::Visible
                };
                let mut source = card_art(input_state.context, node).or_else(|| node.src.clone());
                let mut texture = assets
                    .texture_for(source.as_deref(), target, priority)
                    .or_else(|| assets.cached_texture(source.as_deref()));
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
            } else {
                (None, None, [0, 0])
            };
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
                .or(seek.map(|marks| {
                    (
                        2u8,
                        u64::from(marks.hover.map_or(0, |(x, _)| x.to_bits()))
                            | u64::from(marks.dot.map_or(0, f32::to_bits)) << 32,
                    )
                }));
            let share = |key: &str, fallback: f32| {
                prop(node, key)
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .map_or(fallback, |share| share.clamp(0.0, 1.0))
            };
            let (start, span) = (share("start", 0.0), share("span", 1.0));
            let rect = Rect::from_min_size(
                Pos2::new(rect.min.x + rect.width() * start, rect.min.y),
                Vec2::new(rect.width() * span, rect.height()),
            );
            let tint = super::typography::hex_color(&prop(node, "tint"));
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
            let paint_key = (
                rect,
                paint_clip,
                focused,
                layer,
                self.style_generation,
                scale.to_bits(),
                resolved,
                flags,
                art_key,
                fade.to_bits(),
                edit_key,
                ((clip_key(rounded.as_deref()), dressing_key), tint),
            );
            if widget.painted.replace(Some(paint_key)) == Some(paint_key) {
                submit(id, None);
                layer += 1;
                continue;
            }
            let clip_rect = scene_rect(paint_clip);
            let mut parts: Vec<(u32, Node)> = Vec::new();
            let mut dressed: Vec<(u32, Node)> = Vec::new();
            let mut cast_shadow: Option<(u32, Node)> = None;
            let mut push = |slot: u32, primitive: Primitive| {
                parts.push((
                    slot,
                    Node {
                        layer,
                        clip: clip_rect,
                        rounded: rounded.clone(),
                        primitive: primitive.faded(fade),
                    },
                ));
            };
            let mut look = if input {
                stylesheet::base_with("input", &[])
            } else {
                style.clone()
            };
            if let Some(tint) = tint {
                look.fill = tint;
                look.gradient = None;
            }
            let radius = if search {
                rect.height() * crate::vars::px("pill-ratio")
            } else if input {
                crate::control_radius()
            } else {
                look.radius.of(rect.height())
            };
            let border = if focused && input {
                Some(Border {
                    width: crate::vars::px("focus-ring-width").max(1.0),
                    color: rgba(crate::text_primary()),
                })
            } else if look.stroke > 0.0 {
                Some(Border {
                    width: look.stroke,
                    color: rgba(look.border),
                })
            } else {
                None
            };
            let search_fill = search.then(|| {
                Fill::Solid(rgba(crate::geometry::metrics::ink(
                    crate::theme::style::tone::faint(),
                )))
            });
            let fill = if let Some(fill) = search_fill {
                fill
            } else {
                match look.gradient {
                Some(gradient) => Fill::linear(
                    &gradient.stops[..gradient.len]
                        .iter()
                        .map(|(at, color)| (*at, rgba(*color)))
                        .collect::<Vec<_>>(),
                    gradient.angle,
                ),
                    None => Fill::Solid(rgba(look.fill)),
                }
            };
            if let Some(glow) = look.shadow
                && glow.color.a() > 0
            {
                let cast = rect.translate(Vec2::new(glow.x, glow.y)).expand(glow.spread);
                cast_shadow = Some((
                    SHADOW_SLOT,
                    Node {
                        layer: layer - 1,
                        clip: clip_rect,
                        rounded: rounded.clone(),
                        primitive: Primitive::Shadow {
                            rect: scene_rect(cast),
                            radius: radius + glow.spread,
                            blur: glow.blur,
                            color: rgba(glow.color),
                        }
                        .faded(fade),
                    },
                ));
            }
            if fill != Fill::NONE || border.is_some() || look.backdrop > 0.0 {
                push(
                    0,
                    Primitive::Quad {
                        rect: scene_rect(rect),
                        radii: [radius; 4],
                        fill,
                        border,
                        picture: None,
                        backdrop: look.backdrop,
                    },
                );
            }
            if search {
                let ink = rgba(crate::geometry::metrics::ink(crate::theme::style::tone::muted()));
                let stroke = crate::theme::style::stroke::icon();
                let slot = rect.height() * 0.5;
                let anchor = Pos2::new(rect.left() + slot, rect.center().y);
                let ring = 6.0;
                let center = anchor - Vec2::splat(crate::vars::px("control-search-ring-offset"));
                push(
                    4,
                    Primitive::Quad {
                        rect: fluxa_scene::Rect::new(
                            center.x - ring,
                            center.y - ring,
                            ring * 2.0,
                            ring * 2.0,
                        ),
                        radii: [ring; 4],
                        fill: Fill::NONE,
                        border: Some(Border {
                            width: stroke,
                            color: ink,
                        }),
                        picture: None, backdrop: 0.0, },
                );
                for step in 0..4 {
                    let at = anchor + Vec2::splat(3.0 + step as f32);
                    push(
                        5 + step,
                        Primitive::Quad {
                            rect: fluxa_scene::Rect::new(
                                at.x - stroke * 0.5,
                                at.y - stroke * 0.5,
                                stroke,
                                stroke,
                            ),
                            radii: [stroke * 0.5; 4],
                            fill: Fill::Solid(ink),
                            border: None,
                            picture: None, backdrop: 0.0, },
                    );
                }
            }
            if input || node.kind == "text" {
                let value = prop(node, "value");
                let content = if input && value.is_empty() {
                    prop(node, "placeholder").into_owned()
                } else if input && kind.secret() {
                    "•".repeat(value.chars().count())
                } else if input {
                    value.to_string()
                } else {
                    node.text.clone().unwrap_or_default()
                };
                let text_rect = if search {
                    let lead = rect.height() * 0.5 + crate::geometry::dp::Dp::D16.px();
                    let trail = rect.height() * 0.5 * crate::vars::px("control-search-trail-ratio");
                    Rect::from_min_max(
                        Pos2::new(rect.left() + lead, rect.top()),
                        Pos2::new((rect.right() - trail).max(rect.left() + lead), rect.bottom()),
                    )
                } else if input {
                    rect.shrink2(Vec2::new(crate::vars::px("space-4"), 0.0))
                } else {
                    let [top, right, bottom, left] = node
                        .padding
                        .or(style.padding_box)
                        .unwrap_or([style.padding; 4]);
                    Rect::from_min_max(
                        rect.min + Vec2::new(left, top),
                        rect.max - Vec2::new(right, bottom),
                    )
                };
                let centered = prop(node, "center") == "true";
                let mut text_style = widget.text_style(style);
                if centered {
                    text_style.align = Align::Center;
                }
                let shaped = shaper.lock().unwrap().shape(
                    &content,
                    text_style,
                    (!input).then(|| text_rect.width().max(1.0)),
                );
                let origin = [text_rect.left(), text_rect.center().y - shaped.height * 0.5];
                let ink = if input && value.is_empty() {
                    crate::geometry::metrics::theme().text_muted
                } else if look.text_declared || input {
                    look.text
                } else {
                    super::typography::text_style(node.style.as_deref())
                        .1
                        .color()
                };
                if input && focused {
                    let chars = value.chars().count();
                    let view = edit.filter(|view| view.node == id);
                    let [low, high] = view.map_or([chars, chars], |view| {
                        let [a, b] = view.selection.map(|at| at.min(chars));
                        [a.min(b), a.max(b)]
                    });
                    let measure = |count: usize| {
                        if value.is_empty() || count == 0 {
                            return 0.0;
                        }
                        let head: String = content.chars().take(count).collect();
                        shaper
                            .lock()
                            .unwrap()
                            .shape(&head, text_style, None)
                            .width
                    };
                    let line = scale.recip();
                    if low != high {
                        let from = origin[0] + measure(low);
                        let to = origin[0] + measure(high);
                        push(
                            7,
                            Primitive::Quad {
                                rect: fluxa_scene::Rect::new(from, origin[1], to - from, shaped.height),
                                radii: [0.0; 4],
                                fill: Fill::Solid(Rgba([110, 150, 255, 100])),
                                border: None,
                                picture: None,
                                backdrop: 0.0,
                            },
                        );
                    }
                    if let Some([a, b]) = view.and_then(|view| view.composing)
                        && a != b
                    {
                        let from = origin[0] + measure(a.min(b).min(chars));
                        let to = origin[0] + measure(a.max(b).min(chars));
                        push(
                            8,
                            Primitive::Quad {
                                rect: fluxa_scene::Rect::new(
                                    from,
                                    origin[1] + shaped.height - line * 2.0,
                                    to - from,
                                    line * 2.0,
                                ),
                                radii: [0.0; 4],
                                fill: Fill::Solid(rgba(look.text)),
                                border: None,
                                picture: None,
                                backdrop: 0.0,
                            },
                        );
                    }
                    push(
                        1,
                        Primitive::Quad {
                            rect: fluxa_scene::Rect::new(
                                origin[0] + measure(high),
                                origin[1],
                                line,
                                shaped.height,
                            ),
                            radii: [0.0; 4],
                            fill: Fill::Solid(rgba(look.text)),
                            border: None,
                            picture: None,
                            backdrop: 0.0,
                        },
                    );
                }
                push(
                    2,
                    Primitive::Text {
                        origin,
                        shaped: shaped.clone(),
                        color: rgba(ink),
                    },
                );
            } else if prop(node, "logo") == "wordmark"
                && let Some(texture) = wordmark
            {
                push(
                    3,
                    Primitive::Quad {
                        rect: scene_rect(rect),
                        radii: [0.0; 4],
                        fill: Fill::Solid(Rgba::WHITE),
                        border: None,
                        picture: Some(Picture {
                            texture,
                            uv: fluxa_scene::Rect::new(0.0, 0.0, 1.0, 1.0),
                        }),
                        backdrop: 0.0,
                    },
                );
            }
            if node.kind == "icon"
                && !prop(node, "logo").is_empty()
                && prop(node, "logo") != "wordmark"
                && let Some((texture, _)) = assets.logo(&prop(node, "logo"))
            {
                push(
                    3,
                    Primitive::Quad {
                        rect: scene_rect(rect),
                        radii: [0.0; 4],
                        fill: Fill::Solid(Rgba::WHITE),
                        border: None,
                        picture: Some(Picture {
                            texture: texture_key(texture),
                            uv: fluxa_scene::Rect::new(0.0, 0.0, 1.0, 1.0),
                        }),
                        backdrop: 0.0,
                    },
                );
            } else if node.kind == "icon" && prop(node, "logo").is_empty() {
                let name = prop(node, "name");
                let lit = parent
                    .and_then(|owner| self.states.borrow().get(&owner).map(|(_, flags)| *flags))
                    .is_some_and(|flags| flags & (stylesheet::FOCUSED | stylesheet::SELECTED) != 0);
                let filled = lit || prop(node, "fill") == "true";
                let texture = filled
                    .then(|| assets.icon(&format!("{name}Fill")))
                    .flatten()
                    .or_else(|| assets.icon(&name));
                let grown = parent.is_some_and(|owner| plain.contains_key(&owner));
                let rect = if grown {
                    Rect::from_center_size(rect.center(), rect.size() * PLAIN_FOCUS_SCALE)
                } else {
                    rect
                };
                if let Some(texture) = texture {
                    let tint = if look.text_declared {
                        look.text
                    } else {
                        crate::geometry::metrics::theme().text_primary
                    };
                    push(
                        3,
                        Primitive::Quad {
                            rect: scene_rect(rect),
                            radii: [0.0; 4],
                            fill: Fill::Solid(rgba(tint)),
                            border: None,
                            picture: Some(Picture {
                                texture: texture_key(texture),
                                uv: fluxa_scene::Rect::new(0.0, 0.0, 1.0, 1.0),
                            }),
                            backdrop: 0.0,
                        },
                    );
                }
            }
            if node.kind == "image" {
                let (texture, source, target) = art;
                let cover = prop(node, "fit") == "cover";
                if let Some(texture) = texture {
                    let size = assets.texture_size(source.as_deref()).unwrap_or(target);
                    let contain = matches!(prop(node, "fit").as_ref(), "contain" | "intrinsic");
                    let (dest, uv) = if contain {
                        let mut fitted = crate::widgets::kit::fit_inside(rect, size);
                        if prop(node, "position") == "start" {
                            fitted = fitted.translate(Vec2::new(rect.left() - fitted.left(), 0.0));
                        }
                        (fitted, crate::render::paint::full_uv())
                    } else if cover {
                        let profile = assets.artwork_focus(source.as_deref());
                        let mut focus =
                            crate::render::paint::framed_focus(size, rect, profile.as_deref());
                        if profile.is_none() {
                            focus[1] = prop(node, "focus").parse().unwrap_or(0.5);
                        }
                        (
                            rect,
                            crate::render::paint::cover_uv_focus(size, rect, focus),
                        )
                    } else {
                        (rect, crate::render::paint::cover_uv(size, rect))
                    };
                    let inset = contain
                        && (rect.width() - dest.width() > 1.0
                            || rect.height() - dest.height() > 1.0);
                    let rounded = if inset {
                        0.0
                    } else {
                        radius.min(dest.width().min(dest.height()) * 0.5)
                    };
                    push(
                        3,
                        Primitive::Quad {
                            rect: scene_rect(dest),
                            radii: [rounded; 4],
                            fill: Fill::Solid(Rgba([255, 255, 255, 255])),
                            border: None,
                            picture: Some(Picture {
                                texture: texture_key(texture),
                                uv: fluxa_scene::Rect::new(
                                    uv.min.x,
                                    uv.min.y,
                                    uv.width(),
                                    uv.height(),
                                ),
                            }),
                            backdrop: 0.0,
                        },
                    );
                } else if let Some(url) = plane {
                    let contain = matches!(prop(node, "fit").as_ref(), "contain" | "intrinsic");
                    let anchor = if prop(node, "position") == "start" {
                        [0.0, 0.5]
                    } else {
                        [0.5, 0.5]
                    };
                    push(
                        3,
                        Primitive::Hole {
                            rect: scene_rect(rect),
                            radius: radius.min(rect.width().min(rect.height()) * 0.5),
                            plane: Shared::new(Plane {
                                url,
                                contain,
                                anchor,
                                video: false,
                            }),
                        },
                    );
                }
            }
            if let Some((card, rank)) = &dressing {
                let corner = radius.min(rect.width().min(rect.height()) * 0.5);
                let mut shapes = rounded.as_deref().map_or_else(Vec::new, <[_]>::to_vec);
                shapes.push(Rounded {
                    rect: scene_rect(rect),
                    radii: [corner; 4],
                });
                let shapes: Shared<[Rounded]> = Shared::from(shapes);
                let mut beside = Canvas::new(input_state.context, shaper, scale);
                if let Some(rank) = rank {
                    crate::widgets::poster_overlay::number_beside(&mut beside, rect, *rank);
                }
                let mut inside = Canvas::new(input_state.context, shaper, scale);
                if let Some(card) = card {
                    crate::widgets::poster_overlay::dress(&mut inside, assets, rect, card);
                }
                if let Some(rank) = rank {
                    crate::widgets::poster_overlay::number_over(&mut inside, rect, *rank);
                }
                let beside = beside
                    .parts
                    .into_iter()
                    .map(|part| (part, rounded.clone(), scene_rect(paint_clip)));
                let inside = inside.parts.into_iter().map(|part| {
                    (part, Some(shapes.clone()), scene_rect(paint_clip.intersect(rect)))
                });
                dressed.extend(beside.chain(inside).enumerate().map(
                    |(index, (primitive, rounded, clip))| {
                        (
                            DRESSING_SLOT + index as u32,
                            Node {
                                layer,
                                clip,
                                rounded,
                                primitive: primitive.faded(fade),
                            },
                        )
                    },
                ));
            }
            if let Some(frame) = motion {
                let dest = crate::widgets::kit::fit_inside(rect, frame.image_size);
                let corner = radius.min(rect.width().min(rect.height()) * 0.5);
                let inset = rect.width() - dest.width() > 1.0 || rect.height() - dest.height() > 1.0;
                push(
                    2,
                    Primitive::Quad {
                        rect: scene_rect(rect),
                        radii: [corner; 4],
                        fill: Fill::Solid(rgba(crate::theme::stylesheet::color("well"))),
                        border: None,
                        picture: None,
                        backdrop: 0.0,
                    },
                );
                push(
                    3,
                    Primitive::Quad {
                        rect: scene_rect(dest),
                        radii: [if inset { 0.0 } else { corner }; 4],
                        fill: Fill::Solid(Rgba([255, 255, 255, 255])),
                        border: None,
                        picture: Some(Picture {
                            texture: texture_key(frame.texture),
                            uv: fluxa_scene::Rect::new(
                                frame.uv.min.x,
                                frame.uv.min.y,
                                frame.uv.width(),
                                frame.uv.height(),
                            ),
                        }),
                        backdrop: 0.0,
                    },
                );
            }
            if node.kind == "qr" {
                let modules = prop(node, "modules")
                    .chars()
                    .map(|ch| ch == '1')
                    .collect::<Vec<_>>();
                let count: usize = prop(node, "count").parse().unwrap_or(0);
                push(
                    4,
                    Primitive::Quad {
                        rect: scene_rect(rect),
                        radii: [16.0; 4],
                        fill: Fill::Solid(Rgba::WHITE),
                        border: None,
                        picture: None,
                        backdrop: 0.0,
                    },
                );
                if let Some(total) = count
                    .checked_mul(count)
                    .filter(|total| *total != 0 && *total <= modules.len())
                {
                    let inner = rect.shrink(rect.width() * 0.06);
                    let cell = inner.width() / count as f32;
                    for (index, _) in modules.iter().enumerate().take(total).filter(|(_, d)| **d) {
                        push(
                            16 + index as u32,
                            Primitive::Quad {
                                rect: fluxa_scene::Rect::new(
                                    inner.min.x + (index % count) as f32 * cell,
                                    inner.min.y + (index / count) as f32 * cell,
                                    cell.ceil(),
                                    cell.ceil(),
                                ),
                                radii: [0.0; 4],
                                fill: Fill::Solid(Rgba([0, 0, 0, 255])),
                                border: None,
                                picture: None,
                                backdrop: 0.0,
                            },
                        );
                    }
                }
            }
            if let Some(Some(texture)) = video {
                let radius = node
                    .props
                    .get("radius")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0) as f32;
                let (dest, uv) = match prop(node, "source").as_ref() {
                    "player" => (rect, fluxa_scene::Rect::new(0.0, 0.0, 1.0, 1.0)),
                    "expanded" => {
                        let target = expanded_target(input_state.context, rect);
                        let uv = crate::render::paint::cover_uv([1920, 1080], target);
                        (
                            target,
                            fluxa_scene::Rect::new(uv.min.x, uv.min.y, uv.width(), uv.height()),
                        )
                    }
                    _ => {
                        let focus = node
                            .props
                            .get("focus")
                            .and_then(Value::as_f64)
                            .map_or(0.5, |value| value.clamp(0.0, 1.0) as f32);
                        let uv = crate::render::paint::cover_uv_focus([1920, 1080], rect, [0.5, focus]);
                        (
                            rect,
                            fluxa_scene::Rect::new(uv.min.x, uv.min.y, uv.width(), uv.height()),
                        )
                    }
                };
                if prop(node, "source") != "player"
                    && prop(node, "source") != "expanded"
                    && expanded_trailer(input_state.context).is_none()
                {
                    let part = |point: Pos2| {
                        Pos2::new(point.x / viewport.width.max(1.0), point.y / viewport.height.max(1.0))
                    };
                    input_state.context.data_mut(|data| {
                        data.insert_temp(
                            Id::new("skin-video-origin"),
                            Rect::from_min_max(part(rect.min), part(rect.max)),
                        );
                    });
                }
                if prop(node, "source") == "expanded" {
                    push(
                        5,
                        Primitive::Quad {
                            rect: scene_rect(rect),
                            radii: [0.0; 4],
                            fill: Fill::Solid(Rgba([0, 0, 0, 255])),
                            border: None,
                            picture: None,
                            backdrop: 0.0,
                        },
                    );
                }
                push(
                    6,
                    if texture == crate::DOM_TRAILER {
                        Primitive::Hole {
                            rect: scene_rect(dest),
                            radius,
                            plane: Shared::new(Plane::video()),
                        }
                    } else {
                        Primitive::Quad {
                        rect: scene_rect(dest),
                        radii: [radius; 4],
                        fill: Fill::Solid(Rgba([255, 255, 255, 255])),
                        border: None,
                        picture: Some(Picture {
                            texture: texture_key(texture),
                            uv,
                        }),
                        backdrop: 0.0,
                    }
                    },
                );
            }
            if let Some(marks) = seek {
                let ink = rgba(crate::geometry::metrics::theme().text_primary);
                let halo = crate::vars::px("seek-dot-halo");
                if let Some(x) = marks.dot {
                    let radius = rect.height() * crate::vars::px("seek-dot-ratio");
                    let at = rect.center().y;
                    push(
                        20,
                        Primitive::Quad {
                            rect: fluxa_scene::Rect::new(
                                x - radius - halo,
                                at - radius - halo,
                                (radius + halo) * 2.0,
                                (radius + halo) * 2.0,
                            ),
                            radii: [radius + halo; 4],
                            fill: Fill::Solid(Rgba([0, 0, 0, 90])),
                            border: None,
                            picture: None,
                            backdrop: 0.0,
                        },
                    );
                    push(
                        21,
                        Primitive::Quad {
                            rect: fluxa_scene::Rect::new(
                                x - radius,
                                at - radius,
                                radius * 2.0,
                                radius * 2.0,
                            ),
                            radii: [radius; 4],
                            fill: Fill::Solid(ink),
                            border: None,
                            picture: None,
                            backdrop: 0.0,
                        },
                    );
                }
                if let Some((x, time)) = marks.hover {
                    let label = crate::format_time(time);
                    let shaped = shaper.lock().unwrap().shape(
                        &label,
                        TextStyle {
                            size: crate::vars::px("text-sm"),
                            weight: 500.0,
                            line_height: 1.2,
                            align: Align::Start,
                            lines: 1,
                        },
                        None,
                    );
                    let pad = crate::vars::px("seek-tip-pad");
                    let width = shaped.width + pad * 2.0;
                    let height = shaped.height + pad;
                    let left = (x - width * 0.5)
                        .clamp(rect.left(), (rect.right() - width).max(rect.left()));
                    let top = rect.top() - crate::vars::px("seek-tip-gap") - height;
                    push(
                        22,
                        Primitive::Quad {
                            rect: fluxa_scene::Rect::new(left, top, width, height),
                            radii: [crate::vars::px("player-thumb-radius"); 4],
                            fill: Fill::Solid(Rgba([
                                0,
                                0,
                                0,
                                crate::vars::byte("player-thumb-backdrop"),
                            ])),
                            border: None,
                            picture: None,
                            backdrop: 0.0,
                        },
                    );
                    push(
                        23,
                        Primitive::Text {
                            origin: [left + pad, top + pad * 0.5],
                            shaped,
                            color: ink,
                        },
                    );
                }
            }
            parts.append(&mut dressed);
            parts.extend(cast_shadow);
            submit(id, Some(parts));
            layer += 1;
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
                        layer: layer + 1,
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
        }
        if let Ok(mut slot) = FIELD_KINDS.lock() {
            *slot = fields;
        }
        if self.animating || self.relayout.get() {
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
