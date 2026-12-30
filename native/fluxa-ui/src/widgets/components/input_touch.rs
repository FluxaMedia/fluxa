use super::*;

const STATE: &str = "fluxa-touch-edit";
const GRIPS: &str = "fluxa-touch-grips";

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Cursor,
    Selection,
}

#[derive(Clone, Copy, PartialEq)]
enum Grip {
    Start,
    End,
    Caret,
}

#[derive(Clone, Copy)]
struct Drag {
    grip: Grip,
    grab: Vec2,
}

#[derive(Clone)]
struct Touch {
    field: Id,
    text: u64,
    mode: Option<Mode>,
    toolbar: bool,
    ends: [usize; 2],
    drag: Option<Drag>,
    pressed_at: Option<f64>,
    fired: bool,
    held: Option<[usize; 2]>,
}

impl Touch {}

fn load(ctx: &crate::gfx::Context) -> Option<Touch> {
    ctx.data(|data| data.get_temp::<Touch>(Id::new(STATE)))
}

fn store(ctx: &crate::gfx::Context, touch: Touch) {
    ctx.data_mut(|data| data.insert_temp(Id::new(STATE), touch));
}

pub fn dismiss_text_toolbar(context: &crate::gfx::Context) {
    if let Some(mut touch) = load(context) {
        touch.toolbar = false;
        store(context, touch);
    }
}

pub fn text_grip_hit(context: &crate::gfx::Context, pos: Pos2) -> bool {
    context.data(|data| {
        data.get_temp::<Vec<Rect>>(Id::new(GRIPS))
            .is_some_and(|grips| grips.iter().any(|grip| grip.contains(pos)))
    })
}

pub(super) fn clear_grips(context: &crate::gfx::Context) {
    context.data_mut(|data| data.remove::<Vec<Rect>>(Id::new(GRIPS)));
}
