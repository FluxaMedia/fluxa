use super::*;

pub(super) fn activate(ui: &mut Ui, rect: Rect, target: Option<u64>) {
    if let Some(node) = target.filter(|_| !kit::probing()) {
        if !rect.intersects(ui.clip_rect()) {
            crate::input::interact::offscreen(ui, node, rect);
            return;
        }
        let response = ui.interact(rect, Id::new(("skin-target", node)), Sense::click());
        response.focus_node(ui, node);
    }
}

pub(super) const FOLLOWS_FOCUS: &str = "skin-scroll-y-follows-focus";

pub(super) fn scroll_y<'a, A: HomeAssets>(
    ui: &mut Ui,
    node: &Resolved,
    env: &'a Env<'a, A>,
) -> kit::Item<'a> {
    let key = node.key.clone();
    let gap = gap_of(node, env).unwrap_or(0.0);
    let mut items = Vec::new();
    for (index, item) in children(ui, node, env).into_iter().enumerate() {
        if index > 0 && gap > 0.0 {
            items.push(layout_items::gap(gap));
        }
        items.push(item);
    }
    kit::item(Vec2::ZERO, move |ui, rect| {
        ui.set_clip_rect(rect);
        crate::widgets::components::pan_area(
            ui,
            ("skin-scroll-y", &key),
            |area| area.max_height(rect.height()).auto_shrink([false, false]),
            |ui| {
                ui.data_mut(|data| data.insert_temp(Id::new(FOLLOWS_FOCUS), true));
                kit::lay(ui, items);
                ui.data_mut(|data| data.insert_temp(Id::new(FOLLOWS_FOCUS), false));
            },
        );
    })
    .grow(1.0)
}

#[derive(Clone)]
struct ProbedStrip {
    sig: StripSig,
    children: Arc<Vec<Resolved>>,
    size: Vec2,
}

fn strip_height(key: &str, reach: f32) -> Id {
    Id::new(("skin-strip-height", key, reach as i32))
}

fn vertical_overscan() -> f32 {
    if crate::geometry::metrics::view().form != "tv" {
        return 0.2;
    }
    static OVERSCAN: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *OVERSCAN.get_or_init(|| {
        std::env::var("FLUXA_HOME_ROW_OVERSCAN")
            .ok()
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(0.2)
            .clamp(0.0, 1.5)
    })
}

pub(super) fn scroll<'a, A: HomeAssets>(
    ui: &mut Ui,
    node: &Resolved,
    env: &'a Env<'a, A>,
) -> kit::Item<'a> {
    if prop(node, "axis") == "y" {
        return scroll_y(ui, node, env);
    }
    let name = Some(strip_name(&node.key));
    let gap = gap_of(node, env).unwrap_or(0.0);
    let reach = ui.ctx().content_rect().width();
    let offset = name.map_or(0.0, |name| {
        crate::input::scroll_region::strip_offset(ui.ctx(), name)
    });
    let node = lazy::expand(node, gap, offset, reach, env);
    let share = node.grow.is_some() || node.fill;
    let within = prop(&node, "within") == "true";
    let size_id = Id::new(("skin-strip-size", &node.key));
    let available = ui.available_rect_before_wrap().size();
    let sig = ui
        .ctx()
        .data(|data| data.get_temp::<f32>(strip_height(&node.key, reach)))
        .map(|height| StripSig {
            card: card_sig(ui, available),
            off_screen: false,
            shown: height.to_bits(),
            reach: reach.to_bits(),
        });
    let children = node.children.clone();
    let known = ui
        .ctx()
        .data(|data| data.get_temp::<ProbedStrip>(size_id))
        .filter(|probed| Some(&probed.sig) == sig.as_ref())
        .filter(|probed| Arc::ptr_eq(&probed.children, &children))
        .map(|probed| probed.size);
    let (item, size) = kit::measured_widget(ui, known, move |ui| {
        let offset = name.map_or(0.0, |name| {
            crate::input::scroll_region::strip_offset(ui.ctx(), name)
        });
        let reach = ui.ctx().content_rect().width();
        let height_id = strip_height(&node.key, reach);
        let measured = ui.ctx().data(|data| data.get_temp::<f32>(height_id));
        let probing = kit::probing();
        let rect = ui.max_rect();
        let clip = ui.clip_rect();
        let overscan = clip.height() * vertical_overscan();
        let off_screen = measured.is_some_and(|height| {
            probing
                || rect.top() > clip.bottom() + overscan
                || rect.top() + height < clip.top() - overscan
        });
        let strip_slot = name.filter(|_| !probing && measured.is_some()).map(|name| {
            let shown = crate::widgets::components::resolve_strip(ui, name);
            let sig = StripSig {
                card: card_sig(
                    ui,
                    Vec2::new(ui.max_rect().width(), measured.unwrap_or(0.0)),
                ),
                off_screen,
                shown: shown.to_bits(),
                reach: reach.to_bits(),
            };
            (name, shown, sig)
        });
        if let Some((_, _, sig)) = &strip_slot
            && cached_strip(ui, &node.children, sig, env)
        {
            return;
        }
        if strip_slot.is_some() {
            crate::util::capture::begin();
        }
        let mut x = 0.0;
        let mut near: Option<(usize, usize)> = None;
        let mut at = 0;
        let mut items = Vec::with_capacity(node.children.len());
        for child in node.children.iter() {
            let count = child.run();
            let Some(width) = card_width(child, env) else {
                items.push(build(ui, child, env).shrink(0.0));
                at += count;
                continue;
            };
            let start = x;
            let pitch = width + gap;
            x += pitch * count as f32;
            if count > 1 {
                let lo = ((offset - reach - width - start) / pitch).ceil().max(0.0) as usize;
                let hi = (offset + reach * 2.0 - start) / pitch;
                if hi >= 0.0 && lo < count {
                    let hi = (hi.floor() as usize).min(count - 1);
                    if lo <= hi {
                        near = Some(near.map_or((at + lo, at + hi), |(first, _)| (first, at + hi)));
                    }
                }
                let span = count as f32 * width + (count - 1) as f32 * gap;
                items.push(far_card(child, span, measured.filter(|_| off_screen), env).shrink(0.0));
                at += count;
                continue;
            }
            let far = start + width < offset - reach * 0.1 || start > offset + reach * 1.1;
            if start + width >= offset - reach && start <= offset + reach * 2.0 {
                near = Some(near.map_or((at, at), |(first, _)| (first, at)));
            }
            items.push(if child.kind == "far" || far || off_screen {
                far_card(child, width, measured, env).shrink(0.0)
            } else if let Some(height) = measured.filter(|_| !probing && !expanding_card(ui, child))
            {
                cached_card(ui, child, Vec2::new(width, height), env).shrink(0.0)
            } else {
                build(ui, child, env).shrink(0.0)
            });
            at += 1;
        }
        if !probing
            && let Some((first, last)) = near
            && let Ok(mut windows) = GRID_WINDOWS.lock()
        {
            let window = (first / 4 * 4, (last + 1).div_ceil(4) * 4);
            if windows.get(&node.key) != Some(&window) {
                windows.insert(node.key.clone(), window);
                ui.ctx().request_repaint();
            }
        }
        let strip = layout_items::row(items).gap(gap);
        let ctx = ui.ctx().clone();
        let layer = ui.layer_id();
        let origin = ui.max_rect().min;
        let clip = ui.clip_rect();
        let start = ctx.layer_cursor(layer);
        match (name, &strip_slot) {
            (Some(name), Some((_, shown, _))) => {
                crate::widgets::components::pan_strip_shown(ui, name, *shown, !within, |ui| {
                    kit::lay_overflow(ui, strip);
                });
            }
            (Some(name), None) if within => {
                crate::widgets::components::pan_strip_within(ui, name, |ui| {
                    kit::lay_overflow(ui, strip);
                });
            }
            (Some(name), None) => {
                crate::widgets::components::pan_strip(ui, name, |ui| {
                    kit::lay_overflow(ui, strip);
                });
            }
            (None, _) => {
                kit::lay_hug(ui, strip);
            }
        }
        if let Some((_, _, sig)) = strip_slot {
            let log = crate::util::capture::end();
            let used = ui.min_rect().size();
            if !log.dirty
                && !card_busy(&ctx, &log.states, &log.registers)
                && (fully_in_view(clip, origin.y, used.y)
                    || (off_screen && log.states.is_empty() && log.touches.is_empty()))
            {
                let entry = StripEntry {
                    parent: node.children.clone(),
                    sig,
                    origin,
                    clip,
                    used,
                    shapes: ctx.layer_shapes_since(layer, start),
                    registers: log.registers,
                    states: log.states,
                    claims: log.claims,
                    touches: log.touches,
                    regions: log.regions,
                };
                STRIPS.with(|strips| {
                    let mut strips = strips.borrow_mut();
                    if strips.len() >= CARD_CACHE_LIMIT {
                        strips.clear();
                    }
                    strips.insert(
                        (Arc::as_ptr(&node.children) as usize, off_screen),
                        std::rc::Rc::new(entry),
                    );
                });
            }
        }
        if !probing && !off_screen {
            let reserved = if name.is_some() {
                crate::widgets::components::card_headroom() * 2.0
            } else {
                0.0
            };
            let height = ui.min_rect().height() - reserved;
            ui.ctx()
                .data_mut(|data| data.insert_temp(height_id, height));
        }
    });
    if let Some(sig) = sig.filter(|_| known.is_none()) {
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                size_id,
                ProbedStrip {
                    sig,
                    children,
                    size,
                },
            )
        });
    }
    if share {
        item.basis(0.0).min_width(0.0)
    } else {
        item
    }
}

pub(super) fn motion_overlay(
    ui: &mut Ui,
    rect: Rect,
    url: &str,
    autoplay: bool,
    keys: &[String],
    assets: &mut impl HomeAssets,
) {
    let clip = ui.clip_rect();
    let visible = rect.intersect(clip);
    let on_screen = visible.is_positive() && visible.area() >= rect.area() * 0.6;
    let hovered = ui.rect_contains_pointer(rect);
    let target = fluxa_artwork::animation_target_size(crate::artwork_target_size(
        rect.size(),
        ui.ctx().pixels_per_point(),
    ));
    let playing =
        autoplay && on_screen && (!fluxa_artwork::low_memory() || focused_within(ui.ctx(), keys));
    if !(playing || hovered) {
        return;
    }
    let Some(animated) = assets.animated_texture_for(Some(url), target, ArtworkPriority::Visible)
    else {
        return;
    };
    let dest = kit::fit_inside(rect, animated.image_size);
    ui.painter()
        .rect_filled(rect, 0.0, crate::theme::stylesheet::color("well"));
    texture_image(
        ui.painter(),
        animated.texture,
        dest,
        animated.uv,
        Color32::WHITE,
    );
    ui.ctx().request_repaint();
}

fn focused_within(context: &crate::gfx::Context, keys: &[String]) -> bool {
    keys.iter().any(|key| {
        context
            .data(|data| data.get_temp::<(Rect, u8)>(Id::new(("skin-state", key))))
            .is_some_and(|(_, flags)| flags & crate::theme::stylesheet::FOCUSED != 0)
    })
}
