use crate::*;

const SCREEN_SCROLL_PENDING: &str = "fluxa-screen-scroll-pending";
const SCROLL_DIRECT: &str = "fluxa-scroll-direct";

pub fn set_scroll_direct(context: &crate::gfx::Context, direct: bool) {
    context.data_mut(|data| data.insert_temp(Id::new(SCROLL_DIRECT), direct));
}

pub fn scroll_blocked(context: &crate::gfx::Context) -> bool {
    crate::widgets::components::screen_covered(context)
}

pub fn pointer_over_mini_player(context: &crate::gfx::Context, pos: Pos2) -> bool {
    crate::widgets::components::over_mini_player(context, pos)
}

pub fn screen_scroll_pending(context: &crate::gfx::Context) -> f32 {
    context
        .data(|data| data.get_temp::<f32>(Id::new(SCREEN_SCROLL_PENDING)))
        .unwrap_or(0.0)
}

fn row_pending_id(row: usize) -> Id {
    Id::new(("fluxa-home-row-scroll", row)).with("pending")
}

pub fn row_scroll_pending(context: &crate::gfx::Context, row: usize) -> f32 {
    context
        .data(|data| data.get_temp::<f32>(row_pending_id(row)))
        .unwrap_or(0.0)
}

pub(crate) fn set_screen_scroll_pending(context: &crate::gfx::Context, pending: f32) {
    context.data_mut(|data| data.insert_temp(Id::new(SCREEN_SCROLL_PENDING), pending));
}

pub(crate) fn set_row_scroll_pending(context: &crate::gfx::Context, row: usize, pending: f32) {
    context.data_mut(|data| data.insert_temp(row_pending_id(row), pending));
}

pub fn scroll_pending(context: &crate::gfx::Context, id: crate::ScrollId) -> f32 {
    match id {
        crate::ScrollId::Row(row) => row_scroll_pending(context, row),
        crate::ScrollId::Strip(name) => context
            .data(|data| data.get_temp::<f32>(strip_pending_id(name)))
            .unwrap_or(0.0),
        _ => 0.0,
    }
}

fn strip_pending_id(name: &'static str) -> Id {
    Id::new(("fluxa-strip-scroll", name)).with("pending")
}

pub fn backdrop_target_size(width: f32, pixels_per_point: f32) -> [u32; 2] {
    artwork_target_size(Vec2::new(width, width * 9.0 / 16.0), pixels_per_point)
}

pub(crate) fn artwork_target_size(size: Vec2, pixels_per_point: f32) -> [u32; 2] {
    let scale = if pixels_per_point.is_finite() {
        pixels_per_point.max(0.25)
    } else {
        1.0
    };
    fluxa_artwork::bounded_target([
        (size.x.max(1.0) * scale - 0.01).ceil() as u32,
        (size.y.max(1.0) * scale - 0.01).ceil() as u32,
    ])
}
