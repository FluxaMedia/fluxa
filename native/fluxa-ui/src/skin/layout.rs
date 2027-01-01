use super::grid::{Cell, GridRules, Tracks};
use crate::geometry::flex::Insets;
use crate::gfx::{Pos2, Rect, Vec2};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;
use taffy::prelude::*;

#[derive(Default)]
pub(super) struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(*byte)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }

    fn write_usize(&mut self, value: usize) {
        self.0 = (value as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

pub(super) type IdMap<V> = HashMap<usize, V, BuildHasherDefault<IdHasher>>;
pub(super) type Placed = IdMap<Rect>;
type NodeMap<V> = HashMap<NodeId, V, BuildHasherDefault<IdHasher>>;

#[derive(Clone)]
pub(super) struct Measure {
    key: u64,
    run: Arc<dyn Fn(Option<f32>) -> Vec2 + Send + Sync>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Leaf,
    Row,
    Column,
    Stack,
    Grid,
}

#[derive(Clone, Copy)]
enum Length {
    Auto,
    Px(f32),
    Share(f32),
}

impl From<Length> for Dimension {
    fn from(length: Length) -> Self {
        match length {
            Length::Auto => Dimension::auto(),
            Length::Px(px) => Dimension::length(px),
            Length::Share(share) => Dimension::percent(share),
        }
    }
}

fn bound(px: Option<f32>) -> LengthPercentageAuto {
    px.map_or(LengthPercentageAuto::auto(), LengthPercentageAuto::length)
}

#[derive(Clone)]
pub(super) struct Spec {
    kind: Kind,
    id: Option<usize>,
    size: Size<Length>,
    min_size: Size<Option<f32>>,
    max_size: Size<Option<f32>>,
    measure: Option<Measure>,
    aspect: Option<f32>,
    grow: f32,
    shrink: f32,
    margin: Insets,
    padding: Insets,
    gap: f32,
    gaps: (Option<f32>, Option<f32>),
    wrap: bool,
    basis: Option<f32>,
    absolute: bool,
    offsets: [Option<f32>; 4],
    align: Option<AlignItems>,
    justify: Option<JustifyContent>,
    align_self: Option<AlignSelf>,
    placement: (Option<AlignSelf>, Option<AlignSelf>),
    tracks: Option<GridRules>,
    cell: Option<(Cell, Option<AlignSelf>)>,
    children: Arc<Vec<Spec>>,
}

impl Spec {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            id: None,
            size: Size {
                width: Length::Auto,
                height: Length::Auto,
            },
            min_size: Size {
                width: None,
                height: None,
            },
            max_size: Size {
                width: None,
                height: None,
            },
            measure: None,
            aspect: None,
            grow: 0.0,
            shrink: 1.0,
            margin: Insets::default(),
            padding: Insets::default(),
            gap: 0.0,
            gaps: (None, None),
            wrap: false,
            basis: None,
            absolute: false,
            offsets: [None; 4],
            align: None,
            justify: None,
            align_self: None,
            placement: (None, None),
            tracks: None,
            cell: None,
            children: Arc::default(),
        }
    }

    fn container(kind: Kind, children: impl IntoIterator<Item = Spec>) -> Self {
        let mut spec = Self::new(kind);
        spec.children = Arc::new(children.into_iter().collect());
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

    pub fn grid(rules: GridRules, children: impl IntoIterator<Item = Spec>) -> Self {
        let mut spec = Self::container(Kind::Grid, children);
        spec.tracks = Some(rules);
        spec
    }

    pub fn cell(mut self, cell: Cell, justify: Option<AlignSelf>) -> Self {
        self.cell = Some((cell, justify));
        self
    }

    pub fn leaf(size: Vec2) -> Self {
        let key = (u64::from(size.x.to_bits()) << 32) | u64::from(size.y.to_bits());
        Self::measured(key, move |_| size)
    }

    pub fn measured(key: u64, measure: impl Fn(Option<f32>) -> Vec2 + Send + Sync + 'static) -> Self {
        let mut spec = Self::new(Kind::Leaf);
        spec.measure = Some(Measure {
            key,
            run: Arc::new(measure),
        });
        spec
    }

    pub fn id(mut self, id: usize) -> Self {
        self.id = Some(id);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.size.width = Length::Px(width);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.size.height = Length::Px(height);
        self
    }

    pub fn width_pct(mut self, share: f32) -> Self {
        self.size.width = Length::Share(share.max(0.0));
        self
    }

    pub fn height_pct(mut self, share: f32) -> Self {
        self.size.height = Length::Share(share.max(0.0));
        self
    }

    pub fn aspect(mut self, ratio: f32) -> Self {
        self.aspect = Some(ratio).filter(|ratio| *ratio > 0.0);
        self
    }

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_size.width = Some(width);
        self
    }

    pub fn min_height(mut self, height: f32) -> Self {
        self.min_size.height = Some(height);
        self
    }

    pub fn max_width(mut self, width: f32) -> Self {
        self.max_size.width = Some(width);
        self
    }

    pub fn max_height(mut self, height: f32) -> Self {
        self.max_size.height = Some(height);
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

    pub fn gaps(mut self, row: Option<f32>, column: Option<f32>) -> Self {
        self.gaps = (row, column);
        self
    }

    pub fn positioned(mut self, absolute: bool, offsets: [Option<f32>; 4]) -> Self {
        self.absolute = absolute;
        self.offsets = offsets;
        self
    }

    pub fn basis(mut self, basis: f32) -> Self {
        self.basis = Some(basis);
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

    pub fn solve(self, bounds: Rect) -> Placed {
        Solver::default().solve(self, bounds)
    }

    fn style(&self, parent: Option<Kind>) -> Style {
        let kind = self.kind;
        let mut style = Style {
            size: Size {
                width: self.size.width.into(),
                height: self.size.height.into(),
            },
            min_size: Size {
                width: bound(self.min_size.width),
                height: bound(self.min_size.height),
            },
            max_size: Size {
                width: bound(self.max_size.width),
                height: bound(self.max_size.height),
            },
            aspect_ratio: self.aspect,
            flex_grow: self.grow,
            flex_shrink: self.shrink,
            margin: rect_of(self.margin, |value| LengthPercentageAuto::length(value)),
            padding: rect_of(self.padding, |value| LengthPercentage::length(value)),
            gap: Size {
                width: LengthPercentage::length(self.gaps.1.unwrap_or(self.gap).max(0.0)),
                height: LengthPercentage::length(self.gaps.0.unwrap_or(self.gap).max(0.0)),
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
            Kind::Grid => {
                style.display = Display::Grid;
                if let Some(tracks) = self.tracks.as_ref().map(Tracks::of) {
                    style.grid_template_columns = tracks.columns;
                    style.grid_template_rows = tracks.rows;
                    style.grid_auto_columns = tracks.auto_columns;
                    style.grid_auto_rows = tracks.auto_rows;
                    style.grid_auto_flow = tracks.flow;
                    style.justify_items = tracks.justify_items.unwrap_or(AlignItems::NORMAL);
                }
            }
        }
        if let Some(basis) = self.basis {
            style.flex_basis = taffy::Dimension::length(basis);
        }
        if self.absolute {
            style.position = Position::Absolute;
        }
        let [top, right, bottom, left] = self.offsets.map(|offset| match offset {
            Some(px) => LengthPercentageAuto::length(px),
            None => LengthPercentageAuto::auto(),
        });
        style.inset = taffy::Rect {
            left,
            right,
            top,
            bottom,
        };
        match parent {
            Some(Kind::Stack) => {
                style.grid_row = line(1);
                style.grid_column = line(1);
                style.justify_self = self.placement.0.or(self.align_self);
                style.align_self = self.placement.1;
                if style.max_size.width.is_auto() && self.margin.left >= 0.0 && self.margin.right >= 0.0 {
                    style.max_size.width = LengthPercentageAuto::percent(1.0);
                }
                if self.grow > 0.0 {
                    style.justify_self = Some(AlignSelf::STRETCH);
                    style.align_self = Some(AlignSelf::STRETCH);
                }
            }
            Some(Kind::Grid) => {
                style.align_self = self.align_self;
                if let Some(((column, row), justify)) = &self.cell {
                    style.grid_column = column.clone();
                    style.grid_row = row.clone();
                    style.justify_self = *justify;
                }
            }
            _ => style.align_self = self.align_self,
        }
        style
    }
}

pub(super) struct Solver {
    tree: TaffyTree<Measure>,
    root: Option<NodeId>,
    ids: NodeMap<usize>,
    synced: NodeMap<Arc<Vec<Spec>>>,
}

impl Default for Solver {
    fn default() -> Self {
        let mut tree = TaffyTree::new();
        tree.disable_rounding();
        Self {
            tree,
            root: None,
            ids: NodeMap::default(),
            synced: NodeMap::default(),
        }
    }
}

impl Solver {
    pub fn solve(&mut self, spec: Spec, bounds: Rect) -> Placed {
        let root = self.sync(self.root, &spec, None);
        self.root = Some(root);
        let _ = self.tree.compute_layout_with_measure(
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
        let mut rects = Placed::with_capacity_and_hasher(self.ids.len(), Default::default());
        collect(&self.tree, root, bounds.min, &self.ids, &mut rects);
        rects
    }

    fn sync(&mut self, existing: Option<NodeId>, spec: &Spec, parent: Option<Kind>) -> NodeId {
        let style = spec.style(parent);
        let leaf = spec.measure.is_some();
        let kept = existing.filter(|node| self.tree.get_node_context(*node).is_some() == leaf);
        if kept.is_none()
            && let Some(node) = existing
        {
            self.discard(node);
        }
        let kind = spec.kind;
        let id = spec.id;
        let node = match (kept, spec.measure.clone()) {
            (Some(node), measure) => {
                if self.tree.style(node).ok() != Some(&style) {
                    let _ = self.tree.set_style(node, style);
                }
                match measure {
                    Some(measure) => {
                        let stale = self
                            .tree
                            .get_node_context(node)
                            .is_none_or(|old| old.key != measure.key);
                        if stale {
                            let _ = self.tree.set_node_context(node, Some(measure));
                        }
                    }
                    None => self.sync_children(node, &spec.children, kind),
                }
                node
            }
            (None, Some(measure)) => self
                .tree
                .new_leaf_with_context(style, measure)
                .expect("taffy node"),
            (None, None) => {
                let node = self.tree.new_with_children(style, &[]).expect("taffy node");
                self.sync_children(node, &spec.children, kind);
                node
            }
        };
        match id {
            Some(id) => {
                self.ids.insert(node, id);
            }
            None => {
                self.ids.remove(&node);
            }
        }
        node
    }

    fn sync_children(&mut self, node: NodeId, children: &Arc<Vec<Spec>>, kind: Kind) {
        if self.synced.get(&node).is_some_and(|old| Arc::ptr_eq(old, children)) {
            return;
        }
        self.synced.insert(node, children.clone());
        let old = self.tree.children(node).expect("taffy children");
        let mut pool: Vec<Option<NodeId>> = old.iter().copied().map(Some).collect();
        let mut by_id = IdMap::<usize>::default();
        for (index, child) in old.iter().enumerate() {
            if let Some(id) = self.ids.get(child) {
                by_id.entry(*id).or_insert(index);
            }
        }
        let mut cursor = 0;
        let mut next = Vec::with_capacity(children.len());
        for child in children.iter() {
            let slot = match child.id {
                Some(id) => by_id.get(&id).copied().filter(|index| pool[*index].is_some()),
                None => {
                    while cursor < pool.len()
                        && pool[cursor].is_none_or(|node| self.ids.contains_key(&node))
                    {
                        cursor += 1;
                    }
                    (cursor < pool.len()).then_some(cursor)
                }
            };
            let reuse = slot.and_then(|index| pool[index].take());
            next.push(self.sync(reuse, child, Some(kind)));
        }
        for node in pool.into_iter().flatten() {
            self.discard(node);
        }
        if next != old {
            let _ = self.tree.set_children(node, &next);
        }
    }

    fn discard(&mut self, node: NodeId) {
        let children = self.tree.children(node).unwrap_or_default();
        let _ = self.tree.remove(node);
        self.ids.remove(&node);
        self.synced.remove(&node);
        for child in children {
            self.discard(child);
        }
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
    let size = (measure.run)(width);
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
    ids: &NodeMap<usize>,
    into: &mut Placed,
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
    fn percent_wide_shaped_box_counts_toward_the_height_above_it() {
        let card = || {
            Spec::column([Spec::stack([Spec::leaf(Vec2::new(40.0, 20.0))])
                .width_pct(1.0)
                .aspect(2.0)
                .id(2)])
            .width(300.0)
        };
        let rects = Spec::column([Spec::column([Spec::row([card()]).wrap()]).id(1)])
            .width(600.0)
            .solve(bounds(600.0, 100.0));
        assert_eq!(rects[&2].height(), 150.0);
        assert_eq!(rects[&1].height(), 150.0);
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
    fn crowded_row_leaves_a_box_its_min_width() {
        let rects = Spec::row([
            Spec::column([]).width(104.0).height(10.0).min_width(104.0).id(1),
            Spec::column([]).width(400.0).height(10.0).id(2),
        ])
        .width(300.0)
        .solve(bounds(300.0, 10.0));
        assert_eq!(rects[&1].width(), 104.0);
        assert!(rects[&2].width() < 400.0);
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

    fn shelf(heights: &[f32]) -> Spec {
        Spec::column(
            heights
                .iter()
                .enumerate()
                .map(|(index, height)| Spec::leaf(Vec2::new(40.0, *height)).id(index + 1)),
        )
        .width(200.0)
    }

    #[test]
    fn kept_tree_matches_a_fresh_solve_after_edits() {
        let mut kept = Solver::default();
        let view = bounds(200.0, 400.0);
        for heights in [
            vec![10.0, 20.0, 30.0],
            vec![10.0, 25.0, 30.0],
            vec![10.0, 25.0],
            vec![5.0, 10.0, 25.0, 40.0],
        ] {
            let incremental = kept.solve(shelf(&heights), view);
            let fresh = shelf(&heights).solve(view);
            assert_eq!(incremental, fresh);
        }
    }

    #[test]
    fn untouched_leaves_are_not_remeasured() {
        let mut kept = Solver::default();
        let view = bounds(200.0, 400.0);
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let build = |tail: f32| {
            let counted = calls.clone();
            Spec::column([
                Spec::measured(7, move |_| {
                    counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    Vec2::new(30.0, 30.0)
                })
                .id(1),
                Spec::leaf(Vec2::new(10.0, tail)).id(2),
            ])
            .width(200.0)
        };
        kept.solve(build(10.0), view);
        let first = calls.load(std::sync::atomic::Ordering::Relaxed);
        kept.solve(build(20.0), view);
        assert!(calls.load(std::sync::atomic::Ordering::Relaxed) - first < first);
    }
}
