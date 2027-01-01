use super::*;

pub(crate) fn mix(from: Style, to: Style, t: f32) -> Style {
    Style {
        fill: from.fill.lerp_to_gamma(to.fill, t),
        text: from.text.lerp_to_gamma(to.text, t),
        border: from.border.lerp_to_gamma(to.border, t),
        scale: from.scale + (to.scale - from.scale) * t,
        radius: match (from.radius, to.radius) {
            (Corner::Px(a), Corner::Px(b)) => Corner::Px(a + (b - a) * t),
            _ => to.radius,
        },
        stroke: from.stroke + (to.stroke - from.stroke) * t,
        selected: from.selected + (to.selected - from.selected) * t,
        padding: from.padding + (to.padding - from.padding) * t,
        gap: from.gap + (to.gap - from.gap) * t,
        opacity: from.opacity + (to.opacity - from.opacity) * t,
        min_width: match (from.min_width, to.min_width) {
            (Some(a), Some(b)) => Some(a + (b - a) * t),
            _ => to.min_width,
        },
        max_width: match (from.max_width, to.max_width) {
            (Some(a), Some(b)) => Some(a + (b - a) * t),
            _ => to.max_width,
        },
        min_height: to.min_height,
        max_height: to.max_height,
        bound_calc: to.bound_calc,
        absolute: to.absolute,
        offsets: to.offsets,
        z: to.z,
        more_shadows: to.more_shadows,
        content: to.content,
        container: to.container,
        container_name: to.container_name,
        grid: to.grid,
        layers: to.layers,
        picture: to.picture,
        picture_size: to.picture_size,
        picture_at: to.picture_at,
        picture_repeat: to.picture_repeat,
        dash: to.dash,
        corners: to.corners,
        side_widths: to.side_widths,
        side_colors: to.side_colors,
        letter: to.letter,
        ellipsis: to.ellipsis,
        fit: to.fit,
        lines: to.lines,
        align_self: to.align_self,
        shrink: to.shrink,
        wrap: to.wrap,
        row_gap: to.row_gap,
        column_gap: to.column_gap,
        font_size: to.font_size,
        direction: to.direction,
        align: to.align,
        text_declared: to.text_declared,
        gradient: mix_gradient(from.gradient, to.gradient, t),
        shadow: mix_shadow(from.shadow, to.shadow, t),
        margin: std::array::from_fn(|i| from.margin[i] + (to.margin[i] - from.margin[i]) * t),
        backdrop: from.backdrop + (to.backdrop - from.backdrop) * t,
        width: to.width,
        height: to.height,
        width_vw: to.width_vw,
        width_pct: to.width_pct,
        height_pct: to.height_pct,
        width_calc: to.width_calc,
        height_calc: to.height_calc,
        column_width: to.column_width,
        basis: to.basis,
        columns: to.columns,
        height_vh: to.height_vh,
        overlap_vh: from.overlap_vh + (to.overlap_vh - from.overlap_vh) * t,
        aspect: to.aspect,
        weight: to.weight,
        stretch: to.stretch,
        squash: to.squash,
        magnify: to.magnify,
        reach: to.reach,
        justify: to.justify,
        text_center: to.text_center,
        place: to.place,
        grow: to.grow,
        hidden: to.hidden,
        bleed: to.bleed,
        ringless: to.ringless,
        looping: to.looping,
        inset: to.inset,
        fill_space: to.fill_space,
        order: to.order,
        padding_box: match (from.padding_box, to.padding_box) {
            (Some(a), Some(b)) => Some(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)),
            _ => to.padding_box,
        },
        gap_set: to.gap_set,
        vars: to.vars,
        rotate: from.rotate + (to.rotate - from.rotate) * t,
        translate: std::array::from_fn(|i| {
            from.translate[i] + (to.translate[i] - from.translate[i]) * t
        }),
        transition: to.transition,
        easing: to.easing,
        arrival: to.arrival,
        reflow: to.reflow,
        exit: to.exit,
        clip: to.clip,
        clips_children: to.clips_children,
    }
}

pub(super) fn mix_gradient(
    from: Option<Gradient>,
    to: Option<Gradient>,
    t: f32,
) -> Option<Gradient> {
    match (from, to) {
        (Some(a), Some(b)) if a.len == b.len => {
            let mut stops = b.stops;
            for index in 0..b.len {
                stops[index] = (
                    a.stops[index].0 + (b.stops[index].0 - a.stops[index].0) * t,
                    a.stops[index].1.lerp_to_gamma(b.stops[index].1, t),
                );
            }
            Some(Gradient {
                angle: a.angle + (b.angle - a.angle) * t,
                sweep: b.sweep,
                stops,
                len: b.len,
            })
        }
        (None, Some(b)) => {
            let mut stops = b.stops;
            for stop in stops.iter_mut().take(b.len) {
                stop.1 = stop.1.gamma_multiply(t);
            }
            Some(Gradient { stops, ..b })
        }
        (Some(a), None) => {
            let mut stops = a.stops;
            for stop in stops.iter_mut().take(a.len) {
                stop.1 = stop.1.gamma_multiply(1.0 - t);
            }
            Some(Gradient { stops, ..a })
        }
        (_, to) => to,
    }
}

pub(super) fn mix_shadow(from: Option<Glow>, to: Option<Glow>, t: f32) -> Option<Glow> {
    let clear = |glow: Glow| Glow {
        color: Color32::TRANSPARENT,
        ..glow
    };
    let (a, b) = match (from, to) {
        (None, None) => return None,
        (Some(a), Some(b)) => (a, b),
        (None, Some(b)) => (clear(b), b),
        (Some(a), None) => (a, clear(a)),
    };
    Some(Glow {
        inset: b.inset,
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
        blur: a.blur + (b.blur - a.blur) * t,
        spread: a.spread + (b.spread - a.spread) * t,
        color: a.color.lerp_to_gamma(b.color, t),
    })
}
