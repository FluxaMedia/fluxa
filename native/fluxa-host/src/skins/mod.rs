use crate::state::route::{NativeAction, Route};
use fluxa_skin::{FormFactor, Resolved, ResolvedAction, Skin};
use fluxa_ui::{HomeLayout, HomeModel, SettingsModel, SkinFrame, SkinTarget, UiFormFactorJson};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

mod bundled;
mod consent;
mod editor;
mod ext;
mod fingerprint;
mod inspect;
mod install;
mod keys;
mod nodes;
mod safe;
mod store;
pub mod studio;
#[cfg(test)]
mod tests;
mod theme;
mod tree;
mod watch;

use self::bundled::*;
pub(crate) use self::editor::theme_op;
pub(crate) use self::ext::{
    Request as ScriptRequest, act as script_act, sync as script_sync,
    take_requests as script_requests, tracker_call, trackers,
};
#[cfg(test)]
pub(crate) use self::ext::{SERIAL as SCRIPT_SERIAL, app as script_app, enqueue as script_enqueue};
pub(crate) use self::fingerprint::Extra;
use self::fingerprint::*;
pub(crate) use self::inspect::{close_inspector, inspector_data, toggle_inspector};
use self::install::*;
pub use self::install::{activate, install};
pub(crate) use self::install::{
    ask_removal, go_back, install_from, keep_skin, set_scripts, try_skin, uninstall, use_skin,
};
pub(crate) use self::keys::prepare_light;
use self::keys::*;
use self::nodes::*;
pub(crate) use self::nodes::{
    Local, action_for_node, canonical, detail_node, edit_field, field_name, field_text,
    field_value, fill_for_node, home_card_node, home_card_position, is_field, item_for_node,
    local_for_node, menu_dismissers, remember, remember_more, set_field, skin_action,
    submit_for_node, take_field,
};
pub(crate) use self::safe::resume as leave_safe_mode;
use self::theme::*;
pub(crate) use self::theme::{clear_custom_css, load};
use self::tree::RowsKey;
pub(crate) use self::tree::{Screens, TREE_NANOS, begin_frame, changed, prepare_home, touch, tree};
use self::watch::*;
pub(crate) use self::watch::{next_watch, poll_dev};
static DEFAULT: RwLock<Option<Arc<Skin>>> = RwLock::new(None);
static ACTIVE: RwLock<Option<Arc<Skin>>> = RwLock::new(None);
static PATCHED: RwLock<Option<Arc<Skin>>> = RwLock::new(None);
static PAGE: Mutex<Option<String>> = Mutex::new(None);
static TARGETS: Mutex<Vec<(u64, SkinTarget)>> = Mutex::new(Vec::new());
static RESOLVE: LazyLock<Mutex<HashMap<String, (fluxa_skin::ResolveCache, u64)>>> =
    LazyLock::new(Default::default);
#[derive(Clone)]
struct ScreenData {
    content: u64,
    base: u64,
    rows: RowsKey,
    value: Arc<Value>,
}

static DATA: LazyLock<Mutex<HashMap<String, ScreenData>>> = LazyLock::new(Default::default);
static CACHE: LazyLock<Mutex<HashMap<String, (u64, Arc<Vec<Resolved>>)>>> =
    LazyLock::new(Default::default);
static STAMPS: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(Default::default);
static IDLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static IDLE_FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
const IDLE_REFRESH: u32 = 6;
static FIELDS: LazyLock<Mutex<Fields>> = LazyLock::new(Default::default);
static FAILED: Mutex<Option<String>> = Mutex::new(None);
static MANAGER: Mutex<Manager> = Mutex::new(Manager {
    data_dir: None,
    installed: Vec::new(),
    allowed: Vec::new(),
    message: None,
    busy: false,
    trying: None,
    before: None,
    removing: None,
    grown: Vec::new(),
    broken: Vec::new(),
    generation: 0,
});

#[derive(Hash)]
struct Installed {
    id: String,
    name: String,
    hosts: Vec<String>,
    permissions: Vec<String>,
    scripted: bool,
}

#[derive(Default)]
struct Fields {
    values: Arc<HashMap<String, String>>,
    key: Option<u64>,
}

impl Fields {
    fn edit(&mut self) -> &mut HashMap<String, String> {
        self.key = None;
        Arc::make_mut(&mut self.values)
    }

    fn snapshot(&mut self) -> (Arc<HashMap<String, String>>, u64) {
        let values = &self.values;
        let key = *self.key.get_or_insert_with(|| {
            let mut names: Vec<_> = values.iter().collect();
            names.sort();
            let mut hasher = fluxa_ui::FastHasher::default();
            names.hash(&mut hasher);
            hasher.finish()
        });
        (values.clone(), key)
    }
}

struct Manager {
    data_dir: Option<std::path::PathBuf>,
    installed: Vec<Installed>,
    allowed: Vec<String>,
    message: Option<String>,
    busy: bool,
    trying: Option<String>,
    before: Option<String>,
    removing: Option<String>,
    grown: Vec<String>,
    broken: Vec<String>,
    generation: u64,
}

fn data_dir() -> Option<PathBuf> {
    MANAGER.lock().ok()?.data_dir.clone()
}

fn skin_for(screen: &str) -> Option<Arc<Skin>> {
    let active = ACTIVE.read().ok()?.clone();
    let default = PATCHED
        .read()
        .ok()?
        .clone()
        .or_else(|| DEFAULT.read().ok()?.clone());
    [active, default]
        .into_iter()
        .flatten()
        .find(|skin| skin.replaces(screen))
}

pub(crate) fn open_page(name: &str) {
    let screen = format!("page.{name}");
    if skin_for(&screen).is_some()
        && let Ok(mut page) = PAGE.lock()
    {
        *page = Some(screen);
    }
}

pub(crate) fn close_page() -> bool {
    PAGE.lock().is_ok_and(|mut page| page.take().is_some())
}

pub(crate) fn page_open() -> bool {
    PAGE.lock().is_ok_and(|page| page.is_some())
}

fn menu_data(view: &crate::menus::card_menu::MenuView, library: &fluxa_ui::LibraryModel) -> Value {
    let items: Vec<_> = view
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            json!({
                "index": index,
                "label": item.label,
                "icon": item.icon,
                "appIcon": item.app_icon,
                "person": item.avatar.is_some(),
                "image": item.avatar.as_deref().filter(|url| !url.is_empty()),
                "selected": view.selected == Some(index),
            })
        })
        .collect();
    let card = view.card.as_ref().map(|source| {
        let mut card = serde_json::to_value(source).unwrap_or_default();
        decorate(&mut card, source, &library.personal);
        card
    });
    let origin = view
        .origin
        .map(|[x, y, width, height]| format!("{x} {y} {width} {height}"));
    json!({
        "title": view.title,
        "motion": if origin.is_some() { "menu-fly" } else { "menu-settle" },
        "origin": origin,
        "card": card,
        "episode": view.episode,
        "files": view.files,
        "focus": view.card.is_some() || view.episode.is_some(),
        "short": items.len() <= 9,
        "long": items.len() > 9,
        "items": items,
        "x": view.anchor.x,
        "y": view.anchor.y,
    })
}

pub(crate) fn menu_skinned() -> bool {
    skin_for("menu").is_some()
}

pub(crate) fn canvas(form: UiFormFactorJson) -> Option<f32> {
    let skin = skin_for("home")?;
    skin.canvas(match form {
        UiFormFactorJson::Mobile => FormFactor::Mobile,
        UiFormFactorJson::Desktop => FormFactor::Desktop,
        UiFormFactorJson::Tv => FormFactor::Tv,
    })
}

fn decorate(card: &mut Value, source: &fluxa_ui::HomeCard, personal: &fluxa_ui::PersonalIndex) {
    decorate_personal(card, source, personal);
    let still = (source.row_kind == fluxa_ui::HomeRowKind::Continue)
        .then(|| {
            source
                .raw
                .get("lastEpisodeThumbnail")
                .and_then(Value::as_str)
                .filter(|url| !url.is_empty())
        })
        .flatten();
    card["previewArt"] = json!(
        still
            .or(source.backdrop_url.as_deref())
            .or(source.artwork_url.as_deref())
    );
    card["continue"] = json!(source.row_kind == fluxa_ui::HomeRowKind::Continue);
    card["logoArt"] = source.preview().get("logo").cloned().unwrap_or_default();
}

fn decorate_personal(
    card: &mut Value,
    source: &fluxa_ui::HomeCard,
    personal: &fluxa_ui::PersonalIndex,
) -> bool {
    let personal = source
        .id
        .as_deref()
        .and_then(|id| personal.get(id))
        .unwrap_or_default();
    let mut changed = false;
    for (name, value) in [
        ("saved", json!(personal.saved)),
        ("watched", json!(personal.watched)),
        ("percent", json!(source.progress.max(personal.progress))),
        (
            "hasProgress",
            json!(source.progress > 0.0 || personal.progress > 0.0),
        ),
    ] {
        if card.get(name) != Some(&value) {
            card[name] = value;
            changed = true;
        }
    }
    changed
}

fn decorate_list(list: &mut Value, cards: &[fluxa_ui::HomeCard], library: &fluxa_ui::LibraryModel) {
    for (card, source) in list.as_array_mut().into_iter().flatten().zip(cards) {
        decorate(card, source, &library.personal);
    }
}

fn truthy_arg(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::String(text) => text == "true",
        _ => false,
    }
}

pub(crate) fn native_action(action: &ResolvedAction) -> Option<NativeAction> {
    let value = match action.name.as_str() {
        "play" => {
            json!({"type": "play", "id": text(action, "id")?, "itemType": text(action, "type")?})
        }
        "open_detail" => {
            let id = text(action, "id")?;
            if text(action, "folder").as_deref() == Some("true") {
                return serde_json::from_value(json!({"type": "folder", "id": id})).ok();
            }
            let preview = fluxa_ui::card_preview(&id);
            json!({"type": "detail", "id": id, "itemType": text(action, "type")?, "preview": preview})
        }
        "navigate" => match text(action, "contentType").filter(|kind| !kind.is_empty()) {
            Some(kind) => json!({"type": "browse", "contentType": kind}),
            None => json!({"type": "navigate", "destination": text(action, "screen")?}),
        },
        "back" => json!({"type": "back"}),
        "search" => json!({"type": "search", "query": text(action, "query")?}),
        "load_more" => json!({"type": "loadMore", "rowId": text(action, "row")?}),
        "set_setting" => {
            json!({"type": "settingsChange", "key": text(action, "key")?, "value": action.args.get("value")?})
        }
        "save_field" => {
            json!({"type": "settingsChange", "key": text(action, "key")?, "value": field_value(&text(action, "key")?).unwrap_or_default()})
        }
        "open_settings" => match text(action, "page").and_then(|page| page.parse::<usize>().ok()) {
            Some(index) => json!({"type": "settingsSection", "index": index}),
            None => json!({"type": "navigate", "destination": "settings"}),
        },
        "mark_watched" => {
            let id = text(action, "id")?;
            let watched = action.args.get("watched").is_some_and(truthy_arg);
            let meta = fluxa_ui::card_raw(&id)?;
            json!({"type": "coreCommand", "command": {
                "type": "markWatchedRequested",
                "seriesId": id,
                "videoIds": [id],
                "watched": !watched,
                "meta": meta,
            }})
        }
        "clear_progress" => {
            let meta = fluxa_ui::card_raw(&text(action, "id")?)?;
            json!({"type": "coreCommand", "command": {"type": "clearPlaybackProgressRequested", "meta": meta}})
        }
        "watchlist_toggle" => {
            json!({"type": "toggleWatchlist", "item": {"id": text(action, "id")?, "type": text(action, "type")?}})
        }
        _ => return None,
    };
    serde_json::from_value(value).ok()
}
