mod placed;
use placed::*;
pub(crate) use placed::{Pan, Placed};
mod builders;
mod measure;
mod solve;

use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Space {
    S2,
    S4,
    S6,
    S8,
    S10,
    S12,
    S14,
    S16,
    S20,
    S24,
    S32,
    S48,
}

impl Space {
    pub fn px(self) -> f32 {
        crate::geometry::metrics::theme().space[self as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Radius {
    Md,
    Sheet,
}

impl Radius {
    pub fn px(self) -> f32 {
        crate::geometry::metrics::theme().radius[self as usize]
    }

    pub fn corner(self) -> u8 {
        self.px().round().clamp(0.0, 255.0) as u8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IconSize {
    Sm,
    Md,
    Xl,
}

impl IconSize {
    pub fn px(self) -> f32 {
        crate::geometry::metrics::theme().icon[self as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Weight {
    Regular,
    Medium,
    Bold,
}

impl Weight {
    pub fn font(self, size: f32) -> FontId {
        match self {
            Weight::Regular => crate::render::fonts::regular(size),
            Weight::Medium => crate::render::fonts::medium(size),
            Weight::Bold => crate::render::fonts::bold(size),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Insets {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Insets {
    pub fn all(value: f32) -> Self {
        Self::xy(value, value)
    }

    pub fn xy(x: f32, y: f32) -> Self {
        Self {
            left: x,
            top: y,
            right: x,
            bottom: y,
        }
    }

    fn width(self) -> f32 {
        self.left + self.right
    }

    fn height(self) -> f32 {
        self.top + self.bottom
    }

    fn shrink(self, rect: Rect) -> Rect {
        let min = Pos2::new(rect.left() + self.left, rect.top() + self.top);
        let max = Pos2::new(
            (rect.right() - self.right).max(min.x),
            (rect.bottom() - self.bottom).max(min.y),
        );
        Rect::from_min_max(min, max)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Align {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Justify {
    Start,
    Center,
    End,
    SpaceAround,
    SpaceBetween,
    SpaceEvenly,
}

#[derive(Clone)]
pub(crate) struct Measure(std::rc::Rc<dyn Fn(Option<f32>) -> Vec2>);

impl std::fmt::Debug for Measure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Measure")
    }
}

#[derive(Clone, Debug)]
enum Kind {
    Leaf(Vec2),
    Text(Measure),
    Flex(Axis),
    Stack(Align2),
}

#[derive(Clone, Copy, Default, Debug)]
struct Memo {
    border: Option<Vec2>,
    min: Option<Vec2>,
    width_dependent: Option<bool>,
}

thread_local! {
    static SOLVING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn memoising() -> bool {
    SOLVING.with(|depth| depth.get() > 0)
}

#[derive(Clone, Debug)]
pub(crate) enum Rel {
    Share(f32),
    Calc(
        std::sync::Arc<crate::theme::stylesheet::math::Expr>,
        crate::theme::stylesheet::math::Env,
    ),
}

impl Rel {
    fn at(&self, basis: f32) -> f32 {
        match self {
            Rel::Share(share) => basis * share,
            Rel::Calc(expr, env) => expr
                .eval(&crate::theme::stylesheet::math::Env {
                    percent: Some(basis),
                    ..*env
                })
                .unwrap_or(0.0),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    id: Option<usize>,
    kind: Kind,
    width: Option<f32>,
    height: Option<f32>,
    width_rel: Option<Rel>,
    height_rel: Option<Rel>,
    percent_basis: Option<Vec2>,
    min_w: Option<f32>,
    min_h: Option<f32>,
    max_w: Option<f32>,
    max_h: Option<f32>,
    aspect: Option<f32>,
    basis: Option<f32>,
    grow: f32,
    shrink: f32,
    align_self: Option<Align>,
    margin: Insets,
    padding: Insets,
    gap: f32,
    line_gap: f32,
    align: Option<Align>,
    justify: Option<Justify>,
    placement: (Option<Align>, Option<Align>),
    wrap: bool,
    pan: Option<u64>,
    children: Vec<Node>,
    memo: std::cell::Cell<Memo>,
}

pub(crate) fn row(children: impl IntoIterator<Item = Node>) -> Node {
    Node::container(Kind::Flex(Axis::Row), children)
}

pub(crate) fn column(children: impl IntoIterator<Item = Node>) -> Node {
    Node::container(Kind::Flex(Axis::Column), children)
}

pub(crate) fn stack(align: Align2, children: impl IntoIterator<Item = Node>) -> Node {
    Node::container(Kind::Stack(align), children)
}

pub(crate) fn leaf(size: Vec2) -> Node {
    Node::new(Kind::Leaf(size))
}

pub(crate) fn anchored(bounds: Rect, align: Align2, size: Vec2, inset: f32) -> Rect {
    let tree = stack(align, [leaf(size).id(0)]).padding(Insets::all(inset));
    tree.solve(bounds)
        .find(0)
        .unwrap_or(Rect::from_min_size(bounds.min, size))
}

pub(crate) fn slot(width: f32) -> Node {
    leaf(Vec2::ZERO).width(width).align_self(Align::Stretch)
}

pub(crate) fn fill() -> Node {
    leaf(Vec2::ZERO).grow(1.0).align_self(Align::Stretch)
}

pub(crate) fn text_size(painter: &crate::gfx::Painter, text: &str, font: &FontId) -> Vec2 {
    painter
        .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
        .size()
}

pub(crate) fn measured(measure: impl Fn(Option<f32>) -> Vec2 + 'static) -> Node {
    Node::new(Kind::Text(Measure(std::rc::Rc::new(measure))))
}

pub(crate) fn text(painter: &crate::gfx::Painter, text: &str, font: &FontId) -> Node {
    leaf(text_size(painter, text, font))
}

thread_local! {
    static MUTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn main(axis: Axis, size: Vec2) -> f32 {
    match axis {
        Axis::Row => size.x,
        Axis::Column => size.y,
    }
}

fn cross(axis: Axis, size: Vec2) -> f32 {
    match axis {
        Axis::Row => size.y,
        Axis::Column => size.x,
    }
}

fn vec(axis: Axis, main: f32, cross: f32) -> Vec2 {
    match axis {
        Axis::Row => Vec2::new(main, cross),
        Axis::Column => Vec2::new(cross, main),
    }
}

impl Node {}

pub(crate) fn paint_text(
    painter: &crate::gfx::Painter,
    slot: Rect,
    text: &str,
    font: &FontId,
    color: Color32,
    align: Align2,
) {
    let fitted = crate::truncate_to_width(painter, text, font, slot.width());
    let anchor = align.pos_in_rect(&slot);
    draw_text(painter, anchor, align, fitted, font.clone(), color, None);
}

pub(crate) fn centered(parent: Rect, size: Vec2) -> Rect {
    anchored(parent, Align2::CENTER_CENTER, size, 0.0)
}

pub(crate) fn scaled(parent: Rect, scale: f32) -> Rect {
    Rect::from_center_size(parent.center(), parent.size() * scale)
}

pub(crate) fn centered_at_x(parent: Rect, x: f32, size: Vec2) -> Rect {
    Rect::from_center_size(Pos2::new(x, parent.center().y), size)
}

pub(crate) fn width_clip(parent: Rect, width: f32) -> Rect {
    Rect::from_min_size(parent.min, Vec2::new(width, parent.height()))
}

pub(crate) fn with_height(parent: Rect, height: f32) -> Rect {
    Rect::from_min_size(parent.min, Vec2::new(parent.width(), height))
}

pub(crate) fn trailing_point(parent: Rect, gap: f32) -> Rect {
    Rect::from_min_size(Pos2::new(parent.max.x + gap, parent.min.y), Vec2::ZERO)
}

#[cfg(test)]
mod tests;
