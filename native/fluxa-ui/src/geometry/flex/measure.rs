use super::*;

impl Node {
    pub(super) fn content_size(&self) -> Vec2 {
        match &self.kind {
            Kind::Leaf(size) => *size,
            Kind::Text(measure) => (measure.0)(None),
            Kind::Flex(Axis::Row) if self.wrap && self.width.is_some() => {
                let avail = (self.width.unwrap_or(0.0) - self.padding.width()).max(0.0);
                Vec2::new(avail, self.wrapped_lines_height(avail))
            }
            Kind::Flex(axis) => self.pack(*axis, Node::outer_size),
            Kind::Stack(_) => self
                .children
                .iter()
                .map(Node::outer_size)
                .fold(Vec2::ZERO, |acc, size| acc.max(size)),
        }
    }

    pub(super) fn pack(&self, axis: Axis, size_of: fn(&Node) -> Vec2) -> Vec2 {
        let (mut main_total, mut cross_max) = (0.0, 0.0_f32);
        for child in &self.children {
            let size = size_of(child);
            main_total += main(axis, size);
            cross_max = cross_max.max(cross(axis, size));
        }
        let gaps = self.gap * self.children.len().saturating_sub(1) as f32;
        vec(axis, main_total + gaps, cross_max)
    }

    pub(super) fn wrapped_lines_height(&self, avail: f32) -> f32 {
        let (mut used, mut line_cross, mut total) = (0.0, 0.0_f32, 0.0);
        let mut lines = 0;
        for child in &self.children {
            let size = child.outer_size();
            let needed = if used == 0.0 {
                size.x
            } else {
                used + self.gap + size.x
            };
            if used > 0.0 && needed > avail {
                total += line_cross;
                lines += 1;
                used = size.x;
                line_cross = size.y;
            } else {
                used = needed;
                line_cross = line_cross.max(size.y);
            }
        }
        if !self.children.is_empty() {
            total += line_cross;
            lines += 1;
        }
        total + self.line_gap * (lines.max(1) - 1) as f32
    }

    pub(super) fn width_dependent(&self) -> bool {
        if !memoising() {
            return self.compute_width_dependent();
        }
        let mut memo = self.memo.get();
        if let Some(dependent) = memo.width_dependent {
            return dependent;
        }
        let dependent = self.compute_width_dependent();
        memo.width_dependent = Some(dependent);
        self.memo.set(memo);
        dependent
    }

    pub(super) fn compute_width_dependent(&self) -> bool {
        match &self.kind {
            Kind::Text(_) => true,
            Kind::Flex(Axis::Row) if self.wrap => true,
            Kind::Flex(_) => self.children.iter().any(Node::width_dependent),
            _ => false,
        }
    }

    pub(crate) fn height_for_width(&self, width: f32) -> Option<f32> {
        if self.height.is_some() || !self.width_dependent() {
            return None;
        }
        let border = self
            .width
            .unwrap_or(width - self.margin.width())
            .min(self.max_w.unwrap_or(f32::INFINITY))
            .max(self.min_w.unwrap_or(0.0));
        let inner = (border - self.padding.width()).max(0.0);
        let content = match &self.kind {
            Kind::Text(measure) => (measure.0)(Some(inner)).y,
            Kind::Flex(Axis::Row) if self.wrap => self.wrapped_lines_height(inner),
            Kind::Flex(Axis::Row) => self.row_content_height(inner),
            Kind::Flex(Axis::Column) => self.column_content_height(inner),
            Kind::Leaf(_) | Kind::Stack(_) => return None,
        };
        let height = (content + self.padding.height())
            .min(self.max_h.unwrap_or(f32::INFINITY))
            .max(self.min_h.unwrap_or(0.0));
        Some(height + self.margin.height())
    }

    pub(super) fn row_content_height(&self, inner: f32) -> f32 {
        let line: Vec<usize> = (0..self.children.len()).collect();
        let (lengths, _) = self.flex_lengths(Axis::Row, &line, inner, f32::INFINITY);
        self.children
            .iter()
            .zip(lengths)
            .map(|(child, length)| {
                child
                    .height_for_width(length)
                    .unwrap_or_else(|| child.outer_size().y)
            })
            .fold(0.0, f32::max)
    }

    pub(super) fn column_content_height(&self, inner: f32) -> f32 {
        let gaps = self.gap * self.children.len().saturating_sub(1) as f32;
        let total: f32 = self
            .children
            .iter()
            .map(|child| {
                child
                    .height_for_width(self.cross_width(child, inner))
                    .unwrap_or_else(|| child.outer_size().y)
            })
            .sum();
        total + gaps
    }

    pub(super) fn cross_width(&self, child: &Node, avail: f32) -> f32 {
        let align = child.align_self.or(self.align).unwrap_or(Align::Stretch);
        if align == Align::Stretch && child.width.is_none() && child.aspect.is_none() {
            avail
        } else {
            child.outer_size().x.min(avail)
        }
    }

    pub(super) fn min_content(&self) -> Vec2 {
        match &self.kind {
            Kind::Leaf(size) => *size,
            Kind::Text(measure) => (measure.0)(Some(0.0)),
            Kind::Flex(_) if self.wrap => self
                .children
                .iter()
                .map(Node::min_outer)
                .fold(Vec2::ZERO, |acc, size| acc.max(size)),
            Kind::Flex(axis) => self.pack(*axis, Node::min_outer),
            Kind::Stack(_) => self
                .children
                .iter()
                .map(Node::min_outer)
                .fold(Vec2::ZERO, |acc, size| acc.max(size)),
        }
    }

    pub(super) fn min_outer(&self) -> Vec2 {
        if !memoising() {
            return self.compute_min_outer();
        }
        let mut memo = self.memo.get();
        if let Some(size) = memo.min {
            return size;
        }
        let size = self.compute_min_outer();
        memo.min = Some(size);
        self.memo.set(memo);
        size
    }

    pub(super) fn compute_min_outer(&self) -> Vec2 {
        let content = self.min_content();
        let padded = Vec2::new(
            content.x + self.padding.width(),
            content.y + self.padding.height(),
        );
        let x = match (self.min_w, self.width) {
            (Some(min), _) => min,
            (None, Some(width)) => width.min(padded.x),
            (None, None) => padded.x,
        };
        let y = match (self.min_h, self.height) {
            (Some(min), _) => min,
            (None, Some(height)) => height.min(padded.y),
            (None, None) => padded.y,
        };
        Vec2::new(x + self.margin.width(), y + self.margin.height())
    }

    pub(super) fn border_size(&self) -> Vec2 {
        if !memoising() {
            return self.compute_border_size();
        }
        let mut memo = self.memo.get();
        if let Some(size) = memo.border {
            return size;
        }
        let size = self.compute_border_size();
        memo.border = Some(size);
        self.memo.set(memo);
        size
    }

    pub(super) fn compute_border_size(&self) -> Vec2 {
        let content = self.content_size();
        let padded = Vec2::new(
            content.x + self.padding.width(),
            content.y + self.padding.height(),
        );
        let clamp_w = |w: f32| {
            w.min(self.max_w.unwrap_or(f32::INFINITY))
                .max(self.min_w.unwrap_or(0.0))
        };
        let clamp_h = |h: f32| {
            h.min(self.max_h.unwrap_or(f32::INFINITY))
                .max(self.min_h.unwrap_or(0.0))
        };
        match (self.aspect, self.width, self.height) {
            (Some(ratio), Some(width), None) => {
                let w = clamp_w(width);
                Vec2::new(w, clamp_h(w / ratio))
            }
            (Some(ratio), None, Some(height)) => {
                let h = clamp_h(height);
                Vec2::new(clamp_w(h * ratio), h)
            }
            _ => Vec2::new(
                clamp_w(self.width.unwrap_or(padded.x)),
                clamp_h(self.height.unwrap_or(padded.y)),
            ),
        }
    }

    pub fn grows(&self) -> bool {
        self.grow > 0.0 || self.children.iter().any(Node::grows)
    }

    pub fn grows_across_children(&self) -> bool {
        self.grow > 0.0 || self.children.iter().any(|child| child.grow > 0.0)
    }

    pub fn outer_size(&self) -> Vec2 {
        crate::util::stats::count(&crate::util::stats::OUTER_CALLS);
        let border = self.border_size();
        Vec2::new(
            border.x + self.margin.width(),
            border.y + self.margin.height(),
        )
    }
}
