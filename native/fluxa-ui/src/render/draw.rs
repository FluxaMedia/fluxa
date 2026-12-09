use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Top,
    Left,
}

pub(crate) fn corners(radius: u8, edge: Edge) -> crate::gfx::CornerRadius {
    let on = |hit: bool| if hit { radius } else { 0 };
    crate::gfx::CornerRadius {
        nw: on(matches!(edge, Edge::Top | Edge::Left)),
        ne: on(edge == Edge::Top),
        sw: on(edge == Edge::Left),
        se: 0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cast {
    Up,
    Left,
}

pub(crate) fn shadow(cast: Cast) -> crate::gfx::Shadow {
    let reach = crate::vars::signed("shadow-offset");
    let offset = match cast {
        Cast::Up => [0, -reach],
        Cast::Left => [-reach, 0],
    };
    crate::gfx::Shadow {
        offset,
        blur: crate::vars::byte("shadow-blur"),
        spread: 0,
        color: Color32::from_black_alpha(crate::vars::byte("shadow-alpha")),
    }
}

pub(crate) fn surface_frame(radius: Radius, edge: Edge, cast: Option<Cast>) -> crate::gfx::Frame {
    let frame = crate::gfx::Frame::NONE
        .fill(crate::geometry::metrics::theme().surface_raised)
        .stroke(crate::gfx::Stroke::new(
            stroke::hairline(),
            crate::geometry::metrics::theme().border,
        ))
        .corner_radius(corners(radius.corner(), edge));
    match cast {
        Some(cast) => frame.shadow(shadow(cast)),
        None => frame,
    }
}

pub(crate) fn paint_shadow(
    painter: &crate::gfx::Painter,
    rect: Rect,
    radius: u8,
    shadow: crate::gfx::Shadow,
) {
    painter.add(shadow.as_shape(rect, radius));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_edge_rounds_only_the_upper_corners() {
        let c = corners(24, Edge::Top);
        assert_eq!((c.nw, c.ne, c.sw, c.se), (24, 24, 0, 0));
    }
}
