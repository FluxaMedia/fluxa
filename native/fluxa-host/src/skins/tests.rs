use super::*;
use std::collections::BTreeMap;

fn action(name: &str, args: &[(&str, Value)]) -> ResolvedAction {
    ResolvedAction {
        name: name.to_owned(),
        args: args
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect::<BTreeMap<_, _>>(),
    }
}

#[test]
fn open_detail_carries_id_and_type() {
    let native = native_action(&action(
        "open_detail",
        &[("id", json!("tt1")), ("type", json!("movie"))],
    ));
    assert!(
        matches!(native, Some(NativeAction::Detail { id, item_type, .. }) if id == "tt1" && item_type == "movie")
    );
}

#[test]
fn navigate_rejects_unknown_screens() {
    assert!(native_action(&action("navigate", &[("screen", json!("library"))])).is_some());
    assert!(native_action(&action("navigate", &[("screen", json!("nowhere"))])).is_none());
}

#[test]
fn missing_arguments_produce_no_action() {
    assert!(native_action(&action("play", &[("id", json!("tt1"))])).is_none());
}

#[test]
fn setting_values_keep_their_type() {
    let native = native_action(&action(
        "set_setting",
        &[("key", json!("autoplay")), ("value", json!(true))],
    ));
    assert!(
        matches!(native, Some(NativeAction::SettingsChange { value, .. }) if value == json!(true))
    );
}

#[test]
fn extension_actions_are_not_native() {
    assert!(native_action(&action("ext.example.sync", &[])).is_none());
}

#[test]
fn field_edits_land_in_the_named_field() {
    remember(SkinFrame {
        targets: vec![(40_000_001, SkinTarget::Field("query".to_owned(), None))],
        layout: HomeLayout::default(),
    });
    assert!(is_field(40_000_001));
    assert!(edit_field(40_000_001, |text| text.push_str("dune")));
    assert_eq!(field_text(40_000_001).as_deref(), Some("dune"));
    assert!(!edit_field(40_000_002, |_| {}));
}

fn shown_on(node: &fluxa_skin::Resolved, form: FormFactor) -> bool {
    node.class
        .as_deref()
        .unwrap_or_default()
        .split_whitespace()
        .all(|class| match class {
            "compact-only" => form == FormFactor::Mobile,
            "wide-only" => form != FormFactor::Mobile,
            "desktop-only" => form == FormFactor::Desktop,
            "tv-only" => form == FormFactor::Tv,
            _ => true,
        })
}

fn count_actions(
    nodes: &[fluxa_skin::Resolved],
    name: &str,
    form: FormFactor,
    found: &mut Vec<Value>,
) {
    for node in nodes.iter().filter(|node| shown_on(node, form)) {
        if let Some(action) = node.action.as_ref().filter(|action| action.name == name) {
            found.push(json!(action.args));
        }
        count_actions(&node.children, name, form, found);
    }
}

#[test]
fn default_menu_lists_every_item_on_each_form() {
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let data = json!({
        "const": skin.constants(),
        "menu": {
            "title": "Language",
            "short": true,
            "long": false,
            "x": 300.0,
            "y": 200.0,
            "items": [
                {"index": 0, "label": "English", "icon": null, "appIcon": null, "selected": true},
                {"index": 1, "label": "Turkish", "icon": null, "appIcon": null, "selected": false},
                {"index": 2, "label": "Arabic", "icon": null, "appIcon": null, "selected": false},
            ],
        },
    });
    for form in [FormFactor::Desktop, FormFactor::Mobile, FormFactor::Tv] {
        let tree = skin
            .resolve("menu", &data, &mut Default::default())
            .unwrap()
            .unwrap();
        let mut picks = Vec::new();
        count_actions(&tree, "menu_pick", form, &mut picks);
        assert_eq!(picks.len(), 3, "{form:?}");
        let mut dismiss = Vec::new();
        count_actions(&tree, "menu_dismiss", form, &mut dismiss);
        assert!(!dismiss.is_empty(), "{form:?}");
    }
}

#[test]
fn a_long_menu_scrolls_on_each_form() {
    fn scrolls(nodes: &[fluxa_skin::Resolved], form: FormFactor) -> bool {
        nodes.iter().filter(|node| shown_on(node, form)).any(|node| {
            node.kind == "scroll" && !node.children.is_empty() || scrolls(&node.children, form)
        })
    }
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let items: Vec<_> = (0..75)
        .map(|index| json!({"index": index, "label": "Language", "selected": false}))
        .collect();
    let data = json!({
        "const": skin.constants(),
        "menu": {"title": "Audio", "short": false, "long": true, "x": 300.0, "y": 200.0, "items": items},
    });
    for form in [FormFactor::Desktop, FormFactor::Mobile, FormFactor::Tv] {
        let tree = skin.resolve("menu", &data, &mut Default::default()).unwrap().unwrap();
        assert!(scrolls(&tree, form), "{form:?}");
        let mut picks = Vec::new();
        count_actions(&tree, "menu_pick", form, &mut picks);
        assert_eq!(picks.len(), 75, "{form:?}");
    }
}

#[test]
fn the_files_of_a_source_get_their_own_window_on_each_form() {
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let data = json!({
        "const": skin.constants(),
        "menu": {
            "title": "Files in this source", "short": true, "long": false, "x": 0.0, "y": 0.0,
            "items": [],
            "files": {
                "source": "S", "message": null, "tabbed": true,
                "tabs": [{"index": 100_000, "label": "Episodes (2)", "open": true},
                         {"index": 100_001, "label": "Extras (1)", "open": false}],
                "rows": [
                    {"index": 0, "heading": "Season 1", "number": "E1", "name": "a", "size": "1 GB", "linked": true, "selected": true},
                    {"index": 1, "heading": null, "number": null, "name": "b", "size": "1 GB", "linked": false, "selected": false},
                ],
            },
        },
    });
    for form in [FormFactor::Desktop, FormFactor::Mobile, FormFactor::Tv] {
        let tree = skin
            .resolve("menu", &data, &mut Default::default())
            .unwrap()
            .unwrap();
        let mut picks = Vec::new();
        count_actions(&tree, "menu_pick", form, &mut picks);
        assert_eq!(picks.len(), 4, "{form:?}");
    }
}

#[test]
fn player_panel_rows_activate_by_index() {
    use fluxa_ui::{PanelRow, PanelStep, PlayerModel, PlayerPanel};
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let row = |label: &str| PanelRow {
        label: label.to_owned(),
        ..Default::default()
    };
    let step = |label: &str, step: PanelStep| PanelRow {
        step: Some(step),
        ..row(label)
    };
    let player = PlayerModel {
        panel: Some(PlayerPanel {
            title: "Audio".to_owned(),
            rows: vec![
                PanelRow {
                    heading: true,
                    ..row("Group")
                },
                row("Plain"),
                step("Size", PanelStep::Value),
                step("-", PanelStep::Minus),
                step("+", PanelStep::Plus),
                step("Color", PanelStep::Swatches(2)),
                PanelRow {
                    value: Some("#ff0000".to_owned()),
                    ..step("", PanelStep::Swatch)
                },
                PanelRow {
                    value: Some("#00ff00".to_owned()),
                    ..step("", PanelStep::Swatch)
                },
            ],
            list: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    let data = json!({
        "const": skin.constants(),
        "player": fluxa_ui::player_data(&player),
    });
    for form in [FormFactor::Desktop, FormFactor::Mobile, FormFactor::Tv] {
        let tree = skin
            .resolve("player", &data, &mut Default::default())
            .unwrap()
            .unwrap();
        let mut rows = Vec::new();
        count_actions(&tree, "player_row", form, &mut rows);
        assert_eq!(rows.len(), 5, "{form:?}");
    }
}

#[test]
fn account_page_routes_service_buttons_to_legacy_nodes() {
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let mut settings = SettingsModel::default();
    let mut dump = String::new();
    for title in ["Account", "Services"] {
        settings.active_section = fluxa_ui::SETTINGS_SECTIONS
            .iter()
            .position(|section| section.title == title)
            .unwrap();
        let data = json!({
            "const": skin.constants(),
            "nav": fluxa_ui::nav_data("settings"),
            "settings": settings.values,
            "fields": {},
            "prefs": fluxa_ui::settings_data(&settings, fluxa_ui::UiFormFactor::Desktop),
        });
        let tree = skin
            .resolve("settings", &data, &mut Default::default())
            .unwrap()
            .unwrap();
        let mut nodes = Vec::new();
        count_actions(&tree, "node", FormFactor::Desktop, &mut nodes);
        dump.push_str(&format!("{nodes:?}"));
    }
    for id in [
        fluxa_ui::NODE_SETTINGS_SWITCH_PROFILE,
        fluxa_ui::NODE_SETTINGS_LOG_OUT,
        fluxa_ui::NODE_SETTINGS_ACCOUNT_BASE,
    ] {
        assert!(
            dump.contains(&format!("\"{id}\"")),
            "{id} missing in {dump}"
        );
    }
}

#[test]
fn addon_cards_expose_row_actions_and_install_fill() {
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let mut settings = SettingsModel::default();
    settings.active_section = fluxa_ui::addons_page();
    settings.addons = vec![json!({
        "transportUrl": "https://example.com/manifest.json",
        "manifest": {"name": "ExampleAddon", "version": "1.0.0", "resources": ["catalog"], "types": ["movie"]},
    })];
    let data = json!({
        "const": skin.constants(),
        "nav": fluxa_ui::nav_data("settings"),
        "settings": settings.values,
        "fields": {},
        "prefs": fluxa_ui::settings_data(&settings, fluxa_ui::UiFormFactor::Desktop),
    });
    let tree = skin
        .resolve("settings", &data, &mut Default::default())
        .unwrap()
        .unwrap();
    let mut nodes = Vec::new();
    count_actions(&tree, "node", FormFactor::Desktop, &mut nodes);
    let dump = format!("{nodes:?}");
    let remove = fluxa_ui::addon_action_node(0, 3);
    assert!(dump.contains(&format!("\"{remove}\"")), "{dump}");
    assert!(
        dump.contains(&format!("{}=addonUrl", fluxa_ui::NODE_SETTINGS_ADDON_URL)),
        "{dump}"
    );
}

#[test]
fn plugin_and_server_pages_resolve() {
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    for title in ["Plugins", "Servers", "Usenet"] {
        let mut settings = SettingsModel::default();
        settings.active_section = fluxa_ui::SETTINGS_SECTIONS
            .iter()
            .position(|section| section.title == title)
            .unwrap();
        settings.plugins = json!({
            "repositories": [{"name": "ExampleRepo", "manifestUrl": "https://example.com/m.json", "scraperCount": 1}],
            "scrapers": [{"id": "a", "name": "ExampleSource", "enabled": true}],
        });
        let data = json!({
            "const": skin.constants(),
            "nav": fluxa_ui::nav_data("settings"),
            "settings": settings.values,
            "fields": {},
            "prefs": fluxa_ui::settings_data(&settings, fluxa_ui::UiFormFactor::Desktop),
        });
        let tree = skin
            .resolve("settings", &data, &mut Default::default())
            .unwrap()
            .unwrap();
        let mut nodes = Vec::new();
        count_actions(&tree, "node", FormFactor::Desktop, &mut nodes);
        let dump = format!("{nodes:?}");
        let expected = match title {
            "Plugins" => fluxa_ui::NODE_SETTINGS_PLUGIN_INSTALL,
            "Servers" => fluxa_ui::NODE_SETTINGS_SERVER_CONNECT,
            _ => fluxa_ui::NODE_SETTINGS_USENET_ADD,
        };
        assert!(dump.contains(&format!("\"{expected}\"")), "{title}: {dump}");
    }
}

#[test]
fn empty_home_offers_addons() {
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let data = json!({
        "const": skin.constants(),
        "nav": fluxa_ui::nav_data("home"),
        "home": {"heroSlides": [], "rows": [], "cards": [], "isLoading": false, "addonsPage": 5},
    });
    let tree = skin
        .resolve("home", &data, &mut Default::default())
        .unwrap()
        .unwrap();
    let mut pages = Vec::new();
    count_actions(&tree, "open_settings", FormFactor::Desktop, &mut pages);
    assert!(pages.iter().any(|args| args["page"] == 5), "{pages:?}");
}

#[test]
fn skip_next_and_warning_layers_resolve() {
    use fluxa_ui::{NextEpisodeCard, PlayerModel, SkipCard, SkipKind};
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let player = PlayerModel {
        skip: Some(SkipCard {
            kind: SkipKind::Intro,
            seek_to: 90.0,
            progress: 0.4,
        }),
        next_episode: Some(NextEpisodeCard {
            label: "S1E2".to_owned(),
            title: "Second".to_owned(),
            thumbnail: Some("https://example.com/t.jpg".to_owned()),
            countdown: Some(5),
            still_watching: false,
        }),
        warnings: vec![(
            "Violence".to_owned(),
            "Moderate".to_owned(),
            "moderate".to_owned(),
        )],
        warnings_elapsed: Some(1.0),
        ..Default::default()
    };
    let data = json!({
        "const": skin.constants(),
        "player": fluxa_ui::player_data(&player),
    });
    let tree = skin
        .resolve("player", &data, &mut Default::default())
        .unwrap()
        .unwrap();
    let mut ops = Vec::new();
    count_actions(&tree, "player", FormFactor::Desktop, &mut ops);
    let dump = format!("{ops:?}");
    for op in ["skip", "next_play", "next_dismiss"] {
        assert!(dump.contains(op), "{op} missing in {dump}");
    }
}

#[test]
fn github_links_become_archive_urls() {
    assert_eq!(
        github_archive("https://github.com/example/skin"),
        "https://github.com/example/skin/archive/HEAD.zip"
    );
    assert_eq!(
        github_archive("https://github.com/example/skin/tree/dev/"),
        "https://github.com/example/skin/archive/dev.zip"
    );
    assert_eq!(
        github_archive("https://example.com/skin.zip"),
        "https://example.com/skin.zip"
    );
}

#[test]
fn toast_and_tip_screens_resolve() {
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let data = json!({
        "toast": {"text": "Saved"},
        "tip": {"text": "Hint", "x": 100.0, "y": 80.0},
    });
    let data = json!({
        "toast": {"text": "Saved"},
        "tip": {"text": "Hint", "x": 100.0, "y": 80.0},
        "update": {"version": "1.2.3"},
        "window": {"icon": "CornersOut"},
        "mini": {"playIcon": "PauseFilled", "ratio": 0.4},
        "const": skin.constants(),
    });
    for screen in ["toast", "tip", "update", "window", "mini"] {
        let tree = skin
            .resolve(screen, &data, &mut Default::default())
            .unwrap()
            .unwrap();
        assert!(!tree.is_empty(), "{screen}");
    }
}

#[test]
fn report_and_addon_dialogs_route_to_legacy_nodes() {
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let mut settings = SettingsModel::default();
    settings.report_open = true;
    settings.report_title = "Crash".to_owned();
    settings.report_body = "Details".to_owned();
    let mut ids = Vec::new();
    for dialog in [fluxa_ui::dialog_data(&settings)] {
        let data = json!({"dialog": dialog, "const": skin.constants()});
        let tree = skin
            .resolve("dialog", &data, &mut Default::default())
            .unwrap()
            .unwrap();
        count_actions(&tree, "node", FormFactor::Desktop, &mut ids);
    }
    assert!(ids.len() >= 2, "{ids:?}");
}

#[test]
fn bundled_theme_parses() {
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let css = skin.theme().unwrap();
    let problems = fluxa_ui::reload_styles_with(css, "");
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn every_profile_mode_resolves() {
    use fluxa_ui::{ProfileEntry, ProfilesMode, ProfilesModel};
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let entry = |id: &str| ProfileEntry {
        id: id.to_owned(),
        name: id.to_owned(),
        locked: id == "b",
        ..Default::default()
    };
    let mut model = ProfilesModel {
        profiles: vec![entry("a"), entry("b")],
        ..Default::default()
    };
    let mut seen = Vec::new();
    for step in 0..5 {
        match step {
            1 => model.open_form(None),
            2 => model.mode = ProfilesMode::Avatars,
            3 => {
                model.mode = ProfilesMode::Select;
                model.confirm_delete = Some("a".to_owned());
            }
            4 => {
                model.confirm_delete = None;
                model.request_delete(1);
            }
            _ => {}
        }
        let data = json!({
            "const": skin.constants(),
            "settings": {},
            "fields": {},
            "profiles": fluxa_ui::profiles_data(&model, fluxa_ui::UiFormFactor::Desktop),
        });
        let tree = skin
            .resolve("profiles", &data, &mut Default::default())
            .unwrap()
            .unwrap();
        assert!(!tree.is_empty(), "step {step}");
        seen.push(format!("{tree:?}").len());
    }
    assert!(seen.windows(2).any(|pair| pair[0] != pair[1]));
}

#[test]
fn watch_room_and_entry_resolve() {
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let model = fluxa_ui::WatchTogetherModel {
        room_code: Some("ABC123".to_owned()),
        host: true,
        members: vec![
            fluxa_ui::WatchMemberView {
                id: "a".to_owned(),
                name: "Anna".to_owned(),
                you: true,
                ..Default::default()
            },
            fluxa_ui::WatchMemberView {
                id: "b".to_owned(),
                name: "Marcus".to_owned(),
                ..Default::default()
            },
        ],
        chat: vec![fluxa_ui::WatchChatView {
            name: "Marcus".to_owned(),
            text: "Hi".to_owned(),
            ..Default::default()
        }],
        ..Default::default()
    };
    for model in [model, Default::default()] {
        let data = json!({
            "const": skin.constants(),
            "settings": {},
            "fields": {},
            "watch": fluxa_ui::watch_data(&model),
        });
        for form in [FormFactor::Desktop, FormFactor::Mobile, FormFactor::Tv] {
            let tree = skin
                .resolve("watch", &data, &mut Default::default())
                .unwrap()
                .unwrap();
            assert!(!tree.is_empty(), "{form:?}");
        }
    }
}

#[test]
fn detail_modal_episodes_and_similar_carry_their_index() {
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let data = json!({
        "const": skin.constants(),
        "settings": {},
        "modal": {
            "title": "T", "backdrop": null, "meta": "", "description": "", "playLabel": "Play",
            "watchlistIcon": "Plus", "multiSeason": false, "seasons": [],
            "titles": {"episodes": "Episodes", "similar": "More"},
            "show": {"episodes": true, "similar": true},
            "episodes": [
                {"index": "0", "label": "S1E1", "title": "A", "overview": "", "thumb": null},
                {"index": "1", "label": "S1E2", "title": "B", "overview": "", "thumb": null},
            ],
            "similar": [{"title": "X", "artworkUrl": null}],
        },
    });
    let data =
        json!({"const": data["const"].clone(), "settings": {}, "detail": data["modal"].clone()});
    let tree = skin
        .resolve("detail_modal", &data, &mut Default::default())
        .unwrap()
        .unwrap();
    let mut found = Vec::new();
    count_actions(&tree, "modal", FormFactor::Desktop, &mut found);
    assert!(found.len() >= 6, "{found:?}");
}

#[test]
fn bundled_default_skin_loads() {
    let skin = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    assert_eq!(skin.manifest.id, "default");
}

#[test]
fn moving_focus_keeps_the_tree_of_a_screen_without_home_data() {
    let _serial = SCRIPT_SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    bundled::load_default();
    let mut home = HomeModel::default();
    home.form_factor = fluxa_ui::UiFormFactorJson::Tv;
    home.follow_focus_hero = true;
    home.focus_driven = true;
    home.show_hero_section = true;
    home.cards = vec![Default::default(), Default::default()].into();
    assert!(home.hero_pinned());
    let settings = SettingsModel::default();
    let library = Default::default();
    let discover = fluxa_ui::DiscoverModel::default();
    let calendar = fluxa_ui::CalendarModel::default();
    let detail = fluxa_ui::DetailModel::default();
    let window = |home: &HomeModel| {
        let screens = Screens {
            home,
            settings: &settings,
            library: &library,
            library_tab: fluxa_ui::LibraryTab::Watchlist,
            discover: &discover,
            calendar: &calendar,
            detail: &detail,
        };
        tree(&screens, Route::Home, Extra::Window(false)).unwrap()
    };
    let before = window(&home);
    home.focus_card = Some("second".to_owned());
    assert!(Arc::ptr_eq(&before, &window(&home)));
}

#[test]
fn typing_in_discover_keeps_the_loaded_results() {
    let _serial = SCRIPT_SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    bundled::load_default();
    let mut home = HomeModel::default();
    home.form_factor = fluxa_ui::UiFormFactorJson::Desktop;
    let settings = SettingsModel::default();
    let library = Default::default();
    let calendar = fluxa_ui::CalendarModel::default();
    let detail = fluxa_ui::DetailModel::default();
    let mut discover = fluxa_ui::DiscoverModel {
        searching: true,
        ..Default::default()
    };
    discover.results = (0..400)
        .map(|index| fluxa_ui::HomeCard {
            id: Some(format!("tt{index}")),
            title: format!("Harbor {index}"),
            ..Default::default()
        })
        .collect::<Vec<_>>()
        .into();
    let mut show = |query: &str| {
        discover.query = query.to_owned();
        set_field("discoverSearch", query.to_owned());
        let screens = Screens {
            home: &home,
            settings: &settings,
            library: &library,
            library_tab: fluxa_ui::LibraryTab::Watchlist,
            discover: &discover,
            calendar: &calendar,
            detail: &detail,
        };
        let shown = tree(&screens, Route::Discover, Extra::None).unwrap();
        let data = DATA.lock().unwrap()["discover"].value.clone();
        (format!("{shown:?}"), Arc::as_ptr(&data) as usize, data)
    };
    let (_, first, data) = show("harb");
    drop(data);
    let (shown, second, data) = show("harbo");
    assert_eq!(first, second);
    assert_eq!(data["fields"]["discoverSearch"], "harbo");
    assert!(shown.contains("harbo"));
    drop(data);
    theme::forget_trees();
    assert_eq!(shown, show("harbo").0);
}

#[test]
fn reprojecting_the_same_title_keeps_its_data_key() {
    let project = || fluxa_ui::DetailModel {
        id: "tt1".to_owned(),
        title: "Harbor".to_owned(),
        ..Default::default()
    };
    let first = project();
    let mut again = project();
    assert_eq!(keys::detail_key(&first), keys::detail_key(&again));
    again.selected_season = Some(2);
    assert_ne!(keys::detail_key(&first), keys::detail_key(&again));
}

fn write_skin(dir: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

fn data_dir(name: &str) -> PathBuf {
    let dir = ext::test_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_skin_named_like_the_app_gets_no_free_pass_for_scripts() {
    let _serial = SCRIPT_SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    let dir = data_dir("impostor");
    let source = dir.join("source");
    write_skin(
        &source,
        &[
            (
                "manifest.json",
                r#"{"schemaVersion":1,"id":"default","name":"X","version":"1.0.0","extensions":["e.json"]}"#,
            ),
            (
                "e.json",
                r#"{"schemaVersion":1,"id":"x","name":"X","version":"1.0.0","kind":"script","entry":"s.js"}"#,
            ),
            ("s.js", "class Provider {}"),
        ],
    );
    load(&dir);
    let problems = install(&source, &dir).unwrap_err();
    assert!(problems[0].contains("belongs to the app"), "{problems:?}");
    let skin = fluxa_skin::load_skin(&source, None).unwrap();
    assert!(!consent::allowed(&skin));
}

#[test]
fn removing_a_skin_takes_its_data_and_consent_along() {
    let _serial = SCRIPT_SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    let dir = data_dir("removal");
    let source = dir.join("source");
    write_skin(
        &source,
        &[
            (
                "manifest.json",
                r#"{"schemaVersion":1,"id":"gone","name":"Gone","version":"1.0.0","extensions":["e.json"]}"#,
            ),
            (
                "e.json",
                r#"{"schemaVersion":1,"id":"ext","name":"X","version":"1.0.0","kind":"script","entry":"s.js","permissions":["storage"]}"#,
            ),
            ("s.js", "class Provider {}"),
        ],
    );
    write_skin(&dir, &[("skin-data/storage/ext.json", r#"{"count":4}"#)]);
    load(&dir);
    install(&source, &dir).unwrap();
    activate(&dir, Some("gone")).unwrap();
    set_scripts("gone", true);
    let skin = ACTIVE.read().unwrap().clone().unwrap();
    assert!(consent::allowed(&skin));
    assert_eq!(store::storage(&skin.scripts()[0])["count"], 4);
    uninstall("gone");
    assert!(ACTIVE.read().unwrap().is_none());
    assert!(!consent::allowed(&skin));
    assert!(!dir.join("skins/gone").exists());
    assert!(!dir.join("skin-data/storage/gone").exists());
    assert!(!dir.join("active-skin").exists());
}

#[test]
fn only_secure_or_local_links_are_fetched() {
    let ok = |url: &str| super::install::trusted(&reqwest::Url::parse(url).unwrap());
    assert!(ok("https://example.com/a.css"));
    assert!(ok("http://127.0.0.1:8000/a.css"));
    assert!(ok("http://192.168.1.4/a.css"));
    assert!(!ok("http://example.com/a.css"));
    assert!(!ok("file:///etc/passwd"));
}

fn plain_skin(dir: &Path, id: &str, css: &str) {
    let manifest = format!(
        r#"{{"schemaVersion":1,"id":"{id}","name":"{id}","version":"1.0.0","theme":"style.css"}}"#
    );
    write_skin(
        &dir.join("skins").join(id),
        &[("manifest.json", &manifest), ("style.css", css)],
    );
}

fn active() -> Option<String> {
    ACTIVE
        .read()
        .unwrap()
        .as_ref()
        .map(|skin| skin.manifest.id.clone())
}

#[test]
fn theme_edits_beat_the_skin_and_can_be_undone_and_shared() {
    let _serial = SCRIPT_SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    let dir = data_dir("theme-editor");
    plain_skin(&dir, "blue", ":root { --accent: #0000FF; --radius: 4px; }");
    write_skin(&dir, &[("active-skin", "blue")]);
    load(&dir);
    assert_eq!(fluxa_ui::theme_value("accent"), "#0000FF");
    theme_op("theme_set", "accent", "#00FF00");
    theme_op("theme_up", "radius", "");
    assert_eq!(fluxa_ui::theme_value("accent"), "#00FF00");
    assert_eq!(fluxa_ui::theme_value("radius"), "5px");
    let code = theme_op("theme_copy", "", "").unwrap();
    assert_eq!(code, "--accent: #00FF00; --radius: 5px;");

    super::editor::typed("theme:accent", "#0F0F0");
    assert_eq!(fluxa_ui::theme_value("accent"), "#00FF00");
    theme_op("theme_undo", "", "");
    assert_eq!(fluxa_ui::theme_value("radius"), "4px");
    theme_op("theme_clear", "", "");
    assert_eq!(fluxa_ui::theme_value("accent"), "#0000FF");
    assert!(!dir.join("theme.css").exists());

    set_field("themeCode", format!("{code} --acent: red;"));
    theme_op("theme_paste", "", "");
    assert_eq!(fluxa_ui::theme_value("accent"), "#00FF00");
    let data = manager_data("en_us", &HashMap::new());
    let problem = data["theme"]["problem"].as_str().unwrap();
    assert!(problem.contains("did you mean `accent`"), "{problem}");
    load(&dir);
    assert_eq!(fluxa_ui::theme_value("radius"), "5px");
    load(&data_dir("theme-editor-after"));
}

#[test]
fn a_tried_skin_is_only_saved_when_kept() {
    let _serial = SCRIPT_SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    let dir = data_dir("trying");
    plain_skin(&dir, "one", "");
    plain_skin(&dir, "two", "");
    load(&dir);
    use_skin("one");
    try_skin("two");
    assert_eq!(active().as_deref(), Some("two"));
    assert_eq!(saved_skin(&dir), "one");
    go_back();
    assert_eq!(active().as_deref(), Some("one"));
    try_skin("two");
    keep_skin();
    assert_eq!(saved_skin(&dir), "two");
    go_back();
    assert_eq!(saved_skin(&dir), "one");
    load(&data_dir("trying-after"));
}

#[test]
fn styles_pause_after_two_starts_that_never_drew() {
    let _serial = SCRIPT_SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    let dir = data_dir("safe-mode");
    plain_skin(&dir, "broken", ":root { --accent: #0000FF; }");
    write_skin(&dir, &[("active-skin", "broken")]);
    for expected in [Some("broken"), Some("broken"), None, None] {
        super::safe::restart();
        load(&dir);
        assert_eq!(active().as_deref(), expected);
    }
    assert_eq!(saved_skin(&dir), "broken");
    leave_safe_mode();
    assert_eq!(active().as_deref(), Some("broken"));
    for _ in 0..12 {
        super::safe::frame_drawn();
    }
    assert_eq!(super::safe::strikes(&dir), 0);
    super::safe::restart();
    load(&data_dir("safe-mode-after"));
}

#[test]
fn style_mistakes_show_in_settings_with_file_and_line() {
    let _serial = SCRIPT_SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    let dir = data_dir("mistakes");
    plain_skin(
        &dir,
        "typo",
        ".poster { gap: 4px; }\n.poster { backgroun: #fff; }",
    );
    write_skin(
        &dir,
        &[
            ("active-skin", "typo"),
            ("custom.css", "\n\ncardd { gap: 1px; }"),
        ],
    );
    load(&dir);
    let data = manager_data("en_us", &HashMap::new());
    let broken = data["broken"].to_string();
    assert!(
        broken.contains(".css:2") && broken.contains("did you mean `background`"),
        "{broken}"
    );
    let mistakes = data["mistakes"].to_string();
    assert!(
        mistakes.contains("Your CSS:3") && mistakes.contains("did you mean `card`"),
        "{mistakes}"
    );
    write_skin(&dir, &[("active-skin", ""), ("custom.css", "")]);
    load(&dir);
}

#[test]
fn every_public_piece_exists_in_the_default_skin_and_can_be_wrapped() {
    let _serial = SCRIPT_SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    let default: Value = serde_json::from_str(include_str!(
        "../../../../shared/skins/default/includes.json"
    ))
    .unwrap();
    let mut css = String::new();
    for (piece, includes) in &fluxa_skin::contract().pieces {
        for include in includes.keys() {
            assert!(default.get(include).is_some(), "{piece}: {include}");
        }
        css += &format!("@layout {piece} {{ <column class=\"wrapped\"><original/></column> }}\n");
    }
    let dir = data_dir("pieces");
    plain_skin(&dir, "wrap", &css);
    write_skin(&dir, &[("active-skin", "wrap")]);
    load(&dir);
    let skin = skin_for("home").unwrap();
    let data = json!({"tip": {}, "home": {"rows": []}, "const": skin.constants()});
    let tree = skin
        .resolve("home", &data, &mut Default::default())
        .unwrap()
        .unwrap();
    fn wrapped(nodes: &[Resolved]) -> bool {
        nodes
            .iter()
            .any(|node| format!("{node:?}").contains("wrapped") || wrapped(&node.children))
    }
    assert!(wrapped(&tree));
    write_skin(&dir, &[("active-skin", "")]);
    load(&dir);
}

#[test]
fn the_pieces_example_loads_against_the_default_skin() {
    let default = fluxa_skin::load_embedded(DEFAULT_FILES).unwrap();
    let path = Path::new("../../shared/skins/examples/pieces/pieces.css");
    let skin = fluxa_skin::load_css(path, Some(&default)).unwrap();
    assert!(skin.changes_layout());
}

#[test]
fn the_first_example_in_the_guide_has_no_mistakes() {
    let _serial = SCRIPT_SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    let guide = include_str!("../../../../shared/skins/README.md").replace("\r\n", "\n");
    let css = guide.split("```css\n").nth(1).unwrap();
    let css = css.split("```").next().unwrap();
    let dir = data_dir("guide");
    plain_skin(&dir, "soft", css);
    write_skin(&dir, &[("active-skin", "soft")]);
    load(&dir);
    let data = manager_data("en_us", &HashMap::new());
    assert_eq!(data["broken"], json!([]));
    assert_eq!(active().as_deref(), Some("soft"));
    write_skin(&dir, &[("active-skin", "")]);
    load(&dir);
}

#[test]
fn broken_studio_edit_keeps_the_last_good_skin() {
    let _serial = SCRIPT_SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let files = |css: &str, manifest: &str| {
        BTreeMap::from([
            ("manifest.json".to_owned(), manifest.to_owned()),
            ("style.css".to_owned(), css.to_owned()),
        ])
    };
    let manifest = r#"{"schemaVersion":1,"id":"trial","name":"Trial","version":"1.0.0","theme":"style.css"}"#;
    studio::wear(&files(":root { --accent: #112233; }", manifest));
    assert_eq!(fluxa_ui::theme_value("accent"), "#112233");
    assert!(!studio::wear(&files(":root { --accent: #445566; }", "{")).is_empty());
    assert_eq!(fluxa_ui::theme_value("accent"), "#112233");
    studio::wear(&BTreeMap::new());
    assert_ne!(fluxa_ui::theme_value("accent"), "#112233");
}

#[test]
fn removing_a_continue_watching_card_changes_the_home_cache_key() {
    let home = |ids: &[&str]| {
        let mut home = HomeModel::default();
        home.cards = ids
            .iter()
            .map(|id| fluxa_ui::HomeCard {
                id: Some((*id).to_owned()),
                ..Default::default()
            })
            .collect::<Vec<_>>()
            .into();
        home
    };
    assert_ne!(
        home_cards_key(&home(&["tt1", "tt2"])),
        home_cards_key(&home(&["tt2"]))
    );
}
