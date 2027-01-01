use super::*;

pub(super) static DIRTY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn touch() {
    DIRTY.store(true, std::sync::atomic::Ordering::Relaxed);
}

static WAKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn bump() {
    DIRTY.store(true, std::sync::atomic::Ordering::Relaxed);
    WAKE.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn changed() -> Option<web_time::Instant> {
    WAKE.load(std::sync::atomic::Ordering::Relaxed)
        .then(web_time::Instant::now)
}

pub(crate) fn begin_frame(idle: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    WAKE.store(false, Relaxed);
    super::safe::frame_drawn();
    let idle = idle && !DIRTY.swap(false, Relaxed);
    if idle {
        let frames = IDLE_FRAMES.fetch_add(1, Relaxed) + 1;
        IDLE.store(frames % IDLE_REFRESH != 0, Relaxed);
    } else {
        IDLE_FRAMES.store(0, Relaxed);
        IDLE.store(false, Relaxed);
    }
}

pub(super) fn windows_stamp(windows: &fluxa_skin::Windows) -> u64 {
    let mut hasher = fluxa_ui::FastHasher::default();
    windows.hash(&mut hasher);
    hasher.finish()
}

pub(crate) static TREE_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(super) struct TreeTiming(web_time::Instant);

impl Drop for TreeTiming {
    fn drop(&mut self) {
        TREE_NANOS.fetch_add(
            self.0.elapsed().as_nanos() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Screens<'a> {
    pub home: &'a HomeModel,
    pub settings: &'a SettingsModel,
    pub library: &'a fluxa_ui::Memo<fluxa_ui::LibraryModel>,
    pub library_tab: fluxa_ui::LibraryTab,
    pub discover: &'a fluxa_ui::DiscoverModel,
    pub calendar: &'a fluxa_ui::CalendarModel,
    pub detail: &'a fluxa_ui::DetailModel,
}

pub(crate) fn tree(
    screens: &Screens<'_>,
    route: Route,
    extra: Extra<'_>,
) -> Option<Arc<Vec<Resolved>>> {
    let Screens {
        home,
        settings,
        library,
        library_tab,
        discover,
        calendar,
        detail,
    } = *screens;
    let _timing = TreeTiming(web_time::Instant::now());
    let page = PAGE.lock().ok().and_then(|page| page.clone());
    let screen = match extra {
        Extra::Profiles(_) => "profiles",
        Extra::Player(_) => "player",
        Extra::Folder(..) => "folder",
        Extra::Guide(_) => "live",
        Extra::Welcome(_) => "welcome",
        Extra::Menu(_) => "menu",
        Extra::Search(_) => "search",
        Extra::Toast(_) | Extra::PlayerToast(_) => "toast",
        Extra::Tip(_) => "tip",
        Extra::Inspector(_) => "inspector",
        Extra::Update(_) => "update",
        Extra::WhatsNew(_) => "whatsnew",
        Extra::Window(..) => "window",
        Extra::Trailer(_) => "trailer",
        Extra::Mini(_) => "mini",
        Extra::Watch(_) => "watch",
        Extra::Modal => "detail_modal",
        Extra::Dialog(_) => "dialog",
        Extra::Sources(_) => "sources",
        Extra::Recommendations(_) => "recommendations",
        Extra::None => match &page {
            Some(page) => page,
            None => route.as_str(),
        },
    };
    let skin = skin_for(screen)?;
    let windows = fluxa_ui::grid_windows();
    let stamp = windows_stamp(&windows);
    if IDLE.load(std::sync::atomic::Ordering::Relaxed) {
        if let Ok(cache) = CACHE.lock()
            && let Some((_, tree)) = cache.get(screen)
            && STAMPS
                .lock()
                .is_ok_and(|stamps| stamps.get(screen) == Some(&stamp))
        {
            let tree = tree.clone();
            warm(&skin, screen);
            return Some(tree);
        }
        let known = DATA.lock().ok().and_then(|data| data.get(screen).cloned());
        if let Some(ScreenData {
            base, value: data, ..
        }) = known
        {
            return resolve_screen(&skin, screen, home, settings, &data, base, windows, stamp);
        }
    }
    let (fields, fields_key) = FIELDS
        .lock()
        .map(|mut fields| fields.snapshot())
        .unwrap_or_default();
    let mut nav = fluxa_ui::nav_data(match route {
        Route::Detail => "home",
        Route::Library if library.downloads_open => "downloads",
        _ => screen,
    });

    let overlay = nav["sidebarOverlay"] == true;
    nav["sidebarStyle"] = json!(match (overlay, fluxa_ui::nav_hot()) {
        (false, _) => "",
        (true, true) => "transparent-sidebar",
        (true, false) => "transparent-sidebar resting",
    });
    let behavior = if overlay {
        "collapsed"
    } else {
        settings
            .values
            .get("navSidebarMode")
            .and_then(Value::as_str)
            .unwrap_or("hover")
    };
    let behavior = if behavior == "hover"
        && fluxa_ui::nav_hot()
        && home.form_factor != UiFormFactorJson::Mobile
    {
        "expanded"
    } else {
        behavior
    };
    let current = page.as_deref().and_then(|page| page.strip_prefix("page."));
    nav["pages"] = json!(
        ACTIVE
            .read()
            .ok()
            .and_then(|skin| skin.clone())
            .map(|skin| skin
                .manifest
                .nav
                .iter()
                .map(|entry| json!({
                    "page": entry.page,
                    "label": entry.label,
                    "icon": entry.icon.as_deref().unwrap_or("NavLibrary"),
                    "class": if current == Some(entry.page.as_str()) { "navbar-item-active" } else { "navbar-item" },
                    "active": current == Some(entry.page.as_str()),
                    "state": if current == Some(entry.page.as_str()) { "active" } else { "" },
                }))
                .collect::<Vec<_>>())
            .unwrap_or_default()
    );
    nav["expanded"] = json!(behavior == "expanded");
    nav["collapsed"] = json!(behavior == "collapsed");
    nav["tabLabels"] =
        json!(settings.values.get("navLabels").and_then(Value::as_bool) != Some(false));
    nav["width"] = json!(if behavior == "expanded" { "wide" } else { "" });
    nav["hover"] = json!(
        home.form_factor == UiFormFactorJson::Desktop
            && behavior != "expanded"
            && behavior != "collapsed"
    );
    let screen_data = || match route {
        Route::Library => fluxa_ui::library_data(library, library_tab),
        Route::Discover => fluxa_ui::discover_data(discover),
        Route::Calendar => fluxa_ui::calendar_data(calendar),
        Route::Detail => fluxa_ui::detail_data(detail),
        _ => Value::Null,
    };
    let prefs = if route == Route::Settings {
        prefs_data(settings, home.form_factor.into(), &fields)
    } else {
        Value::Null
    };
    let screen_key = if route == Route::Discover {
        let mut hasher = fluxa_ui::FastHasher::default();
        (
            discover.results.len(),
            discover.results.last().and_then(|card| card.id.as_deref()),
            discover.next_page.as_ref().map(json_key),
            discover.generation,
            discover.searching,
            &discover.content_type,
            &discover.selected_catalog_key,
            &discover.selected_extra_value,
            discover.is_loading || discover.catalogs_loading,
            discover.error.is_some(),
        )
            .hash(&mut hasher);
        hasher.finish()
    } else if route == Route::Library {
        let mut hasher = fluxa_ui::FastHasher::default();
        (library.revision(), library_tab.core_tab_key()).hash(&mut hasher);
        hasher.finish()
    } else if route == Route::Settings {
        json_key(&prefs)
    } else if route == Route::Detail {
        detail_key(detail)
    } else if route == Route::Calendar {
        calendar_key(calendar)
    } else {
        0
    };
    let screen_key = {
        let mut hasher = fluxa_ui::FastHasher::default();
        (screen_key, Arc::as_ptr(&library.personal) as usize).hash(&mut hasher);
        hasher.finish()
    };
    let build_extra = || match extra {
        Extra::Profiles(model) => fluxa_ui::profiles_data(model, home.form_factor.into()),
        Extra::Player(model) => {
            fluxa_ui::player_data_for(model, matches!(home.form_factor, UiFormFactorJson::Mobile))
        }
        Extra::Folder(model, tab) => fluxa_ui::folder_data(model, tab),
        Extra::Guide(model) => fluxa_ui::guide_data(model),
        Extra::Welcome(model) => fluxa_ui::welcome_data(model),
        Extra::Menu(view) => menu_data(view, library),
        Extra::Search(data) => data.clone(),
        Extra::Toast(text) => json!({"text": text}),
        Extra::PlayerToast(data) => (*data).clone(),
        Extra::Modal => fluxa_ui::detail_data(detail),
        Extra::Dialog(data) => data.clone(),
        Extra::Sources(player) => fluxa_ui::sources_data(player),
        Extra::Recommendations(player) => fluxa_ui::recommendations_data(player),
        Extra::Mini(player) => json!({
            "playIcon": if player.paused { "PlayFilled" } else { "PauseFilled" },
            "ratio": if player.duration > 0.0 { (player.position / player.duration).clamp(0.0, 1.0) } else { 0.0 },
        }),
        Extra::Watch(model) => fluxa_ui::watch_data(model),
        Extra::Update(version) => json!({"version": version}),
        Extra::Trailer(data) | Extra::Inspector(data) | Extra::WhatsNew(data) => (*data).clone(),
        Extra::Window(full) => json!({"icon": if full { "CornersIn" } else { "CornersOut" }}),
        Extra::Tip(tip) => json!({
            "text": tip.text,
            "x": tip.rect.center().x,
            "y": tip.rect.bottom() + 8.0,
            "above": tip.rect.top() - 8.0,
        }),
        Extra::None => Value::Null,
    };
    let (extra_key, built) = match extra {
        Extra::Modal => (detail_key(detail), None),
        Extra::Folder(model, tab) => (folder_key(model, tab), None),
        _ => {
            let data = build_extra();
            (json_key(&data), Some(data))
        }
    };
    if let Some(active) = ACTIVE.read().ok().and_then(|slot| slot.clone()) {
        ext::start(&active);
    }
    let content = fingerprint(
        screen,
        &skin,
        home,
        settings,
        nav["rail"] == true,
        &(hero_key(home), screen_key, extra_key),
        ext::version(),
    );
    let base = {
        let mut hasher = fluxa_ui::FastHasher::default();
        content.hash(&mut hasher);
        if skin.reads(screen, "home") {
            (
                trailer_item(home),
                home.trailer_sound,
                home.hero_pinned().then_some(home.hero_source()),
                home.hero_open,
            )
                .hash(&mut hasher);
        }
        if skin.reads(screen, "nav") {
            json_key(&nav).hash(&mut hasher);
        }
        if skin.reads(screen, "fields") {
            fields_key.hash(&mut hasher);
        }
        if route == Route::Discover && skin.reads(screen, "discover") {
            discover.query.hash(&mut hasher);
        }
        hasher.finish()
    };
    let key = tree_key(base, &windows);
    if let Ok(cache) = CACHE.lock()
        && let Some((cached, tree)) = cache.get(screen)
        && *cached == key
    {
        if let Ok(mut stamps) = STAMPS.lock() {
            stamps.insert(screen.to_owned(), stamp);
        }
        return Some(tree.clone());
    }
    let language = settings
        .values
        .get("language")
        .and_then(Value::as_str)
        .unwrap_or("en")
        .to_owned();
    let mut previous_base = None;
    let mut patched = Vec::new();
    let cached = DATA.lock().ok().and_then(|mut cache| {
        let entry = cache.get_mut(screen)?;
        if entry.content != content {
            return None;
        }
        if entry.base != base {
            let data = Arc::get_mut(&mut entry.value)?;
            if data["home"].is_object() {
                patched.extend(patch(data, "home", live_home(home)));
            }
            patched.extend(patch(data, "nav", entries(&nav)));
            let typed = json!(*fields);
            if let Some(kept) = data["fields"].as_object_mut() {
                kept.retain(|name, _| {
                    let keep = typed.get(name).is_some();
                    if !keep {
                        patched.push(slot_path("fields", name));
                    }
                    keep
                });
            }
            patched.extend(patch(data, "fields", entries(&typed)));
            if data["discover"].is_object() {
                let query = json!(discover.query);
                patched.extend(patch(data, "discover", vec![("query", query)]));
            }
            previous_base = Some(entry.base);
            entry.base = base;
        }
        Some(entry.value.clone())
    });
    if let Some(previous) = previous_base
        && let Ok(mut caches) = RESOLVE.lock()
        && let Some((cache, _)) = caches.get_mut(screen)
    {
        let paths: Vec<_> = patched.iter().map(String::as_str).collect();
        cache.update_data_paths(previous, base, &paths);
    }
    let data = match cached {
        Some(data) => data,
        None => {
            let extra_data = built.unwrap_or_else(build_extra);
            let active = match route {
                Route::Calendar => 1,
                Route::Library if library.downloads_open => 2,
                _ => 0,
            };
            let sections: Vec<_> = [
                ("library", "nav.library"),
                ("calendar", "nav.calendar"),
                ("downloads", "library.downloads"),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (id, label))| {
                json!({
                    "id": id,
                    "key": "section",
                    "label": fluxa_ui::localized(label, &language),
                    "selected": index == active,
                })
            })
            .collect();
            fluxa_ui::set_top_numbers(settings.top_numbers());
            let mut rows_id = RowsKey::default();
            let home_data = if skin.reads(screen, "home") {
                let rows = if skin.reads(screen, "home.rows") {
                    let landscape = settings.poster_landscape();
                    rows_id = rows_identity(home, &library.personal, landscape);
                    home_rows(screen, home, &library.personal, landscape, rows_id)?
                } else {
                    json!([])
                };
                home_value(home, library, screen == "home", rows)?
            } else {
                Value::Null
            };
            let mut data = json!({
                "home": Value::Null,
                "library": Value::Null,
                "discover": Value::Null,
                "calendar": Value::Null,
                "detail": if matches!(extra, Extra::Modal) { extra_data.clone() } else { Value::Null },
                "profiles": if matches!(extra, Extra::Profiles(_)) { extra_data.clone() } else { Value::Null },
                "player": if matches!(extra, Extra::Player(_)) { extra_data.clone() } else { Value::Null },
                "folder": if matches!(extra, Extra::Folder(..)) { extra_data.clone() } else { Value::Null },
                "guide": if matches!(extra, Extra::Guide(_)) { extra_data.clone() } else { Value::Null },
                "welcome": if matches!(extra, Extra::Welcome(_)) { extra_data.clone() } else { Value::Null },
                "menu": if matches!(extra, Extra::Menu(_)) { extra_data.clone() } else { Value::Null },
                "search": if matches!(extra, Extra::Search(_)) { extra_data.clone() } else { Value::Null },
                "toast": if matches!(extra, Extra::Toast(_) | Extra::PlayerToast(_)) { extra_data.clone() } else { Value::Null },
                "tip": if matches!(extra, Extra::Tip(_)) { extra_data.clone() } else { Value::Null },
                "inspector": if matches!(extra, Extra::Inspector(_)) { extra_data.clone() } else { Value::Null },
                "update": if matches!(extra, Extra::Update(_)) { extra_data.clone() } else { Value::Null },
                "whatsnew": if matches!(extra, Extra::WhatsNew(_)) { extra_data.clone() } else { Value::Null },
                "window": if matches!(extra, Extra::Window(..)) { extra_data.clone() } else { Value::Null },
                "trailer": if matches!(extra, Extra::Trailer(_)) { extra_data.clone() } else { Value::Null },
                "mini": if matches!(extra, Extra::Mini(_)) { extra_data.clone() } else { Value::Null },
                "sources": if matches!(extra, Extra::Sources(_)) { extra_data.clone() } else { Value::Null },
                "recommendations": if matches!(extra, Extra::Recommendations(_)) { extra_data.clone() } else { Value::Null },
                "dialog": if matches!(extra, Extra::Dialog(_)) { extra_data.clone() } else { Value::Null },
                "watch": if matches!(extra, Extra::Watch(_)) { extra_data } else { Value::Null },
                "const": skin.constants(),
                "sections": sections,
                "settings": settings.values,
                "prefs": prefs,
                "fields": *fields,
                "nav": nav,
                "ext": ext::snapshot(),
                "app": ext::app(),
            });
            data["home"] = home_data;
            if data["home"].is_object() && data["nav"]["rail"] != Value::Bool(true) {
                data["home"]["heroClass"] = json!("under-nav");
            }
            let slot = match route {
                Route::Library => Some("library"),
                Route::Discover => Some("discover"),
                Route::Calendar => Some("calendar"),
                Route::Detail if !matches!(extra, Extra::Modal) => Some("detail"),
                _ => None,
            };
            let slot = slot.filter(|slot| skin.reads(screen, slot));
            if let Some(slot) = slot {
                data[slot] = screen_data();
            }
            match slot {
                Some("library") => decorate_list(
                    &mut data["library"]["cards"],
                    library.cards(library_tab),
                    library,
                ),
                Some("discover") => {
                    decorate_list(&mut data["discover"]["results"], &discover.results, library);
                    let sections = data["discover"]["sections"].as_array_mut();
                    for (section, source) in
                        sections.into_iter().flatten().zip(&discover.sections)
                    {
                        let cards = &discover.results[source.start..source.start + source.len];
                        decorate_list(&mut section["cards"], cards, library);
                    }
                }
                _ => {}
            }
            if data["detail"].is_object() {
                decorate_list(&mut data["detail"]["similar"], &detail.similar, library);
                decorate_list(&mut data["detail"]["franchise"], &detail.franchise, library);
            }
            if let Extra::Folder(model, tab) = extra {
                let tab = tab.min(model.tabs.len().saturating_sub(1));
                decorate_list(&mut data["folder"]["cards"], model.cards(tab), library);
                let rows = data["folder"]["rows"].as_array_mut().into_iter().flatten();
                for (row, source) in rows.zip(model.home_rows()) {
                    decorate_list(&mut row["cards"], &source.cards, library);
                }
            }
            match slot {
                Some("library") => {
                    fluxa_ui::publish_screen_cards(screen, &[library.cards(library_tab)])
                }
                Some("discover") => fluxa_ui::publish_screen_cards(screen, &[&discover.results]),
                Some("detail") => {
                    fluxa_ui::publish_screen_cards(screen, &[&detail.similar, &detail.franchise])
                }
                _ => {}
            }
            if let Extra::Folder(model, tab) = extra {
                let tab = tab.min(model.tabs.len().saturating_sub(1));
                let rows = model.home_rows();
                let mut lists = vec![model.cards(tab)];
                lists.extend(rows.iter().map(|row| &row.cards[..]));
                fluxa_ui::publish_screen_cards(screen, &lists);
            }
            let data = Arc::new(data);
            if let Ok(mut cache) = DATA.lock()
                && let Some(old) = cache.insert(
                    screen.to_owned(),
                    ScreenData {
                        content,
                        base,
                        rows: rows_id,
                        value: data.clone(),
                    },
                )
            {
                crate::state::sync::retire(old);
            }
            data
        }
    };
    resolve_screen(&skin, screen, home, settings, &data, base, windows, stamp)
}

pub(super) type RowsKey = (usize, u64, usize, bool, u64);

struct Prepared {
    key: RowsKey,
    _personal: Arc<fluxa_ui::PersonalIndex>,
    rows: Value,
    cards: fluxa_ui::CardIndex,
}

static PREPARED: Mutex<Vec<Prepared>> = Mutex::new(Vec::new());

const PREPARED_KEPT: usize = 2;

fn rows_identity(
    home: &HomeModel,
    personal: &Arc<fluxa_ui::PersonalIndex>,
    landscape: bool,
) -> RowsKey {
    (
        home.rows.as_ptr() as usize,
        home_cards_key(home),
        Arc::as_ptr(personal) as usize,
        landscape,
        fluxa_ui::top_numbers_key(),
    )
}

fn build_rows(
    home: &HomeModel,
    personal: &fluxa_ui::PersonalIndex,
    landscape: bool,
) -> Option<Value> {
    home.rows
        .iter()
        .enumerate()
        .map(|(row_index, row)| build_row(row_index, row, personal, landscape))
        .collect::<Option<Vec<_>>>()
        .map(Value::Array)
}

fn build_row(
    row_index: usize,
    row: &fluxa_ui::HomeRow,
    personal: &fluxa_ui::PersonalIndex,
    landscape: bool,
) -> Option<Value> {
    let mut data = serde_json::to_value(row).ok()?;
    for (index, card) in data["cards"].as_array_mut()?.iter_mut().enumerate() {
        card["homeRow"] = json!(row_index + 1);
        card["homeColumn"] = json!(index);
        card["folder"] = json!(if row.kind == fluxa_ui::HomeRowKind::Collection {
            "true"
        } else {
            ""
        });
        if landscape && row.kind != fluxa_ui::HomeRowKind::Collection {
            card["shape"] = json!("landscape");
        }
        if let Some(rank) = fluxa_ui::poster_rank(&row.title, row.kind, index) {
            card["rank"] = json!(rank);
        }
        decorate(card, &row.cards[index], personal);
        fluxa_skin::sign(card);
    }
    fluxa_skin::sign(&mut data);
    Some(data)
}

struct Shapes {
    key: RowsKey,
    _personal: Arc<fluxa_ui::PersonalIndex>,
    rows: Vec<fluxa_ui::HomeRow>,
}

static SHAPES: Mutex<Option<Shapes>> = Mutex::new(None);

fn remember_shapes(home: &HomeModel, personal: &Arc<fluxa_ui::PersonalIndex>, key: RowsKey) {
    if let Ok(mut shapes) = SHAPES.lock() {
        *shapes = Some(Shapes {
            key,
            _personal: personal.clone(),
            rows: home.rows.to_vec(),
        });
    }
}

fn same_header(a: &fluxa_ui::HomeRow, b: &fluxa_ui::HomeRow) -> bool {
    Arc::ptr_eq(&a.cards, &b.cards)
        && a.id == b.id
        && a.title == b.title
        && a.type_label == b.type_label
        && a.kind == b.kind
        && a.can_load_more == b.can_load_more
}

fn merge_rows(
    old: Value,
    shapes: &Shapes,
    home: &HomeModel,
    personal: &fluxa_ui::PersonalIndex,
    landscape: bool,
    key: RowsKey,
) -> Option<(Value, bool)> {
    let Value::Array(mut old) = old else {
        return None;
    };
    if (shapes.key.3, shapes.key.4) != (key.3, key.4) || old.len() != shapes.rows.len() {
        return None;
    }
    let repersonalized = shapes.key.2 != key.2;
    let mut kept: std::collections::HashMap<usize, usize> = shapes
        .rows
        .iter()
        .enumerate()
        .map(|(at, row)| (row.cards.as_ptr() as usize, at))
        .collect();
    let mut changed = home.rows.len() != shapes.rows.len();
    let mut rows = Vec::with_capacity(home.rows.len());
    for (row_index, row) in home.rows.iter().enumerate() {
        let reused = kept
            .remove(&(row.cards.as_ptr() as usize))
            .filter(|&at| same_header(&shapes.rows[at], row));
        let Some(at) = reused else {
            changed = true;
            rows.push(build_row(row_index, row, personal, landscape)?);
            continue;
        };
        let mut data = std::mem::take(&mut old[at]);
        let moved = at != row_index;
        changed |= moved;
        if moved || repersonalized {
            let mut touched = false;
            for (card, source) in data["cards"].as_array_mut()?.iter_mut().zip(row.cards.iter()) {
                if moved {
                    card["homeRow"] = json!(row_index + 1);
                    fluxa_skin::restamp(card, row_index as u64 + 1);
                    touched = true;
                }
                if repersonalized && decorate_personal(card, source, personal) {
                    fluxa_skin::sign(card);
                    touched = true;
                }
            }
            if touched {
                fluxa_skin::sign(&mut data);
            }
        }
        rows.push(data);
    }
    Some((Value::Array(rows), changed))
}

fn index_home(home: &HomeModel) -> fluxa_ui::CardIndex {
    fluxa_ui::index_cards(
        std::iter::once(&home.cards).chain(home.rows.iter().map(|row| &row.cards)),
    )
}

pub(crate) fn prepare_home(
    home: &HomeModel,
    personal: &Arc<fluxa_ui::PersonalIndex>,
    landscape: bool,
) {
    slides_digest(home);
    if cfg!(target_arch = "wasm32") {
        return;
    }
    let key = rows_identity(home, personal, landscape);
    let Some(rows) = build_rows(home, personal, landscape) else {
        return;
    };
    let cards = index_home(home);
    if let Ok(mut prepared) = PREPARED.lock() {
        prepared.push(Prepared {
            key,
            _personal: personal.clone(),
            rows,
            cards,
        });
        if prepared.len() > PREPARED_KEPT {
            crate::state::sync::retire(prepared.remove(0).rows);
        }
    }
}

fn same_rows(a: RowsKey, b: RowsKey) -> bool {
    (a.0, a.1, a.3, a.4) == (b.0, b.1, b.3, b.4)
}

fn redecorate(rows: &mut Value, home: &HomeModel, personal: &fluxa_ui::PersonalIndex) {
    for (row, data) in home
        .rows
        .iter()
        .zip(rows.as_array_mut().into_iter().flatten())
    {
        let mut changed = false;
        for (card, source) in data["cards"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .zip(row.cards.iter())
        {
            if decorate_personal(card, source, personal) {
                fluxa_skin::sign(card);
                changed = true;
            }
        }
        if changed {
            fluxa_skin::sign(data);
        }
    }
}

fn home_rows(
    screen: &str,
    home: &HomeModel,
    personal: &Arc<fluxa_ui::PersonalIndex>,
    landscape: bool,
    key: RowsKey,
) -> Option<Value> {
    let ready = PREPARED.lock().ok().and_then(|mut prepared| {
        let at = prepared
            .iter()
            .position(|entry| entry.key == key)
            .or_else(|| prepared.iter().position(|entry| same_rows(entry.key, key)))?;
        Some(prepared.remove(at))
    });
    if let Some(mut ready) = ready {
        if ready.key != key {
            redecorate(&mut ready.rows, home, personal);
        }
        crate::state::sync::retire(fluxa_ui::publish_cards(ready.cards));
        remember_shapes(home, personal, key);
        return Some(ready.rows);
    }
    let old = DATA.lock().ok().and_then(|mut cache| cache.remove(screen));
    if let Some(mut old) = old {
        let kept = old.rows;
        let rows = Arc::get_mut(&mut old.value)
            .and_then(|data| data.get_mut("home")?.get_mut("rows").map(Value::take));
        crate::state::sync::retire(old);
        let merged = SHAPES.lock().ok().and_then(|shapes| {
            let shapes = shapes.as_ref().filter(|shapes| shapes.key == kept)?;
            merge_rows(rows?, shapes, home, personal, landscape, key)
        });
        if let Some((rows, changed)) = merged {
            if changed {
                crate::state::sync::retire(fluxa_ui::publish_cards(index_home(home)));
            }
            remember_shapes(home, personal, key);
            return Some(rows);
        }
    }
    let rows = build_rows(home, personal, landscape)?;
    crate::state::sync::retire(fluxa_ui::publish_cards(index_home(home)));
    remember_shapes(home, personal, key);
    Some(rows)
}

fn home_value(
    home: &HomeModel,
    library: &fluxa_ui::LibraryModel,
    expandable: bool,
    rows: Value,
) -> Option<Value> {
    let mut home_data = serde_json::to_value(home).ok()?;
    home_data["heroSlides"] = fluxa_ui::hero_slides_data(home);
    for (hero, slide) in home
        .hero_slides
        .iter()
        .zip(home_data["heroSlides"].as_array_mut()?)
    {
        let saved = hero
            .item_id
            .as_deref()
            .and_then(|id| library.personal.get(id))
            .is_some_and(|personal| personal.saved);
        slide["saved"] = json!(saved);
    }
    home_data["pinned"] = json!(home.hero_pinned());
    if home.hero_pinned() {
        home_data["focusHero"] = fluxa_ui::focus_hero_data(home).unwrap_or_default();
    }
    home_data["heroOpen"] = json!(hero_open_class(home));
    home_data["addonsPage"] = json!(fluxa_ui::addons_page());
    home_data["rows"] = rows;
    for (index, (source, card)) in home
        .cards
        .iter()
        .zip(home_data["cards"].as_array_mut()?)
        .enumerate()
    {
        card["homeRow"] = json!(0);
        card["homeColumn"] = json!(index);
        card["folder"] = json!("");
        decorate(card, source, &library.personal);
    }
    home_data["categories"] = json!(
        home.categories
            .iter()
            .map(|category| json!({
                "node": category.node(),
                "label": category.label_key(),
                "active": *category == home.active_category,
            }))
            .collect::<Vec<_>>()
    );
    home_data["trailerItem"] = json!(trailer_item(home));
    home_data["soundIcon"] = json!(sound_icon(home));
    home_data["lift"] = json!(if home.poster_lift { "true" } else { "" });
    let expand = home.expanded_posters && expandable;
    home_data["hoverDelay"] = if home.poster_hover_preview && !expand {
        json!(home.hover_preview_delay.to_string())
    } else {
        json!("")
    };
    home_data["expandDelay"] = if expand {
        json!(home.expanded_posters_delay.to_string())
    } else {
        json!("")
    };
    Some(home_data)
}

fn hero_open_class(home: &HomeModel) -> &'static str {
    if home.hero_open { "grown" } else { "" }
}

fn trailer_item(home: &HomeModel) -> &str {
    home.trailer
        .as_ref()
        .filter(|trailer| trailer.texture.is_some() && !trailer.finished)
        .map_or("", |trailer| trailer.item_id.as_str())
}

fn sound_icon(home: &HomeModel) -> &'static str {
    if home.trailer_sound {
        "Volume"
    } else {
        "VolumeMuted"
    }
}

fn live_home(home: &HomeModel) -> Vec<(&'static str, Value)> {
    let mut live = vec![
        ("trailerItem", json!(trailer_item(home))),
        ("soundIcon", json!(sound_icon(home))),
        ("trailer_sound", json!(home.trailer_sound)),
        ("heroOpen", json!(hero_open_class(home))),
    ];
    if home.hero_pinned() {
        let hero = fluxa_ui::focus_hero_data(home).unwrap_or_default();
        live.push(("focusHero", hero));
    }
    live
}

fn entries(value: &Value) -> Vec<(&str, Value)> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| (name.as_str(), value.clone()))
        .collect()
}

fn slot_path(slot: &str, name: &str) -> String {
    if name.contains(['.', '[']) {
        slot.to_owned()
    } else {
        format!("{slot}.{name}")
    }
}

fn patch(data: &mut Value, slot: &str, values: Vec<(&str, Value)>) -> Vec<String> {
    let mut changed = Vec::new();
    for (name, value) in values {
        if data[slot].get(name) != Some(&value) {
            data[slot][name] = value;
            changed.push(slot_path(slot, name));
        }
    }
    changed
}

fn tree_key(base: u64, windows: &fluxa_skin::Windows) -> u64 {
    let mut hasher = fluxa_ui::FastHasher::default();
    (base, windows).hash(&mut hasher);
    hasher.finish()
}

const WARM_PER_FRAME: usize = 1;

fn warm(skin: &Skin, screen: &str) {
    let Some(ScreenData {
        base, value: data, ..
    }) = DATA.lock().ok().and_then(|data| data.get(screen).cloned())
    else {
        return;
    };
    if let Ok(mut caches) = RESOLVE.lock()
        && let Some((cache, _)) = caches.get_mut(screen)
        && cache.data_stamp == base
    {
        skin.warm(screen, &data, cache, WARM_PER_FRAME);
    }
}

fn generation(list: &fluxa_skin::LazyList) -> Option<u64> {
    CACHE.lock().ok()?.get(list.tag()).map(|(key, _)| *key)
}

fn realize(
    list: &fluxa_skin::LazyList,
    range: std::ops::Range<usize>,
) -> Option<Vec<Vec<Resolved>>> {
    let screen = list.tag();
    let skin = skin_for(screen)?;
    let ScreenData { value, .. } = DATA.lock().ok()?.get(screen)?.clone();
    let mut caches = RESOLVE.lock().ok()?;
    let (cache, _) = caches.get_mut(screen)?;
    skin.realize(list, &value, cache, range).ok()
}

fn resolve_screen(
    skin: &Skin,
    screen: &str,
    home: &HomeModel,
    settings: &SettingsModel,
    data: &Value,
    base: u64,
    windows: fluxa_skin::Windows,
    stamp: u64,
) -> Option<Arc<Vec<Resolved>>> {
    let language = settings
        .values
        .get("language")
        .and_then(Value::as_str)
        .unwrap_or("en")
        .to_owned();
    let items_base = {
        let mut hasher = fluxa_ui::FastHasher::default();
        (screen, &skin.manifest.id, &skin.manifest.version, &language).hash(&mut hasher);
        std::mem::discriminant(&home.form_factor).hash(&mut hasher);
        hasher.finish()
    };
    static REALIZER: std::sync::Once = std::sync::Once::new();
    REALIZER.call_once(|| fluxa_ui::set_realizer(realize, generation));
    let key = tree_key(base, &windows);
    let resolved = {
        let mut caches = RESOLVE.lock().ok()?;
        let cache = caches
            .entry(screen.to_owned())
            .or_insert_with(|| (fluxa_skin::ResolveCache::new(), 0));
        if cache.1 != items_base {
            cache.0.clear_items();
            cache.1 = items_base;
        }
        cache.0.windows = windows;
        cache.0.lazy = true;
        cache.0.tag = screen.to_owned();
        cache.0.data_stamp = base;
        cache.0.language = language;
        cache.0.translate = Some(fluxa_ui::localized);
        skin.resolve(screen, data, &mut cache.0)?
    };
    match resolved {
        Ok(tree) => {
            let tree = Arc::new(tree);
            if let Ok(mut cache) = CACHE.lock()
                && let Some(old) = cache.insert(screen.to_owned(), (key, tree.clone()))
            {
                crate::state::sync::retire(old);
            }
            if let Ok(mut stamps) = STAMPS.lock() {
                stamps.insert(screen.to_owned(), stamp);
            }
            Some(tree)
        }
        Err(error) => {
            let message = format!("skin {}: {screen}: {error}", skin.manifest.id);
            if let Ok(mut last) = FAILED.lock()
                && last.as_deref() != Some(&message)
            {
                crate::host_log(&message);
                *last = Some(message);
            }
            None
        }
    }
}

pub(super) fn prefs_data(
    settings: &SettingsModel,
    form: fluxa_ui::UiFormFactor,
    fields: &HashMap<String, String>,
) -> Value {
    let mut data = fluxa_ui::settings_data(settings, form);
    if fluxa_ui::SETTINGS_SECTIONS
        .get(settings.active_section)
        .is_some_and(|section| section.title == "Theme")
    {
        data["skins"] = manager_data(settings.language(), fields);
    }
    if fluxa_ui::SETTINGS_SECTIONS
        .get(settings.active_section)
        .is_some_and(|section| section.title == "Posters")
    {
        data["preview"] = json!(fluxa_ui::preview_cards(3, settings.poster_landscape()));
    }
    for list in ["leadInputs", "inputs"] {
        for input in data[list].as_array_mut().into_iter().flatten() {
            let typed = input["key"].as_str().and_then(|key| fields.get(key));
            if let Some(typed) = typed {
                input["value"] = json!(typed);
            }
        }
    }
    let tracker_rows = ext::tracker_rows(settings.language());
    if let Some(group) = data["blocks"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .rev()
        .find(|group| {
            group["rows"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|row| row["kind"] == "service"))
        })
        && let Some(rows) = group["rows"].as_array_mut()
    {
        rows.extend(tracker_rows);
    }
    if let Some(blocks) = data["blocks"].as_array_mut() {
        for row in blocks
            .iter_mut()
            .filter_map(|group| group["rows"].as_array_mut())
            .flatten()
        {
            let typed = row["key"]
                .as_str()
                .filter(|_| matches!(row["kind"].as_str(), Some("form" | "field")))
                .and_then(|key| fields.get(key));
            if let Some(typed) = typed {
                row["value"] = json!(typed);
            }
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, cards: usize) -> Arc<Value> {
        let items: Vec<Value> = (0..cards)
            .map(|at| json!({"id": format!("{id}{at}"), "name": format!("{id} {at}")}))
            .collect();
        Arc::new(json!({"id": id, "title": id, "items": items}))
    }

    fn model(rows: &[Arc<Value>]) -> HomeModel {
        let snapshot = json!({"home": {}});
        fluxa_ui::home_model_with_rows(
            &snapshot,
            rows,
            fluxa_ui::UiFormFactorJson::Desktop,
            None,
            None,
        )
    }

    fn unsigned(mut value: Value) -> Value {
        match &mut value {
            Value::Object(map) => {
                map.remove("@signature");
                for item in map.values_mut() {
                    *item = unsigned(std::mem::take(item));
                }
            }
            Value::Array(items) => {
                for item in items {
                    *item = unsigned(std::mem::take(item));
                }
            }
            _ => {}
        }
        value
    }

    #[test]
    fn reused_rows_match_a_full_build() {
        let nobody = Arc::new(fluxa_ui::PersonalIndex::default());
        let first = [row("a", 3), row("b", 2), row("c", 2)];
        let before = model(&first);
        let old = build_rows(&before, &nobody, false).unwrap();
        let shapes = Shapes {
            key: rows_identity(&before, &nobody, false),
            _personal: nobody.clone(),
            rows: before.rows.to_vec(),
        };
        let second = [
            row("new", 2),
            first[0].clone(),
            first[2].clone(),
            row("b", 4),
        ];
        let after = model(&second);
        let key = rows_identity(&after, &nobody, false);
        let (merged, changed) =
            merge_rows(old, &shapes, &after, &nobody, false, key).unwrap();
        assert!(changed);
        assert_eq!(
            unsigned(merged),
            unsigned(build_rows(&after, &nobody, false).unwrap())
        );
    }
}
