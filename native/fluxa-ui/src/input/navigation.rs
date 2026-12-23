use crate::*;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

static TOP_LABELS: AtomicU8 = AtomicU8::new(0);
pub(crate) fn set_top_labels(behavior: &str) {
    let mode = match behavior {
        "expanded" => 1,
        "collapsed" => 2,
        _ => 0,
    };
    TOP_LABELS.store(mode, Ordering::Relaxed);
}

static NAV_BOTTOM: AtomicU32 = AtomicU32::new(0);

pub fn nav_bar_bottom() -> f32 {
    f32::from_bits(NAV_BOTTOM.load(Ordering::Relaxed))
}
static NAV_BAND: AtomicU32 = AtomicU32::new(0);

pub fn nav_band() -> f32 {
    f32::from_bits(NAV_BAND.load(Ordering::Relaxed))
}
static NAV_LANGUAGE: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

pub fn set_nav_language(language: &str) {
    if let Ok(mut current) = NAV_LANGUAGE.write()
        && *current != language
    {
        *current = language.to_owned();
    }
}

const NAV_KEYS: [&str; 6] = [
    "home",
    "discover",
    "movies",
    "series",
    "library",
    "downloads",
];
pub(crate) fn nav_text(key: &str) -> String {
    let language = NAV_LANGUAGE.read().map(|l| l.clone()).unwrap_or_default();
    localized(key, &language)
}

pub(crate) fn nav_labels() -> [String; 6] {
    let language = NAV_LANGUAGE.read().map(|l| l.clone()).unwrap_or_default();
    [
        "nav.home",
        "nav.discover",
        "auto.movies",
        "auto.series_02b3bdba",
        "nav.library",
        "library.downloads",
    ]
    .map(|key| localized(key, &language))
}

pub(crate) fn nav_entries() -> Vec<(usize, String)> {
    let labels = nav_labels();
    let order = fluxa_theme::user::nav_items().unwrap_or_else(|| {
        let mut order = NAV_KEYS.map(str::to_owned).to_vec();
        if crate::widgets::sidebar::is_tv() {
            order.swap(0, 1);
        }
        order
    });
    order
        .iter()
        .filter_map(|key| NAV_KEYS.iter().position(|known| known == key))
        .map(|index| (index, labels[index].clone()))
        .collect()
}

pub fn nav_data(active: &str) -> serde_json::Value {
    let screens = NAV_KEYS;
    let icons = [
        "NavHome",
        "NavSearch",
        "NavMovies",
        "NavSeries",
        "NavLibrary",
        "Downloads",
    ];
    let items: Vec<_> = nav_entries()
        .into_iter()
        .map(|(index, label)| {
            let class = if screens[index] == active {
                "navbar-item-active"
            } else {
                "navbar-item"
            };
            let content_type = match screens[index] {
                "movies" => "movie",
                "series" => "series",
                _ => "",
            };
            let class = if content_type.is_empty() {
                class.to_owned()
            } else {
                format!("{class} browse")
            };
            serde_json::json!({
                "screen": if content_type.is_empty() { screens[index] } else { "discover" },
                "contentType": content_type,
                "label": label,
                "icon": icons[index],
                "class": class,
                "state": match (screens[index] == active, content_type.is_empty()) {
                    (true, true) => "active",
                    (true, false) => "active browse",
                    (false, true) => "",
                    (false, false) => "browse",
                },
                "active": screens[index] == active,
            })
        })
        .collect();
    let on_item = items.iter().any(|item| item["active"] == true);
    serde_json::json!({
        "items": items,
        "rail": crate::widgets::sidebar::rail_enabled(),
        "sidebarOverlay": crate::widgets::sidebar::overlays_content(),
        "profile": { "active": !on_item },
        "update": crate::screens::update::update_data(),
    })
}

pub fn is_navigation_node(node: u64) -> bool {
    matches!(
        node,
        NODE_HOME
            | NODE_LIBRARY
            | NODE_DISCOVER
            | NODE_CALENDAR
            | NODE_LIVE_TV
            | NODE_PROFILE
            | NODE_SIDEBAR_SEARCH
            | NODE_SIDEBAR_DOWNLOADS
            | NODE_UPDATE_OPEN
    )
}
