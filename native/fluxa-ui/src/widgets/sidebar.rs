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
static HOT: AtomicBool = AtomicBool::new(false);
static HOT_CHANGED: AtomicBool = AtomicBool::new(false);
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

pub(crate) fn is_tv() -> bool {
    TV.load(Ordering::Relaxed)
}

pub(crate) fn overlays_content() -> bool {
    OVERLAY.load(Ordering::Relaxed)
}

pub(crate) fn rail_enabled() -> bool {
    MODE.load(Ordering::Relaxed) != OFF
}

pub fn set_nav_hot(hot: bool) {
    if HOT.swap(hot, Ordering::Relaxed) != hot {
        HOT_CHANGED.store(true, Ordering::Relaxed);
    }
}

pub fn nav_hot() -> bool {
    HOT.load(Ordering::Relaxed)
}

pub fn take_nav_hot_changed() -> bool {
    HOT_CHANGED.swap(false, Ordering::Relaxed)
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
