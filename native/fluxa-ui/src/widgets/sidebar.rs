use crate::*;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

const OFF: u8 = 0;
const HOVER: u8 = 1;
const EXPANDED: u8 = 2;
const COLLAPSED: u8 = 3;

static LIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static MODE: AtomicU8 = AtomicU8::new(OFF);
static OVERLAY: AtomicBool = AtomicBool::new(false);
static IMMERSIVE: AtomicBool = AtomicBool::new(false);
static TV: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static FOCUSED: AtomicU64 = AtomicU64::new(0);
static QUERY: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());
static TYPED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn set_nav_live(available: bool) {
    LIVE.store(available, Ordering::Relaxed);
}

pub fn set_nav_search(query: &str) {
    if let Ok(mut current) = QUERY.write()
        && *current != query
    {
        *current = query.to_owned();
    }
}

pub fn take_nav_search() -> Option<String> {
    TYPED.lock().ok()?.take()
}

pub fn set_nav_sidebar(layout: &str, behavior: &str, transparent: bool) {
    crate::input::navigation::set_top_labels(behavior);
    let mode = if layout != "sidebar" {
        OFF
    } else {
        match behavior {
            "expanded" => EXPANDED,
            "collapsed" => COLLAPSED,
            _ => HOVER,
        }
    };
    MODE.store(mode, Ordering::Relaxed);
    OVERLAY.store(mode != OFF && transparent, Ordering::Relaxed);
}

pub(crate) fn overlays_content() -> bool {
    OVERLAY.load(Ordering::Relaxed)
}

pub(crate) fn rail_enabled() -> bool {
    MODE.load(Ordering::Relaxed) != OFF
}

pub(crate) fn gutter(context: &crate::gfx::Context) -> f32 {
    (-context.content_rect().left()).max(0.0)
}

pub(crate) fn holds_focus(mut nodes: impl Iterator<Item = u64>) -> bool {
    let focused = FOCUSED.load(Ordering::Relaxed);
    focused != 0 && nodes.any(|node| node == focused)
}

pub fn set_nav_focus(node: Option<u64>) {
    FOCUSED.store(node.unwrap_or(0), Ordering::Relaxed);
}

fn widths(form_factor: UiFormFactor) -> (f32, f32) {
    let form = if form_factor == UiFormFactor::Tv {
        "tv"
    } else {
        "desktop"
    };
    (
        crate::vars::px(&format!("navigation-rail-width-{form}")),
        crate::vars::px(&format!("navigation-rail-expanded-width-{form}")),
    )
}

pub(crate) fn tv() -> bool {
    TV.load(Ordering::Relaxed)
}

pub fn set_immersive(on: bool) {
    IMMERSIVE.store(on, Ordering::Relaxed);
}

pub(crate) fn side_inset(width: f32, form_factor: UiFormFactor) -> f32 {
    TV.store(form_factor == UiFormFactor::Tv, Ordering::Relaxed);
    let mode = MODE.load(Ordering::Relaxed);
    if mode == OFF
        || form_factor == UiFormFactor::Mobile
        || IMMERSIVE.load(Ordering::Relaxed)
        || overlays_content()
    {
        return 0.0;
    }
    let (rail, expanded) = widths(form_factor);
    let inset = if mode == EXPANDED { expanded } else { rail };
    if width - inset < 600.0 { 0.0 } else { inset }
}

pub(crate) fn state_sig(hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    LIVE.load(Ordering::Relaxed).hash(hasher);
    MODE.load(Ordering::Relaxed).hash(hasher);
    overlays_content().hash(hasher);
    IMMERSIVE.load(Ordering::Relaxed).hash(hasher);
    FOCUSED.load(Ordering::Relaxed).hash(hasher);
    if let Ok(query) = QUERY.read() {
        query.hash(hasher);
    }
}
