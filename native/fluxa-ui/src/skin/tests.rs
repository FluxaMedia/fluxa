use super::*;
use fluxa_skin::{FormFactor, load_skin};
use serde_json::json;

struct NoAssets;

impl HomeAssets for NoAssets {
    fn texture(&mut self, _url: Option<&str>) -> Option<TextureId> {
        None
    }
}

fn card(n: usize) -> serde_json::Value {
    json!({"id": format!("tt{n}"), "itemType": "movie", "title": format!("Title {n}"), "subtitle": "2024", "artworkUrl": null})
}

fn skin_from(node: serde_json::Value) -> Vec<Resolved> {
    let manifest = json!({
        "schemaVersion": 1, "id": "t", "name": "t", "version": "1.0.0",
        "screens": {"home": "screens/home.json"}, "includes": ["includes.json"], "theme": "style.css"
    })
    .to_string();
    let node = node.to_string();
    let skin = fluxa_skin::load_embedded(&[
        ("skin.json", manifest.as_str()),
        ("includes.json", "{}"),
        ("screens/home.json", node.as_str()),
        ("style.css", ""),
    ])
    .unwrap();
    skin.resolve("home", &json!({}), &mut Default::default())
        .unwrap()
        .unwrap()
}

fn sample_tree(rows: usize, per_row: usize) -> Vec<Resolved> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/skins/sample");
    let skin = load_skin(&dir).unwrap();
    let rows: Vec<_> = (0..rows)
        .map(|row| json!({"title": format!("Row {row}"), "cards": (0..per_row).map(card).collect::<Vec<_>>()}))
        .collect();
    let data = json!({"home": {"title": "Welcome", "eyebrow": "Tonight", "rows": rows}});
    skin.resolve("home", &data, &mut Default::default())
        .unwrap()
        .unwrap()
}

fn render(tree: &[Resolved]) -> (Vec<(u64, ResolvedAction)>, Vec<(u64, Rect)>) {
    render_in(tree, Viewport::new(1280, 800, UiFormFactor::Desktop))
}

fn render_in(
    tree: &[Resolved],
    viewport: Viewport,
) -> (Vec<(u64, ResolvedAction)>, Vec<(u64, Rect)>) {
    let context = crate::gfx::Context::default();
    context.set_fonts(crate::render::fonts::definitions());
    let mut assets = NoAssets;
    let tree = Arc::new(tree.to_vec());
    let mut frame = None;
    let mut targets = Vec::new();
    for _ in 0..2 {
        crate::begin_focus_frame(&context, None);
        context
            .run_ui(
                crate::gfx::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                    ..Default::default()
                },
                |ui| frame = Some(draw_skin(ui.ctx(), viewport, &tree, &mut assets)),
            )
            .drop_without_applying_deltas();
        targets = crate::take_focus_targets(&context).0;
    }
    let actions = frame
        .map(|frame| frame.targets)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(node, target)| match target {
            SkinTarget::Action(action) => Some((node, (*action).clone())),
            SkinTarget::Field(_) | SkinTarget::Control => None,
        })
        .collect();
    (actions, targets)
}

#[test]
fn text_inside_an_action_row_does_not_swallow_the_click() {
    let tree = skin_from(json!({
        "type": "row",
        "padding": 8,
        "action": {"name": "choose", "args": {"key": "section", "value": "calendar"}},
        "children": [{"type": "text", "text": "Calendar"}]
    }));
    let (actions, rects) = render(&tree);
    let tree = Arc::new(tree);
    let node = actions[0].0;
    let target = rects.iter().find(|(id, _)| *id == node).unwrap().1.center();
    let viewport = Viewport::new(1280, 800, UiFormFactor::Desktop);
    let context = crate::gfx::Context::default();
    context.set_fonts(crate::render::fonts::definitions());
    let mut assets = NoAssets;
    let button = |pressed| crate::gfx::Event::PointerButton {
        pos: target,
        button: crate::gfx::PointerButton::Primary,
        pressed,
        modifiers: crate::gfx::Modifiers::NONE,
    };
    let mut hit = None;
    for events in [
        vec![],
        vec![],
        vec![crate::gfx::Event::PointerMoved(target)],
        vec![button(true)],
        vec![button(false)],
    ] {
        crate::begin_focus_frame(&context, None);
        context
            .run_ui(
                crate::gfx::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    draw_skin(ui.ctx(), viewport, &tree, &mut assets);
                },
            )
            .drop_without_applying_deltas();
        hit = hit.or(crate::take_focus_targets(&context).1);
    }
    assert_eq!(hit, Some(node));
}

#[test]
fn every_action_gets_a_focus_target_with_a_real_size() {
    let (actions, targets) = render(&sample_tree(1, 3));
    assert_eq!(actions.len(), 2 + 3 + 3);
    assert_eq!(targets.len(), actions.len());
    for (node, rect) in &targets {
        assert!(actions.iter().any(|(id, _)| id == node));
        assert!(
            rect.width() > 0.0 && rect.height() > 0.0,
            "{node} at {rect:?}"
        );
    }
}

#[test]
fn header_actions_sit_on_the_right_of_the_screen() {
    let (actions, targets) = render(&sample_tree(0, 0));
    let find = |name: &str, screen: &str| {
        let node = actions
            .iter()
            .find(|(_, a)| a.name == name && a.args["screen"] == json!(screen))
            .unwrap()
            .0;
        targets.iter().find(|(id, _)| *id == node).unwrap().1
    };
    let search = find("navigate", "discover");
    let profile = targets
        .iter()
        .map(|(_, rect)| *rect)
        .max_by(|a, b| a.max.x.total_cmp(&b.max.x))
        .unwrap();
    assert!(search.min.x > 640.0, "{search:?}");
    assert!(profile.max.x <= 1280.0, "{profile:?}");
}

#[test]
fn strip_cards_keep_their_order_and_do_not_overlap() {
    let (actions, targets) = render(&sample_tree(1, 5));
    let mut cards: Vec<(String, Rect)> = targets
        .iter()
        .filter_map(|(node, rect)| {
            let (_, action) = actions.iter().find(|(id, _)| id == node)?;
            (action.name == "open_detail").then(|| (action.args["id"].to_string(), *rect))
        })
        .collect();
    assert_eq!(cards.len(), 5);
    cards.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
    assert!(
        cards
            .windows(2)
            .all(|pair| pair[0].1.max.x <= pair[1].1.min.x)
    );
    let ids: Vec<_> = cards.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["\"tt0\"", "\"tt1\"", "\"tt2\"", "\"tt3\"", "\"tt4\""]);
}

#[test]
fn rows_stack_downwards_past_the_screen() {
    let (_, targets) = render(&sample_tree(6, 2));
    let lowest = targets
        .iter()
        .map(|(_, rect)| rect.max.y)
        .fold(0.0, f32::max);
    assert!(lowest > 800.0, "{lowest}");
}

#[test]
fn styled_row_with_an_action_is_a_clickable_box() {
    let tree: Vec<Resolved> = serde_json::from_value::<fluxa_skin::Node>(json!({
        "type": "row", "class": "button.secondary", "padding": 12, "gap": 8,
        "action": {"name": "navigate", "args": {"screen": "library"}},
        "children": [{"type": "text", "text": "Library"}]
    }))
    .map(|node| {
        fluxa_skin::resolve(
            &node,
            &Default::default(),
            &json!({}),
            &mut Default::default(),
        )
        .unwrap()
    })
    .unwrap();
    let (actions, targets) = render(&tree);
    assert_eq!(actions.len(), 1);
    assert_eq!(targets.len(), 1);
    assert!(targets[0].1.width() > 40.0 && targets[0].1.height() > 20.0);
}

#[test]
fn default_home_renders_navbar_hero_and_shelves() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shared/skins/default");
    let skin = load_skin(&dir).unwrap();
    let slide = json!({"title": "Slide", "eyebrow": "2026", "itemId": "tt1", "itemType": "movie", "backgroundUrl": null, "logoUrl": null});
    let data = json!({
        "home": {
            "heroSlides": [slide],
            "rows": [{"title": "Row", "cards": (0..4).map(card).collect::<Vec<_>>()}]
        },
        "nav": crate::nav_data("home"),
    });
    let tree = skin
        .resolve("home", &data, &mut Default::default())
        .unwrap()
        .unwrap();
    let (actions, targets) = render(&tree);
    let names: Vec<_> = actions
        .iter()
        .map(|(_, action)| action.name.as_str())
        .collect();
    assert!(names.iter().filter(|name| **name == "navigate").count() >= 3);
    assert!(names.contains(&"play") && names.contains(&"watchlist_toggle"));
    assert_eq!(
        names.iter().filter(|name| **name == "open_detail").count(),
        4
    );
    assert!(
        targets
            .iter()
            .all(|(_, rect)| rect.width() > 0.0 && rect.height() > 0.0)
    );
}

type LazyEnv = (fluxa_skin::Skin, Value, fluxa_skin::ResolveCache);

static LAZY_SKINS: std::sync::Mutex<Option<HashMap<String, LazyEnv>>> = std::sync::Mutex::new(None);

static LAZY_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn install_lazy(tag: &str, skin: fluxa_skin::Skin, data: Value, cache: fluxa_skin::ResolveCache) {
    LAZY_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    LAZY_SKINS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(tag.to_owned(), (skin, data, cache));
    crate::set_realizer(
        |list, range| {
            let mut slot = LAZY_SKINS.lock().ok()?;
            let (skin, data, cache) = slot.as_mut()?.get_mut(list.tag())?;
            skin.realize(list, data, cache, range).ok()
        },
        |_| Some(LAZY_GENERATION.load(std::sync::atomic::Ordering::Relaxed)),
    );
}

#[test]
fn lazy_continue_shelf_realizes_less_than_the_eager_one() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shared/skins/default");
    let skin = load_skin(&dir).unwrap();
    let data = json!({
        "home": {
            "heroSlides": [],
            "cards": (0..30).map(card).collect::<Vec<_>>(),
            "rows": []
        },
        "nav": crate::nav_data("home"),
    });
    let eager = skin
        .resolve("home", &data, &mut Default::default())
        .unwrap()
        .unwrap();
    let (eager_actions, eager_targets) = render(&eager);

    let mut cache = fluxa_skin::ResolveCache::default();
    cache.lazy = true;
    cache.tag = "continue".to_owned();
    let lazy = skin.resolve("home", &data, &mut cache).unwrap().unwrap();
    install_lazy("continue", skin, data, cache);
    let (lazy_actions, lazy_targets) = render(&lazy);
    let plays = |actions: &[(u64, fluxa_skin::ResolvedAction)]| {
        actions
            .iter()
            .filter(|(_, action)| action.name == "play")
            .count()
    };
    assert_eq!(plays(&eager_actions), 30);
    assert!(
        (10..30).contains(&plays(&lazy_actions)),
        "{}",
        plays(&lazy_actions)
    );
    assert!(lazy_targets.len() < eager_targets.len());
}

#[test]
fn lazy_grid_realizes_a_screenful_of_cells() {
    let node = json!({
        "type": "grid", "props": {"columns": 4},
        "children": [{
            "each": "items", "as": "it", "window": true, "limit": 400,
            "template": {
                "type": "row", "padding": 8,
                "action": {"name": "play", "args": {"id": "{it}"}},
                "children": [{"type": "text", "text": "{it}"}]
            }
        }]
    })
    .to_string();
    let manifest = json!({
        "schemaVersion": 1, "id": "t", "name": "t", "version": "1.0.0",
        "screens": {"home": "screens/home.json"}, "includes": ["includes.json"], "theme": "style.css"
    })
    .to_string();
    let skin = fluxa_skin::load_embedded(&[
        ("skin.json", manifest.as_str()),
        ("includes.json", "{}"),
        ("screens/home.json", node.as_str()),
        ("style.css", ""),
    ])
    .unwrap();
    let data = json!({"items": (0..400).collect::<Vec<_>>()});
    let mut cache = fluxa_skin::ResolveCache::default();
    cache.lazy = true;
    cache.tag = "grid".to_owned();
    let tree = skin.resolve("home", &data, &mut cache).unwrap().unwrap();
    install_lazy("grid", skin, data, cache);
    let (actions, _) = render(&tree);
    let plays = actions.iter().filter(|(_, a)| a.name == "play").count();
    assert!((16..=64).contains(&plays), "{plays}");
}

#[test]
fn lazy_flow_realizes_the_first_rows_and_stubs_the_rest() {
    let node = json!({
        "type": "column",
        "children": [{
            "each": "rows", "as": "row", "window": true, "flow": true, "initial": 3, "limit": 50,
            "template": {
                "type": "row", "padding": 8, "height": 700,
                "action": {"name": "play", "args": {"id": "{row}"}},
                "children": [{"type": "text", "text": "{row}"}]
            }
        }]
    })
    .to_string();
    let manifest = json!({
        "schemaVersion": 1, "id": "t", "name": "t", "version": "1.0.0",
        "screens": {"home": "screens/home.json"}, "includes": ["includes.json"], "theme": "style.css"
    })
    .to_string();
    let skin = fluxa_skin::load_embedded(&[
        ("skin.json", manifest.as_str()),
        ("includes.json", "{}"),
        ("screens/home.json", node.as_str()),
        ("style.css", ""),
    ])
    .unwrap();
    let data = json!({"rows": (0..20).collect::<Vec<_>>()});
    let mut cache = fluxa_skin::ResolveCache::default();
    cache.lazy = true;
    cache.tag = "flow".to_owned();
    let tree = skin.resolve("home", &data, &mut cache).unwrap().unwrap();
    assert!(tree[0].children[0].lazy.is_some());
    install_lazy("flow", skin, data, cache);
    let (actions, _) = render(&tree);
    let plays = actions.iter().filter(|(_, a)| a.name == "play").count();
    assert!((3..8).contains(&plays), "{plays}");
}

#[test]
fn artwork_in_rows_below_the_first_screen_is_prefetched() {
    let node = json!({
        "type": "column",
        "children": [{
            "each": "rows", "as": "row", "window": true, "flow": true, "initial": 3, "limit": 50,
            "template": {
                "type": "column", "height": 700,
                "children": [{"type": "image", "src": "https://example.test/{row}.jpg", "height": 300}]
            }
        }]
    })
    .to_string();
    let manifest = json!({
        "schemaVersion": 1, "id": "t", "name": "t", "version": "1.0.0",
        "screens": {"home": "screens/home.json"}, "includes": ["includes.json"], "theme": "style.css"
    })
    .to_string();
    let skin = fluxa_skin::load_embedded(&[
        ("skin.json", manifest.as_str()),
        ("includes.json", "{}"),
        ("screens/home.json", node.as_str()),
        ("style.css", ""),
    ])
    .unwrap();
    let data = json!({"rows": (0..12).collect::<Vec<_>>()});
    let mut cache = fluxa_skin::ResolveCache::default();
    cache.lazy = true;
    cache.tag = "below".to_owned();
    let tree = Arc::new(skin.resolve("home", &data, &mut cache).unwrap().unwrap());
    install_lazy("below", skin, data, cache);
    let context = crate::gfx::Context::default();
    context.set_fonts(crate::render::fonts::definitions());
    let mut assets = Sizes::default();
    context
        .run_ui(Default::default(), |ui| {
            let viewport = Viewport::new(1280, 720, UiFormFactor::Tv);
            draw_skin(ui.ctx(), viewport, &tree, &mut assets);
        })
        .drop_without_applying_deltas();
    let planned = assets.0.iter().filter(|(prefetch, _)| *prefetch).count();
    assert!(planned >= 12, "{planned}");
}

#[test]
fn disabled_button_claims_no_target() {
    let tree: Vec<Resolved> = serde_json::from_value::<fluxa_skin::Node>(json!({
        "type": "row", "children": [], "props": {"disabled": true},
        "action": {"name": "back"}
    }))
    .map(|node| {
        fluxa_skin::resolve(
            &node,
            &Default::default(),
            &json!({}),
            &mut Default::default(),
        )
        .unwrap()
    })
    .unwrap();
    let (actions, targets) = render(&tree);
    assert!(actions.is_empty() && targets.is_empty());
}
#[test]
fn form_controls_claim_targets_and_toggle_flips_the_value() {
    let tree: Vec<Resolved> = serde_json::from_value::<fluxa_skin::Node>(json!({
        "type": "column", "gap": 12, "children": [
            {"type": "input", "props": {"key": "query", "placeholder": "Search"}},
            {"type": "row", "children": [], "action": {"name": "set_setting", "args": {"key": "autoplay", "value": true}}}
        ]
    }))
    .map(|node| {
        fluxa_skin::resolve(
            &node,
            &Default::default(),
            &json!({}),
            &mut Default::default(),
        )
        .unwrap()
    })
    .unwrap();
    let (actions, targets) = render(&tree);
    assert_eq!(targets.len(), 2);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].1.args.get("value"), Some(&json!(true)));
}

#[test]
fn grid_column_width_from_css_fits_as_many_columns_as_the_width_allows() {
    crate::reload_styles_with(".autogrid { column-width: 200px; gap: 10px; }").unwrap();
    let cell = |index: usize| {
        json!({
            "type": "row",
            "padding": 8,
            "action": {"name": "choose", "args": {"key": "k", "value": index.to_string()}},
            "children": [{"type": "text", "text": format!("c{index}")}]
        })
    };
    let tree = skin_from(json!({
        "type": "grid",
        "class": "autogrid",
        "children": (0..12).map(cell).collect::<Vec<_>>()
    }));
    let (_, rects) = render(&tree);
    let mut lefts: Vec<i32> = rects
        .iter()
        .map(|(_, rect)| rect.min.x.round() as i32)
        .collect();
    lefts.sort_unstable();
    lefts.dedup();
    crate::geometry::metrics::enter(Viewport::new(1280, 800, UiFormFactor::Desktop));
    let inner = 1280.0
        - crate::vars::px("gutter") * 2.0
        - crate::widgets::sidebar::side_inset(1280.0, UiFormFactor::Desktop);
    let expected = (((inner + 10.0) / 210.0).floor() as usize).max(1);
    assert_eq!(lefts.len(), expected, "{lefts:?}");
}

#[test]
fn a_focused_card_that_grows_does_not_stretch_the_grid_rows() {
    crate::reload_styles_with(
        ".tiles { column-width: 200px; gap: 10px; } .tile:focus { scale: 1.1; } .art { aspect-ratio: 2 / 3; }",
    )
    .unwrap();
    let cell = |index: usize| {
        json!({
            "type": "column",
            "class": "tile",
            "props": {"pop": "true"},
            "action": {"name": "choose", "args": {"key": "k", "value": index.to_string()}},
            "children": [{"type": "stack", "class": "art"}]
        })
    };
    let tree = Arc::new(skin_from(json!({
        "type": "grid",
        "class": "tiles",
        "children": (0..24).map(cell).collect::<Vec<_>>()
    })));
    let viewport = Viewport::new(1280, 800, UiFormFactor::Desktop);
    let context = crate::gfx::Context::default();
    context.set_fonts(crate::render::fonts::definitions());
    let mut focused = None;
    let mut tops = Vec::new();
    for tick in 0..30 {
        crate::begin_focus_frame(&context, focused);
        context
            .run_ui(
                crate::gfx::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                    time: Some(tick as f64 / 60.0),
                    ..Default::default()
                },
                |ui| {
                    draw_skin(ui.ctx(), viewport, &tree, &mut NoAssets);
                },
            )
            .drop_without_applying_deltas();
        let targets = crate::take_focus_targets(&context).0;
        focused = targets.first().map(|(node, _)| *node);
        tops.push(targets.last().map(|(_, rect)| rect.min.y.round()));
    }
    assert_eq!(tops[9], tops[29], "{tops:?}");
}

#[test]
fn strip_takes_its_gap_from_the_class() {
    crate::reload_styles_with(".strip-gap { gap: 24px; }").unwrap();
    let cell = |index: usize| {
        json!({
            "type": "row",
            "width": 100,
            "height": 40,
            "action": {"name": "choose", "args": {"key": "k", "value": index.to_string()}},
            "children": [{"type": "text", "text": format!("c{index}")}]
        })
    };
    let tree = skin_from(json!({
        "type": "scroll",
        "class": "strip-gap",
        "children": (0..3).map(cell).collect::<Vec<_>>()
    }));
    let (_, rects) = render(&tree);
    let mut lefts: Vec<f32> = rects.iter().map(|(_, rect)| rect.min.x).collect();
    lefts.sort_by(f32::total_cmp);
    assert_eq!(lefts.len(), 3);
    assert_eq!(lefts[1] - lefts[0], 124.0);
    assert_eq!(lefts[2] - lefts[1], 124.0);
}

#[test]
fn row_children_center_across_unless_the_class_says_otherwise() {
    let tree: Vec<Resolved> = serde_json::from_value::<fluxa_skin::Node>(json!({
        "type": "row", "padding": 0,
        "children": [
            {"type": "fixed", "width": 20, "height": 60},
            {"type": "row", "children": [], "width": 20, "height": 20, "action": {"name": "back"}}
        ]
    }))
    .map(|node| {
        fluxa_skin::resolve(
            &node,
            &Default::default(),
            &json!({}),
            &mut Default::default(),
        )
        .unwrap()
    })
    .unwrap();
    let (_, targets) = render(&tree);
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].1.min.y, 20.0);
}

fn sized_target(css: &str, class: &str) -> Rect {
    crate::reload_styles_with(css).unwrap();
    let tree = skin_from(json!({
        "type": "column",
        "children": [{
            "type": "row",
            "class": class,
            "action": {"name": "back"},
            "children": []
        }]
    }));
    let (_, targets) = render(&tree);
    assert_eq!(targets.len(), 1);
    targets[0].1
}

#[test]
fn ratio_with_only_a_width_sets_the_height() {
    let rect = sized_target(".thumb { width: 160px; aspect-ratio: 16 / 9; }", "thumb");
    assert_eq!(rect.size(), Vec2::new(160.0, 90.0));
}

#[test]
fn ratio_with_only_a_height_sets_the_width() {
    let rect = sized_target(".art { height: 210px; aspect-ratio: 2 / 3; }", "art");
    assert_eq!(rect.size(), Vec2::new(140.0, 210.0));
}

#[test]
fn full_width_row_inside_a_padded_column_stops_at_the_padding() {
    crate::reload_styles_with(
        ".frame { padding: 20px; align-items: flex-start; } .bar { width: 100%; height: 30px; }",
    )
    .unwrap();
    let tree = skin_from(json!({
        "type": "column",
        "class": "frame",
        "children": [{
            "type": "row",
            "class": "bar",
            "action": {"name": "back"},
            "children": []
        }]
    }));
    let (_, targets) = render(&tree);
    assert_eq!(targets.len(), 1);
    let frame_width = 1280.0;
    assert_eq!(targets[0].1.width(), frame_width - 40.0);
}

fn padded_bar(css: &str, class: &str) -> Rect {
    crate::reload_styles_with(&format!(
        ".frame {{ padding: 20px; align-items: flex-start; }} {css}"
    ))
    .unwrap();
    let tree = skin_from(json!({
        "type": "column",
        "class": "frame",
        "children": [{
            "type": "row",
            "class": class,
            "action": {"name": "back"},
            "children": []
        }]
    }));
    let (_, targets) = render(&tree);
    assert_eq!(targets.len(), 1);
    targets[0].1
}

#[test]
fn calc_width_subtracts_from_the_padded_parent() {
    let rect = padded_bar(".bar { width: calc(100% - 10px); height: 30px; }", "bar");
    assert_eq!(rect.width(), 1230.0);
}

#[test]
fn clamp_width_follows_the_parent_between_bounds() {
    let rect = padded_bar(
        ".bar { width: clamp(100px, 50%, 400px); height: 30px; }",
        "bar",
    );
    assert_eq!(rect.width(), 400.0);
    let rect = padded_bar(
        ".bar { width: clamp(100px, 10%, 400px); height: 30px; }",
        "bar",
    );
    assert_eq!(rect.width(), 124.0);
}

#[test]
fn viewport_and_rem_units_mix_without_a_parent_share() {
    let rect = padded_bar(".bar { width: calc(50vw + 1rem); height: 30px; }", "bar");
    assert_eq!(rect.width(), 640.0 + 16.0);
    let rect = padded_bar(".bar { width: min(50vw, 300px); height: 30px; }", "bar");
    assert_eq!(rect.width(), 300.0);
}

#[test]
fn calc_height_in_a_stack_is_measured_from_the_content_box() {
    crate::reload_styles_with(
        ".frame { padding: 20px; height: 100vh; } .bar { width: 50px; height: calc(100% - 10px); }",
    )
    .unwrap();
    let tree = skin_from(json!({
        "type": "stack",
        "class": "frame",
        "children": [{
            "type": "row",
            "class": "bar",
            "action": {"name": "back"},
            "children": []
        }]
    }));
    let (_, targets) = render(&tree);
    assert_eq!(targets[0].1.height(), 800.0 - 40.0 - 10.0);
}

#[test]
fn a_later_width_replaces_an_earlier_one_of_another_unit() {
    let css = ".bar { width: 200px; height: 30px; } .wide { width: 100%; } .calc { width: calc(100% - 40px); } .fixed { width: 90px; }";
    assert_eq!(padded_bar(css, "bar wide").width(), 1240.0);
    assert_eq!(padded_bar(css, "bar calc").width(), 1200.0);
    assert_eq!(padded_bar(css, "bar wide fixed").width(), 90.0);
    assert_eq!(padded_bar(css, "bar calc wide").width(), 1240.0);
    assert_eq!(padded_bar(css, "bar wide calc").width(), 1200.0);
}

#[test]
fn full_size_root_layer_fills_the_viewport_without_viewport_units() {
    crate::reload_styles_with(".pct-box { width: 100%; height: 100%; }").unwrap();
    let tree = skin_from(json!({
        "type": "stack",
        "class": "pct-box",
        "children": [{
            "type": "column",
            "class": "pct-box",
            "children": [{
                "type": "row",
                "class": "pct-box",
                "action": {"name": "back"},
                "children": []
            }]
        }]
    }));
    let (_, targets) = render(&tree);
    assert_eq!(targets[0].1.size(), Vec2::new(1280.0, 800.0));
}

fn corner_tree(stack_class: &str, child_class: &str) -> Vec<Resolved> {
    skin_from(json!({
        "type": "column",
        "children": [{
            "type": "stack",
            "class": stack_class,
            "children": [{
                "type": "row",
                "class": child_class,
                "action": {"name": "back"},
                "children": []
            }]
        }]
    }))
}

#[test]
fn stack_class_place_moves_its_children_to_the_corner() {
    crate::reload_styles_with(
        ".scene { width: 400px; height: 300px; place: bottom right; } .tile { width: 50px; height: 20px; }",
    )
    .unwrap();
    let (_, targets) = render(&corner_tree("scene", "tile"));
    assert_eq!(targets[0].1.max, Pos2::new(400.0, 300.0));
}

#[test]
fn stack_child_class_place_overrides_the_stack_default() {
    crate::reload_styles_with(
        ".scene { width: 400px; height: 300px; } .tile { width: 50px; height: 20px; place: bottom right; }",
    )
    .unwrap();
    let (_, targets) = render(&corner_tree("scene", "tile"));
    assert_eq!(targets[0].1.max, Pos2::new(400.0, 300.0));
}

#[test]
fn stack_children_stay_top_left_without_a_place() {
    crate::reload_styles_with(
        ".scene { width: 400px; height: 300px; } .tile { width: 50px; height: 20px; }",
    )
    .unwrap();
    let (_, targets) = render(&corner_tree("scene", "tile"));
    assert_eq!(targets[0].1.min, Pos2::ZERO);
}

#[test]
fn column_children_stretch_across_unless_the_class_says_otherwise() {
    crate::reload_styles_with(
        ".stack-col { width: 300px; } .start-col { width: 300px; align-items: flex-start; }",
    )
    .unwrap();
    let tile = |class: &str| {
        skin_from(json!({
            "type": "column",
            "class": class,
            "children": [{"type": "row", "height": 20, "action": {"name": "back"}, "children": []}]
        }))
    };
    let (_, stretched) = render(&tile("stack-col"));
    assert_eq!(stretched[0].1.width(), 300.0);
    let (_, started) = render(&tile("start-col"));
    assert_eq!(started[0].1.width(), 0.0);
}

fn sweep_positions() -> Vec<Option<Pos2>> {
    let mut path = vec![Some(Pos2::new(200.0, 300.0)); 4];
    for step in 0..14 {
        path.push(Some(Pos2::new(
            60.0 + step as f32 * 85.0,
            160.0 + step as f32 * 30.0,
        )));
        path.push(Some(Pos2::new(
            60.0 + step as f32 * 85.0,
            160.0 + step as f32 * 30.0,
        )));
        path.push(Some(Pos2::new(
            60.0 + step as f32 * 85.0,
            160.0 + step as f32 * 30.0,
        )));
    }
    path.extend(vec![Some(Pos2::new(640.0, 400.0)); 4]);
    path.push(None);
    path.extend(vec![None; 3]);
    path
}

struct Dump {
    output: Option<crate::gfx::RunOutput>,
    focus: Vec<(u64, Rect)>,
    targets: String,
}

impl Drop for Dump {
    fn drop(&mut self) {
        if let Some(output) = self.output.take() {
            output.drop_without_applying_deltas();
        }
    }
}

fn run_sweep(mode: replay::Mode, tree: &Arc<Vec<Resolved>>, path: &[Option<Pos2>]) -> Vec<Dump> {
    replay::force_mode(Some(mode));
    let viewport = Viewport::new(1280, 800, UiFormFactor::Desktop);
    let context = crate::gfx::Context::default();
    context.set_fonts(crate::render::fonts::definitions());
    let mut assets = NoAssets;
    let mut last = None;
    let mut dumps = Vec::new();
    for (tick, pos) in path.iter().enumerate() {
        let mut events = Vec::new();
        if *pos != last {
            events.push(match pos {
                Some(pos) => crate::gfx::Event::PointerMoved(*pos),
                None => crate::gfx::Event::PointerGone,
            });
        }
        last = *pos;
        let mut frame = None;
        crate::begin_focus_frame(&context, None);
        let output = context.run_ui(
            crate::gfx::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                time: Some(tick as f64 / 60.0),
                events,
                ..Default::default()
            },
            |ui| frame = Some(draw_skin(ui.ctx(), viewport, tree, &mut assets)),
        );
        let frame = frame.unwrap();
        dumps.push(Dump {
            output: Some(output),
            focus: crate::take_focus_targets(&context).0,
            targets: format!("{:?}{:?}", frame.targets.len(), frame.layout),
        });
    }
    replay::force_mode(None);
    dumps
}

#[test]
fn skipping_frames_keeps_every_frame_identical_across_a_pointer_sweep() {
    let tree = Arc::new(sample_tree(3, 12));
    let path = sweep_positions();
    let reference = run_sweep(replay::Mode::Off, &tree, &path);
    let (skipped_before, _, _) = replay::skipped_builds();
    let skipping = run_sweep(replay::Mode::On, &tree, &path);
    let (skipped_after, _, _) = replay::skipped_builds();
    assert_eq!(reference.len(), skipping.len());
    for (frame, (a, b)) in reference.iter().zip(&skipping).enumerate() {
        assert!(
            a.output
                .as_ref()
                .unwrap()
                .same_paint(b.output.as_ref().unwrap()),
            "paint differs at frame {frame}"
        );
        assert_eq!(a.focus, b.focus, "focus targets differ at frame {frame}");
        assert_eq!(a.targets, b.targets, "layout differs at frame {frame}");
    }
    assert!(skipped_after > skipped_before, "nothing was skipped");
}

struct Rig {
    context: crate::gfx::Context,
    tick: u32,
}

struct Shot {
    tree: Arc<Vec<Resolved>>,
    width: u32,
    opacity: f32,
    reserved: u64,
    events: Vec<crate::gfx::Event>,
    ppp: f32,
}

impl Rig {
    fn new() -> Self {
        let context = crate::gfx::Context::default();
        context.set_fonts(crate::render::fonts::definitions());
        replay::force_mode(Some(replay::Mode::On));
        Self { context, tick: 0 }
    }

    fn frame(&mut self, shot: &Shot) -> bool {
        let viewport = Viewport::new(shot.width, 800, UiFormFactor::Desktop);
        let before = replay::skipped_builds().0;
        let mut assets = NoAssets;
        crate::begin_focus_frame(&self.context, None);
        self.context.set_ppp_for_test(shot.ppp);
        self.tick += 1;
        let output = self.context.run_ui(
            crate::gfx::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    Pos2::ZERO,
                    Vec2::new(shot.width as f32, 800.0),
                )),
                time: Some(self.tick as f64 / 60.0),
                events: shot.events.clone(),
                ..Default::default()
            },
            |ui| {
                if shot.reserved > 0 {
                    draw_skin_pinned(ui.ctx(), viewport, &shot.tree, &mut assets, shot.reserved);
                } else {
                    draw_skin_faded(ui.ctx(), viewport, &shot.tree, &mut assets, shot.opacity);
                }
            },
        );
        output.drop_without_applying_deltas();
        let _ = crate::take_focus_targets(&self.context);
        replay::skipped_builds().0 > before
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        replay::force_mode(None);
    }
}

impl Shot {
    fn new(tree: &Arc<Vec<Resolved>>) -> Self {
        Self {
            tree: tree.clone(),
            width: 1280,
            opacity: 1.0,
            reserved: 0,
            events: Vec::new(),
            ppp: 1.0,
        }
    }
}

fn settle(rig: &mut Rig, shot: &Shot) {
    for _ in 0..40 {
        rig.frame(shot);
    }
    assert!(rig.frame(shot), "an unchanged frame should be skipped");
}

#[test]
fn unchanged_frame_is_skipped_after_it_settles() {
    let tree = Arc::new(sample_tree(2, 6));
    let mut rig = Rig::new();
    settle(&mut rig, &Shot::new(&tree));
}

#[test]
fn a_new_tree_is_never_skipped() {
    let tree = Arc::new(sample_tree(2, 6));
    let mut rig = Rig::new();
    settle(&mut rig, &Shot::new(&tree));
    let other = Arc::new(tree.as_ref().clone());
    assert!(!rig.frame(&Shot::new(&other)));
}

#[test]
fn a_resized_viewport_is_never_skipped() {
    let tree = Arc::new(sample_tree(2, 6));
    let mut rig = Rig::new();
    settle(&mut rig, &Shot::new(&tree));
    let mut shot = Shot::new(&tree);
    shot.width = 1100;
    assert!(!rig.frame(&shot));
}

#[test]
fn a_scale_change_is_never_skipped() {
    let tree = Arc::new(sample_tree(2, 6));
    let mut rig = Rig::new();
    settle(&mut rig, &Shot::new(&tree));
    let mut shot = Shot::new(&tree);
    shot.ppp = 2.0;
    assert!(!rig.frame(&shot));
}

#[test]
fn a_different_opacity_is_never_skipped() {
    let tree = Arc::new(sample_tree(2, 6));
    let mut rig = Rig::new();
    settle(&mut rig, &Shot::new(&tree));
    let mut shot = Shot::new(&tree);
    shot.opacity = 0.5;
    assert!(!rig.frame(&shot));
}

#[test]
fn a_moved_pointer_is_never_skipped() {
    let tree = Arc::new(sample_tree(2, 6));
    let mut rig = Rig::new();
    settle(&mut rig, &Shot::new(&tree));
    let mut shot = Shot::new(&tree);
    shot.events = vec![crate::gfx::Event::PointerMoved(Pos2::new(300.0, 300.0))];
    assert!(!rig.frame(&shot));
    shot.events.clear();
    assert!(!rig.frame(&shot));
    assert!(rig.frame(&shot));
}

#[test]
fn a_key_event_is_never_skipped() {
    let tree = Arc::new(sample_tree(2, 6));
    let mut rig = Rig::new();
    settle(&mut rig, &Shot::new(&tree));
    let mut shot = Shot::new(&tree);
    shot.events = vec![crate::gfx::Event::Key {
        key: crate::gfx::Key::ArrowDown,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    }];
    assert!(!rig.frame(&shot));
}

#[test]
fn a_global_setting_change_is_never_skipped() {
    let tree = Arc::new(sample_tree(2, 6));
    let mut rig = Rig::new();
    settle(&mut rig, &Shot::new(&tree));
    crate::set_liquid_glass(true);
    let skipped = rig.frame(&Shot::new(&tree));
    crate::set_liquid_glass(false);
    assert!(!skipped);
}

#[test]
fn a_stylesheet_change_is_never_skipped() {
    let tree = Arc::new(sample_tree(2, 6));
    let mut rig = Rig::new();
    settle(&mut rig, &Shot::new(&tree));
    crate::util::capture::bump_epoch();
    assert!(!rig.frame(&Shot::new(&tree)));
}

#[test]
fn a_different_node_slot_range_is_never_skipped() {
    let tree = Arc::new(sample_tree(2, 6));
    let mut rig = Rig::new();
    settle(&mut rig, &Shot::new(&tree));
    let mut shot = Shot::new(&tree);
    shot.reserved = 4;
    assert!(!rig.frame(&shot));
}

#[test]
fn notched_polygon_triangulates_without_overlap() {
    let points = [
        Pos2::new(0.0, 0.0),
        Pos2::new(10.0, 0.0),
        Pos2::new(10.0, 10.0),
        Pos2::new(5.0, 4.0),
        Pos2::new(0.0, 10.0),
    ];
    let indices = triangulate(&points);
    assert_eq!(indices.len(), 9);
    let area: f32 = indices
        .chunks(3)
        .map(|tri| {
            cross_area(
                points[tri[0] as usize],
                points[tri[1] as usize],
                points[tri[2] as usize],
            )
        })
        .sum();
    assert!((area - 70.0).abs() < 0.01);
}

fn cross_area(a: Pos2, b: Pos2, c: Pos2) -> f32 {
    ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs() / 2.0
}

#[test]
fn bleed_reaches_the_screen_edge_while_inset_keeps_content_in_the_safe_area() {
    crate::reload_styles_with(
        ".backdrop { bleed: top left right; height: 200px; } .content { inset: left right; height: 40px; } .leaf { width: 10px; height: 10px; }",
    )
    .unwrap();
    let tree = skin_from(json!({
        "type": "column",
        "children": [{
            "type": "stack",
            "class": "backdrop",
            "action": {"name": "back"},
            "children": [{
                "type": "row",
                "class": "content",
                "children": [{
                    "type": "row",
                    "class": "leaf",
                    "action": {"name": "back"},
                    "children": []
                }]
            }]
        }]
    }));
    let viewport = Viewport::new(1280, 800, UiFormFactor::Desktop).with_safe_area(30.0, 40.0, 50.0);
    let (_, targets) = render_in(&tree, viewport);
    assert_eq!(targets.len(), 2);
    let rects: Vec<Rect> = targets.iter().map(|(_, rect)| *rect).collect();
    let backdrop = rects
        .iter()
        .copied()
        .max_by(|a, b| a.area().total_cmp(&b.area()))
        .unwrap();
    let leaf = rects
        .iter()
        .copied()
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .unwrap();
    assert_eq!(backdrop.min, Pos2::ZERO);
    assert_eq!(backdrop.max.x, 1280.0);
    assert_eq!(backdrop.height(), 230.0);
    assert_eq!(leaf.min.x, 40.0);
}

#[derive(Default)]
struct Sizes(Vec<(bool, [u32; 2])>);

impl HomeAssets for Sizes {
    fn texture(&mut self, _url: Option<&str>) -> Option<TextureId> {
        None
    }

    fn texture_for(
        &mut self,
        _url: Option<&str>,
        target_size: [u32; 2],
        priority: ArtworkPriority,
    ) -> Option<TextureId> {
        self.0
            .push((matches!(priority, ArtworkPriority::Prefetch), target_size));
        None
    }
}

#[test]
fn artwork_is_prefetched_at_the_size_it_is_drawn_on_a_dense_screen() {
    crate::reload_styles_with(".art { width: 128px; aspect-ratio: 2 / 3; }").unwrap();
    let tree = Arc::new(skin_from(json!({
        "type": "column",
        "children": [
            {"type": "image", "src": "https://example.test/poster.jpg", "class": "art"},
            {
                "type": "image",
                "src": "https://example.test/hero.jpg",
                "height": 300,
                "props": {"fit": "cover"}
            }
        ]
    })));
    let context = crate::gfx::Context::default();
    context.set_fonts(crate::render::fonts::definitions());
    context.set_ppp_for_test(2.0);
    let mut assets = Sizes::default();
    for _ in 0..2 {
        context
            .run_ui(Default::default(), |ui| {
                draw_skin(
                    ui.ctx(),
                    Viewport::new(1280, 800, UiFormFactor::Desktop),
                    &tree,
                    &mut assets,
                );
            })
            .drop_without_applying_deltas();
    }
    let sizes = |prefetched: bool| {
        assets
            .0
            .iter()
            .filter(|(prefetch, _)| *prefetch == prefetched)
            .map(|(_, size)| *size)
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert!(!sizes(false).is_empty());
    assert_eq!(sizes(true), sizes(false));
}

#[test]
fn first_frame_prefetches_for_the_screen_being_drawn() {
    crate::reload_styles_with(".art { width: poster-width; aspect-ratio: 2 / 3; }").unwrap();
    crate::geometry::metrics::enter(Viewport::new(1280, 800, UiFormFactor::Desktop));
    let tree = Arc::new(skin_from(json!({
        "type": "column",
        "children": [{"type": "image", "src": "https://example.test/poster.jpg", "class": "art"}]
    })));
    let context = crate::gfx::Context::default();
    context.set_fonts(crate::render::fonts::definitions());
    let mut assets = Sizes::default();
    context
        .run_ui(Default::default(), |ui| {
            draw_skin(
                ui.ctx(),
                Viewport::new(960, 540, UiFormFactor::Tv),
                &tree,
                &mut assets,
            );
        })
        .drop_without_applying_deltas();
    let planned: Vec<_> = assets.0.iter().filter(|(prefetch, _)| *prefetch).collect();
    let drawn: Vec<_> = assets.0.iter().filter(|(prefetch, _)| !*prefetch).collect();
    assert_eq!(planned[0].1, drawn[0].1);
}

#[test]
fn a_popping_card_keeps_asking_for_one_artwork_size() {
    crate::reload_styles_with(
        ".card { width: 128px; transition: 0.2s; } .card:focus { scale: 1.12; } .art { aspect-ratio: 2 / 3; }",
    )
    .unwrap();
    let tree = Arc::new(skin_from(json!({
        "type": "column",
        "children": [{
            "type": "stack",
            "class": "card",
            "action": {"name": "back"},
            "props": {"pop": "true"},
            "children": [{
                "type": "image",
                "src": "https://example.test/poster.jpg",
                "class": "art fill-space"
            }]
        }]
    })));
    let viewport = Viewport::new(1280, 800, UiFormFactor::Tv);
    let context = crate::gfx::Context::default();
    context.set_fonts(crate::render::fonts::definitions());
    let mut assets = Sizes::default();
    let mut node = None;
    for step in 0..30 {
        crate::begin_focus_frame(&context, node);
        let input = crate::gfx::RawInput {
            time: Some(f64::from(step) / 60.0),
            ..Default::default()
        };
        context
            .run_ui(input, |ui| {
                draw_skin(ui.ctx(), viewport, &tree, &mut assets);
            })
            .drop_without_applying_deltas();
        node = crate::take_focus_targets(&context).0.first().map(|t| t.0);
    }
    let drawn: std::collections::BTreeSet<_> = assets
        .0
        .iter()
        .filter(|(prefetch, _)| !*prefetch)
        .map(|(_, size)| *size)
        .collect();
    assert_eq!(drawn.len(), 1, "{drawn:?}");
}

#[test]
fn artwork_inside_a_hover_popover_is_not_prefetched_for_every_card() {
    crate::reload_styles_with(".art { width: 128px; aspect-ratio: 2 / 3; }").unwrap();
    let tree = Arc::new(skin_from(json!({
        "type": "column",
        "children": [
            {"type": "image", "src": "https://example.test/poster.jpg", "class": "art"},
            {
                "type": "column",
                "props": {"float": true},
                "children": [{
                    "type": "image",
                    "src": "https://example.test/preview.jpg",
                    "class": "art"
                }]
            }
        ]
    })));
    let context = crate::gfx::Context::default();
    context.set_fonts(crate::render::fonts::definitions());
    let mut assets = Sizes::default();
    context
        .run_ui(Default::default(), |ui| {
            draw_skin(
                ui.ctx(),
                Viewport::new(1280, 800, UiFormFactor::Desktop),
                &tree,
                &mut assets,
            );
        })
        .drop_without_applying_deltas();
    let planned = assets.0.iter().filter(|(prefetch, _)| *prefetch).count();
    assert_eq!(planned, 1);
}

#[test]
fn focused_card_ring_hugs_the_artwork_not_the_title() {
    let tree = Arc::new(skin_from(json!({
        "type": "column",
        "children": [{
            "type": "column",
            "class": "poster",
            "action": {"name": "open_detail", "args": {"id": "a", "type": "movie"}},
            "children": [
                {"type": "image", "class": "poster-art surface solid"},
                {"type": "text", "text": "Trending"}
            ]
        }]
    })));
    let context = crate::gfx::Context::default();
    context.set_fonts(crate::render::fonts::definitions());
    let viewport = Viewport::new(960, 540, UiFormFactor::Tv);
    let mut focused = None;
    let mut targets = Vec::new();
    for _ in 0..3 {
        crate::begin_focus_frame(&context, focused);
        context
            .run_ui(
                crate::gfx::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(960.0, 540.0))),
                    ..Default::default()
                },
                |ui| {
                    draw_skin(ui.ctx(), viewport, &tree, &mut NoAssets);
                },
            )
            .drop_without_applying_deltas();
        targets = crate::take_focus_targets(&context).0;
        focused = targets.first().map(|(node, _)| *node);
    }
    let (node, card) = targets[0];
    let (art, _) = context
        .data(|data| data.get_temp::<Option<(Rect, f32)>>(Id::new(("fluxa-hug", node))))
        .expect("declared")
        .expect("ringed");
    assert!(art.bottom() < card.bottom(), "{art:?} {card:?}");
}

#[test]
fn pending_card_rebuilds_when_either_texture_arrives() {
    struct Assets {
        requested: Option<TextureId>,
        fallback: Option<TextureId>,
    }
    impl HomeAssets for Assets {
        fn texture(&mut self, _: Option<&str>) -> Option<TextureId> {
            self.requested
        }
        fn cached_texture(&self, _: Option<&str>) -> Option<TextureId> {
            self.fallback
        }
    }

    let url = Some("https://example.com/poster.jpg");
    let request = Some(([120, 180], ArtworkPriority::Visible));
    crate::capture::begin();
    crate::capture::note_texture(url, request, None);
    crate::capture::note_texture(url, None, None);
    let log = crate::capture::end();
    let mut assets = Assets {
        requested: None,
        fallback: None,
    };
    assert!(!log.dirty);
    assert!(textures_match(&log.touches, &mut assets));
    assets.fallback = Some(TextureId::Managed(1));
    assert!(!textures_match(&log.touches, &mut assets));
    assets.fallback = None;
    assets.requested = Some(TextureId::Managed(2));
    assert!(!textures_match(&log.touches, &mut assets));
}

#[test]
#[ignore]
fn bench_scroll_frames() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shared/skins/default");
    let skin = load_skin(&dir).unwrap();
    let shelf = |r: usize| {
        json!({
            "id": format!("row{r}"), "title": format!("Row {r}"),
            "cards": (0..30).map(|c| json!({
                "id": format!("r{r}-{c}"), "itemType": "series",
                "title": format!("Sample Title {r} {c}"), "subtitle": "2021", "artworkUrl": null,
            })).collect::<Vec<_>>()
        })
    };
    let data = json!({
        "home": {
            "heroSlides": [],
            "cards": (0..30).map(card).collect::<Vec<_>>(),
            "rows": (1..9).map(shelf).collect::<Vec<_>>()
        },
        "nav": crate::nav_data("home"),
    });
    let mut cache = fluxa_skin::ResolveCache::default();
    cache.lazy = true;
    cache.tag = "bench".to_owned();
    let tree = Arc::new(skin.resolve("home", &data, &mut cache).unwrap().unwrap());
    install_lazy("bench", skin, data, cache);
    let mut viewport = Viewport::new(1920, 1080, UiFormFactor::Tv);
    viewport.scroll_y = std::env::var("BENCH_SCROLL")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(700.0);
    crate::geometry::metrics::enter(viewport);
    let context = crate::gfx::Context::default();
    context.set_fonts(crate::render::fonts::definitions());
    let mut assets = NoAssets;
    let mut time = 0.0f64;
    let mut focused: Option<u64> = None;
    let mut targets: Vec<(u64, Rect)> = Vec::new();
    let mut costs = Vec::new();
    let mut frame_at = |focused: Option<u64>, time: &mut f64| {
        *time += 1.0 / 60.0;
        crate::begin_focus_frame(&context, focused);
        let start = std::time::Instant::now();
        let output = context.run_ui(
            crate::gfx::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0))),
                time: Some(*time),
                predicted_dt: 1.0 / 60.0,
                ..Default::default()
            },
            |ui| {
                draw_skin(ui.ctx(), viewport, &tree, &mut assets);
            },
        );
        let took = start.elapsed();
        output.drop_without_applying_deltas();
        (took, crate::take_focus_targets(&context).0)
    };
    for _ in 0..30 {
        targets = frame_at(focused, &mut time).1;
    }
    let first = targets
        .iter()
        .filter(|(_, rect)| rect.min.y > 400.0)
        .min_by(|a, b| {
            a.1.min
                .y
                .total_cmp(&b.1.min.y)
                .then(a.1.min.x.total_cmp(&b.1.min.x))
        })
        .map(|(node, _)| *node);
    focused = first;
    for _ in 0..30 {
        targets = frame_at(focused, &mut time).1;
    }
    for step in 0..std::env::var("BENCH_STEPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(40)
    {
        let here = targets
            .iter()
            .find(|(node, _)| Some(*node) == focused)
            .map(|(_, r)| *r);
        if let Some(here) = here {
            focused = targets
                .iter()
                .filter(|(_, r)| (r.min.y - here.min.y).abs() < 4.0 && r.min.x > here.min.x + 1.0)
                .min_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x))
                .map(|(node, _)| *node)
                .or(focused);
        }
        for _ in 0..12 {
            let (took, found) = frame_at(focused, &mut time);
            targets = found;
            if step >= 5 {
                costs.push(took.as_secs_f64() * 1000.0);
            }
        }
    }
    eprintln!(
        "diag targets={} focused={:?} built={} hits={} misses={} tree={}",
        targets.len(),
        focused,
        BUILT_NODES.load(std::sync::atomic::Ordering::Relaxed),
        CARD_HITS.load(std::sync::atomic::Ordering::Relaxed),
        CARD_MISSES.load(std::sync::atomic::Ordering::Relaxed),
        tree.len()
    );
    eprintln!(
        "allocs/frame={} bytes/frame={}",
        ALLOCS.load(std::sync::atomic::Ordering::Relaxed) / (costs.len() as u64 + 1000),
        BYTES.load(std::sync::atomic::Ordering::Relaxed) / (costs.len() as u64 + 1000)
    );
    eprintln!("DBG {:?}", 0);
    costs.sort_by(|a, b| a.total_cmp(b));
    let at = |p: f64| costs[((costs.len() - 1) as f64 * p) as usize];
    eprintln!(
        "FRAMES n={} p50={:.2}ms p95={:.2}ms max={:.2}ms mean={:.2}ms",
        costs.len(),
        at(0.5),
        at(0.95),
        costs[costs.len() - 1],
        costs.iter().sum::<f64>() / costs.len() as f64
    );
}

#[test]
fn tv_discover_renders_split_in_app_keyboard() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shared/skins/default");
    let skin = load_skin(&dir).unwrap();
    let data = json!({
        "discover": {
            "query": "",
            "loading": false,
            "contentType": "movie",
            "typeOptions": [{"value": "movie", "label": "Movies"}],
            "catalog": "top",
            "catalogOptions": [{"value": "top", "label": "Top"}],
            "hasExtra": false,
            "extra": "",
            "extraOptions": [],
            "results": [card(0)],
            "nextPage": null
        },
        "nav": crate::nav_data("discover"),
    });
    let tree = skin
        .resolve("discover", &data, &mut Default::default())
        .unwrap()
        .unwrap();
    let (actions, targets) = render_in(&tree, Viewport::new(960, 540, UiFormFactor::Tv));
    let tv_keys: Vec<_> = actions
        .iter()
        .filter(|(_, action)| action.name == "tv_key")
        .collect();
    assert_eq!(tv_keys.len(), 39, "expected 3 action keys + 36 char keys");
    let key_rect = targets
        .iter()
        .find(|(id, _)| *id == tv_keys[0].0)
        .unwrap()
        .1;
    let card_id = actions
        .iter()
        .find(|(_, action)| action.name == "open_detail")
        .unwrap()
        .0;
    let card_rect = targets.iter().find(|(id, _)| *id == card_id).unwrap().1;
    assert!(
        key_rect.max.x < card_rect.min.x,
        "keyboard ({key_rect:?}) should sit left of results ({card_rect:?})"
    );
}

struct Counting;
static ALLOCS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        BYTES.fetch_add(layout.size() as u64, std::sync::atomic::Ordering::Relaxed);
        unsafe { std::alloc::System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        unsafe { std::alloc::System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, new: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        BYTES.fetch_add(new as u64, std::sync::atomic::Ordering::Relaxed);
        unsafe { std::alloc::System.realloc(ptr, layout, new) }
    }
}
#[global_allocator]
static COUNTING: Counting = Counting;
