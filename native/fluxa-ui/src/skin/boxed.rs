use super::*;

pub fn skin_group_rect(context: &crate::gfx::Context, group: &str) -> Option<Rect> {
    context.data(|data| data.get_temp::<Rect>(Id::new(("skin-group", group))))
}
