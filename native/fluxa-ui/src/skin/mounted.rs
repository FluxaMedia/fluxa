use super::glide::Glide;
use super::layout::{IdMap, Placed, Solver, Spec};
use super::window::{self, Axis, Scroller, Track};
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
    chain: Vec<Shared<Link>>,
    children: Vec<Widget>,
    target: Anim,
    tween: Option<Tween>,
    natural: Cell<f32>,
    painted: RefCell<Option<Painted>>,
    order: Cell<i32>,
    spec: RefCell<Option<([u32; 6], Option<Spec>)>>,
    page: Cell<usize>,
    context: u64,
    tracks: Vec<String>,
    strips: usize,
    list: Option<Box<str>>,
    role: u16,
    look: Cell<Option<(u64, Style)>>,
    room: f32,
    reveals: bool,
}

const AHEAD: usize = 2;

const FIXED: u16 = 1;
const RAIL: u16 = 2;
const PANE: u16 = 4;
const CHOSEN: u16 = 8;
const MODAL: u16 = 16;
const SEEKS: u16 = 32;
const FLOATS: u16 = 64;
const ROW: u16 = 128;
const COLUMN: u16 = 256;
const LOGO: u16 = 512;
const STRIPPED: u16 = 1024;
const HOVERS: u16 = 2048;
const SURFACE: u16 = 4096;
const SPLIT: u16 = 8192;
const TINTED: u16 = 16384;
const DISABLED: u16 = 32768;

fn role(skin: &Resolved) -> u16 {
    let group = prop(skin, "group");
    let scrolls = skin.kind == "scroll";
    let column = scrolls && prop(skin, "axis") == "y";
    u16::from(skin.kind == "fixed") * FIXED
        | u16::from(group == "sidebar") * RAIL
        | u16::from(group == "pane") * PANE
        | u16::from(skin.props.get("selected").is_some_and(truthy)) * CHOSEN
        | u16::from(skin.props.get("modal").is_some_and(truthy)) * MODAL
        | u16::from(prop(skin, "drag") == "seek") * SEEKS
        | u16::from(prop(skin, "float") == "true") * FLOATS
        | u16::from(scrolls && !column) * ROW
        | u16::from(column) * COLUMN
        | u16::from(skin.kind == "icon" && skin.props.contains_key("logo")) * LOGO
        | u16::from(skin.props.contains_key("strips")) * STRIPPED
        | u16::from(skin.props.contains_key("hover")) * HOVERS
        | u16::from(skin.props.get("surface").is_some_and(truthy)) * SURFACE
        | u16::from(skin.props.contains_key("start") || skin.props.contains_key("span")) * SPLIT
        | u16::from(skin.props.contains_key("tint")) * TINTED
        | u16::from(skin.props.get("disabled").is_some_and(truthy)) * DISABLED
}

type PaintKey = (
    bool,
    u64,
    u32,
    Style,
    u8,
    Option<(u8, u64)>,
    u32,
    u64,
    (u64, Option<Color32>, u64),
);

const PAGE_GROUP: usize = 1;

fn glide_seconds() -> f64 {
    if crate::theme::motion::reduced() {
        0.0
    } else {
        f64::from(crate::vars::px("scroll-glide"))
    }
}

fn unbounded() -> Rect {
    Rect::from_min_max(Pos2::new(-1.0e5, -1.0e5), Pos2::new(1.0e5, 1.0e5))
}

struct Group {
    index: usize,
    paged: bool,
}

struct Painted {
    key: PaintKey,
    order: i32,
    rect: Rect,
    clip: Rect,
    rounded: Option<Shared<[Rounded]>>,
    parts: Vec<(u32, Node)>,
    frame: u64,
}

impl Painted {
    fn relayered(&mut self, order: i32) {
        for (_, node) in &mut self.parts {
            node.layer += order - self.order;
        }
        self.order = order;
    }

    fn moved(&self, rect: Rect, clip: Rect, rounded: Option<&Shared<[Rounded]>>) -> Option<Vec<(u32, Node)>> {
        let grown = rect.size() - self.rect.size();
        if grown.x.abs() > 0.01 || grown.y.abs() > 0.01 {
            return None;
        }
        let by = rect.min - self.rect.min;
        let was_clip = scene_rect(self.clip);
        let was_inside = scene_rect(self.clip.intersect(self.rect));
        let own = |shape: &Rounded| {
            shape.rect == scene_rect(self.rect)
        };
        self.parts
            .iter()
            .map(|(slot, node)| {
                let clip = if node.clip == was_clip {
                    scene_rect(clip)
                } else if node.clip == was_inside {
                    scene_rect(clip.intersect(rect))
                } else {
                    return None;
                };
                let rounded = match node.rounded.as_deref() {
                    shapes if shapes == self.rounded.as_deref() => rounded.cloned(),
                    Some([outer @ .., last])
                        if own(last) && outer == self.rounded.as_deref().unwrap_or_default() =>
                    {
                        let mut shapes = rounded.map_or_else(Vec::new, |shapes| shapes.to_vec());
                        shapes.push(Rounded {
                            rect: scene_rect(rect),
                            radii: last.radii,
                        });
                        Some(Shared::from(shapes))
                    }
                    _ => return None,
                };
                Some((
                    *slot,
                    Node {
                        layer: node.layer,
                        clip,
                        rounded,
                        primitive: translated(&node.primitive, by),
                    },
                ))
            })
            .collect()
    }
}

fn translated(primitive: &Primitive, by: Vec2) -> Primitive {
    let mut moved = primitive.clone();
    match &mut moved {
        Primitive::Quad { rect, .. } | Primitive::Shadow { rect, .. } | Primitive::Hole { rect, .. } => {
            rect.x += by.x;
            rect.y += by.y;
        }
        Primitive::Text { origin, .. } => {
            origin[0] += by.x;
            origin[1] += by.y;
        }
        Primitive::Turned { pivot, inner, .. } => {
            pivot[0] += by.x;
            pivot[1] += by.y;
            **inner = translated(inner, by);
        }
    }
    moved
}

#[derive(Clone, Copy, PartialEq)]
struct Anim {
    opacity: f32,
    width: Option<f32>,
    height: Option<f32>,
    height_vh: Option<f32>,
    max_width: Option<f32>,
}

impl Anim {
    fn of(style: &Style) -> Self {
        Self {
            opacity: style.opacity,
            width: style.width,
            height: style.height,
            height_vh: style.height_vh,
            max_width: style.max_width,
        }
    }

    fn mix(self, to: Self, t: f32) -> Self {
        let blend = |a: f32, b: f32| a + (b - a) * t;
        Self {
            opacity: blend(self.opacity, to.opacity),
            width: self.width.zip(to.width).map(|(a, b)| blend(a, b)).or(to.width),
            height: self.height.zip(to.height).map(|(a, b)| blend(a, b)).or(to.height),
            height_vh: self
                .height_vh
                .zip(to.height_vh)
                .map(|(a, b)| blend(a, b))
                .or(to.height_vh),
            max_width: self
                .max_width
                .zip(to.max_width)
                .map(|(a, b)| blend(a, b))
                .or(to.max_width),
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
    behind: bool,
    gliding: Cell<bool>,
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
    ids: HashMap<String, usize>,
    tracks: HashMap<String, Track>,
    members: IdMap<(String, usize)>,
    pins: RefCell<Vec<(String, usize)>>,
    revealed: Vec<(String, usize)>,
    row_offsets: Vec<f32>,
    float: Cell<Option<usize>>,
    invalid: RefCell<Vec<usize>>,
    frame: Cell<u64>,
    scrolled: HashMap<String, Vec2>,
    glides: RefCell<HashMap<String, Glide>>,
    groups: RefCell<HashMap<String, Group>>,
    pub layered: bool,
    states: std::cell::RefCell<IdMap<(Rect, u8)>>,
    focused_styles: std::cell::RefCell<IdMap<Style>>,
    hover: RefCell<Hovers>,
    float_solver: SolverSlot,
    rail_open: Cell<bool>,
    rail_surface: Cell<Option<Rect>>,
    pagers: RefCell<HashMap<usize, web_time::Instant>>,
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
    widget.painted.take();
    for child in &widget.children {
        forget(child);
    }
}

#[derive(Default)]
struct Catalog {
    logos: Vec<String>,
    rows: Vec<(usize, Vec<usize>)>,
    panes: Vec<Vec<usize>>,
}

impl Catalog {
    fn of(roots: &[Widget]) -> Self {
        fn walk(nodes: &[Widget], path: &mut Vec<usize>, ordinal: &mut usize, into: &mut Catalog) {
            for (index, widget) in nodes.iter().enumerate() {
                path.push(index);
                if widget.role & LOGO != 0 {
                    let name = prop(&widget.skin, "logo");
                    if !name.is_empty()
                        && name != "wordmark"
                        && !into.logos.iter().any(|known| known == name.as_ref())
                    {
                        into.logos.push(name.into_owned());
                    }
                }
                if widget.role & STRIPPED != 0 {
                    *ordinal += number(&widget.skin, "strips").unwrap_or(0.0) as usize;
                }
                if widget.role & ROW != 0 {
                    into.rows.push((*ordinal, path.clone()));
                    *ordinal += 1;
                } else if widget.role & COLUMN != 0 {
                    into.panes.push(path.clone());
                }
                walk(&widget.children, path, ordinal, into);
                path.pop();
            }
        }
        let mut catalog = Self::default();
        walk(roots, &mut Vec::new(), &mut 0, &mut catalog);
        catalog
    }
}

const FIXED_INSET: f32 = 12.0;
const DRESSING_SLOT: u32 = 1 << 16;
const RING_GAP: f32 = 3.0;
const PLAIN_FOCUS_SCALE: f32 = 1.25;
const SHADOW_SLOT: u32 = 63;
pub(crate) const ID_STRIDE: usize = 1 << 20;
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

    fn is_none(self) -> bool {
        self.scale == 1.0 && self.shift == Vec2::ZERO
    }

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

struct View<'a> {
    scrolled: &'a HashMap<String, Vec2>,
    fresh: HashMap<String, Vec2>,
    placed: &'a Placed,
    size: Vec2,
    scroll_y: f32,
    margin: usize,
}

impl View<'_> {
    fn offset(&self, track: &Track) -> f32 {
        match &track.scroller {
            Some(Scroller::Strip(key)) => self.at(key).x,
            Some(Scroller::Pane(key)) => self.at(key).y,
            _ => self.scroll_y,
        }
    }

    fn at(&self, key: &str) -> Vec2 {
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

    fn covers(&self, track: &Track, pins: &[usize]) -> bool {
        let offset = self.offset(track);
        let extent = self.extent(track);
        let need = track.demand(offset, extent, track.overscan(extent) * 0.5, self.margin, pins);
        track.holds(&need)
    }
}

fn pinned(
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

struct Pass<'a> {
    next_id: &'a mut usize,
    ids: &'a mut HashMap<String, usize>,
    tracks: &'a mut HashMap<String, Track>,
    members: &'a mut IdMap<(String, usize)>,
    pins: &'a [(String, usize)],
    revealed: &'a [(String, usize)],
    view: View<'a>,
    row_offsets: &'a [f32],
    float: Option<usize>,
    stale: &'a [usize],
    restyle: bool,
    ordinal: usize,
    scroller: (Scroller, Option<usize>),
    item: Option<(String, usize)>,
    seen: Vec<String>,
    tweening: bool,
    changed: bool,
}

#[derive(Clone, Copy)]
struct Mark {
    index: usize,
    len: usize,
    item: Option<(usize, usize)>,
}

struct Listed {
    key: String,
    source: String,
    items: Vec<Vec<usize>>,
}

fn proportional(skin: &Resolved, style: &Style) -> bool {
    !skin.fill
        && !style.fill_space
        && skin.width.or(style.width).is_none()
        && style.width_pct.is_some()
        && skin.height.or(style.height).or(style.height_pct).or(style.height_vh).is_none()
        && style.height_calc == 0
        && style.aspect.is_some_and(|ratio| ratio > 0.0)
}

fn grid_cells(skin: &Resolved, style: &Style, view: Vec2, room: f32) -> (f32, f32, f32, f32) {
    let own = skin
        .width
        .or(style.width_vw.map(|share| share * view.x));
    let margin = if own.is_some() || prop(skin, "gutter") == "none" {
        0.0
    } else {
        crate::vars::px("gutter")
    };
    let room = if room > 0.0 { room } else { view.x };
    let inner = own.unwrap_or(room - margin * 2.0);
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
    fn expand(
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
            let mut track = self.tracks.remove(&key).unwrap_or_default();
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
            let spans = if self.view.margin == AHEAD {
                ahead
            } else {
                track.keeping(track.demand(offset, extent, over, 1, &pins), &ahead)
            };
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
                for (at, item) in super::lazy::realize_items(handle, range.clone()).into_iter().enumerate() {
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
            });
            self.tracks.insert(key, track);
            base += count;
        }
        (nodes, marks, listed)
    }

    fn covered(&self, key: &str) -> bool {
        self.tracks.get(key).is_some_and(|track| {
            self.view
                .covers(track, &pinned(self.pins, self.revealed, key, track))
        })
    }

    fn id(&mut self, key: &str) -> usize {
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

fn holds(widget: &Widget, id: usize) -> bool {
    widget.id == id || widget.children.iter().any(|child| holds(child, id))
}

fn in_paint_order<'a>(widgets: &'a [Widget], into: &mut Vec<&'a Widget>, fixed: &mut Vec<&'a Widget>, floats: &mut Vec<&'a Widget>) {
    for widget in widgets {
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
    for child in &widget.children {
        subtree(child, into);
    }
}

impl Widget {
    fn reconcile(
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
            let list: Option<Box<str>> = super::lazy::tag(skin).map(Box::from);
            if let Some(old) = old.as_mut()
                && old.list != list
            {
                old.children.clear();
            }
            let context = crate::util::fast::hash((signature, index, index + 1 == len));
            let natural = old.as_ref().map_or(0.0, |old| old.natural.get());
            let carried = old
                .as_ref()
                .map(|old| (old.target, old.tween.as_ref().map(|t| (t.from, t.start, t.secs)), Anim::of(&old.style)));
            let unchanged = old.as_ref().is_some_and(|old| {
                !pass.restyle
                    && old.context == context
                    && old.skin == *skin
                    && !pass.stale.iter().any(|&id| holds(old, id))
                    && (old.tracks.is_empty()
                        || super::lazy::reusable(&old.skin)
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
            let (children, painted, order, page) = old
                .map(|old| {
                    let same_paint = old.skin.kind == skin.kind
                        && old.skin.props == skin.props
                        && old.skin.text == skin.text
                        && old.skin.class == skin.class;
                    let painted = if same_paint { old.painted } else { Default::default() };
                    (old.children, painted, old.order, old.page)
                })
                .unwrap_or_default();
            let chain = links.clone();
            let (parts, reveals, style) = styled.unwrap_or_else(|| {
                let parts = class_parts(skin, Some((index, len)));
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
                    frame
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
            let children = if style.hidden || float {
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
                Self::reconcile(children, &skin.children, &[], pass, ancestors, links, inner)
            };
            pass.scroller = scroller;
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
                style.height_vh = shown.height_vh;
                style.max_width = shown.max_width;
            }
            pass.tweening |= tween.is_some();
            pass.changed |= pass.restyle || was_laid.is_none_or(|(same, was)| !same || was != style);
            let spec = kept.filter(|_| !pass.changed);
            pass.changed |= changed_before;
            let room = pass.view.placed.get(&id).map_or(0.0, |rect| rect.width());
            built.push(Self {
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
                children,
                painted,
                order,
                page,
                context,
                tracks: pass.seen[tracks_before..].to_vec(),
                strips: pass.ordinal - ordinal_before,
                list,
                role: role(skin),
                look: Cell::new(None),
                reveals,
            });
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
            built.extend(widgets);
            start = end;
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
        let frame = [view.x, view.y, safe.top, safe.right, safe.bottom, safe.left].map(f32::to_bits);
        if let Some((kept, spec)) = self.spec.borrow().as_ref()
            && *kept == frame
        {
            return spec.clone();
        }
        let spec = self.lay(view, shaper, scale, wordmark_aspect, safe, None);
        *self.spec.borrow_mut() = Some((frame, spec.clone()));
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
                && !self.reveals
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
            "row" | "column" | "page" => {
                let row = style.direction.map_or(skin.kind == "row", |direction| {
                    direction == crate::theme::stylesheet::Direction::Row
                });
                if row {
                    Spec::row(children)
                } else {
                    Spec::column(children)
                }
            }
            "grid" => {
                let (cell, gap, ..) = grid_cells(skin, style, view, self.room);
                Spec::row(self.children.iter().filter_map(|child| {
                    let spec = child.layout(view, shaper, scale, wordmark_aspect, safe)?;
                    Some(if child.skin.props.contains_key("spacer") {
                        spec.width_pct(1.0)
                    } else {
                        spec.width(cell)
                    })
                }))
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
            "image" if proportional(skin, style) => {
                let ratio = style.aspect.unwrap_or(1.0);
                Spec::measured(u64::from(ratio.to_bits()), move |width| {
                    let width = width.filter(|width| width.is_finite()).unwrap_or(size.x);
                    Vec2::new(width, width / ratio)
                })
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
            if let Some(ratio) = style.aspect.filter(|_| skin.height.or(style.height).is_none()) {
                layout = layout.aspect(ratio);
            }
        } else if let Some(width) = style.width_pct.filter(|width| spread == 0.0 || *width < 1.0) {
            layout = layout.width_pct(width);
            if let Some(ratio) = style.aspect.filter(|_| skin.height.or(style.height).is_none()) {
                layout = layout.aspect(ratio);
            }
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
            "grid" => grid_cells(skin, style, view, self.room).2,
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
                grid_cells(skin, style, view, self.room).1
            } else {
                skin.gap.unwrap_or(style.gap)
            });
        if matches!(skin.kind.as_str(), "page" | "grid") && skin.width.or(style.width).is_none() {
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

fn step(widgets: &mut [Widget]) -> (bool, bool) {
    let mut active = false;
    let mut moved = false;
    for widget in widgets {
        let (running, mut changed) = step(&mut widget.children);
        active |= running;
        if let Some(tween) = widget.tween.as_ref() {
            let t = (tween.start.elapsed().as_secs_f32() / tween.secs).clamp(0.0, 1.0);
            let shown = tween.from.mix(widget.target, t * t * (3.0 - 2.0 * t));
            changed |= t >= 1.0
                || shown.width != widget.style.width
                || shown.height != widget.style.height
                || shown.height_vh != widget.style.height_vh
                || shown.max_width != widget.style.max_width;
            widget.style.opacity = shown.opacity;
            widget.style.width = shown.width;
            widget.style.height = shown.height;
            widget.style.height_vh = shown.height_vh;
            widget.style.max_width = shown.max_width;
            if t >= 1.0 {
                widget.tween = None;
            } else {
                active = true;
            }
        }
        if changed {
            widget.spec.take();
        }
        moved |= changed;
    }
    (active, moved)
}

fn pending_above<'a>(mut siblings: &'a [Widget], path: &[&'a Widget], view: f32) -> f32 {
    let mut pending = 0.0;
    for step in path {
        pending += siblings
            .iter()
            .take_while(|widget| widget.id != step.id)
            .filter(|widget| widget.tween.is_some() && widget.skin.kind != "fixed")
            .map(|widget| {
                let grown = |now: Option<f32>, rest: Option<f32>| now.zip(rest).map_or(0.0, |(now, rest)| now - rest);
                grown(widget.style.height, widget.target.height)
                    + grown(widget.style.height_vh, widget.target.height_vh) * view
            })
            .sum::<f32>();
        siblings = &step.children;
    }
    pending
}

fn misfit_grids(widgets: &[Widget], placed: &Placed, into: &mut Vec<usize>) {
    for widget in widgets {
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

impl MountedSkin {
    fn view(&self, viewport: Viewport) -> View<'_> {
        View {
            scrolled: &self.scrolled,
            fresh: HashMap::new(),
            placed: &self.placed,
            size: Vec2::new(viewport.width, viewport.height),
            scroll_y: viewport.scroll_y,
            margin: 1,
        }
    }

    fn settled(&self, viewport: Viewport) -> bool {
        let view = self.view(viewport);
        let pins = self.pins.borrow();
        self.roots.iter().flat_map(|root| &root.tracks).all(|key| {
            self.tracks.get(key).is_some_and(|track| {
                view.covers(track, &pinned(&pins, &self.revealed, key, track))
            })
        })
    }

    pub fn moving(&self) -> bool {
        self.animating || self.gliding.get()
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
            && let Some(asked) = super::reveal::take()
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
        if !source_changed
            && !prepare
            && !reshaped
            && !restyle
            && invalid.is_empty()
            && self.settled(viewport)
        {
            self.viewport = Some(viewport);
            return false;
        }
        if restyle {
            self.tracks.clear();
        }
        let mut moved = reshaped || !invalid.is_empty() || restyle;
        let mut unsolved = moved;
        let mut rebuilt = false;
        for _ in 0..SETTLE_PASSES {
            let rebuild = prepare || source_changed || restyle || !invalid.is_empty() || !self.settled(viewport);
            let seen = if rebuild {
                rebuilt = true;
                let pins = self.pins.borrow().clone();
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
                    restyle,
                    ordinal: 0,
                    scroller: (Scroller::Screen, None),
                    item: None,
                    seen: Vec::new(),
                    tweening: false,
                    changed: false,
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
                let seen = std::mem::take(&mut pass.seen);
                self.animating |= pass.tweening;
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
            if !unsolved && self.settled(viewport) {
                break;
            }
        }
        self.behind = rebuilt && !prepare;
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
        for widget in fixed.into_iter().chain(floats) {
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

    fn solve(&mut self, viewport: Viewport, shaper: &SharedShaper, scale: f32, wordmark_aspect: f32) {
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

fn ready_logo(
    context: &crate::gfx::Context,
    node: &Resolved,
    target: [u32; 2],
    assets: &mut impl HomeAssets,
) {
    let lane = Id::new("title-logo-target");
    if node.class.as_deref().is_some_and(|class| class.split_whitespace().any(|name| name == "title-logo")) {
        context.data_mut(|data| data.insert_temp(lane, target));
        return;
    }
    let card = prop(node, "overlayCard");
    if card.is_empty() {
        return;
    }
    let Some(target) = context.data(|data| data.get_temp::<[u32; 2]>(lane)) else {
        return;
    };
    let Some(card) = crate::widgets::card_registry::card(&card) else {
        return;
    };
    crate::widgets::card_logos::want(&card);
    if let Some(url) = crate::widgets::card_logos::logo_of(&card) {
        assets.prefetch_for(Some(&url), target, ArtworkPriority::Prefetch);
    }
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
    duration: f64,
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
    Some(SeekMarks { hover, dot, duration })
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
                    hero: node.props.get("subtitles").is_some_and(truthy),
                    kind: prop(node, "type").to_string(),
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
        style.vars.hash(&mut hasher);
        let key = hasher.finish();
        memo.insert(link.id, key);
        key
    }

    fn panes<'a>(&'a self) -> Vec<&'a Widget> {
        self.catalog
            .panes
            .iter()
            .filter_map(|path| self.widget_at(path))
            .collect()
    }

    fn rows<'a>(&'a self) -> Vec<(usize, &'a Widget)> {
        self.catalog
            .rows
            .iter()
            .filter_map(|(ordinal, path)| Some((*ordinal, self.widget_at(path)?)))
            .collect()
    }

    fn widget_at(&self, path: &[usize]) -> Option<&Widget> {
        let mut level = &self.roots;
        let mut found = None;
        for &index in path {
            let widget = level.get(index)?;
            level = &widget.children;
            found = Some(widget);
        }
        found
    }

    fn glide(&self, key: &str, to: f32, now: f64, seconds: f64) -> f32 {
        let mut glides = self.glides.borrow_mut();
        if let Some(glide) = glides.get_mut(key) {
            return glide.follow(to, now, seconds);
        }
        glides.insert(key.to_string(), Glide::at(to));
        to
    }

    pub fn stop_glides(&mut self) {
        self.glides.get_mut().clear();
        self.groups.get_mut().clear();
    }

    fn apply_row_offsets(&mut self) {
        let offsets: Vec<(String, f32)> = self
            .rows()
            .into_iter()
            .filter_map(|(ordinal, widget)| {
                Some((widget.skin.key.clone(), *self.row_offsets.get(ordinal)?))
            })
            .collect();
        for (key, offset) in offsets {
            self.scrolled.insert(key, Vec2::new(offset, 0.0));
        }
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
        self.row_offsets.clear();
        self.row_offsets.extend_from_slice(offsets);
        let rows: Vec<(String, f32)> = self
            .rows()
            .into_iter()
            .map(|(ordinal, widget)| {
                (widget.skin.key.clone(), offsets.get(ordinal).copied().unwrap_or(0.0))
            })
            .collect();
        for (key, offset) in rows {
            self.scrolled.insert(key, Vec2::new(offset, 0.0));
        }
    }

    pub fn reveal(&mut self, node: u64) {
        for step in self.reveal_chain(node) {
            let horizontal = step.axis == crate::ScrollAxis::Horizontal;
            let Some(key) = self.scroll_key(step.id) else {
                continue;
            };
            let shift = self.scrolled.get(&key).copied().unwrap_or(Vec2::ZERO);
            let offset = if horizontal { shift.x } else { shift.y };
            let next = step.offset(offset, step.view, 0.0);
            if next != offset {
                let shift = if horizontal {
                    Vec2::new(next, 0.0)
                } else {
                    Vec2::new(0.0, next)
                };
                self.scrolled.insert(key, shift);
            }
        }
    }

    pub fn reveal_chain(&self, node: u64) -> Vec<crate::Reveal> {
        fn find<'a>(widgets: &'a [Widget], id: usize, path: &mut Vec<&'a Widget>) -> bool {
            widgets.iter().any(|widget| {
                path.push(widget);
                if widget.id == id || find(&widget.children, id, path) {
                    return true;
                }
                path.pop();
                false
            })
        }
        let mut path = Vec::new();
        let (Some(viewport), Some(id)) = (self.viewport, node.checked_sub(NODE_SKIN_BASE)) else {
            return Vec::new();
        };
        if !find(&self.roots, id as usize, &mut path) {
            return Vec::new();
        }
        let Some((target, ancestors)) = path.split_last() else {
            return Vec::new();
        };
        let Some(&focused) = self.placed.get(&target.id) else {
            return Vec::new();
        };
        let target = path
            .windows(2)
            .rev()
            .find(|pair| {
                let holder = &pair[0].skin;
                holder.kind == "grid" || holder.kind == "scroll" && prop(holder, "axis") != "y"
            })
            .and_then(|pair| self.placed.get(&pair[1].id))
            .map_or(focused, |card| {
                Rect::from_min_max(
                    Pos2::new(focused.left().min(card.left()), focused.top().min(card.top())),
                    Pos2::new(focused.right().max(card.right()), focused.bottom().max(card.bottom())),
                )
            });
        let pending = pending_above(&self.roots, &path, viewport.height);
        let target = Rect::from_min_max(
            Pos2::new(target.left(), target.top() - pending),
            Pos2::new(target.right(), target.bottom() - pending),
        );
        let regions = self.scroll_regions();
        let mut steps: Vec<crate::Reveal> = ancestors
            .iter()
            .rev()
            .filter(|widget| widget.skin.kind == "scroll")
            .filter_map(|widget| {
                let id = if prop(&widget.skin, "axis") == "y" {
                    let index = self.panes().iter().position(|pane| pane.id == widget.id)?;
                    crate::ScrollId::Pane(index)
                } else {
                    let (ordinal, _) = self.rows().into_iter().find(|(_, row)| row.id == widget.id)?;
                    crate::ScrollId::Row(ordinal)
                };
                let region = regions.iter().find(|region| region.id == id)?;
                Some(crate::Reveal {
                    lead: (viewport.is_tv() && matches!(id, crate::ScrollId::Row(_)))
                        .then_some(region.lead),
                    id,
                    axis: region.axis,
                    view: *self.placed.get(&widget.id)?,
                    target,
                    max: region.max,
                })
            })
            .collect();
        if ancestors.iter().all(|widget| widget.skin.kind != "fixed") {
            steps.push(crate::Reveal {
                lead: None,
                id: crate::ScrollId::Screen,
                axis: crate::ScrollAxis::Vertical,
                view: Rect::from_min_size(Pos2::ZERO, Vec2::new(viewport.width, viewport.height)),
                target,
                max: (self.content_height() - viewport.height).max(0.0),
            });
        }
        steps
    }

    fn scroll_key(&self, id: crate::ScrollId) -> Option<String> {
        let widget = match id {
            crate::ScrollId::Pane(index) => self.panes().get(index).copied(),
            crate::ScrollId::Row(ordinal) => self
                .rows()
                .into_iter()
                .find(|(known, _)| *known == ordinal)
                .map(|(_, widget)| widget),
            _ => None,
        }?;
        Some(widget.skin.key.clone())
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
            lead: 0.0,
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
                lead: 0.0,
            });
        }
        for (ordinal, widget) in self.rows() {
            let Some(&laid) = self.placed.get(&widget.id) else {
                continue;
            };
            let content = widget
                .children
                .iter()
                .filter_map(|child| self.placed.get(&child.id))
                .map(|rect| rect.right())
                .fold(laid.left(), f32::max);
            let start = widget
                .children
                .iter()
                .filter_map(|child| self.placed.get(&child.id))
                .map(|rect| rect.left())
                .fold(content, f32::min);
            let item = widget
                .children
                .iter()
                .filter(|child| !child.skin.props.contains_key("spacer"))
                .find_map(|child| self.placed.get(&child.id))
                .map_or(0.0, Rect::width);
            regions.push(crate::ScrollRegion {
                id: crate::ScrollId::Row(ordinal),
                axis: crate::ScrollAxis::Horizontal,
                rect: laid.translate(page),
                max: if viewport.is_tv() {
                    (content - start - item).max(0.0)
                } else {
                    (content - laid.right()).max(0.0)
                },
                lead: start - laid.left(),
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

    fn group(&self, key: &str, paged: bool) -> Option<usize> {
        let mut groups = self.groups.borrow_mut();
        if let Some(group) = groups.get_mut(key) {
            group.paged = paged;
            return Some(group.index);
        }
        let index = PAGE_GROUP + 1 + groups.len();
        (index < fluxa_scene::MAX_GROUPS).then(|| {
            groups.insert(key.to_string(), Group { index, paged });
            index
        })
    }

    fn pending(&self, key: &str) -> f32 {
        self.glides.borrow().get(key).map_or(0.0, Glide::pending)
    }

    pub fn motion(&self) -> Option<crate::skin::Motion> {
        if !self.layered || !self.gliding.get() {
            return None;
        }
        let seconds = glide_seconds();
        let glides = self.glides.borrow();
        let track = |key: &str| glides.get(key).map_or_else(Default::default, |glide| glide.track(seconds));
        let page = track("");
        let mut groups = vec![(PAGE_GROUP, [Default::default(), page])];
        groups.extend(self.groups.borrow().iter().map(|(key, group)| {
            let down = if group.paged { page } else { Default::default() };
            (group.index, [track(key), down])
        }));
        Some(crate::skin::Motion { groups })
    }

    fn shown(&self, key: &str) -> f32 {
        self.glides.borrow().get(key).map_or(0.0, Glide::shown)
    }

    pub fn offsets(&self) -> Vec<(usize, [f32; 2])> {
        let page = -self.shown("");
        let mut offsets = vec![(PAGE_GROUP, [0.0, page])];
        offsets.extend(self.groups.borrow().iter().map(|(key, group)| {
            let down = if group.paged { page } else { 0.0 };
            (group.index, [-self.shown(key), down])
        }));
        offsets
    }

    pub fn paint(
        &self,
        shaper: &SharedShaper,
        scale: f32,
        focus: Option<u64>,
        wordmark: Option<TextureKey>,
        assets: &mut impl HomeAssets,
        input_state: PaintInput<'_>,
        mut submit: impl FnMut(u64, usize, Option<Vec<(u32, Node)>>),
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
        let drawn = self.frame.get() + 1;
        self.frame.set(drawn);
        let now = input_state.context.input(|input| input.time());
        let glide_seconds = glide_seconds();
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
        let layered = self.layered;
        let page = Vec2::new(0.0, -if layered { viewport.scroll_y } else { scroll_y });
        let mut stack: Vec<(&Widget, Vec2, Rect, Option<usize>, usize)> = self
            .roots
            .iter()
            .rev()
            .map(|root| {
                if layered && root.skin.kind != "fixed" && root.role & FIXED == 0 {
                    (root, page, unbounded(), None, PAGE_GROUP)
                } else {
                    (root, page, clip, None, 0)
                }
            })
            .collect();
        let mut deferred: Vec<(&Widget, Vec2, Rect, Option<usize>, usize)> = Vec::new();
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
        let mut bases = [Vec2::ZERO; fluxa_scene::MAX_GROUPS];
        if layered {
            bases[PAGE_GROUP] = page;
        }
        let mut rail_surface: Option<Rect> = None;
        let mut beneath: Vec<usize> = Vec::new();
        let mut railed: IdMap<()> = IdMap::default();
        let mut scopes: IdMap<u64> = IdMap::default();
        let metrics = crate::geometry::metrics::active_key();
        let mut paned: IdMap<()> = IdMap::default();
        loop {
            let Some((widget, offset, inherited, parent, group)) = stack.pop() else {
                if overlay || deferred.is_empty() {
                    if !floating && let Some((root, at, _)) = &floats {
                        floating = true;
                        stack.push((*root, *at, clip, None, 0));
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
                deferred.push((widget, Vec2::ZERO, clip, parent, 0));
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
            if !outer.is_none() {
                zooms.insert(widget.id, outer);
            }
            let rect = outer.rect(resting_rect);
            let mut child_offset = offset;
            let mut child_clip = inherited;
            let lag = match parent.and_then(|owner| drifts.get(&owner)) {
                Some(&lag) => lag,
                None if widget.skin.kind == "fixed" => Vec2::ZERO,
                None => Vec2::new(0.0, if layered { 0.0 } else { screen_pending }),
            };
            let mut child_lag = lag;
            let mut child_group = group;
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
                    let own = (layered && inherited == unbounded())
                        .then(|| self.group(&widget.skin.key, group == PAGE_GROUP))
                        .flatten();
                    match own {
                        Some(own) => {
                            child_group = own;
                            bases[own] = bases[group] - Vec2::new(shift.x, 0.0);
                        }
                        None => {
                            child_lag.x += pending;
                            shift.x = shown;
                        }
                    }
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
                            let past = (slot - placed.left() + shift.x) / placed.width().max(1.0);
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
            for child in widget.children.iter().rev() {
                stack.push((child, child_offset, child_clip, Some(widget.id), child_group));
            }
            let node = &widget.skin;
            let id = NODE_SKIN_BASE + widget.id as u64;
            let input = node.kind == "input";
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
            let shown_in = if inherited == unbounded() { clip } else { inherited };
            let drift = match group {
                0 => Vec2::ZERO,
                PAGE_GROUP => Vec2::new(0.0, screen_pending),
                _ => {
                    let groups = self.groups.borrow();
                    let own = groups.iter().find(|(_, own)| own.index == group);
                    own.map_or(Vec2::ZERO, |(key, own)| {
                        let down = if own.paged { screen_pending } else { 0.0 };
                        Vec2::new(self.pending(key), down)
                    })
                }
            };
            if !rect.intersects(shown_in)
                && !rect.translate(drift).intersects(shown_in)
                && node.kind != "fixed"
            {
                if let Some(target) = focus_target(node) {
                    frame.layout.focusable.push((id, rect));
                    frame.targets.push((id, target));
                }
                continue;
            }
            if widget.role & SEEKS != 0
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
            if widget.role & MODAL != 0 {
                frame.layout.focusable.clear();
            }
            if widget.role & SURFACE != 0 {
                frame.layout.focusable.push((crate::NODE_SURFACE, rect));
            }
            if input {
                fields.push((id, kind));
            }
            let target = focus_target(node);
            let focused = target.is_some() && focus == Some(id);
            let seek = (widget.role & SEEKS != 0)
                .then(|| seek_marks(node, rect, input_state.pointer, focused))
                .flatten();
            let video = (node.kind == "video").then(|| video_texture(node, input_state.context));
            if let Some(target) = target {
                if beneath_rail {
                    beneath.push(frame.layout.focusable.len());
                }
                frame.layout.focusable.push((id, rect));
                frame.targets.push((id, target));
            }
            let paint_clip = inherited.intersect(if input { rect } else { inherited });
            let interactive = node.action.is_some() || input;
            let hovered = pointer.is_some_and(|at| paint_clip.contains(at) && rect.contains(at));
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
                    self.invalid.borrow_mut().push(widget.id);
                    input_state.context.request_repaint();
                } else {
                    input_state
                        .context
                        .request_repaint_after(std::time::Duration::from_secs_f64(interval));
                }
            }
            if widget.role & RAIL != 0 {
                rail_surface = Some(rect);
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
            if widget.role & HOVERS != 0
                && let Some(delay) = prop(node, "hover").parse::<f64>().ok().filter(|_| prop(node, "hoverOff").is_empty())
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
                                floats = Some((float, min - root.min, open.placed.clone()));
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
            }
            let selected = widget.role & CHOSEN != 0;
            let pressed = hovered && input_state.down;
            let flags = u8::from(hovered) * stylesheet::HOVERED
                | u8::from(focused) * stylesheet::FOCUSED
                | u8::from(pressed) * stylesheet::PRESSED
                | u8::from(selected) * stylesheet::SELECTED;
            self.states.borrow_mut().insert(widget.id, (rect, flags));
            let resolved = match widget.parts {
                Some((rule, modifiers)) => {
                    let enabled = widget.role & DISABLED == 0;
                    let key = crate::util::fast::hash((
                        self.scope_key(&widget.chain, pointer, &mut scopes),
                        stylesheet::generation(),
                        metrics,
                        flags,
                        enabled,
                        interactive,
                    ));
                    match widget.look.get().filter(|(kept, _)| *kept == key) {
                        Some((_, style)) => style,
                        None => {
                            let frames = self.frames(widget, input_state.pointer);
                            let (style, settled) = crate::theme::motion::settling(|| {
                                stylesheet::within(&frames, || {
                                    stylesheet::resolve_with(
                                        input_state.context,
                                        rule,
                                        Id::new(("mounted", widget.id)),
                                        stylesheet::State {
                                            hovered,
                                            pressed,
                                            focused,
                                            enabled,
                                            selected,
                                            passive: !interactive,
                                        },
                                        modifiers,
                                    )
                                })
                            });
                            widget.look.set(settled.then_some((key, style)));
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
            if !zoom.is_none() {
                zooms.insert(widget.id, zoom);
            }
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
            let alpha = parent.and_then(|id| alphas.get(&id).copied()).unwrap_or(1.0)
                * style.opacity.clamp(0.0, 1.0)
                * dimmed.get(&widget.id).copied().unwrap_or(1.0);
            if alpha != 1.0 {
                alphas.insert(widget.id, alpha);
            }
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
                        (u64::from(marks.hover.map_or(0, |(x, _)| x.to_bits()))
                            | u64::from(marks.dot.map_or(0, f32::to_bits)) << 32)
                            ^ marks
                                .hover
                                .and_then(|(_, time)| {
                                    seek_preview(input_state.context)
                                        .thumbnail_near(time, marks.duration)
                                })
                                .map_or(0, |(at, _)| at.to_bits().rotate_left(17)),
                    )
                }));
            let share = |key: &str, fallback: f32| {
                prop(node, key)
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .map_or(fallback, |share| share.clamp(0.0, 1.0))
            };
            let base = bases[group];
            let rect = rect.translate(-base);
            let paint_clip = if paint_clip == unbounded() {
                paint_clip
            } else {
                paint_clip.translate(-base)
            };
            let rounded = match rounded {
                Some(shapes) if base != Vec2::ZERO => Some(Shared::from(
                    shapes
                        .iter()
                        .map(|shape| Rounded {
                            rect: fluxa_scene::Rect::new(
                                shape.rect.x - base.x,
                                shape.rect.y - base.y,
                                shape.rect.w,
                                shape.rect.h,
                            ),
                            radii: shape.radii,
                        })
                        .collect::<Vec<_>>(),
                )),
                rounded => rounded,
            };
            let (start, span) = if widget.role & SPLIT != 0 {
                (share("start", 0.0), share("span", 1.0))
            } else {
                (0.0, 1.0)
            };
            let rect = Rect::from_min_size(
                Pos2::new(rect.min.x + rect.width() * start, rect.min.y),
                Vec2::new(rect.width() * span, rect.height()),
            );
            let tint = (widget.role & TINTED != 0)
                .then(|| super::typography::hex_color(&prop(node, "tint")))
                .flatten();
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
            let video_key = crate::util::fast::hash((&cue, growth));
            let layer = self.layer_base + widget.order.get();
            let paint_key: PaintKey = (
                focused,
                self.style_generation,
                scale.to_bits(),
                resolved,
                flags,
                art_key,
                fade.to_bits(),
                edit_key,
                (dressing_key, tint, video_key),
            );
            if let Some(was) = widget.painted.borrow_mut().as_mut()
                && was.key == paint_key
            {
                let still = was.rect == rect && was.clip == paint_clip && was.rounded == rounded;
                let moved = (!still && node.kind != "video")
                    .then(|| was.moved(rect, paint_clip, rounded.as_ref()))
                    .flatten();
                if still || moved.is_some() {
                    let untouched = still && was.order == layer && was.frame + 1 == drawn;
                    if let Some(parts) = moved {
                        was.parts = parts;
                        was.rect = rect;
                        was.clip = paint_clip;
                        was.rounded = rounded.clone();
                    }
                    was.relayered(layer);
                    was.frame = drawn;
                    submit(id, group, (!untouched).then(|| was.parts.clone()));
                    continue;
                }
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
            let search_fill = (search && style.fill == Color32::TRANSPARENT).then(|| {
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
                            fitted = fitted.translate(Vec2::new(
                                rect.left() - fitted.left(),
                                rect.bottom() - fitted.bottom(),
                            ));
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
                        [0.0, 1.0]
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
                            Id::new("skin-video-area"),
                            rect.intersect(paint_clip).translate(base),
                        );
                        data.insert_temp(
                            Id::new("skin-video-origin"),
                            Rect::from_min_max(part(rect.min + base), part(rect.max + base)),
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
                    let preview = seek_preview(input_state.context);
                    let clock = crate::format_time(time);
                    let label = preview
                        .chapter_at(time)
                        .map_or_else(|| clock.clone(), |title| format!("{clock}  ·  {title}"));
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
                    let still = preview.thumbnail_near(time, marks.duration).map(|(_, texture)| {
                        let aspect = input_state
                            .context
                            .texture_size(texture)
                            .filter(|size| size[1] > 0)
                            .map_or(16.0 / 9.0, |size| size[0] as f32 / size[1] as f32);
                        let width = crate::vars::px("seek-preview-width");
                        (texture, Vec2::new(width, width / aspect))
                    });
                    let body = still.map_or(Vec2::ZERO, |(_, size)| size);
                    let width = shaped.width.max(body.x) + pad * 2.0;
                    let lift = still.map_or(0.0, |_| body.y + pad);
                    let height = shaped.height + pad + lift;
                    let left = (x - width * 0.5)
                        .clamp(rect.left(), (rect.right() - width).max(rect.left()));
                    let top = rect.top() - crate::vars::px("seek-tip-gap") - height;
                    let radius = crate::vars::px("player-thumb-radius");
                    push(
                        22,
                        Primitive::Quad {
                            rect: fluxa_scene::Rect::new(left, top, width, height),
                            radii: [radius; 4],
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
                    if let Some((texture, size)) = still {
                        push(
                            23,
                            Primitive::Quad {
                                rect: fluxa_scene::Rect::new(
                                    left + (width - size.x) * 0.5,
                                    top + pad,
                                    size.x,
                                    size.y,
                                ),
                                radii: [radius; 4],
                                fill: Fill::Solid(Rgba::WHITE),
                                border: None,
                                picture: Some(Picture {
                                    texture: texture_key(texture),
                                    uv: fluxa_scene::Rect::new(0.0, 0.0, 1.0, 1.0),
                                }),
                                backdrop: 0.0,
                            },
                        );
                    }
                    push(
                        24,
                        Primitive::Text {
                            origin: [left + (width - shaped.width) * 0.5, top + pad * 0.5 + lift],
                            shaped,
                            color: ink,
                        },
                    );
                }
            }
            parts.append(&mut dressed);
            parts.extend(cast_shadow);
            *widget.painted.borrow_mut() = Some(Painted {
                key: paint_key,
                order: layer,
                rect,
                clip: paint_clip,
                rounded: rounded.clone(),
                parts: parts.clone(),
                frame: drawn,
            });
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
                line.clip = clip_rect;
                parts.push((30, line));
            }
            submit(id, group, Some(parts));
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
                0,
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
