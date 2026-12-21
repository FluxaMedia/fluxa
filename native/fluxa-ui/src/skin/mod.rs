use super::*;
use crate::geometry::flex::{Align as FlexAlign, Insets, Justify as FlexJustify};
use crate::gfx::Ui;
use crate::theme::stylesheet::{Alignment, Justify as StyleJustify};
use crate::widgets::components::{InputKind, texture_image};
use crate::widgets::kit::{self, Role, Type, layout_items};
use fluxa_skin::{Align, Justify, Resolved, ResolvedAction, truthy};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub(super) const FEED_OVERLAP: &str = "skin-feed-overlap";

mod boxed;
mod cache;
mod expand;
mod flow;
mod grid;
mod indicator;
mod layout;
mod lazy;
mod media;
mod mounted;
pub use mounted::{EditView, MountedSkin, PaintInput, SharedShaper, prime, set_edit_view};
pub(crate) use mounted::{rgba, scene_quad, scene_rect, texture_key};
mod pinned;
mod prefetch;
mod replay;
mod scroll;
mod slots;
mod style;
#[cfg(test)]
mod tests;
mod typography;

pub use self::boxed::skin_group_rect;
use self::boxed::*;
use self::cache::*;
use self::expand::*;
use self::flow::*;
pub use self::flow::{grid_windows, reveal_shelf_card, row_strip};
use self::grid::*;
use self::indicator::*;
pub use self::lazy::set_realizer;
use self::lazy::{expand_flow, has_flow};
pub use self::media::pager_swipe;
use self::media::*;
pub use self::media::{
    PlayingVideo, VideoRequest, expanded_trailer, playing_video, set_expanded_trailer, player_video, set_player_video,
    set_playing_video, take_video_request, video_playing,
};
use self::pinned::*;
use self::prefetch::*;
pub use self::replay::take_skips;
use self::scroll::*;
use self::style::*;
use self::typography::{hex_color, text};

#[derive(Clone, Debug, PartialEq)]
pub enum SkinTarget {
    Action(Arc<ResolvedAction>),
    Field(String),
    Control,
}

pub struct SkinFrame {
    pub targets: Vec<(u64, SkinTarget)>,
    pub layout: HomeLayout,
}

static FIELD_KINDS: Mutex<Vec<(u64, InputKind)>> = Mutex::new(Vec::new());

pub(crate) fn field_kind(node: u64) -> Option<InputKind> {
    FIELD_KINDS
        .lock()
        .ok()?
        .iter()
        .find(|(id, _)| *id == node)
        .map(|(_, kind)| *kind)
}

struct Env<'a, A: HomeAssets> {
    band: Option<(f32, f32)>,
    view: Cell<Vec2>,
    ppp: f32,
    safe: Insets,
    assets: &'a RefCell<&'a mut A>,
    targets: &'a RefCell<Vec<(u64, SkinTarget)>>,
    fields: &'a RefCell<Vec<(u64, InputKind)>>,
    layout: &'a RefCell<HomeLayout>,
    first_slot: u64,
    frame: u64,
    claimed: &'a RefCell<HashSet<u64, crate::util::fast::Build>>,
    ancestors: &'a RefCell<Vec<std::rc::Rc<Ancestor>>>,
    positions: &'a Positions,
    inner: &'a RefCell<Vec<Option<f32>>>,
    styles: &'a RefCell<
        HashMap<
            u64,
            Option<std::rc::Rc<crate::theme::stylesheet::Style>>,
            crate::util::fast::Build,
        >,
    >,
}

impl<A: HomeAssets> Env<'_, A> {
    fn claim(
        &self,
        key: &str,
        action: Option<&Arc<ResolvedAction>>,
        disabled: bool,
    ) -> Option<u64> {
        let action = action.filter(|_| !disabled)?;
        self.claim_target(key, SkinTarget::Action(action.clone()))
    }

    fn claim_field(&self, key: &str, field: &str, kind: InputKind) -> Option<u64> {
        crate::util::capture::mark_dirty();
        let node = self.claim_target(key, SkinTarget::Field(field.to_owned()))?;
        let mut fields = self.fields.borrow_mut();
        if !fields.iter().any(|(id, _)| *id == node) {
            fields.push((node, kind));
        }
        Some(node)
    }

    fn claimed_node(&self, key: &str) -> Option<u64> {
        let node = NODE_SKIN_BASE + slots::known(self.first_slot, key)?;
        self.claimed.borrow().contains(&node).then_some(node)
    }

    fn claim_target(&self, key: &str, target: SkinTarget) -> Option<u64> {
        let node = NODE_SKIN_BASE + slots::slot(self.first_slot, key, self.frame)?;
        crate::util::capture::note_claim(key, &target);
        if self.claimed.borrow_mut().insert(node) {
            self.targets.borrow_mut().push((node, target));
        }
        Some(node)
    }
}

pub fn draw_skin(
    context: &crate::gfx::Context,
    viewport: Viewport,
    tree: &Arc<Vec<Resolved>>,
    assets: &mut impl HomeAssets,
) -> SkinFrame {
    draw_tree(context, viewport, tree, assets, true, 1.0, 0)
}

pub fn draw_skin_overlay(
    context: &crate::gfx::Context,
    viewport: Viewport,
    tree: &Arc<Vec<Resolved>>,
    assets: &mut impl HomeAssets,
) -> SkinFrame {
    draw_tree(context, viewport, tree, assets, false, 1.0, 0)
}

pub fn draw_skin_pinned(
    context: &crate::gfx::Context,
    viewport: Viewport,
    tree: &Arc<Vec<Resolved>>,
    assets: &mut impl HomeAssets,
    reserved: u64,
) -> SkinFrame {
    draw_tree(
        context,
        viewport,
        tree,
        assets,
        false,
        1.0,
        crate::input::nodes::NODE_SKIN_COUNT - reserved,
    )
}

pub fn draw_skin_faded(
    context: &crate::gfx::Context,
    viewport: Viewport,
    tree: &Arc<Vec<Resolved>>,
    assets: &mut impl HomeAssets,
    opacity: f32,
) -> SkinFrame {
    draw_tree(context, viewport, tree, assets, false, opacity, 0)
}

pub fn draw_skin_transient(
    context: &crate::gfx::Context,
    viewport: Viewport,
    tree: Option<&Arc<Vec<Resolved>>>,
    assets: &mut impl HomeAssets,
    key: &str,
    reserved: u64,
) -> Option<SkinFrame> {
    let id = Id::new(("skin-transient", key));
    let kept = id.with("tree");
    let first_slot = if reserved == 0 {
        0
    } else {
        crate::input::nodes::NODE_SKIN_COUNT - reserved
    };
    let previous: Option<Arc<Vec<Resolved>>> = context.data(|data| data.get_temp(kept));
    match tree {
        Some(tree) => {
            if previous.is_none() {
                crate::theme::motion::reset(context, id);
            }
            context.data_mut(|data| data.insert_temp(kept, tree.clone()));
            let opacity = if previous.is_none() {
                crate::theme::motion::appear(
                    context,
                    id,
                    crate::theme::motion::normal(),
                    crate::theme::motion::Ease::Out,
                )
            } else {
                crate::theme::motion::presence(context, id, true, crate::theme::motion::normal())
            };
            TOP_LAYER.set(true);
            let frame = draw_tree(context, viewport, tree, assets, false, opacity, first_slot);
            TOP_LAYER.set(false);
            Some(frame)
        }
        None => {
            let previous = previous?;
            let opacity =
                crate::theme::motion::presence(context, id, false, crate::theme::motion::normal());
            if opacity <= 0.001 {
                context.data_mut(|data| data.remove::<Arc<Vec<Resolved>>>(kept));
                crate::theme::motion::reset(context, id);
                return None;
            }
            TOP_LAYER.set(true);
            draw_tree(
                context, viewport, &previous, assets, false, opacity, first_slot,
            );
            TOP_LAYER.set(false);
            None
        }
    }
}

pub fn transient_opacity(context: &crate::gfx::Context, key: &str, present: bool) -> f32 {
    let id = Id::new(("skin-transient", key));
    let live = id.with("live");
    let was = context
        .data(|data| data.get_temp::<bool>(live))
        .unwrap_or(false);
    if present {
        if !was {
            crate::theme::motion::reset(context, id);
        }
        context.data_mut(|data| data.insert_temp(live, true));
        if was {
            crate::theme::motion::presence(context, id, true, crate::theme::motion::normal())
        } else {
            crate::theme::motion::appear(
                context,
                id,
                crate::theme::motion::normal(),
                crate::theme::motion::Ease::Out,
            )
        }
    } else if was {
        let opacity =
            crate::theme::motion::presence(context, id, false, crate::theme::motion::normal());
        if opacity <= 0.001 {
            context.data_mut(|data| data.remove::<bool>(live));
            crate::theme::motion::reset(context, id);
            return 0.0;
        }
        opacity
    } else {
        0.0
    }
}

thread_local! {
    static TOP_LAYER: Cell<bool> = const { Cell::new(false) };
}

fn hover_pos(context: &crate::gfx::Context) -> Option<Pos2> {
    if !TOP_LAYER.get() && crate::widgets::components::screen_covered(context) {
        return None;
    }
    context.pointer_hover_pos()
}

fn is_navbar(node: &Resolved) -> bool {
    prop(node, "group") == "navbar"
}

fn is_sidebar(node: &Resolved) -> bool {
    prop(node, "group") == "sidebar"
}

fn overlays(node: &Resolved) -> bool {
    prop(node, "overlay") == "true"
}

fn nav_band_height(tree: &[Resolved], viewport: Viewport) -> f32 {
    let shown = |node: &Resolved| {
        is_navbar(node)
            && !class_parts(node, None).is_some_and(|(rule, modifiers)| {
                crate::theme::stylesheet::base_read(&rule, &modifiers, |style| style.hidden)
            })
    };
    let mut pinned = tree
        .iter()
        .flat_map(|node| std::iter::once(node).chain(node.children.iter()))
        .filter(|node| node.kind == "fixed");
    let bar = pinned.find(|node| node.children.iter().any(shown));
    if !viewport.is_tv() || bar.is_none_or(overlays) {
        return 0.0;
    }
    crate::theme::stylesheet::base("nav-band")
        .height
        .unwrap_or(0.0)
}

fn draw_tree(
    context: &crate::gfx::Context,
    viewport: Viewport,
    tree: &Arc<Vec<Resolved>>,
    assets: &mut impl HomeAssets,
    opaque: bool,
    opacity: f32,
    first_slot: u64,
) -> SkinFrame {
    crate::geometry::metrics::enter(viewport);
    let screen = Rect::from_min_max(Pos2::ZERO, Pos2::new(viewport.width, viewport.height));
    if opaque {
        let painter = context.layer_painter(crate::gfx::LayerId::background());
        let mut backdrop = screen;
        backdrop.min.x -= viewport.side_inset;
        painter.rect_filled(backdrop, 0.0, background());
        crate::render::paint::paint_ambient(&painter, screen, &*assets);
    }
    let safe = viewport.safe_area();
    let assets = RefCell::new(assets);
    let targets = RefCell::new(Vec::new());
    let fields = RefCell::new(Vec::new());
    let layout = RefCell::new(HomeLayout::default());
    let claimed = RefCell::new(HashSet::default());
    let ancestors = RefCell::new(Vec::new());
    let inner = RefCell::new(Vec::new());
    let styles = RefCell::new(HashMap::default());
    let positions = positions_of(tree);
    let mut env = Env {
        band: None,
        view: Cell::new(Vec2::new(viewport.width, viewport.height)),
        ppp: context.pixels_per_point(),
        safe,
        assets: &assets,
        targets: &targets,
        fields: &fields,
        layout: &layout,
        first_slot,
        frame: context.cumulative_frame_nr(),
        claimed: &claimed,
        ancestors: &ancestors,
        positions: &positions,
        inner: &inner,
        styles: &styles,
    };
    let band = nav_band_height(tree, viewport);
    if opaque {
        crate::input::navigation::set_nav_band(band);
        if band > 0.0 {
            env.band = Some((band, safe.top));
            env.safe.top = 0.0;
        }
    }
    let top = env.band.map_or(0.0, |(band, _)| band);
    let inner_safe = env.safe;
    prefetch(&env, tree);
    let body = |ui: &mut Ui| {
        if opacity < 1.0 {
            ui.multiply_opacity(opacity);
        }
        let plan = replay::begin(ui, &env, tree, viewport, opaque, first_slot);
        if matches!(plan, replay::Plan::Replayed) {
            return;
        }
        let (pinned, flowing): (Vec<_>, Vec<_>) =
            tree.iter().partition(|node| node.kind == "fixed");
        let items = flowing
            .into_iter()
            .chain(pinned)
            .map(|node| {
                let timer = crate::util::stats::start();
                let item = build(ui, node, &env);
                timer.add(&crate::util::stats::BUILD_NS);
                item
            })
            .collect();
        let root = layout_items::column(items)
            .padding(inner_safe)
            .percent_of(Vec2::new(
                viewport.width - inner_safe.left - inner_safe.right,
                viewport.height - top - inner_safe.top - inner_safe.bottom,
            ));
        kit::lay(ui, vec![root]);
        if let replay::Plan::Build(session) = plan {
            session.finish(ui, &env);
        }
    };
    if opaque {
        crate::widgets::kit::screen_body_below(context, viewport, "fluxa-skin", (), top, body);
    } else {
        kit::overlay_body(context, viewport, "fluxa-skin", body);
    }
    flow_publish(context);
    if let Ok(mut kinds) = FIELD_KINDS.lock() {
        *kinds = fields.into_inner();
    }
    SkinFrame {
        targets: targets.into_inner(),
        layout: layout.into_inner(),
    }
}

fn build<'a, A: HomeAssets>(ui: &mut Ui, node: &Resolved, env: &'a Env<'a, A>) -> kit::Item<'a> {
    if node.kind == "far" {
        return flow_far(ui, node);
    }
    let item = build_node(ui, node, env);
    let key = prop(node, "windowed").into_owned();
    if key.is_empty() {
        return item;
    }
    let ctx = ui.ctx().clone();
    layout_items::column(vec![item]).painted_shared(move |ui, rect| {
        let clip = ui.clip_rect();
        flow_report(&ctx, &key, rect, clip);
    })
}

pub static CARD_HITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static CARD_MISSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static BUILT_NODES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn build_node<'a, A: HomeAssets>(
    ui: &mut Ui,
    node: &Resolved,
    env: &'a Env<'a, A>,
) -> kit::Item<'a> {
    BUILT_NODES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pop = prop(node, "pop") == "true";
    let scale_now = if pop { state_scale(ui, node, env) } else { 1.0 };
    let popped = pop
        .then_some(scale_now)
        .filter(|scale| (scale - 1.0).abs() > 0.001);
    let lifted = (prop(node, "lift") == "true").then(|| lift_ease(ui, node));
    let expand_delay: Option<f64> = prop(node, "expand")
        .parse()
        .ok()
        .filter(|_| prop(node, "expandOff").is_empty());
    let mut grown;
    let mut expanding = None;
    let node = match expand_delay {
        Some(delay) => {
            let ease = expand_ease(
                ui,
                node,
                delay,
                crate::vars::px("screen-poster-expand-seconds"),
                || expand_ready(node, env),
            );
            if ease <= 0.0 {
                expanding = Some((ease, node.props.get("expandBase").and_then(Value::as_f64)));
                node
            } else {
                grown = node.clone();
                if let Some(base) = node.width.or_else(|| {
                    class_parts(node, env.positions.get(&node.key).copied()).and_then(
                        |(rule, modifiers)| {
                            crate::theme::stylesheet::base_read(&rule, &modifiers, |style| {
                                style.width
                            })
                        },
                    )
                }) {
                    let wide = base * 1.5 * crate::vars::px("screen-poster-expand-aspect");
                    grown.width = Some(base + (wide - base).max(0.0) * ease);
                    std::sync::Arc::make_mut(&mut grown.props)
                        .insert("expandBase".to_owned(), Value::from(base));
                }
                expanding = Some((ease, grown.props.get("expandBase").and_then(Value::as_f64)));
                &grown
            }
        }
        None => node,
    };
    let mut scaled;
    let mut pop_growth = None;
    let node = match (popped, expanding.map_or(0.0, |(ease, _)| ease)) {
        (Some(scale), ease) if ease == 0.0 => {
            let base = node.width.or_else(|| {
                class_parts(node, env.positions.get(&node.key).copied()).and_then(
                    |(rule, modifiers)| {
                        crate::theme::stylesheet::base_read(&rule, &modifiers, |style| style.width)
                    },
                )
            });
            match base {
                Some(base) => {
                    scaled = node.clone();
                    scaled.width = Some(base * scale);
                    pop_growth = Some(Vec2::new(base * (scale - 1.0), base * 1.5 * (scale - 1.0)));
                    &scaled
                }
                None => node,
            }
        }
        _ => node,
    };
    let sheet_style = sheet_style(node, env);
    if sheet_style.as_ref().is_some_and(|style| style.hidden) {
        return layout_items::gap(0.0);
    }
    let folded;
    let filled;
    let node = match &sheet_style {
        Some(style) if style.fill_space && !node.fill => {
            filled = Resolved {
                fill: true,
                ..node.clone()
            };
            &filled
        }
        _ => node,
    };
    let node = match &sheet_style {
        Some(style)
            if matches!(node.kind.as_str(), "spacer" | "text" | "input")
                && (node.width.is_none() && style.width.is_some()
                    || node.height.is_none() && style.height.is_some()
                    || node.grow.is_none() && style.grow.is_some()) =>
        {
            folded = Resolved {
                width: node.width.or(style.width),
                height: node.height.or(style.height),
                grow: node.grow.or(style.grow),
                ..node.clone()
            };
            &folded
        }
        _ => node,
    };
    let parent_inner = env.inner.borrow().last().copied().flatten();
    let own_width = node
        .props
        .get("expandBase")
        .and_then(Value::as_f64)
        .map(|base| base as f32)
        .or(node.width)
        .or(node.width_vw.map(|share| share * env.view.get().x))
        .or(sheet_style.as_ref().and_then(|style| style.width))
        .or(sheet_style
            .as_ref()
            .and_then(|style| style.width_vw)
            .map(|share| share * env.view.get().x))
        .or(sheet_style
            .as_ref()
            .and_then(|style| style.width_pct)
            .zip(parent_inner)
            .map(|(share, width)| share * width))
        .or(sheet_style
            .as_ref()
            .and_then(|style| calc_size(style.width_calc, env.view.get(), parent_inner)));
    let sides = node
        .padding
        .or(sheet_style.as_ref().and_then(|style| style.padding_box))
        .map_or(0.0, |[_, right, _, left]| right + left)
        + sheet_style.as_ref().map_or(0.0, |style| {
            let inset = bled(style.inset, env.safe);
            inset.left + inset.right
        });
    let inner = own_width.or(parent_inner).map(|width| width - sides);
    env.inner.borrow_mut().push(inner);
    let scoped = !node.children.is_empty() && node.class.is_some();
    if scoped {
        env.ancestors.borrow_mut().push(std::rc::Rc::new(Ancestor {
            serial: next_serial(),
            classes: node
                .class
                .as_deref()
                .unwrap_or_default()
                .split_whitespace()
                .map(class_name)
                .collect(),
            key: node.key.clone(),
            state_id: Id::new(("skin-state", &node.key)),
            inherited: sheet_style
                .as_deref()
                .cloned()
                .unwrap_or_else(crate::theme::stylesheet::Style::blank),
        }));
    }
    let outer = expanding.map(|state| EXPAND.replace(Some(state)));
    let outer_pop = pop.then(|| POP.replace(Some(scale_now)));
    let item = match node.kind.as_str() {
        "row"
            if sheet_style.as_ref().and_then(|style| style.direction)
                == Some(crate::theme::stylesheet::Direction::Column) =>
        {
            layout_items::column(children(ui, node, env))
        }
        "row" => {
            let row = layout_items::row(children(ui, node, env));
            if node.props.get("wrap").is_some_and(truthy) {
                row.wrap()
            } else {
                row.pan(key_hash(&node.key))
            }
        }
        "column" => layout_items::column(children(ui, node, env)),
        "stack" => layout_items::stack(children(ui, node, env)),
        "grid" => grid(ui, node, env),
        "page" => layout_items::column(children(ui, node, env))
            .padding(Insets::xy(crate::vars::px("gutter"), 0.0))
            .align_self(FlexAlign::Stretch),
        "scroll" => scroll(ui, node, env),
        "pager" => pager(ui, node, env),
        "spacer" => spacer(node),
        "text" => text(ui, node, env),
        "image" => image(ui, node, env),
        "video" => video(node),
        "fixed" => fixed(ui, node, env),
        "icon" => icon(node, env),
        "input" => input(ui, node, env),
        "qr" => qr(node),
        _ => layout_items::gap(0.0),
    };
    if let Some(outer) = outer {
        EXPAND.set(outer);
    }
    if let Some(outer_pop) = outer_pop {
        POP.set(outer_pop);
    }
    if scoped {
        env.ancestors.borrow_mut().pop();
    }
    env.inner.borrow_mut().pop();
    let margin = sheet_style.as_ref().map_or(0.0, |style| style.margin);
    let bleed = sheet_style
        .as_ref()
        .map_or(Insets::default(), |style| bled(style.bleed, env.safe));
    let item = frame(
        boxed(item, node, env),
        node,
        env.view.get(),
        sheet_style.as_deref(),
        parent_inner,
        bleed,
        sheet_style
            .as_ref()
            .map_or(Insets::default(), |style| bled(style.inset, env.safe)),
    );
    let lead = rank_lead(node, own_width);
    let item = if lead > 0.0 {
        layout_items::row(vec![layout_items::gap(lead), item])
    } else {
        item
    };
    let item = match pop_growth {
        Some(extra) => item.margin(Insets {
            left: -extra.x * 0.5,
            right: -extra.x * 0.5,
            top: -extra.y * 0.5,
            bottom: -extra.y * 0.5,
        }),
        None => item,
    };
    let overlap = sheet_style
        .as_ref()
        .map_or(0.0, |style| style.overlap_vh * env.view.get().y);
    if overlap > 0.0 {
        ui.ctx()
            .data_mut(|data| data.insert_temp(Id::new(FEED_OVERLAP), overlap));
    }
    let item = if overlap > 0.0 {
        item.margin(Insets {
            left: 0.0,
            right: 0.0,
            top: -overlap,
            bottom: 0.0,
        })
    } else {
        item
    };
    let item = if bleed == Insets::default() {
        item
    } else {
        item.margin(Insets {
            left: -bleed.left,
            right: -bleed.right,
            top: -bleed.top,
            bottom: -bleed.bottom,
        })
    };
    let item = match lifted {
        Some(ease) => {
            let reach = crate::vars::px("card-lift");
            layout_items::column(vec![item]).padding(Insets {
                left: 0.0,
                top: reach * (1.0 - ease),
                right: 0.0,
                bottom: reach * ease,
            })
        }
        None => item,
    };
    if margin > 0.0 {
        let mut wrapper = layout_items::column(vec![item]).padding(Insets::all(margin));
        if node.fill {
            wrapper = wrapper.grow(1.0).align_self(FlexAlign::Stretch);
        } else if let Some(grow) = node.grow {
            wrapper = wrapper.grow(grow);
        }
        return wrapper;
    }
    item
}

fn bled(mask: u8, safe: Insets) -> Insets {
    let side = |bit: u8, inset: f32| if mask & bit != 0 { inset } else { 0.0 };
    Insets {
        top: side(0b0001, safe.top),
        right: side(0b0010, safe.right),
        bottom: side(0b0100, safe.bottom),
        left: side(0b1000, safe.left),
    }
}

fn is_float(node: &Resolved) -> bool {
    node.props.get("float").is_some_and(truthy)
}

fn icon<'a, A: HomeAssets>(node: &Resolved, env: &'a Env<'a, A>) -> kit::Item<'a> {
    let name = prop(node, "name").into_owned();
    let size = node
        .props
        .get("size")
        .and_then(|value| value.as_f64())
        .map_or(crate::vars::px("icon-button-size") * 0.5, |size| {
            size as f32
        });
    let key = node.key.clone();
    let chain = env.ancestors.borrow().clone();
    let (rule, modifiers) = class_parts(node, None).unwrap_or(("", &[]));
    let tint = move |context: &crate::gfx::Context| {
        let frames = ancestor_states(context, &chain);
        crate::theme::stylesheet::within(&frames, || {
            let style = if rule.is_empty() {
                crate::theme::stylesheet::base_with(rule, modifiers)
            } else {
                crate::theme::stylesheet::resolve_with(
                    context,
                    rule,
                    Id::new(("skin-icon", &key)),
                    crate::theme::stylesheet::State {
                        hovered: false,
                        pressed: false,
                        focused: false,
                        enabled: true,
                        selected: false,
                        passive: true,
                    },
                    modifiers,
                )
            };
            if style.text_declared {
                style.text
            } else {
                crate::geometry::metrics::theme().text_primary
            }
        })
    };
    let assets = env.assets;
    let keys = ancestor_keys(env);
    let logo = prop(node, "logo").into_owned();
    if !logo.is_empty() {
        let found = assets.borrow().logo(&logo);
        let Some((texture, aspect)) = found else {
            return layout_items::gap(0.0);
        };
        return kit::shared(aspect * size, move |ui, rect| {
            let rect = lens(ui.ctx(), &keys, rect);
            ui.painter().image(
                texture,
                rect,
                crate::render::paint::full_uv(),
                Color32::WHITE,
            );
        });
    }
    let spinning = prop(node, "spin") == "true";
    let filled = prop(node, "fill") == "true";
    kit::shared(Vec2::splat(size), move |ui, rect| {
        let tint = tint(ui.ctx());
        let rect = lens(ui.ctx(), &keys, rect);
        let grown = keys.iter().find_map(|key| {
            ui.ctx()
                .data(|data| data.get_temp::<Option<f32>>(Id::new(("skin-grow", key))))
                .flatten()
        });
        let rect = grown.map_or(rect, |scale| crate::geometry::flex::scaled(rect, scale));
        let filled = filled || grown.is_some();
        let assets = assets.borrow();
        let texture = filled
            .then(|| assets.icon(&format!("{name}Fill")))
            .flatten()
            .or_else(|| assets.icon(&name));
        let Some(texture) = texture else {
            return;
        };
        if !spinning {
            ui.painter()
                .image(texture, rect, crate::render::paint::full_uv(), tint);
            return;
        }
        let angle = ui.input(|input| input.time()) as f32 * std::f32::consts::TAU;
        let (sin, cos) = angle.sin_cos();
        let center = rect.center();
        let uv = crate::render::paint::full_uv();
        let mut mesh = crate::gfx::epaint::Mesh::with_texture(texture);
        let corners = [
            (rect.left_top(), uv.left_top()),
            (rect.right_top(), uv.right_top()),
            (rect.right_bottom(), uv.right_bottom()),
            (rect.left_bottom(), uv.left_bottom()),
        ];
        for (pos, uv) in corners {
            let d = pos - center;
            mesh.vertices.push(crate::gfx::epaint::Vertex {
                pos: center + Vec2::new(d.x * cos - d.y * sin, d.x * sin + d.y * cos),
                uv,
                color: tint,
            });
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3]);
        ui.painter().add(crate::gfx::Shape::mesh(mesh));
        ui.ctx().request_repaint();
    })
}

fn expanded_width(base: f32, ease: f32) -> f32 {
    base * (1.0 + (crate::vars::px("screen-poster-expand-aspect") * 1.5 - 1.0) * ease)
}

fn children<'a, A: HomeAssets>(
    ui: &mut Ui,
    node: &Resolved,
    env: &'a Env<'a, A>,
) -> Vec<kit::Item<'a>> {
    let (ease, base) = EXPAND.get().unwrap_or((0.0, None));
    let flowed;
    let node = if has_flow(node) {
        flowed = expand_flow(ui, node);
        &flowed
    } else {
        node
    };
    let mut shown: Vec<&Resolved> = node
        .children
        .iter()
        .filter(|child| !is_float(child))
        .filter(|child| !is_hidden(child, env))
        .filter(|child| {
            let flag = |name: &str| child.props.get(name).is_some_and(truthy);
            let after = child
                .props
                .get("after")
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as f32;
            (!flag("expandedOnly") || ease > after.max(0.0)) && (!flag("posterOnly") || ease < 0.5)
        })
        .collect();
    if crate::theme::stylesheet::uses_order() {
        shown.sort_by_key(|child| {
            class_parts(child, env.positions.get(&child.key).copied()).map_or(
                0,
                |(rule, modifiers)| {
                    crate::theme::stylesheet::base_read(&rule, &modifiers, |style| style.order)
                },
            )
        });
    }
    shown
        .into_iter()
        .map(|child| {
            match (
                base,
                child.props.get("expandedOnly").is_some_and(truthy)
                    && matches!(child.kind.as_str(), "image" | "video"),
            ) {
                (Some(base), true) => {
                    let mut sized = child.clone();
                    let base = base as f32;
                    let full = expanded_width(base, 1.0);
                    sized.width = Some(expanded_width(base, ease));
                    sized.height = child.height.or(Some(base * 1.5));
                    std::sync::Arc::make_mut(&mut sized.props)
                        .insert("expandedW".to_owned(), Value::from(full));
                    std::sync::Arc::make_mut(&mut sized.props)
                        .insert("expandedH".to_owned(), Value::from(base * 1.5));
                    std::sync::Arc::make_mut(&mut sized.props)
                        .insert("posterW".to_owned(), Value::from(base));
                    build(ui, &sized, env)
                }
                _ => build_in(ui, child, node, env),
            }
        })
        .collect()
}

fn is_hidden<'a, A: HomeAssets>(node: &Resolved, env: &'a Env<'a, A>) -> bool {
    node.class.is_some() && sheet_style(node, env).is_some_and(|style| style.hidden)
}

fn sheet_style<'a, A: HomeAssets>(
    node: &Resolved,
    env: &'a Env<'a, A>,
) -> Option<std::rc::Rc<crate::theme::stylesheet::Style>> {
    let timer = crate::util::stats::start();
    crate::util::stats::count(&crate::util::stats::STYLE_CALLS);
    let depth = env.ancestors.borrow().len();
    let memo = crate::util::fast::hash((&node.key, &node.class, &node.kind, depth));
    if let Some(found) = env.styles.borrow().get(&memo) {
        return found.clone();
    }
    let style =
        class_parts(node, env.positions.get(&node.key).copied()).map(|(rule, modifiers)| {
            let shared = {
                let ancestors = env.ancestors.borrow();
                crate::util::fast::hash((
                    ancestors.last().map(|parent| &parent.key),
                    ancestors.len(),
                    rule,
                    modifiers,
                ))
            };
            if let Some(Some(found)) = env.styles.borrow().get(&shared) {
                return found.clone();
            }
            let chain = plain_frames(&env.ancestors.borrow());
            let style = std::rc::Rc::new(crate::theme::stylesheet::within(&chain, || {
                crate::theme::stylesheet::base_with(rule, modifiers)
            }));
            env.styles.borrow_mut().insert(shared, Some(style.clone()));
            style
        });
    env.styles.borrow_mut().insert(memo, style.clone());
    timer.add(&crate::util::stats::STYLE_NS);
    style
}

fn calc_size(id: u32, view: Vec2, percent: Option<f32>) -> Option<f32> {
    crate::theme::stylesheet::math::get(id)?
        .eval(&crate::theme::stylesheet::math::Env::at(view, percent))
}

fn calc_relative(id: u32) -> Option<std::sync::Arc<crate::theme::stylesheet::math::Expr>> {
    crate::theme::stylesheet::math::get(id).filter(|expr| expr.uses_percent())
}

fn gap_of<'a, A: HomeAssets>(node: &Resolved, env: &'a Env<'a, A>) -> Option<f32> {
    node.gap
        .or_else(|| sheet_style(node, env).and_then(|style| style.gap_set))
}

fn fixed_width<'a, A: HomeAssets>(node: &Resolved, env: &'a Env<'a, A>) -> f32 {
    node.width
        .or_else(|| sheet_style(node, env).and_then(|style| style.width))
        .or_else(|| {
            (node.kind == "icon").then(|| {
                node.props
                    .get("size")
                    .and_then(Value::as_f64)
                    .map_or(0.0, |size| size as f32)
            })
        })
        .unwrap_or(0.0)
}

fn build_in<'a, A: HomeAssets>(
    ui: &mut Ui,
    child: &Resolved,
    parent: &Resolved,
    env: &'a Env<'a, A>,
) -> kit::Item<'a> {
    let inherited = env.inner.borrow().last().copied().flatten();
    let own = sheet_style(child, env);
    let grows = child.grow.is_some() || own.as_ref().is_some_and(|style| style.grow.is_some());
    let sized = child.width.is_some() || own.as_ref().is_some_and(|style| style.width.is_some());
    let shared = parent.kind == "row" && grows && !sized;
    let Some(width) = inherited.filter(|_| shared) else {
        return build(ui, child, env);
    };
    let siblings = parent
        .children
        .iter()
        .filter(|other| !is_float(other) && !is_hidden(other, env));
    let count = siblings.clone().count();
    let reserved: f32 = siblings
        .filter(|other| other.key != child.key)
        .map(|other| fixed_width(other, env))
        .sum::<f32>()
        + gap_of(parent, env).unwrap_or(0.0) * count.saturating_sub(1) as f32;
    env.inner
        .borrow_mut()
        .push(Some((width - reserved).max(0.0)));
    let item = build(ui, child, env);
    env.inner.borrow_mut().pop();
    item
}

fn frame<'a>(
    mut item: kit::Item<'a>,
    node: &Resolved,
    view: Vec2,
    style: Option<&crate::theme::stylesheet::Style>,
    parent: Option<f32>,
    bleed: Insets,
    inset: Insets,
) -> kit::Item<'a> {
    let aspect = style.and_then(|style| style.aspect);
    let mut width = node
        .width
        .or(node.width_vw.map(|share| share * view.x))
        .or(style.and_then(|style| style.width))
        .or(style
            .and_then(|style| style.width_vw)
            .map(|share| share * view.x));
    let height = node
        .height
        .or(node.height_vh.map(|share| share * view.y))
        .or(style.and_then(|style| style.height))
        .or(style
            .and_then(|style| style.height_vh)
            .map(|share| share * view.y));
    let mut width = width.or(style.and_then(|style| calc_size(style.width_calc, view, None)));
    let height = height.or(style.and_then(|style| calc_size(style.height_calc, view, None)));
    let mut width = width.map(|width| width + bleed.left + bleed.right);
    let height = height.map(|height| height + bleed.top + bleed.bottom);
    let spans_parent = style.is_some_and(|style| {
        style.width_pct.is_some() || calc_relative(style.width_calc).is_some()
    });
    if aspect.is_some() && height.is_none() && !spans_parent {
        width = width.or(parent);
    }
    if let Some(ratio) = aspect {
        item = item.aspect(ratio);
    }
    if let Some(share) = style
        .and_then(|style| style.width_pct)
        .filter(|_| width.is_none())
    {
        item = item.width_pct(share);
    }
    if let Some(share) = style
        .and_then(|style| style.height_pct)
        .filter(|_| height.is_none())
    {
        item = item.height_pct(share);
    }
    if let Some(expr) = style
        .and_then(|style| calc_relative(style.width_calc))
        .filter(|_| width.is_none())
    {
        item = item.width_rel(crate::geometry::flex::Rel::Calc(
            expr,
            crate::theme::stylesheet::math::Env::at(view, None),
        ));
    }
    if let Some(expr) = style
        .and_then(|style| calc_relative(style.height_calc))
        .filter(|_| height.is_none())
    {
        item = item.height_rel(crate::geometry::flex::Rel::Calc(
            expr,
            crate::theme::stylesheet::math::Env::at(view, None),
        ));
    }
    let intrinsic_image = node.kind == "image" && prop(node, "fit") == "intrinsic";
    if let Some(width) = width.filter(|_| !intrinsic_image) {
        item = item.width(width);
    }
    if let Some(height) = height.filter(|_| !intrinsic_image) {
        item = item.height(height);
    }
    if let Some(max) = style
        .and_then(|style| style.max_width)
        .filter(|_| node.kind != "text")
    {
        item = item.max_width(max);
    }
    if let Some(grow) = node.grow.or(style.and_then(|style| style.grow)) {
        item = item.grow(grow);
    }
    if node.fill {
        item = item.grow(1.0).align_self(FlexAlign::Stretch);
    }
    if let Some(gap) = node.gap.or(style.and_then(|style| style.gap_set)) {
        item = item.gap(gap);
    }
    let padding = node.padding.or(style.and_then(|style| style.padding_box));
    let padding = if inset == Insets::default() {
        padding
    } else {
        let [top, right, bottom, left] = padding.unwrap_or([0.0; 4]);
        Some([
            top + inset.top,
            right + inset.right,
            bottom + inset.bottom,
            left + inset.left,
        ])
    };
    if let Some([top, right, bottom, left]) = padding {
        let insets = Insets {
            left,
            top,
            right,
            bottom,
        };
        let drawn_by_text = node.kind == "text" && !style.is_some_and(style::shaped);
        item = if drawn_by_text {
            layout_items::column(vec![item]).padding(insets)
        } else {
            item.padding(insets)
        };
    }
    let placed = style.and_then(|style| style.place).map(|place| {
        let (cross, main) = if node.kind == "row" {
            (place.vertical, place.horizontal)
        } else {
            (place.horizontal, place.vertical)
        };
        (
            cross,
            main.map(|main| match main {
                Alignment::Center => StyleJustify::Center,
                Alignment::End => StyleJustify::End,
                _ => StyleJustify::Start,
            }),
        )
    });
    if let Some(place) = style.and_then(|style| style.place) {
        let flex = |align: Option<Alignment>| {
            align.map(|align| match align {
                Alignment::Start => FlexAlign::Start,
                Alignment::Center => FlexAlign::Center,
                Alignment::End => FlexAlign::End,
                Alignment::Stretch => FlexAlign::Stretch,
            })
        };
        item = item.placed(flex(place.horizontal), flex(place.vertical));
    }
    let align = node
        .align
        .map(|align| match align {
            Align::Start => Alignment::Start,
            Align::Center => Alignment::Center,
            Align::End => Alignment::End,
            Align::Stretch => Alignment::Stretch,
        })
        .or(style.and_then(|style| style.align))
        .or(placed.and_then(|(cross, _)| cross))
        .or((node.kind == "row").then_some(Alignment::Center));
    if let Some(align) = align {
        item = item.align(match align {
            Alignment::Start => FlexAlign::Start,
            Alignment::Center => FlexAlign::Center,
            Alignment::End => FlexAlign::End,
            Alignment::Stretch => FlexAlign::Stretch,
        });
    }
    let justify = node
        .justify
        .map(|justify| match justify {
            Justify::Start => StyleJustify::Start,
            Justify::Center => StyleJustify::Center,
            Justify::End => StyleJustify::End,
            Justify::SpaceBetween => StyleJustify::SpaceBetween,
            Justify::SpaceAround => StyleJustify::SpaceAround,
            Justify::SpaceEvenly => StyleJustify::SpaceEvenly,
        })
        .or(style.and_then(|style| style.justify))
        .or(placed.and_then(|(_, main)| main));
    if let Some(justify) = justify {
        item = item.justify(match justify {
            StyleJustify::Start => FlexJustify::Start,
            StyleJustify::Center => FlexJustify::Center,
            StyleJustify::End => FlexJustify::End,
            StyleJustify::SpaceBetween => FlexJustify::SpaceBetween,
            StyleJustify::SpaceAround => FlexJustify::SpaceAround,
            StyleJustify::SpaceEvenly => FlexJustify::SpaceEvenly,
        });
    }
    item
}

fn spacer<'a>(node: &Resolved) -> kit::Item<'a> {
    match node.width.or(node.height) {
        Some(px) if node.grow.is_none() => layout_items::gap(px),
        _ => layout_items::fill(),
    }
}

fn prop<'a>(node: &'a Resolved, key: &str) -> std::borrow::Cow<'a, str> {
    match node.props.get(key) {
        Some(Value::String(text)) => std::borrow::Cow::Borrowed(text.as_str()),
        Some(Value::Bool(true)) => std::borrow::Cow::Borrowed("true"),
        Some(Value::Bool(false)) => std::borrow::Cow::Borrowed("false"),
        Some(other) => std::borrow::Cow::Owned(fluxa_skin::display(other)),
        None => std::borrow::Cow::Borrowed(""),
    }
}

fn input<'a, A: HomeAssets>(ui: &mut Ui, node: &Resolved, env: &'a Env<'a, A>) -> kit::Item<'a> {
    let field = prop(node, "key").into_owned();
    let hint = prop(node, "placeholder").into_owned();
    let value = prop(node, "value").into_owned();
    let kind = match &*prop(node, "kind") {
        "search" => InputKind::Search,
        "password" => InputKind::Password,
        "url" => InputKind::Url,
        "number" => InputKind::Number { secret: false },
        "multiline" => InputKind::Multiline,
        _ => InputKind::Text,
    };
    let fixed = node.width;
    let stretch = node.fill || node.grow.is_some();
    let tall = node.height;
    let target = Some(&*field)
        .filter(|field| !field.is_empty())
        .and_then(|field| env.claim_field(&node.key, field, kind));
    let layout = env.layout;
    kit::widget(ui, move |ui| {
        let width = fixed.unwrap_or_else(|| {
            if stretch && !kit::probing() {
                ui.available_width()
            } else if stretch {
                crate::vars::px("screen-control-height") * 3.0
            } else {
                crate::vars::px("horizontal-card-width")
            }
        });
        let mut text = value.clone();
        let response = if matches!(kind, InputKind::Search) {
            crate::widgets::components::search_field(
                ui,
                &mut text,
                &hint,
                width,
                crate::vars::px("screen-control-height") + 4.0,
            )
        } else if let (InputKind::Multiline, Some(height)) = (kind, tall) {
            crate::widgets::components::text_area(ui, &mut text, &hint, Vec2::new(width, height))
        } else {
            crate::widgets::components::text_input(ui, &mut text, &hint, width, kind)
        };
        let Some(node) = target.filter(|_| !kit::probing()) else {
            return;
        };
        response.clone().focus_node(ui, node);
        if matches!(field.as_str(), "welcomeEmail" | "welcomePassword") {
            crate::widgets::components::bind_mounted_field(ui, &response, node);
        }
        crate::widgets::components::take_field_focus(ui, &field, &response, text.chars().count());
        let field = ui.min_rect();
        crate::widgets::components::hug(ui.ctx(), node, Some((field, field.height() * 0.5)));
        if response.changed() {
            let mut layout = layout.borrow_mut();
            layout.text_input = Some(text);
            layout.text_input_node = Some(node);
        }
    })
}
