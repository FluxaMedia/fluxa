use super::*;

impl Node {
    pub(super) fn span(&self, axis: Axis) -> (f32, f32, f32) {
        crate::util::stats::count(&crate::util::stats::SPAN_CALLS);
        let outer = main(axis, self.outer_size());
        let margin = main(axis, Vec2::new(self.margin.width(), self.margin.height()));
        let base = match self.basis {
            Some(basis) => basis + margin,
            None => outer,
        };
        let min = main(axis, self.min_outer()).min(base);
        let max = match axis {
            Axis::Row => self.max_w,
            Axis::Column => self.max_h,
        }
        .map_or(f32::INFINITY, |max| max + margin);
        (base, min, max.max(base).max(min))
    }

    pub fn solve(&self, bounds: Rect) -> Placed {
        let timer = crate::util::stats::start();
        crate::util::stats::count(&crate::util::stats::SOLVES);
        self.reset_memo();
        SOLVING.with(|depth| depth.set(depth.get() + 1));
        let placed = self.place(bounds);
        SOLVING.with(|depth| depth.set(depth.get() - 1));
        timer.add(&crate::util::stats::LAYOUT_NS);
        report(&placed);
        placed
    }

    pub(super) fn place(&self, bounds: Rect) -> Placed {
        let bounds = self.margin.shrink(bounds);
        let inner = self.padding.shrink(bounds);
        let resolved;
        let node = if self.children.iter().any(Node::relative) {
            resolved = self.with_percent_sizes(inner.size());
            &resolved
        } else {
            self
        };
        let children = match &node.kind {
            Kind::Leaf(_) | Kind::Text(_) => Vec::new(),
            Kind::Flex(axis) => node.solve_flex(*axis, inner),
            Kind::Stack(origin) => node
                .children
                .iter()
                .map(|child| {
                    let horizontal = child.placement.0.or(child.align_self).or(node.align);
                    let vertical = child.placement.1.or(match node.justify {
                        Some(Justify::Center) => Some(Align::Center),
                        Some(Justify::End) => Some(Align::End),
                        Some(_) => Some(Align::Start),
                        None => None,
                    });
                    child.place(node.stack_slot(*origin, child, inner, (horizontal, vertical)))
                })
                .collect(),
        };
        let pan = self.pan.filter(|_| !self.wrap).and_then(|key| {
            let right = children
                .iter()
                .map(|child| child.rect.right())
                .fold(inner.left(), f32::max);
            (matches!(self.kind, Kind::Flex(Axis::Row)) && right > inner.right() + PAN_SLACK).then(
                || Pan {
                    key,
                    viewport: inner,
                    content: right - inner.left(),
                },
            )
        });
        Placed {
            id: self.id,
            rect: bounds,
            children,
            layered: matches!(self.kind, Kind::Stack(_)),
            bleeds: self.margin.left < 0.0
                || self.margin.top < 0.0
                || self.margin.right < 0.0
                || self.margin.bottom < 0.0,
            pan,
        }
    }

    pub(super) fn stack_slot(
        &self,
        origin: Align2,
        child: &Node,
        inner: Rect,
        (horizontal, vertical): (Option<Align>, Option<Align>),
    ) -> Rect {
        let outer = child.outer_size();
        let mut size = if child.grow > 0.0 {
            inner.size()
        } else {
            outer.min(inner.size())
        };
        if horizontal == Some(Align::Stretch) && child.width.is_none() {
            size.x = inner.width();
        }
        if vertical == Some(Align::Stretch) && child.height.is_none() {
            size.y = inner.height();
        }
        let base = origin.align_size_within_rect(size, inner);
        let free = inner.size() - size;
        let place = |axis: Option<Align>, free: f32, at: f32, start: f32| match axis {
            Some(Align::Start | Align::Stretch) => start,
            Some(Align::Center) => start + free * 0.5,
            Some(Align::End) => start + free,
            None => at,
        };
        let min = Pos2::new(
            place(horizontal, free.x, base.min.x, inner.left()),
            place(vertical, free.y, base.min.y, inner.top()),
        );
        Rect::from_min_size(min, size)
    }

    pub(super) fn relative(&self) -> bool {
        self.width_rel.is_some() || self.height_rel.is_some()
    }

    pub(super) fn with_percent_sizes(&self, space: Vec2) -> Node {
        let mut node = self.clone();
        node.resolve_children(space);
        node
    }

    pub(super) fn resolve_children(&mut self, space: Vec2) {
        for child in &mut self.children {
            if let Some(rel) = child.width_rel.take() {
                child.width = Some((rel.at(space.x) - child.margin.width()).max(0.0));
                child.memo.set(Memo::default());
            }
            if let Some(rel) = child.height_rel.take() {
                child.height = Some((rel.at(space.y) - child.margin.height()).max(0.0));
                child.memo.set(Memo::default());
            }
        }
    }

    pub(super) fn solve_flex(&self, axis: Axis, inner: Rect) -> Vec<Placed> {
        let main_avail = main(axis, inner.size()).max(0.0);
        let cross_avail = cross(axis, inner.size()).max(0.0);
        let mut lines: Vec<Vec<usize>> = vec![Vec::new()];
        let mut used = 0.0;
        for (index, child) in self.children.iter().enumerate() {
            let base = child.span(axis).0;
            let line = lines.last_mut().unwrap();
            let needed = if line.is_empty() {
                base
            } else {
                used + self.gap + base
            };
            if self.wrap && !line.is_empty() && needed > main_avail {
                lines.push(vec![index]);
                used = base;
            } else {
                line.push(index);
                used = needed;
            }
        }

        let line_cross: Vec<f32> = if self.wrap {
            lines
                .iter()
                .map(|line| {
                    line.iter()
                        .map(|&i| {
                            let child = &self.children[i];
                            let wrapped = child
                                .height_for_width(child.span(axis).0.min(main_avail))
                                .filter(|_| axis == Axis::Row);
                            wrapped.unwrap_or_else(|| cross(axis, child.outer_size()))
                        })
                        .fold(0.0, f32::max)
                })
                .collect()
        } else {
            vec![cross_avail]
        };

        let mut slots = vec![Rect::NOTHING; self.children.len()];
        let mut offset = 0.0;
        for (line, line_cross) in lines.iter().zip(line_cross) {
            let line_rect = match axis {
                Axis::Row => Rect::from_min_size(
                    Pos2::new(inner.left(), inner.top() + offset),
                    Vec2::new(main_avail, line_cross),
                ),
                Axis::Column => Rect::from_min_size(
                    Pos2::new(inner.left() + offset, inner.top()),
                    Vec2::new(line_cross, main_avail),
                ),
            };
            for (&index, slot) in line.iter().zip(self.place_line(axis, line, line_rect)) {
                slots[index] = slot;
            }
            offset += line_cross + self.line_gap;
        }
        self.children
            .iter()
            .zip(slots)
            .map(|(child, slot)| child.place(slot))
            .collect()
    }

    pub(super) fn flex_lengths(
        &self,
        axis: Axis,
        line: &[usize],
        main_avail: f32,
        cross_avail: f32,
    ) -> (Vec<f32>, f32) {
        let count = line.len();
        let gaps = self.gap * count.saturating_sub(1) as f32;
        let spans: Vec<(f32, f32, f32)> = line
            .iter()
            .map(|&i| {
                let child = &self.children[i];
                let (base, min, max) = child.span(axis);
                let wrapped = Some(axis)
                    .filter(|axis| *axis == Axis::Column)
                    .and_then(|_| child.height_for_width(self.cross_width(child, cross_avail)));
                match wrapped {
                    Some(height) => (height, min.min(height), max.max(height)),
                    None => (base, min, max),
                }
            })
            .collect();
        let mut lengths: Vec<f32> = spans.iter().map(|span| span.0).collect();
        let mut free = main_avail - gaps - lengths.iter().sum::<f32>();

        if free > 0.01 {
            let mut open: Vec<usize> = (0..count)
                .filter(|&i| self.children[line[i]].grow > 0.0)
                .collect();
            while free > 0.01 && !open.is_empty() {
                let total: f32 = open.iter().map(|&i| self.children[line[i]].grow).sum();
                let share = free;
                let mut saturated = Vec::new();
                for &i in &open {
                    let want = share * self.children[line[i]].grow / total;
                    let next = (lengths[i] + want).min(spans[i].2);
                    free -= next - lengths[i];
                    lengths[i] = next;
                    if next >= spans[i].2 {
                        saturated.push(i);
                    }
                }
                if saturated.is_empty() {
                    break;
                }
                open.retain(|i| !saturated.contains(i));
            }
        } else if free < -0.01 && (axis == Axis::Row || self.height.is_some()) {
            let mut deficit = -free;
            let mut frozen = vec![false; count];
            for _ in 0..count {
                let weights: Vec<f32> = (0..count)
                    .map(|i| {
                        if frozen[i] {
                            0.0
                        } else {
                            self.children[line[i]].shrink * lengths[i]
                        }
                    })
                    .collect();
                let total: f32 = weights.iter().sum();
                if total <= 0.0 || deficit <= 0.01 {
                    break;
                }
                let mut spent = 0.0;
                let mut clamped = false;
                for i in 0..count {
                    if weights[i] <= 0.0 {
                        continue;
                    }
                    let cut = deficit * weights[i] / total;
                    let next = (lengths[i] - cut).max(spans[i].1);
                    if next > lengths[i] - cut {
                        frozen[i] = true;
                        clamped = true;
                    }
                    spent += lengths[i] - next;
                    lengths[i] = next;
                }
                deficit -= spent;
                if !clamped {
                    break;
                }
            }
            free = -deficit;
        }
        (lengths, free)
    }

    pub(super) fn place_line(&self, axis: Axis, line: &[usize], rect: Rect) -> Vec<Rect> {
        let count = line.len();
        if count == 0 {
            return Vec::new();
        }
        let main_avail = main(axis, rect.size());
        let cross_avail = cross(axis, rect.size());
        let (lengths, free) = self.flex_lengths(axis, line, main_avail, cross_avail);

        let free = free.max(0.0);
        let (mut cursor, gap) = match self.justify.unwrap_or(Justify::Start) {
            Justify::Start => (0.0, self.gap),
            Justify::Center => (free * 0.5, self.gap),
            Justify::End => (free, self.gap),
            Justify::SpaceAround => {
                let share = free / count as f32;
                (share * 0.5, self.gap + share)
            }
            Justify::SpaceBetween if count > 1 => (0.0, self.gap + free / (count - 1) as f32),
            Justify::SpaceBetween => (0.0, self.gap),
            Justify::SpaceEvenly => {
                let share = free / (count + 1) as f32;
                (share, self.gap + share)
            }
        };

        let mut slots = Vec::with_capacity(count);
        for (&index, length) in line.iter().zip(lengths) {
            let child = &self.children[index];
            let align = child.align_self.or(self.align).unwrap_or(Align::Stretch);
            let mut wanted = cross(axis, child.outer_size());
            if axis == Axis::Row
                && let Some(height) = child.height_for_width(length)
            {
                wanted = height;
            }
            if let Some(ratio) = child.aspect.filter(|_| child.fixed_cross(axis).is_none()) {
                let main_margin = match axis {
                    Axis::Row => child.margin.width(),
                    Axis::Column => child.margin.height(),
                };
                let inner = length - main_margin;
                wanted = match axis {
                    Axis::Row => inner / ratio + child.margin.height(),
                    Axis::Column => inner * ratio + child.margin.width(),
                };
            }
            let stretch = align == Align::Stretch
                && child.fixed_cross(axis).is_none()
                && child.aspect.is_none();
            let size = if stretch {
                cross_avail
            } else {
                wanted.min(cross_avail)
            };
            let shift = match align {
                Align::Start | Align::Stretch => 0.0,
                Align::Center => (cross_avail - size) * 0.5,
                Align::End => cross_avail - size,
            };
            let origin = match axis {
                Axis::Row => Pos2::new(rect.left() + cursor, rect.top() + shift),
                Axis::Column => Pos2::new(rect.left() + shift, rect.top() + cursor),
            };
            slots.push(Rect::from_min_size(origin, vec(axis, length, size)));
            cursor += length + gap;
        }
        slots
    }

    pub(super) fn fixed_cross(&self, axis: Axis) -> Option<f32> {
        match axis {
            Axis::Row => self.height,
            Axis::Column => self.width,
        }
    }
}
