use super::*;

impl Node {
    pub(super) fn new(kind: Kind) -> Self {
        Self {
            id: None,
            kind,
            width: None,
            height: None,
            width_rel: None,
            height_rel: None,
            percent_basis: None,
            min_w: None,
            min_h: None,
            max_w: None,
            max_h: None,
            aspect: None,
            basis: None,
            grow: 0.0,
            shrink: 1.0,
            align_self: None,
            margin: Insets::default(),
            padding: Insets::default(),
            gap: 0.0,
            line_gap: 0.0,
            align: None,
            justify: None,
            placement: (None, None),
            wrap: false,
            pan: None,
            children: Vec::new(),
            memo: std::cell::Cell::default(),
        }
    }

    pub(super) fn reset_memo(&self) {
        self.memo.set(Memo::default());
        for child in &self.children {
            child.reset_memo();
        }
    }

    pub(super) fn container(kind: Kind, children: impl IntoIterator<Item = Node>) -> Self {
        let mut node = Self::new(kind);
        node.children = children.into_iter().collect();
        node
    }

    pub fn with_children(mut self, children: impl IntoIterator<Item = Node>) -> Self {
        self.children = children.into_iter().collect();
        if let Some(space) = self.percent_basis {
            self.resolve_children(space);
        }
        self
    }

    pub fn percent_of(mut self, space: Vec2) -> Self {
        self.percent_basis = Some(space);
        self
    }

    pub fn id(mut self, id: usize) -> Self {
        self.id = Some(id);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    pub fn width_pct(self, share: f32) -> Self {
        self.width_rel(Rel::Share(share.max(0.0)))
    }

    pub fn height_pct(self, share: f32) -> Self {
        self.height_rel(Rel::Share(share.max(0.0)))
    }

    pub fn width_rel(mut self, rel: Rel) -> Self {
        self.width_rel = Some(rel);
        self
    }

    pub fn height_rel(mut self, rel: Rel) -> Self {
        self.height_rel = Some(rel);
        self
    }

    pub fn min_width(mut self, value: f32) -> Self {
        self.min_w = Some(value);
        self
    }

    pub fn min_height(mut self, value: f32) -> Self {
        self.min_h = Some(value);
        self
    }

    pub fn max_width(mut self, value: f32) -> Self {
        self.max_w = Some(value);
        self
    }

    pub fn aspect(mut self, ratio: f32) -> Self {
        self.aspect = Some(ratio).filter(|ratio| *ratio > 0.0);
        self
    }

    pub fn basis(mut self, value: f32) -> Self {
        self.basis = Some(value);
        self
    }

    pub fn shrink(mut self, shrink: f32) -> Self {
        self.shrink = shrink.max(0.0);
        self
    }

    pub fn align_self(mut self, align: Align) -> Self {
        self.align_self = Some(align);
        self
    }

    pub fn margin(mut self, margin: Insets) -> Self {
        self.margin = margin;
        self
    }

    pub fn grow(mut self, grow: f32) -> Self {
        self.grow = grow;
        self
    }

    pub fn padding(mut self, padding: Insets) -> Self {
        self.padding = padding;
        self
    }

    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap.max(0.0);
        self.line_gap = self.gap;
        self
    }

    pub fn line_gap(mut self, gap: f32) -> Self {
        self.line_gap = gap.max(0.0);
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        self.align = Some(align);
        self
    }

    pub fn justify(mut self, justify: Justify) -> Self {
        self.justify = Some(justify);
        self
    }

    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }

    pub fn placed(mut self, horizontal: Option<Align>, vertical: Option<Align>) -> Self {
        self.placement = (horizontal, vertical);
        self
    }

    pub fn pan(mut self, key: u64) -> Self {
        self.pan = Some(key);
        self
    }
}
