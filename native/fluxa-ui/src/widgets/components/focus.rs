use super::*;

pub(crate) fn ring_look(
    context: &crate::gfx::Context,
    node: u64,
    scope: u64,
    rect: Rect,
    radius: f32,
) -> (Rect, f32, f32, Color32) {
    let skinned = ring_style();
    let width = skinned
        .filter(|style| style.stroke > 0.0)
        .map_or_else(|| crate::vars::px("focus-ring-width"), |style| style.stroke);
    let color = skinned
        .filter(|style| style.border.a() > 0)
        .map_or_else(crate::accent, |style| style.border);
    let seconds = f64::from(crate::vars::px("focus-ring-slide"));
    let (rect, radius) = slide(
        context,
        ring_id(),
        node,
        scope,
        rect,
        radius,
        seconds,
    );
    (rect.expand(width), radius + width, width, color)
}

fn ring_id() -> Id {
    Id::new("fluxa-focus-ring")
}

pub(crate) fn drop_ring(context: &crate::gfx::Context, scope: u64) {
    forget(context, ring_id(), scope);
}

fn forget(context: &crate::gfx::Context, id: Id, scope: u64) {
    context.data_mut(|data| {
        if data
            .get_temp::<RingState>(id)
            .is_some_and(|state| state.scope == scope)
        {
            data.remove::<RingState>(id);
        }
    });
}

fn ring_style() -> Option<crate::theme::stylesheet::Style> {
    crate::theme::stylesheet::has_rule("focus-ring")
        .then(|| crate::theme::stylesheet::base("focus-ring"))
}

#[derive(Clone, Copy)]
struct RingState {
    node: u64,
    scope: u64,
    from: Rect,
    from_radius: f32,
    start: f64,
    shown: Rect,
    shown_radius: f32,
}

fn mix(from: Rect, to: Rect, t: f32) -> Rect {
    let at = |a: Pos2, b: Pos2| Pos2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
    Rect::from_min_max(at(from.min, to.min), at(from.max, to.max))
}

fn slide(
    context: &crate::gfx::Context,
    id: Id,
    node: u64,
    scope: u64,
    rect: Rect,
    radius: f32,
    seconds: f64,
) -> (Rect, f32) {
    let now = context.input(|input| input.time());
    let previous = context
        .data(|data| data.get_temp::<RingState>(id))
        .filter(|state| state.scope == scope);
    let snap = seconds <= 0.0 || crate::theme::motion::reduced();
    let state = match previous {
        Some(previous) if !snap => {
            let moved = previous.node != node;
            RingState {
                node,
                scope,
                from: if moved { previous.shown } else { previous.from },
                from_radius: if moved {
                    previous.shown_radius
                } else {
                    previous.from_radius
                },
                start: if moved { now } else { previous.start },
                ..previous
            }
        }
        _ => RingState {
            node,
            scope,
            from: rect,
            from_radius: radius,
            start: now - seconds,
            shown: rect,
            shown_radius: radius,
        },
    };
    let progress = if snap {
        1.0
    } else {
        ((now - state.start) / seconds).clamp(0.0, 1.0) as f32
    };
    if progress < 1.0 {
        context.request_repaint();
    }
    let eased = crate::theme::motion::cubic_out(progress);
    let shown = mix(state.from, rect, eased);
    let shown_radius = state.from_radius + (radius - state.from_radius) * eased;
    context.data_mut(|data| {
        data.insert_temp(
            id,
            RingState {
                shown,
                shown_radius,
                ..state
            },
        )
    });
    (shown, shown_radius)
}

pub fn is_text_node(node: u64) -> bool {
    matches!(
        node,
        crate::NODE_LIBRARY_SEARCH
            | crate::NODE_DISCOVER_SEARCH
            | crate::NODE_SIDEBAR_SEARCH
            | crate::NODE_SETTINGS_SEARCH
            | crate::NODE_SETTINGS_ADDON_URL
            | crate::NODE_SETTINGS_PLUGIN_URL
            | crate::NODE_SETTINGS_STREAMKIT_ADDON_URL
            | crate::NODE_SETTINGS_WATCH_CODE
            | crate::NODE_REPORT_TITLE
            | crate::NODE_ADDON_EDIT_NAME
            | crate::NODE_REPORT_BODY
    ) || crate::poster_field(node).is_some()
        || crate::server_input(node).is_some()
        || crate::usenet_input(node).is_some()
        || crate::badge_input(node).is_some()
        || crate::plugin_config_input(node).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown_after(context: &crate::gfx::Context, time: f64, node: u64, scope: u64, rect: Rect) -> Rect {
        let input = crate::gfx::FrameInput {
            time,
            ..Default::default()
        };
        let mut shown = Rect::ZERO;
        context.run(input, |context| {
            shown = slide(context, Id::new("ring"), node, scope, rect, 0.0, 0.17).0;
        });
        shown
    }

    #[test]
    fn ring_slides_between_items_and_snaps_across_screens() {
        let context = crate::gfx::Context::default();
        let first = Rect::from_min_size(Pos2::new(100.0, 400.0), Vec2::new(200.0, 300.0));
        let second = Rect::from_min_size(Pos2::new(700.0, 400.0), Vec2::new(200.0, 300.0));
        assert_eq!(shown_after(&context, 1.0, 1, 7, first), first);
        assert_eq!(shown_after(&context, 2.0, 2, 7, second), first);
        let midway = shown_after(&context, 2.05, 2, 7, second);
        assert!(midway.min.x > first.min.x && midway.min.x < second.min.x);
        assert_eq!(shown_after(&context, 3.0, 2, 7, second), second);
        assert_eq!(shown_after(&context, 4.0, 1, 8, first), first);
        forget(&context, Id::new("ring"), 8);
        assert_eq!(shown_after(&context, 5.0, 2, 8, second), second);
    }
}
