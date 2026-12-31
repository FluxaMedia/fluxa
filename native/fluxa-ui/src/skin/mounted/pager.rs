use super::*;

pub(super) struct Pager {
    since: web_time::Instant,
    beside: Option<Beside>,
}

struct Beside {
    page: usize,
    side: f32,
    offset: f32,
    settling: Option<(web_time::Instant, f32)>,
}

fn plays_video(node: &Resolved, item: &str) -> bool {
    (node.kind == "video" && prop(node, "item") == item)
        || node.children.iter().any(|child| plays_video(child, item))
}

fn drop_videos(widget: &Widget, placed: &mut Placed) {
    if widget.skin.kind == "video" {
        placed.remove(&widget.id);
    }
    for child in &widget.children {
        drop_videos(child, placed);
    }
}

impl MountedSkin {
    fn page_width(&self, widget: &Widget) -> f32 {
        widget
            .children
            .get(widget.page.get())
            .and_then(|page| self.placed.get(&page.id))
            .map_or(0.0, Rect::width)
    }

    pub(super) fn page_offset(&self, widget: &Widget, index: usize) -> Vec2 {
        let pagers = self.pagers.borrow();
        let Some(beside) = pagers.get(&widget.id).and_then(|pager| pager.beside.as_ref()) else {
            return Vec2::ZERO;
        };
        let shift = if index == beside.page { beside.side * self.page_width(widget) } else { 0.0 };
        Vec2::new(beside.offset + shift, 0.0)
    }

    pub(super) fn place_turning_pages(
        &mut self,
        view: Vec2,
        shaper: &SharedShaper,
        scale: f32,
        wordmark_aspect: f32,
        safe: Insets,
    ) {
        fn find(widgets: &[Widget], id: usize) -> Option<&Widget> {
            widgets
                .iter()
                .find_map(|widget| if widget.id == id { Some(widget) } else { find(&widget.children, id) })
        }
        for (&id, pager) in self.pagers.get_mut() {
            let Some(beside) = &pager.beside else {
                continue;
            };
            let Some(area) = self.placed.get(&id).copied() else {
                continue;
            };
            let Some(page) = find(&self.roots, id).and_then(|widget| widget.children.get(beside.page)) else {
                pager.beside = None;
                continue;
            };
            let Some(spec) = page.layout(view, shaper, scale, wordmark_aspect, safe) else {
                continue;
            };
            let spec = Spec::column([spec]).width(area.width()).height(area.height());
            let mut placed = self.page_solver.solve(spec, area);
            drop_videos(page, &mut placed);
            self.placed.extend(placed);
        }
    }

    pub(super) fn turn_page(&self, widget: &Widget, area: Rect, context: &crate::gfx::Context) {
        crate::skin::offer_swipe(context, area);
        let swipe = crate::skin::take_swipe(context);
        let dragged = crate::skin::pager_dragged(context);
        let interval = prop(&widget.skin, "interval").parse::<f64>().unwrap_or(8.0).max(1.0);
        let now = web_time::Instant::now();
        let count = widget.children.len();
        let shown = widget.page.get().min(count - 1);
        let trailer = crate::skin::playing_video(context)
            .filter(|playing| plays_video(&widget.children[shown].skin, &playing.item));
        let mut pagers = self.pagers.borrow_mut();
        let pager = pagers.entry(widget.id).or_insert(Pager { since: now, beside: None });
        let advance = match trailer {
            _ if dragged.is_some() => false,
            Some(playing) if !playing.finished => {
                pager.since = now;
                false
            }
            Some(_) => true,
            None => now.duration_since(pager.since).as_secs_f64() >= interval,
        };
        let neighbour = |forward: bool| (shown + if forward { 1 } else { count - 1 }) % count;
        let seconds = if crate::theme::motion::reduced() { 0.0 } else { widget.style.transition };
        let relayout = || self.invalid.borrow_mut().push(widget.id);

        if advance || swipe.is_some() {
            let forward = swipe != Some(false);
            let next = neighbour(forward);
            let side = if forward { 1.0 } else { -1.0 };
            let reached = pager.beside.take().map_or(0.0, |beside| beside.offset);
            let offset = reached + side * self.page_width(widget);
            pager.since = now;
            pager.beside = (seconds > 0.0).then_some(Beside {
                page: shown,
                side: -side,
                offset,
                settling: Some((now, offset)),
            });
            widget.page.set(next);
            relayout();
            context.request_repaint();
            return;
        }
        if let Some(by) = dragged.filter(|_| seconds > 0.0) {
            pager.since = now;
            let forward = by < 0.0;
            let page = neighbour(forward);
            let side = if forward { 1.0 } else { -1.0 };
            if pager.beside.as_ref().is_none_or(|beside| beside.page != page) {
                relayout();
            }
            pager.beside = Some(Beside { page, side, offset: by, settling: None });
            context.request_repaint();
            return;
        }
        if let Some(beside) = &mut pager.beside {
            let (start, from) = *beside.settling.get_or_insert((now, beside.offset));
            let t = (now.duration_since(start).as_secs_f32() / seconds.max(0.001)).min(1.0);
            beside.offset = from * (1.0 - widget.style.easing.at(t));
            if t >= 1.0 {
                pager.beside = None;
                relayout();
            }
            context.request_repaint();
            return;
        }
        context.request_repaint_after(std::time::Duration::from_secs_f64(interval));
    }
}
