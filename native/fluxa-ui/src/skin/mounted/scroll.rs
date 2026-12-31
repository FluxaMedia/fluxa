use super::*;

const REVEAL_MARGIN: f32 = 20.0;
pub(super) const PAGE_AHEAD: f32 = 3.0;

pub(super) fn focusable(widget: &Widget) -> bool {
    widget.skin.action.is_some() || widget.children.iter().any(focusable)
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

impl MountedSkin {
    pub(super) fn next_page(&self, grid: &Resolved, near: bool) -> Option<serde_json::Value> {
        let mut asked = self.asked.borrow_mut();
        let Some(request) = grid.props.get("more").filter(|more| more.is_object()) else {
            asked.remove(&grid.key);
            return None;
        };
        if !near || asked.get(&grid.key) == Some(request) {
            return None;
        }
        asked.insert(grid.key.clone(), request.clone());
        Some(request.clone())
    }

    pub(super) fn glide(&self, key: &str, to: f32, now: f64, seconds: f64) -> f32 {
        let mut glides = self.glides.borrow_mut();
        if let Some(glide) = glides.get_mut(key) {
            return glide.follow(to, now, seconds);
        }
        glides.insert(key.to_string(), Glide::at(to));
        to
    }

    pub fn set_glide_scroll(&mut self, glide: bool) {
        self.glide_scroll = glide;
    }

    pub fn stop_glides(&mut self) {
        self.glides.get_mut().clear();
    }

    pub(super) fn apply_row_offsets(&mut self) {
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

    pub fn scroll_pane(&mut self, at: Pos2, delta: f32) -> Option<f32> {
        let (key, max) = self
            .scroll_regions()
            .into_iter()
            .find(|region| {
                matches!(region.id, crate::ScrollId::Pane(_))
                    && region.max > 0.0
                    && region.rect.contains(at)
            })
            .and_then(|region| Some((self.scroll_key(region.id)?, region.max)))?;
        let offset = self.scrolled.get(&key).map_or(0.0, |shift| shift.y);
        let offset = (offset + delta).clamp(0.0, max);
        self.scrolled.insert(key, Vec2::new(0.0, offset));
        Some(offset)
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

    pub fn hold(&mut self, item: Option<(&str, usize)>) {
        self.revealed = item
            .map(|(list, index)| (list.to_owned(), index))
            .into_iter()
            .collect();
    }

    pub fn reveal_held(&mut self) -> bool {
        let [(list, index)] = self.revealed.as_slice() else {
            return false;
        };
        let held = self
            .members
            .iter()
            .filter(|(id, (key, line))| {
                self.placed.contains_key(*id)
                    && self.tracks.get(key).is_some_and(|track| {
                        track.source == *list && *line == index / track.per_line.max(1)
                    })
            })
            .map(|(id, _)| *id)
            .min();
        let Some(id) = held else {
            return false;
        };
        self.reveal(NODE_SKIN_BASE + id as u64);
        true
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
        let framed = self
            .framed(&path, target, viewport.height - crate::nav_band() - REVEAL_MARGIN * 2.0)
            .map_or(target, |(top, bottom)| {
                Rect::from_min_max(
                    Pos2::new(target.left(), top - pending),
                    Pos2::new(target.right(), bottom - pending),
                )
            });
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
                    lead: (viewport.is_tv()
                        && matches!(id, crate::ScrollId::Row(_))
                        && prop(&widget.skin, "reveal") != "nearest")
                        .then_some(region.lead),
                    id,
                    axis: region.axis,
                    view: *self.placed.get(&widget.id)?,
                    target: if region.axis == crate::ScrollAxis::Vertical { framed } else { target },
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
                target: framed,
                max: (self.content_height() - self.dock_top(viewport)).max(0.0),
            });
        }
        steps
    }

    fn framed(&self, path: &[&Widget], focused: Rect, view: f32) -> Option<(f32, f32)> {
        let at = path.iter().rposition(|widget| {
            widget
                .skin
                .style
                .as_deref()
                .is_some_and(|style| style.split_whitespace().any(|word| word == "section"))
        })?;
        let section = *self.placed.get(&path[at].id)?;
        let below = path[at.checked_sub(1)?]
            .children
            .iter()
            .skip_while(|widget| widget.id != path[at].id)
            .skip(1);
        let trailing = !below.clone().any(focusable);
        let end = below
            .filter(|_| trailing)
            .filter_map(|widget| self.placed.get(&widget.id))
            .fold(focused.bottom().max(section.bottom()), |end, rect| end.max(rect.bottom()));
        let wanted = if trailing { end } else { focused.bottom() };
        let top = section.top().max(wanted - view).min(focused.top());
        Some((top, end.min(top + view).max(focused.bottom())))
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
            max: (self.content_height() - self.dock_top(viewport)).max(0.0),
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
                max: (content - laid.bottom().min(self.dock_top(viewport))).max(0.0),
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

    fn dock_top(&self, viewport: Viewport) -> f32 {
        let view = viewport.height;
        fn docked(widgets: &[Widget], placed: &Placed, layer: f32, top: &mut f32) {
            for widget in widgets.iter().filter(|widget| !widget.style.hidden) {
                match placed.get(&widget.id) {
                    Some(rect) if rect.height() > 0.0 && rect.height() < layer => {
                        *top = top.min(rect.top());
                    }
                    _ => docked(&widget.children, placed, layer, top),
                }
            }
        }
        fn walk(widgets: &[Widget], placed: &Placed, layer: f32, top: &mut f32) {
            for widget in widgets.iter().filter(|widget| !widget.style.hidden) {
                if widget.skin.kind == "fixed" && prop(&widget.skin, "anchor") == "bottom" {
                    docked(&widget.children, placed, layer, top);
                } else {
                    walk(&widget.children, placed, layer, top);
                }
            }
        }
        if let Some((_, top)) = self.dock.get().filter(|(known, _)| *known == view) {
            return top;
        }
        let mut top = view;
        let layer = view - viewport.safe_area().bottom - 0.5;
        walk(&self.roots, &self.placed, layer, &mut top);
        self.dock.set(Some((view, top)));
        top
    }

    pub fn content_height(&self) -> f32 {
        self.roots
            .iter()
            .filter(|root| root.skin.kind != "fixed")
            .filter_map(|root| self.placed.get(&root.id))
            .map(|rect| rect.bottom())
            .fold(0.0, f32::max)
    }
}
