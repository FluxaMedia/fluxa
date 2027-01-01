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

mod arrange;
mod art;
mod crumble;
mod dissolve;
mod draw;
mod ghost;
mod kept;
mod measure;
mod paint;
mod pager;
mod painted;
mod reconcile;
mod scroll;
mod slide;
mod travel;
mod tween;

use self::arrange::{AHEAD, SolverSlot};
pub use self::arrange::prime;
pub use self::crumble::crumble;
use self::art::{art_request, backdrop_id, card_art, episode_still_id, expanded_target, ready_logo, video_texture, warm_pages};
pub use self::art::{backdrop_size, episode_still_size};
use self::ghost::Ghost;
use self::kept::{Kept, Moment, Recorder, Shown, keeps, unstill};
use self::measure::{corner, margins};
use self::paint::holds;
pub use self::paint::{EditView, PaintInput, set_edit_view};
use self::painted::{PaintKey, Painted, forget};
use self::reconcile::{Pass, View, grid_cells, page_margins, pinned, proportional};
use self::scroll::PAGE_AHEAD;
use self::travel::Travel;
use self::tween::{Anim, Tween, step};

pub type SharedShaper = Shared<Mutex<Shaper>>;

#[derive(Clone)]
struct Link {
    id: usize,
    classes: Vec<Shared<str>>,
    inherited: Style,
}

struct Widget(Box<Block>);

impl std::ops::Deref for Widget {
    type Target = Block;

    fn deref(&self) -> &Block {
        &self.0
    }
}

impl std::ops::DerefMut for Widget {
    fn deref_mut(&mut self) -> &mut Block {
        &mut self.0
    }
}

struct Block {
    id: usize,
    skin: Resolved,
    style: Style,
    parts: Option<ClassParts>,
    chain: Vec<Shared<Link>>,
    children: Vec<Widget>,
    target: Anim,
    tween: Option<Tween>,
    natural: Cell<f32>,
    painted: RefCell<Option<Box<Painted>>>,
    kept: RefCell<Option<Box<Kept>>>,
    keeps: bool,
    flight: Option<u64>,
    order: Cell<i32>,
    spec: RefCell<Option<([u32; 6], Option<Spec>)>>,
    page: Cell<usize>,
    context: u64,
    tracks: Vec<String>,
    strips: usize,
    list: Option<Box<str>>,
    role: u16,
    within: u32,
    look: RefCell<Option<Box<(u64, Style)>>>,
    room: f32,
    reveals: bool,
    shift: RefCell<Option<Box<Shift>>>,
    drawn: Cell<u64>,
    born: Cell<f64>,
}

#[derive(Clone, Copy)]
struct Shift {
    from: Style,
    inherited: Style,
    passed: Style,
    start: Option<f64>,
}

impl Widget {
    fn shown(&self) -> Style {
        self.painted.borrow().as_ref().map_or(self.style, |painted| painted.style)
    }
}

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
const GRID: u32 = 1 << 16;
const EASES: u32 = 1 << 17;
const TRAVELS: u32 = 1 << 18;
const INDICATES: u32 = 1 << 19;
const MARKS: u32 = 1 << 20;
const UNSTILL: u32 = 1 << 21;
const REFLOWS: u32 = 1 << 22;

fn within(role: u16, skin: &Resolved, style: &Style, children: &[Widget]) -> u32 {
    let own = u32::from(role)
        | u32::from(skin.kind == "grid") * GRID
        | u32::from(style.transition > 0.0) * EASES
        | u32::from(skin.props.contains_key("flight")) * (TRAVELS | MARKS)
        | u32::from(skin.props.contains_key("indicator")) * INDICATES
        | u32::from(style.reflow > 0.0) * REFLOWS
        | u32::from(unstill(skin)) * UNSTILL;
    children.iter().fold(own, |all, child| all | child.within & !(INDICATES | MARKS))
}

fn role(skin: &Resolved) -> u16 {
    let group = prop(skin, "group");
    let scrolls = skin.kind == "scroll";
    let column = scrolls && prop(skin, "axis") == "y";
    u16::from(skin.kind == "fixed") * FIXED
        | u16::from(matches!(group.as_ref(), "sidebar" | "navbar")) * RAIL
        | u16::from(group == "pane") * PANE
        | u16::from(skin.props.get("selected").is_some_and(truthy)) * CHOSEN
        | u16::from(skin.props.get("modal").is_some_and(truthy)) * MODAL
        | u16::from(matches!(prop(skin, "drag").as_ref(), "seek" | "volume" | "setting")) * SEEKS
        | u16::from(prop(skin, "float") == "true") * FLOATS
        | u16::from(scrolls && !column) * ROW
        | u16::from(column) * COLUMN
        | u16::from(skin.kind == "icon" && skin.props.contains_key("logo")) * LOGO
        | u16::from(skin.props.contains_key("strips")) * STRIPPED
        | u16::from(skin.props.contains_key("hover")) * HOVERS
        | u16::from(skin.props.get("surface").is_some_and(truthy)) * SURFACE
        | u16::from(skin.props.contains_key("start") || skin.props.contains_key("span")) * SPLIT
        | u16::from(["tint", "color", "border"].iter().any(|key| skin.props.contains_key(*key))) * TINTED
        | u16::from(skin.props.get("disabled").is_some_and(truthy)) * DISABLED
}

#[derive(Default)]
pub struct MountedSkin {
    animating: bool,
    behind: bool,
    gliding: Cell<bool>,
    glide_scroll: bool,
    source: Option<Arc<Vec<Resolved>>>,
    roots: Vec<Widget>,
    viewport: Option<Viewport>,
    style_generation: u64,
    next_id: usize,
    layer_base: i32,
    scale: f32,
    wordmark_aspect: f32,
    placed: Placed,
    queried: Vec<(usize, Vec2)>,
    solver: SolverSlot,
    catalog: Catalog,
    ids: HashMap<String, usize, crate::util::fast::Build>,
    tracks: HashMap<String, Track>,
    members: IdMap<(String, usize)>,
    pins: RefCell<Vec<(String, usize)>>,
    revealed: Vec<(String, usize)>,
    row_offsets: Vec<f32>,
    float: Cell<Option<usize>>,
    invalid: RefCell<Vec<usize>>,
    frame: Cell<u64>,
    arranged: u64,
    scrolled: HashMap<String, Vec2>,
    glides: RefCell<HashMap<String, Glide>>,
    states: std::cell::RefCell<IdMap<(Rect, u8)>>,
    focused_styles: std::cell::RefCell<IdMap<Style>>,
    hover: RefCell<Hovers>,
    was_down: Cell<bool>,
    held: Cell<Option<usize>>,
    slid: Cell<Option<f64>>,
    float_solver: SolverSlot,
    rail_open: Cell<bool>,
    unseen: bool,
    rail_surface: Cell<Option<Rect>>,
    dock: Cell<Option<(f32, f32)>>,
    pagers: RefCell<HashMap<usize, pager::Pager>>,
    page_solver: SolverSlot,
    travel: RefCell<Travel>,
    ghosts: RefCell<Vec<Ghost>>,
    asked: RefCell<HashMap<String, serde_json::Value>>,
}

#[derive(Default)]
struct Hovers {
    since: IdMap<web_time::Instant>,
    open: Option<OpenFloat>,
}

struct OpenFloat {
    card: usize,
    size: Vec2,
    rect: Rect,
    placed: Placed,
}

#[derive(Default)]
struct Catalog {
    logos: Vec<String>,
    rows: Vec<(usize, Vec<usize>)>,
    panes: Vec<Vec<usize>>,
}

impl Catalog {
    fn of(roots: &[Widget]) -> Self {
        const LISTED: u32 = (LOGO | STRIPPED | ROW | COLUMN) as u32;
        fn walk(nodes: &[Widget], path: &mut Vec<usize>, ordinal: &mut usize, into: &mut Catalog) {
            for (index, widget) in nodes.iter().enumerate().filter(|(_, widget)| widget.within & LISTED != 0) {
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

pub(crate) const ID_STRIDE: usize = 1 << 20;

const LAYER_STRIDE: i32 = 1 << 20;

fn number(node: &Resolved, key: &str) -> Option<f32> {
    node.props.get(key).and_then(|value| match value {
        serde_json::Value::Number(number) => number.as_f64().map(|number| number as f32),
        serde_json::Value::String(text) => text.parse().ok(),
        _ => None,
    })
}

thread_local! {
    static LOGOS: std::cell::RefCell<HashMap<String, Vec2>> = Default::default();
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

impl MountedSkin {
    pub fn stacked(index: usize) -> Self {
        Self {
            next_id: index * ID_STRIDE,
            layer_base: index as i32 * LAYER_STRIDE,
            ..Self::default()
        }
    }

    pub fn uninspected(self) -> Self {
        Self {
            unseen: true,
            ..self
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
}
