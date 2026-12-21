use crate::*;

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
}
