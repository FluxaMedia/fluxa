use fluxa_renderer::ui::{GamepadButton, Key};
use serde_json::{Value, json};
use web_time::Instant;

use crate::controls::input::{request_discover_search, schedule_discover_search};
use crate::{
    KeyInput, NativeAction, RendererState, Route, ScrollKey, UiAction, core_value,
    logical_viewport, rebuild_current_ui, remember_actions, reset_ui,
};

const FIELD: &str = "unifiedSearch";
const PER_GROUP: usize = 5;
const CONTENT_LIMIT: usize = 8;
const WHEEL_STEP: f32 = 40.0;

#[derive(Default)]
pub(crate) struct UnifiedSearch {
    query: String,
    previous: String,
    seen: Option<(u64, usize, usize)>,
    hits: Vec<Hit>,
    selected: usize,
    start: usize,
    wheel: f32,
}

#[derive(Clone)]
enum Target {
    Node(u64),
    Settings { section: usize, row: Option<String> },
    Action(Box<NativeAction>),
    Channel(Value),
}

#[derive(Clone)]
struct Hit {
    group: &'static str,
    title: String,
    detail: String,
    icon: &'static str,
    terms: Vec<String>,
    target: Target,
}

impl Hit {
    fn new(group: &'static str, title: String, icon: &'static str, target: Target) -> Self {
        Self {
            group,
            title,
            detail: String::new(),
            icon,
            terms: Vec::new(),
            target,
        }
    }
}

fn language(state: &RendererState) -> String {
    state.settings.language().to_owned()
}

pub(crate) fn is_open(state: &RendererState) -> bool {
    state.search.is_some()
}

pub(crate) fn open(state: &mut RendererState) {
    if state.search.is_none() {
        state.card_menu = None;
        crate::skins::take_field(FIELD);
        state.search = Some(UnifiedSearch {
            previous: state.discover.query.clone(),
            ..UnifiedSearch::default()
        });
        refresh(state);
    }
    state.keyboard_focus_visible = false;
    if let Some(gpu) = state.gpu.as_ref() {
        fluxa_ui::request_field_focus(
            fluxa_ui::gfx::Context::from_backend(&gpu.egui_context),
            FIELD,
        );
    }
}

pub(crate) fn dismiss(state: &mut RendererState) {
    let Some(search) = state.search.take() else {
        return;
    };
    restore_discover(state, &search.previous);
    crate::skins::take_field(FIELD);
    reset_ui(state);
}

fn restore_discover(state: &mut RendererState, previous: &str) {
    if state.discover.query != previous {
        state.discover.query = previous.to_owned();
        state.search_due = None;
        request_discover_search(state);
    }
}

pub(crate) fn tick(state: &mut RendererState) {
    if state.search.is_none() {
        return;
    }
    if state.player_full() || state.profiles.is_some() || state.welcome.is_some() {
        dismiss(state);
        return;
    }
    let query = crate::skins::field_value(FIELD)
        .unwrap_or_default()
        .trim()
        .to_owned();
    let seen = (
        state.discover.generation,
        state.discover.results.len(),
        state.guide.channels.len(),
    );
    let Some(search) = state.search.as_mut() else {
        return;
    };
    let typed = search.query != query;
    if !typed && search.seen == Some(seen) {
        return;
    }
    if typed {
        search.query = query.clone();
        search.selected = 0;
        search.start = 0;
    }
    search.seen = Some(seen);
    let previous = search.previous.clone();
    refresh(state);
    if typed {
        if query.chars().count() >= 2 && !opens_directly(state) {
            state.discover.query = query;
            schedule_discover_search(state);
        } else {
            restore_discover(state, &previous);
        }
    }
    state.redraw_at = Some(Instant::now());
}

fn opens_directly(state: &RendererState) -> bool {
    state
        .search
        .as_ref()
        .is_some_and(|search| search.hits.iter().any(|hit| hit.group == "open"))
}

fn refresh(state: &mut RendererState) {
    let Some(query) = state.search.as_ref().map(|search| search.query.clone()) else {
        return;
    };
    let language = language(state);
    let mut candidates = screens(&language);
    if !query.is_empty() {
        candidates.extend(settings(state));
        candidates.extend(library(state, &language));
        candidates.extend(channels(state));
    }
    let entries: Vec<_> = candidates
        .iter()
        .enumerate()
        .map(|(key, hit)| {
            json!({"key": key, "group": hit.group, "title": hit.title, "terms": hit.terms})
        })
        .collect();
    let per_group = if query.is_empty() {
        candidates.len()
    } else {
        PER_GROUP
    };
    let plan = core_value(
        "unifiedSearch",
        json!({"query": query, "entries": entries, "perGroup": per_group}),
    )
    .unwrap_or_default();
    let mut hits: Vec<Hit> = plan["open"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|action| direct(action, &query, &language))
        .collect();
    let direct_only = !hits.is_empty();
    hits.extend(
        plan["keys"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|key| candidates.get(key.as_u64()? as usize).cloned()),
    );
    if !direct_only && query.chars().count() >= 2 {
        hits.extend(content(state, &query));
        hits.push(Hit::new(
            "discover",
            fluxa_ui::localized("search.in_discover", &language).replace("%s", &query),
            "Search",
            Target::Action(Box::new(NativeAction::Search {
                query: query.clone(),
            })),
        ));
    }
    if let Some(search) = state.search.as_mut() {
        search.selected = search.selected.min(hits.len().saturating_sub(1));
        search.hits = hits;
    }
}

fn screens(language: &str) -> Vec<Hit> {
    [
        ("nav.home", "NavHome", fluxa_ui::NODE_HOME),
        ("nav.discover", "NavSearch", fluxa_ui::NODE_DISCOVER),
        ("nav.library", "NavLibrary", fluxa_ui::NODE_LIBRARY),
        ("nav.calendar", "Calendar", fluxa_ui::NODE_CALENDAR),
        ("nav.live_tv", "Live", fluxa_ui::NODE_LIVE_TV),
        (
            "library.downloads",
            "Downloads",
            fluxa_ui::NODE_SIDEBAR_DOWNLOADS,
        ),
        ("nav.settings", "Settings", fluxa_ui::NODE_PROFILE),
    ]
    .into_iter()
    .map(|(key, icon, node)| {
        let mut hit = Hit::new(
            "go",
            fluxa_ui::localized(key, language),
            icon,
            Target::Node(node),
        );
        hit.terms = vec![fluxa_ui::localized(key, "en")];
        hit
    })
    .collect()
}

fn settings(state: &RendererState) -> Vec<Hit> {
    fluxa_ui::settings_search_entries(&state.settings, logical_viewport(state))
        .into_iter()
        .map(|entry| Hit {
            group: "settings",
            title: entry.title.clone(),
            detail: entry.detail,
            icon: "Settings",
            terms: entry.terms,
            target: Target::Settings {
                section: entry.section,
                row: entry.row.then_some(entry.title.clone()),
            },
        })
        .collect()
}

fn detail_hit(group: &'static str, card: &fluxa_ui::HomeCard) -> Option<Hit> {
    let mut hit = Hit::new(
        group,
        card.title.clone(),
        "Movie",
        Target::Action(Box::new(NativeAction::Detail {
            id: card.id.clone()?,
            item_type: card.item_type.clone()?,
            preview: card.preview(),
        })),
    );
    hit.detail = card.subtitle.clone();
    Some(hit)
}

fn library(state: &RendererState, language: &str) -> Vec<Hit> {
    let library = &state.library;
    let mut seen = std::collections::HashSet::new();
    [
        &library.watching,
        &library.watchlist,
        &library.liked,
        &library.completed,
        &library.on_hold,
        &library.dropped,
    ]
    .into_iter()
    .flatten()
    .filter(|card| seen.insert(card.id.clone()))
    .filter_map(|card| detail_hit("library", card))
    .map(|mut hit| {
        if hit.detail.is_empty() {
            hit.detail = fluxa_ui::localized("nav.library", language);
        }
        hit
    })
    .collect()
}

fn channels(state: &RendererState) -> Vec<Hit> {
    state
        .guide
        .channels
        .iter()
        .map(|channel| {
            Hit::new(
                "channels",
                channel.name.clone(),
                "Live",
                Target::Channel(channel.raw.clone()),
            )
        })
        .collect()
}

fn content(state: &RendererState, query: &str) -> Vec<Hit> {
    let answered = state
        .core_snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.pointer("/search/query"))
        .and_then(Value::as_str)
        .is_some_and(|answered| answered.trim() == query);
    if !answered {
        return Vec::new();
    }
    state
        .discover
        .results
        .iter()
        .filter_map(|card| detail_hit("content", card))
        .take(CONTENT_LIMIT)
        .collect()
}

fn direct(action: &Value, query: &str, language: &str) -> Option<Hit> {
    let native: NativeAction = serde_json::from_value(action.clone()).ok()?;
    let title = match &native {
        NativeAction::Detail { id, item_type, .. } => {
            let kind = fluxa_ui::localized(&format!("settings.addon_type.{item_type}"), language);
            format!("{id} · {kind}")
        }
        _ => query.to_owned(),
    };
    Some(Hit::new(
        "open",
        title,
        "Search",
        Target::Action(Box::new(native)),
    ))
}

fn visible_rows(state: &RendererState) -> usize {
    let height = logical_viewport(state).height;
    (((height - 260.0) / 52.0) as usize).clamp(3, 10)
}

pub(crate) fn view(state: &mut RendererState) -> Option<Value> {
    let rows = state.search.as_ref().map(|_| visible_rows(state))?;
    let language = language(state);
    let search = state.search.as_mut()?;
    search.start = search
        .start
        .min(search.selected)
        .max((search.selected + 1).saturating_sub(rows));
    let mut group = "";
    let items: Vec<_> = search
        .hits
        .iter()
        .enumerate()
        .skip(search.start)
        .take(rows)
        .map(|(index, hit)| {
            let header = if group == hit.group || hit.group == "discover" {
                String::new()
            } else {
                fluxa_ui::localized(&format!("search.group.{}", hit.group), &language)
            };
            group = hit.group;
            json!({
                "index": index,
                "header": header,
                "title": hit.title,
                "detail": hit.detail,
                "icon": hit.icon,
                "selected": index == search.selected,
            })
        })
        .collect();
    Some(json!({
        "placeholder": fluxa_ui::localized("search.placeholder", &language),
        "emptyText": fluxa_ui::localized("search.empty", &language),
        "empty": items.is_empty(),
        "items": items,
    }))
}

fn step(state: &mut RendererState, forward: bool) {
    let Some(search) = state.search.as_mut() else {
        return;
    };
    let count = search.hits.len().max(1);
    search.selected = if forward {
        (search.selected + 1) % count
    } else {
        (search.selected + count - 1) % count
    };
}

pub(crate) fn wheel(state: &mut RendererState, delta_y: f32) {
    let Some(search) = state.search.as_mut() else {
        return;
    };
    search.wheel += delta_y;
    let steps = (search.wheel / WHEEL_STEP) as i32;
    search.wheel -= steps as f32 * WHEEL_STEP;
    let last = search.hits.len().saturating_sub(1) as i32;
    search.selected = (search.selected as i32 + steps).clamp(0, last) as usize;
}

pub(crate) fn chord(state: &mut RendererState, chord: &str) -> bool {
    if state.search.is_none() {
        return false;
    }
    match chord {
        "up" | "shift+tab" => step(state, false),
        "down" | "tab" => step(state, true),
        "enter" => activate(state),
        "escape" => dismiss(state),
        _ => return false,
    }
    true
}

pub(crate) fn key(state: &mut RendererState, input: KeyInput) -> bool {
    if state.search.is_none() {
        return false;
    }
    match input {
        KeyInput::Key(Key::Up | Key::ShiftTab) | KeyInput::Gamepad(GamepadButton::DPadUp) => {
            step(state, false);
        }
        KeyInput::Key(Key::Down | Key::Tab) | KeyInput::Gamepad(GamepadButton::DPadDown) => {
            step(state, true);
        }
        KeyInput::Key(Key::Enter) | KeyInput::Gamepad(GamepadButton::South) => activate(state),
        KeyInput::Key(Key::Back | Key::Escape) | KeyInput::Gamepad(GamepadButton::East) => {
            dismiss(state);
        }
        _ => return false,
    }
    true
}

pub(crate) fn activate(state: &mut RendererState) {
    if let Some(index) = state.search.as_ref().map(|search| search.selected) {
        pick(state, index);
    }
}

pub(crate) fn pick(state: &mut RendererState, index: usize) {
    let Some(target) = state
        .search
        .as_ref()
        .and_then(|search| search.hits.get(index))
        .map(|hit| hit.target.clone())
    else {
        return;
    };
    let Some(search) = state.search.take() else {
        return;
    };
    crate::skins::take_field(FIELD);
    match &target {
        Target::Action(action) => match action.as_ref() {
            NativeAction::Search { query } => {
                state.search_due = None;
                crate::skins::set_field("discoverSearch", query.clone());
            }
            _ => restore_discover(state, &search.previous),
        },
        _ => restore_discover(state, &search.previous),
    }
    reset_ui(state);
    match target {
        Target::Node(node) => {
            rebuild_current_ui(state);
            remember_actions(state, vec![UiAction::Activated(node)]);
        }
        Target::Settings { section, row } => open_settings(state, section, row),
        Target::Action(action) => state.pending_native_actions.push(*action),
        Target::Channel(raw) => {
            let item = crate::state::actions::playback_item(&raw, None, None);
            state
                .pending_native_actions
                .push(NativeAction::StartPlayback { item });
        }
    }
}

fn open_settings(state: &mut RendererState, section: usize, row: Option<String>) {
    state.settings.active_section = section;
    state.settings.section_open = true;
    state.settings.page_open = true;
    state.settings.search = row.unwrap_or_default();
    crate::skins::set_field("settingsSearch", state.settings.search.clone());
    state.scroll_reset(ScrollKey::Screen(Route::Settings));
    state.pending_native_actions.push(NativeAction::Navigate {
        destination: Route::Settings,
    });
}
