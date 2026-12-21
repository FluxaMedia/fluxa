use crate::*;

#[derive(Clone, Default)]
struct FocusFrame {
    focused: Option<u64>,
    targets: Vec<(u64, Rect)>,
    activated: Option<u64>,
    neighbors: Vec<(u64, Dir, u64)>,
    auto: bool,
    auto_next: u64,
    barrier: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Neighbors {
    pub up: Option<u64>,
    pub down: Option<u64>,
    pub left: Option<u64>,
    pub right: Option<u64>,
}

fn frame_id() -> Id {
    Id::new("fluxa-focus-frame")
}

pub fn begin_focus_frame(context: &crate::gfx::Context, focused: Option<u64>) {
    context.data_mut(|data| {
        data.insert_temp(
            frame_id(),
            FocusFrame {
                focused,
                ..Default::default()
            },
        )
    });
}

pub fn set_auto_focus(context: &crate::gfx::Context, on: bool) {
    context.data_mut(|data| {
        data.get_temp_mut_or_default::<FocusFrame>(frame_id()).auto = on;
    });
}

pub fn is_auto_node(node: u64) -> bool {
    (crate::NODE_AUTO_BASE..crate::NODE_AUTO_BASE + crate::NODE_AUTO_COUNT).contains(&node)
}

pub fn take_focus_targets(context: &crate::gfx::Context) -> (Vec<(u64, Rect)>, Option<u64>) {
    context.data_mut(|data| {
        let frame = data.get_temp_mut_or_default::<FocusFrame>(frame_id());
        frame.auto_next = 0;
        (std::mem::take(&mut frame.targets), frame.activated.take())
    })
}

pub fn take_focus_barrier(context: &crate::gfx::Context) -> bool {
    context.data_mut(|data| {
        std::mem::take(
            &mut data
                .get_temp_mut_or_default::<FocusFrame>(frame_id())
                .barrier,
        )
    })
}

pub fn take_focus_neighbors(context: &crate::gfx::Context) -> Vec<(u64, Dir, u64)> {
    context.data_mut(|data| {
        std::mem::take(
            &mut data
                .get_temp_mut_or_default::<FocusFrame>(frame_id())
                .neighbors,
        )
    })
}
