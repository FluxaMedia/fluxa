use crate::geometry::flex::Insets;
use crate::gfx::{Pos2, Rect, Vec2};
use std::collections::HashMap;
use std::rc::Rc;
use taffy::prelude::*;

pub(super) type Measure = Rc<dyn Fn(Option<f32>) -> Vec2>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Leaf,
    Row,
    Column,
    Stack,
}

pub(super) struct Spec {
    kind: Kind,
    id: Option<usize>,
    size: Size<Dimension>,
    min_size: Size<LengthPercentageAuto>,
    max_size: Size<LengthPercentageAuto>,
    measure: Option<Measure>,
    grow: f32,
    shrink: f32,
    margin: Insets,
    padding: Insets,
    gap: f32,
    wrap: bool,
    align: Option<AlignItems>,
    justify: Option<JustifyContent>,
    align_self: Option<AlignSelf>,
    placement: (Option<AlignSelf>, Option<AlignSelf>),
    children: Vec<Spec>,
}

impl Spec {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            id: None,
            size: Size::AUTO,
            min_size: Size::AUTO,
            max_size: Size::AUTO,
            measure: None,
            grow: 0.0,
            shrink: 1.0,
            margin: Insets::default(),
            padding: Insets::default(),
            gap: 0.0,
            wrap: false,
            align: None,
            justify: None,
            align_self: None,
            placement: (None, None),
            children: Vec::new(),
        }
    }

    fn container(kind: Kind, children: impl IntoIterator<Item = Spec>) -> Self {
        let mut spec = Self::new(kind);
        spec.children = children.into_iter().collect();
        spec
    }

    pub fn row(children: impl IntoIterator<Item = Spec>) -> Self {
        Self::container(Kind::Row, children)
    }

    pub fn column(children: impl IntoIterator<Item = Spec>) -> Self {
        Self::container(Kind::Column, children)
    }

    pub fn stack(children: impl IntoIterator<Item = Spec>) -> Self {
        Self::container(Kind::Stack, children)
    }

    pub fn leaf(size: Vec2) -> Self {
        Self::measured(move |_| size)
    }

    pub fn measured(measure: impl Fn(Option<f32>) -> Vec2 + 'static) -> Self {
        let mut spec = Self::new(Kind::Leaf);
        spec.measure = Some(Rc::new(measure));
        spec
    }

    pub fn id(mut self, id: usize) -> Self {
        self.id = Some(id);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.size.width = Dimension::length(width);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.size.height = Dimension::length(height);
        self
    }

    pub fn width_pct(mut self, share: f32) -> Self {
        self.size.width = Dimension::percent(share.max(0.0));
        self
    }

    pub fn height_pct(mut self, share: f32) -> Self {
        self.size.height = Dimension::percent(share.max(0.0));
        self
    }

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_size.width = LengthPercentageAuto::length(width);
        self
    }

    pub fn max_width(mut self, width: f32) -> Self {
        self.max_size.width = LengthPercentageAuto::length(width);
        self
    }

    pub fn grow(mut self, grow: f32) -> Self {
        self.grow = grow;
        self
    }

    pub fn shrink(mut self, shrink: f32) -> Self {
        self.shrink = shrink.max(0.0);
        self
    }

    pub fn margin(mut self, margin: Insets) -> Self {
        self.margin = margin;
        self
    }

    pub fn padding(mut self, padding: Insets) -> Self {
        self.padding = padding;
        self
    }

    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap.max(0.0);
        self
    }

    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }

    pub fn align(mut self, align: AlignItems) -> Self {
        self.align = Some(align);
        self
    }

    pub fn justify(mut self, justify: JustifyContent) -> Self {
        self.justify = Some(justify);
        self
    }

    pub fn align_self(mut self, align: AlignSelf) -> Self {
        self.align_self = Some(align);
        self
    }

    pub fn placed(mut self, horizontal: Option<AlignSelf>, vertical: Option<AlignSelf>) -> Self {
        self.placement = (horizontal, vertical);
        self
    }

    pub fn solve(self, bounds: Rect) -> HashMap<usize, Rect> {
        let mut tree: TaffyTree<Measure> = TaffyTree::new();
        tree.disable_rounding();
        let mut ids = HashMap::new();
        let root = self.build(&mut tree, None, &mut ids);
        let _ = tree.compute_layout_with_measure(
            root,
            Size {
                width: AvailableSpace::Definite(bounds.width()),
                height: AvailableSpace::Definite(bounds.height()),
            },
            |input, _, context, style| {
                taffy::compute_leaf_layout(
                    input,
                    style,
                    |_, _| 0.0,
                    |known, available| measure(known, available, context),
                )
            },
        );
        let mut rects = HashMap::new();
        collect(&tree, root, bounds.min, &ids, &mut rects);
        rects
    }

    fn build(
        self,
        tree: &mut TaffyTree<Measure>,
        parent: Option<Kind>,
        ids: &mut HashMap<NodeId, usize>,
    ) -> NodeId {
        let kind = self.kind;
        let mut style = Style {
            size: self.size,
            min_size: self.min_size,
            max_size: self.max_size,
            flex_grow: self.grow,
            flex_shrink: self.shrink,
            margin: rect_of(self.margin, |value| LengthPercentageAuto::length(value)),
            padding: rect_of(self.padding, |value| LengthPercentage::length(value)),
            gap: Size {
                width: LengthPercentage::length(self.gap),
                height: LengthPercentage::length(self.gap),
            },
            align_items: self.align.unwrap_or(AlignItems::NORMAL),
            justify_content: self.justify.unwrap_or(JustifyContent::NORMAL),
            ..Style::default()
        };
        match kind {
            Kind::Leaf => {}
            Kind::Row | Kind::Column => {
                style.display = Display::Flex;
                style.flex_direction = if kind == Kind::Row {
                    FlexDirection::Row
                } else {
                    FlexDirection::Column
                };
                if self.wrap {
                    style.flex_wrap = FlexWrap::Wrap;
                }
            }
            Kind::Stack => {
                style.display = Display::Grid;
                style.grid_template_columns = vec![minmax(length(0.0), fr(1.0))];
                style.grid_template_rows = vec![minmax(length(0.0), fr(1.0))];
                style.justify_items = AlignItems::START;
                style.align_items = AlignItems::START;
            }
        }
        match parent {
            Some(Kind::Stack) => {
                style.grid_row = line(1);
                style.grid_column = line(1);
                style.justify_self = self.placement.0.or(self.align_self);
                style.align_self = self.placement.1;
                if self.grow > 0.0 {
                    style.justify_self = Some(AlignSelf::STRETCH);
                    style.align_self = Some(AlignSelf::STRETCH);
                }
            }
            _ => style.align_self = self.align_self,
        }
        let children: Vec<NodeId> = self
            .children
            .into_iter()
            .map(|child| child.build(tree, Some(kind), ids))
            .collect();
        let node = match self.measure {
            Some(measure) => tree.new_leaf_with_context(style, measure),
            None => tree.new_with_children(style, &children),
        }
        .expect("taffy node");
        if let Some(id) = self.id {
            ids.insert(node, id);
        }
        node
    }
}

fn measure(
    known: Size<Option<f32>>,
    available: Size<AvailableSpace>,
    context: Option<&mut Measure>,
) -> Size<f32> {
    let Some(measure) = context else {
        return Size::ZERO;
    };
    let width = known.width.or(match available.width {
        AvailableSpace::Definite(width) => Some(width),
        AvailableSpace::MinContent => Some(0.0),
        AvailableSpace::MaxContent => None,
    });
    let size = measure(width);
    Size {
        width: known.width.unwrap_or(size.x),
        height: known.height.unwrap_or(size.y),
    }
}

fn rect_of<T: Copy>(insets: Insets, make: impl Fn(f32) -> T) -> taffy::Rect<T> {
    taffy::Rect {
        left: make(insets.left),
        right: make(insets.right),
        top: make(insets.top),
        bottom: make(insets.bottom),
    }
}

fn collect(
    tree: &TaffyTree<Measure>,
    node: NodeId,
    origin: Pos2,
    ids: &HashMap<NodeId, usize>,
    into: &mut HashMap<usize, Rect>,
) {
    let layout = tree.layout(node).expect("taffy layout");
    let min = origin + Vec2::new(layout.location.x, layout.location.y);
    if let Some(id) = ids.get(&node) {
        into.entry(*id).or_insert(Rect::from_min_size(
            min,
            Vec2::new(layout.size.width, layout.size.height),
        ));
    }
    for child in tree.children(node).expect("taffy children") {
        collect(tree, child, min, ids, into);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(width: f32, height: f32) -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(width, height))
    }

    #[test]
    fn childless_column_keeps_its_height() {
        let rects = Spec::column([
            Spec::column([]).height(120.0).shrink(0.0).id(1),
            Spec::column([]).height(80.0).shrink(0.0).id(2),
        ])
        .width(300.0)
        .height(200.0)
        .solve(bounds(300.0, 200.0));
        assert_eq!(rects[&1].height(), 120.0);
        assert_eq!(rects[&2].min.y, 120.0);
    }

    #[test]
    fn negative_margin_pulls_the_next_sibling_up() {
        let rects = Spec::column([
            Spec::leaf(Vec2::new(10.0, 100.0)).id(1),
            Spec::leaf(Vec2::new(10.0, 50.0))
                .margin(Insets {
                    left: 0.0,
                    right: 0.0,
                    top: -30.0,
                    bottom: 0.0,
                })
                .id(2),
        ])
        .solve(bounds(300.0, 400.0));
        assert_eq!(rects[&2].min.y, 70.0);
    }

    #[test]
    fn stack_places_children_in_their_corners() {
        let rects = Spec::stack([
            Spec::leaf(Vec2::new(20.0, 10.0))
                .placed(Some(AlignSelf::END), Some(AlignSelf::END))
                .id(1),
            Spec::leaf(Vec2::new(5.0, 5.0)).id(2),
        ])
        .width(100.0)
        .height(60.0)
        .solve(bounds(100.0, 60.0));
        assert_eq!(rects[&1].min, Pos2::new(80.0, 50.0));
        assert_eq!(rects[&2].min, Pos2::ZERO);
    }
}
