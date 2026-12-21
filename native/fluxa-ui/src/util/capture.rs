use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::sync::Arc;

use crate::gfx::Rect;
use crate::screens::home::ArtworkPriority;

#[derive(Clone)]
pub(crate) struct Touch {
    pub url: Option<String>,
    pub request: Option<([u32; 2], ArtworkPriority)>,
    pub id: Option<crate::gfx::TextureId>,
}

#[derive(Clone)]
pub(crate) struct Widget {
    pub rect: Rect,
    pub id: crate::gfx::Id,
    pub sense: crate::gfx::Sense,
    pub clip: Rect,
}

#[derive(Clone)]
pub(crate) struct Focus {
    pub node: u64,
    pub rect: Rect,
    pub clicked: bool,
    pub auto: bool,
}

#[derive(Default)]
pub(crate) struct Log {
    pub dirty: bool,
    pub strict: bool,
    pub touches: Vec<Touch>,
    pub registers: Vec<(u64, Rect)>,
    pub states: Vec<(Arc<str>, Rect, u8)>,
    pub claims: Vec<(Arc<str>, crate::skin::SkinTarget)>,
    pub regions: Vec<crate::ScrollRegion>,
    pub widgets: Vec<Widget>,
    pub focus: Vec<Focus>,
    pub cursors: Vec<crate::gfx::CursorIcon>,
}

thread_local! {
    static STACK: RefCell<Vec<Log>> = const { RefCell::new(Vec::new()) };
    static EPOCH: Cell<u64> = const { Cell::new(0) };
    static KEYS: RefCell<HashSet<Arc<str>, crate::util::fast::Build>> = RefCell::new(HashSet::default());
}

fn with(apply: impl FnOnce(&mut Log)) {
    STACK.with(|stack| {
        if let Some(log) = stack.borrow_mut().last_mut() {
            apply(log);
        }
    });
}

pub(crate) fn mark_strict() {
    with(|log| log.strict = true);
}

pub fn mark_dirty() {
    with(|log| log.dirty = true);
}

pub fn note_texture(
    url: Option<&str>,
    request: Option<([u32; 2], ArtworkPriority)>,
    id: Option<crate::gfx::TextureId>,
) {
    with(|log| {
        log.touches.push(Touch {
            url: url.map(str::to_owned),
            request,
            id,
        })
    });
}

pub(crate) fn note_register(node: u64, rect: Rect) {
    with(|log| log.registers.push((node, rect)));
}

pub fn bump_epoch() {
    EPOCH.with(|epoch| epoch.set(epoch.get() + 1));
}

pub(crate) fn note_region(region: crate::ScrollRegion) {
    with(|log| log.regions.push(region));
}

pub(crate) fn note_widget(rect: Rect, id: crate::gfx::Id, sense: crate::gfx::Sense, clip: Rect) {
    with(|log| {
        log.widgets.push(Widget {
            rect,
            id,
            sense,
            clip,
        })
    });
}

pub(crate) fn note_focus(node: u64, rect: Rect, clicked: bool, auto: bool) {
    with(|log| {
        log.focus.push(Focus {
            node,
            rect,
            clicked,
            auto,
        })
    });
}

pub(crate) fn note_cursor(icon: crate::gfx::CursorIcon) {
    with(|log| log.cursors.push(icon));
}
