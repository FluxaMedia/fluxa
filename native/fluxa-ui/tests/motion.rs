use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use fluxa_scene::{Fill, Node, Primitive};
use fluxa_ui::gfx::{Context, FrameInput, Pos2, TextureId};
use fluxa_ui::{HomeAssets, MountedSkin, PaintInput, SharedShaper, UiFormFactor, Viewport};
use serde_json::json;

const CSS: &str = "
@keyframes come { 0% { opacity: 0; } }
@keyframes go { 100% { opacity: 0; } }
@keyframes slide { 0% { translate: 100px 0; } }
.box { width: 100px; height: 50px; background: #ffffff; }
.card { animation: come 1s linear; exit: go 1s linear; }
.slider { animation: slide 1s linear; }
.swap { transition: 1s linear; }
.swap.dark { background: #ffffff00; }
.item { reflow: 1s; transition: 1s linear; }
.pace { transition: 1s linear; }
.tab { width: 100px; height: 50px; }
.tab:selected { background: #ffffff; }
.tile { width: 100px; height: 120px; radius: 12px; overflow: hidden; background: #202020; }
.tile:hover { background: #404040; }
.art { width: 100px; height: 80px; }
.name { color: #ffffff; font-size: 14px; }
";

struct Blank;

impl HomeAssets for Blank {
    fn texture(&mut self, url: Option<&str>) -> Option<TextureId> {
        url.and_then(|url| url.strip_prefix("https://example.com/"))
            .and_then(|name| name.parse().ok())
            .map(TextureId::User)
    }
}

struct Stage {
    skin: MountedSkin,
    context: Context,
    shaper: SharedShaper,
    shown: HashMap<u64, Vec<(u32, Node)>>,
    requested: Vec<serde_json::Value>,
    layout: fluxa_ui::HomeLayout,
    scroll: f32,
    pointer: Option<Pos2>,
    down: bool,
    viewport: Viewport,
    data: serde_json::Value,
    held: Option<(&'static str, usize)>,
    _turn: Option<MutexGuard<'static, ()>>,
}

static STYLES: Mutex<()> = Mutex::new(());
static LONG_LIST: Mutex<serde_json::Value> = Mutex::new(serde_json::Value::Null);

fn lazily() -> fluxa_skin::ResolveCache {
    let mut cache = fluxa_skin::ResolveCache::new();
    cache.lazy = true;
    cache
}

impl Stage {
    fn new(css: &str) -> Self {
        let turn = STYLES.lock().unwrap_or_else(|lock| lock.into_inner());
        fluxa_ui::set_reduce_motion(false);
        assert!(fluxa_ui::reload_styles(css).is_empty());
        Self {
            _turn: Some(turn),
            ..Self::bare()
        }
    }

    fn bare() -> Self {
        Self {
            skin: MountedSkin::default(),
            context: Context::default(),
            shaper: SharedShaper::new(Mutex::new(fluxa_text::Shaper::new())),
            shown: HashMap::new(),
            requested: Vec::new(),
            layout: fluxa_ui::HomeLayout::default(),
            scroll: 0.0,
            pointer: None,
            down: false,
            viewport: Viewport::new(400, 300, UiFormFactor::Desktop),
            data: json!({}),
            held: None,
            _turn: None,
        }
    }

    fn frame(&mut self, time: f64, children: serde_json::Value) {
        self.root(time, json!({"type": "stack", "children": children}));
    }

    fn root(&mut self, time: f64, root: serde_json::Value) {
        let node: fluxa_skin::Node = serde_json::from_value(root).expect("node");
        let long = self.data.get("menu").is_some();
        let mut cache = if long { lazily() } else { Default::default() };
        let tree = fluxa_skin::resolve(&node, &BTreeMap::new(), &self.data, &mut cache)
            .expect("resolves");
        let held = self.held;
        let viewport = Viewport { scroll_y: self.scroll, ..self.viewport };
        let mut next = HashMap::new();
        let Self { skin, context, shaper, shown, requested, layout, pointer, down, .. } = self;
        let input = FrameInput { time, ..Default::default() };
        context.run(input, |context| {
            skin.hold(held);
            skin.arrange(&Arc::new(tree.clone()), viewport, shaper, 1.0, 1.0);
            let _ = skin.reveal_held();
            let input = PaintInput { context, pointer: *pointer, down: *down, opacity: 1.0 };
            let frame = skin.paint(shaper, 1.0, None, None, &mut Blank, input, |id, parts| {
                let parts = parts.or_else(|| shown.remove(&id)).expect("known node");
                next.insert(id, parts);
            });
            *layout = frame.layout;
            *requested = layout.load_more.clone();
        });
        self.shown = next;
    }

    fn boxes(&self) -> Vec<(f32, f32)> {
        self.shown
            .values()
            .flatten()
            .filter_map(|(_, node)| match &node.primitive {
                Primitive::Quad { rect, fill: Fill::Solid(color), .. } => Some((rect.x, f32::from(color.0[3]) / 255.0)),
                _ => None,
            })
            .collect()
    }

    fn opacity(&self) -> f32 {
        let boxes = self.boxes();
        assert_eq!(boxes.len(), 1, "{boxes:?}");
        boxes[0].1
    }
}

fn close(value: f32, wanted: f32) {
    assert!((value - wanted).abs() < 0.02, "{value} is not {wanted}");
}

#[test]
fn a_dismissed_card_breaks_into_pieces_while_its_neighbour_stays() {
    let mut stage = Stage::new(CSS);
    let card = |id: &str| json!({"type": "column", "class": "box", "props": {"flight": id}});
    let both = json!([{"type": "row", "children": [card("kept"), card("gone")]}]);
    let one = json!([{"type": "row", "children": [card("kept")]}]);
    stage.frame(1.0, both.clone());
    stage.frame(2.0, both);
    fluxa_ui::crumble("gone");
    stage.frame(2.1, one.clone());
    stage.frame(2.5, one.clone());
    let pieces = stage.boxes().len();
    assert!(pieces > 10, "{pieces}");
    assert!(stage.skin.moving());
    stage.frame(3.7, one.clone());
    stage.frame(3.8, one);
    assert_eq!(stage.boxes().len(), 1);
    assert!(!stage.skin.moving());
}

#[test]
fn a_removed_node_fades_out_and_then_the_screen_goes_quiet() {
    let mut stage = Stage::new(CSS);
    let card = json!([{"type": "column", "class": "box card"}]);
    stage.frame(1.0, card.clone());
    stage.frame(3.0, card);
    close(stage.opacity(), 1.0);
    stage.frame(3.1, json!([]));
    close(stage.opacity(), 1.0);
    stage.frame(3.6, json!([]));
    close(stage.opacity(), 0.5);
    assert!(stage.skin.moving());
    stage.frame(4.2, json!([]));
    assert!(stage.boxes().is_empty());
    assert!(!stage.skin.moving());
}

#[test]
fn a_node_that_returns_while_leaving_continues_from_what_is_on_screen() {
    let mut stage = Stage::new(CSS);
    let card = json!([{"type": "column", "class": "box card"}]);
    stage.frame(1.0, card.clone());
    stage.frame(3.0, card.clone());
    stage.frame(3.1, json!([]));
    stage.frame(3.7, json!([]));
    close(stage.opacity(), 0.4);
    stage.frame(3.7, card.clone());
    close(stage.opacity(), 0.4);
    stage.frame(4.0, card);
    close(stage.opacity(), 0.7);
}

#[test]
fn reduced_motion_removes_nodes_at_once() {
    let mut stage = Stage::new(CSS);
    fluxa_ui::set_reduce_motion(true);
    stage.frame(1.0, json!([{"type": "column", "class": "box card"}]));
    close(stage.opacity(), 1.0);
    stage.frame(1.1, json!([]));
    assert!(stage.boxes().is_empty());
    fluxa_ui::set_reduce_motion(false);
}

#[test]
fn zero_motion_skips_entrances_and_exits() {
    let mut stage = Stage::new(&format!("{CSS} :root {{ --motion: 0; }}"));
    stage.frame(1.0, json!([{"type": "column", "class": "box card"}]));
    close(stage.opacity(), 1.0);
    stage.frame(1.1, json!([]));
    assert!(stage.boxes().is_empty());
}

#[test]
fn a_class_change_blends_and_reverses_from_the_blend() {
    let mut stage = Stage::new(CSS);
    let light = json!([{"type": "column", "class": "box swap"}]);
    let dark = json!([{"type": "column", "class": "box swap dark"}]);
    stage.frame(1.0, light.clone());
    stage.frame(2.0, dark.clone());
    close(stage.opacity(), 1.0);
    stage.frame(2.6, dark);
    close(stage.opacity(), 0.4);
    stage.frame(2.6, light.clone());
    close(stage.opacity(), 0.4);
    stage.frame(3.1, light);
    close(stage.opacity(), 0.7);
}

#[test]
fn a_new_scene_replays_the_entrance_but_leaves_shared_nodes_alone() {
    let mut stage = Stage::new(CSS);
    let screen = |scene: &str| {
        json!({"type": "stack", "class": "card", "props": {"scene": scene}, "children": [
            {"type": "column", "class": "box"},
            {"type": "fixed", "key": "nav", "children": [{"type": "column", "class": "box slider"}]},
        ]})
    };
    stage.root(1.0, screen("home"));
    stage.root(3.0, screen("home"));
    let resting: Vec<f32> = stage.boxes().iter().map(|(x, _)| *x).collect();
    stage.root(3.1, screen("library"));
    stage.root(3.4, screen("library"));
    let mut opacities: Vec<f32> = stage.boxes().iter().map(|(_, alpha)| *alpha).collect();
    opacities.sort_by(f32::total_cmp);
    assert_eq!(opacities.len(), 3);
    close(opacities[0], 0.3);
    close(opacities[1], 0.7);
    close(opacities[2], 1.0);
    assert!(stage.boxes().iter().all(|(x, _)| resting.contains(x)));
}

fn cards(names: &[&str]) -> serde_json::Value {
    let cards: Vec<_> = names
        .iter()
        .map(|name| json!({"type": "column", "class": "box item", "props": {"flight": name}}))
        .collect();
    json!([{"type": "row", "children": cards}])
}

fn places(stage: &Stage) -> Vec<f32> {
    let mut places: Vec<f32> = stage.boxes().iter().map(|(x, _)| x.round()).collect();
    places.sort_by(f32::total_cmp);
    places
}

#[test]
fn cards_glide_into_the_gap_a_removed_card_leaves() {
    let mut stage = Stage::new(CSS);
    stage.frame(0.0, cards(&["a", "b", "c"]));
    stage.frame(1.0, cards(&["b", "c"]));
    assert_eq!(places(&stage), [100.0, 200.0]);
    stage.frame(1.5, cards(&["b", "c"]));
    assert_eq!(places(&stage), [50.0, 150.0]);
    stage.frame(1.6, cards(&["a", "b", "c"]));
    assert_eq!(places(&stage), [0.0, 40.0, 140.0]);
    stage.frame(3.0, cards(&["a", "b", "c"]));
    assert_eq!(places(&stage), [0.0, 100.0, 200.0]);
}

fn tabs(chosen: usize) -> serde_json::Value {
    let tabs: Vec<_> = (0..3)
        .map(|at| json!({"type": "column", "class": "tab", "props": {"selected": at == chosen}}))
        .collect();
    json!([{"type": "row", "props": {"indicator": "pace"}, "children": tabs}])
}

fn lit(stage: &Stage) -> Vec<f32> {
    let lit = stage.boxes().into_iter().filter(|(_, alpha)| *alpha > 0.5);
    lit.map(|(x, _)| x.round()).collect()
}

#[test]
fn one_highlight_slides_between_tabs_and_turns_back_midway() {
    let mut stage = Stage::new(CSS);
    stage.frame(0.0, tabs(0));
    stage.frame(1.0, tabs(2));
    assert_eq!(lit(&stage), [0.0]);
    stage.frame(1.5, tabs(2));
    assert_eq!(lit(&stage), [100.0]);
    stage.frame(1.6, tabs(0));
    stage.frame(2.1, tabs(0));
    assert_eq!(lit(&stage), [60.0]);
    stage.frame(3.0, tabs(0));
    assert_eq!(lit(&stage), [0.0]);
}

#[test]
fn reduced_motion_moves_cards_and_highlight_at_once() {
    let mut stage = Stage::new(CSS);
    fluxa_ui::set_reduce_motion(true);
    stage.frame(0.0, cards(&["a", "b"]));
    stage.frame(1.0, cards(&["b"]));
    assert_eq!(places(&stage), [0.0]);
    stage.frame(2.0, tabs(0));
    stage.frame(3.0, tabs(2));
    assert_eq!(lit(&stage), [200.0]);
    fluxa_ui::set_reduce_motion(false);
}

#[test]
fn a_grid_asks_for_each_page_once_as_its_end_comes_near() {
    let mut stage = Stage::new(".tall { height: 5000px; }");
    let page = |skip: u32| json!({"type": "discoverPageRequested", "skip": skip});
    let grid = |more: serde_json::Value, class: &str| {
        json!([{"type": "grid", "key": "results", "props": {"more": more}, "children": [
            {"type": "column", "class": class}
        ]}])
    };
    stage.frame(1.0, grid(page(20), "tall"));
    assert!(stage.requested.is_empty());
    stage.frame(1.1, grid(page(20), "box"));
    assert_eq!(stage.requested, [page(20)]);
    stage.frame(1.2, grid(page(20), "box"));
    assert!(stage.requested.is_empty());
    stage.frame(1.3, grid(page(40), "box"));
    assert_eq!(stage.requested, [page(40)]);
    stage.frame(1.4, grid(serde_json::Value::Null, "box"));
    stage.frame(1.5, grid(page(40), "box"));
    assert_eq!(stage.requested, [page(40)]);
}

fn tiles(count: usize) -> serde_json::Value {
    let tile = |at: usize| {
        json!({"type": "column", "class": "tile", "action": {"name": "open", "args": {"id": at.to_string()}}, "children": [
            {"type": "image", "class": "art", "src": format!("https://example.com/{at}")},
            {"type": "text", "class": "name", "text": format!("Title {at}")},
        ]})
    };
    let rows: Vec<_> = (0..count)
        .step_by(3)
        .map(|at| json!({"type": "row", "children": (at..at + 3).map(tile).collect::<Vec<_>>()}))
        .collect();
    json!([{"type": "column", "children": rows}])
}

fn drawing(stage: &Stage) -> Vec<String> {
    let mut nodes: Vec<_> = stage
        .shown
        .iter()
        .flat_map(|(id, parts)| parts.iter().map(move |(slot, node)| (*id, *slot, node)))
        .collect();
    nodes.sort_by_key(|(id, slot, _)| (*id, *slot));
    nodes.iter().map(|node| format!("{node:?}")).collect()
}

#[test]
fn scrolled_tiles_match_a_page_drawn_from_scratch() {
    let mut stage = Stage::new(CSS);
    let pointer = Some(Pos2::new(150.0, 150.0));
    for (step, scroll) in [0.0, 0.0, 7.0, 64.0, 65.0, 130.0, 400.0, 405.0, 90.0, 0.0, 12.0].into_iter().enumerate() {
        let time = 1.0 + step as f64;
        stage.pointer = pointer.filter(|_| step >= 5);
        stage.scroll = scroll;
        for tick in 0..if stage.pointer.is_some() { 30 } else { 1 } {
            stage.frame(time + f64::from(tick) * 0.03, tiles(18));
        }
        let mut fresh = Stage::bare();
        fresh.shaper = stage.shaper.clone();
        fresh.pointer = stage.pointer;
        fresh.scroll = scroll;
        fresh.frame(time, tiles(18));
        fresh.frame(time, tiles(18));
        assert!(drawing(&fresh).len() > 6);
        for (kept, drawn) in drawing(&stage).iter().zip(&drawing(&fresh)) {
            assert_eq!(kept, drawn, "scrolled to {scroll}");
        }
        assert_eq!(stage.shown.len(), fresh.shown.len(), "scrolled to {scroll}");
        assert_eq!(stage.layout.focusable, fresh.layout.focusable, "scrolled to {scroll}");
        assert_eq!(stage.layout.clipped, fresh.layout.clipped, "scrolled to {scroll}");
    }
}

#[test]
fn a_page_ends_at_the_bottom_bar_above_a_navigation_inset() {
    let mut stage = Stage::new(".page { width: 100px; height: 500px; } .holder { width: 100vw; height: 100vh; justify-content: flex-end; } .bar { width: 100px; height: 60px; }");
    stage.viewport = Viewport::new(400, 300, UiFormFactor::Mobile).with_safe_bottom(48.0);
    stage.frame(1.0, json!([{"type": "column", "class": "page"}]));
    let ends_at = |stage: &Stage| stage.skin.scroll_regions()[0].max;
    let without_bar = ends_at(&stage);
    stage.root(1.1, json!({"type": "column", "children": [
        {"type": "column", "class": "page"},
        {"type": "fixed", "props": {"anchor": "bottom"}, "children": [
            {"type": "column", "class": "holder", "children": [{"type": "column", "class": "bar"}]}
        ]}
    ]}));
    close(ends_at(&stage) - without_bar, 108.0);
}

#[test]
fn a_dragged_pager_brings_the_next_page_in_beside_it() {
    let mut stage = Stage::new(".box { width: 100px; height: 50px; background: #ffffff; } .turns { width: 100px; height: 50px; transition: 1s linear; }");
    let pager = json!([{"type": "pager", "class": "turns", "children": [
        {"type": "column", "class": "box"}, {"type": "column", "class": "box"}
    ]}]);
    stage.frame(1.0, pager.clone());
    let at = Pos2::new(50.0, 25.0);
    assert!(fluxa_ui::pager_at(&stage.context, at));
    fluxa_ui::drag_pager(&stage.context, -40.0);
    stage.frame(1.1, pager.clone());
    stage.frame(1.2, pager);
    let mut places: Vec<f32> = stage.boxes().iter().map(|(x, _)| *x).collect();
    places.sort_by(f32::total_cmp);
    assert_eq!(places.len(), 2);
    close(places[1] - places[0], 100.0);
}

#[test]
fn a_long_list_in_a_popover_stays_in_the_window() {
    let mut stage = Stage::new(".row { width: 100px; height: 40px; }");
    let menu = |count: usize| {
        let rows: Vec<_> = (0..count).map(|_| json!({"type": "column", "class": "row"})).collect();
        json!([{"type": "fixed", "props": {"x": 20, "y": 200}, "children": [
            {"type": "column", "children": [
                {"type": "scroll", "props": {"axis": "y"}, "children": [{"type": "column", "children": rows}]}
            ]}
        ]}])
    };
    let list = |stage: &Stage| {
        stage
            .skin
            .scroll_regions()
            .into_iter()
            .find(|region| matches!(region.id, fluxa_ui::ScrollId::Pane(_)))
            .expect("list")
    };
    stage.frame(1.0, menu(3));
    close(list(&stage).rect.height(), 120.0);
    close(list(&stage).max, 0.0);
    stage.frame(1.1, menu(20));
    let long = list(&stage);
    assert!(long.rect.top() > 0.0 && long.rect.bottom() < 300.0, "{:?}", long.rect);
    close(long.max, 800.0 - long.rect.height());

    assert_eq!(stage.skin.scroll_pane(Pos2::new(300.0, 100.0), 80.0), None);
    assert_eq!(stage.skin.scroll_pane(Pos2::new(30.0, 100.0), 80.0), Some(80.0));
    assert_eq!(stage.skin.scroll_pane(Pos2::new(30.0, 100.0), 900.0), Some(long.max));
}

#[test]
fn the_held_row_of_a_long_list_is_shown_wherever_the_cursor_jumps() {
    fluxa_ui::set_realizer(
        |list, range| {
            let data = LONG_LIST.lock().ok()?.clone();
            list.realize(&BTreeMap::new(), &data, &mut lazily(), range).ok()
        },
        |_| None,
    );
    let mut stage = Stage::new(CSS);
    let list = |stage: &mut Stage, time: f64, count: usize, marked: usize| {
        let rows: Vec<_> = (0..count).map(|index| json!({"marked": index == marked})).collect();
        stage.data = json!({"menu": {"rows": rows}});
        stage.data.clone_into(&mut LONG_LIST.lock().unwrap());
        stage.frame(
            time,
            json!([{"type": "scroll", "class": "list", "props": {"axis": "y"}, "children": [
                {"type": "column", "children": [
                    {"each": "menu.rows", "as": "row", "template": {"type": "column", "class": "line", "children": [
                        {"type": "column", "class": "box", "when": "row.marked"},
                    ]}},
                ]},
            ]}]),
        );
        let shown = stage.shown.values().flatten().find_map(|(_, node)| match &node.primitive {
            Primitive::Quad { rect, fill: Fill::Solid(_), .. } => Some(rect.y),
            _ => None,
        });
        shown.is_some_and(|y| (-0.5..=150.5).contains(&y))
    };
    let css = format!("{CSS} .list {{ width: 200px; height: 200px; }} .line {{ height: 50px; }}");
    assert!(fluxa_ui::reload_styles(&css).is_empty());
    assert!(list(&mut stage, 1.0, 60, 0));
    assert!(!list(&mut stage, 1.1, 60, 50), "the cursor is where nothing is mounted");
    stage.held = Some(("menu.rows", 50));
    list(&mut stage, 1.2, 60, 50);
    assert!(list(&mut stage, 3.0, 60, 50));
    stage.held = Some(("menu.rows", 0));
    list(&mut stage, 3.1, 3, 0);
    assert!(list(&mut stage, 5.0, 3, 0));
}

#[test]
fn a_settings_bar_follows_a_held_pointer_and_reports_each_value_once() {
    let mut stage = Stage::new(CSS);
    let bar = |ratio: f32| json!([{"type": "stack", "class": "box", "props": {
        "drag": "setting", "setting": "episodes", "min": "0", "max": "4", "step": "1", "stops": "0,2,3,4"
    }, "children": [{"type": "column", "class": "fill-space", "props": {"span": ratio.to_string()}}]}]);
    let mut at = |stage: &mut Stage, time: f64, x: f32, y: f32, down: bool, ratio: f32| {
        stage.pointer = Some(Pos2::new(x, y));
        stage.down = down;
        stage.frame(time, bar(ratio));
        stage.layout.setting_change.take().map(|(key, value)| {
            assert_eq!(key, "episodes");
            value
        })
    };
    assert_eq!(at(&mut stage, 1.0, 34.0, 25.0, false, 0.0), None, "hovering changes nothing");
    assert_eq!(stage.layout.sliders.len(), 1);
    assert!(stage.layout.sliders[0].contains(Pos2::new(34.0, 25.0)));
    assert_eq!(stage.layout.seek_hover, None);
    assert_eq!(at(&mut stage, 1.1, 34.0, 25.0, true, 0.0), Some(json!(2)));
    assert_eq!(at(&mut stage, 1.2, 36.0, 25.0, true, 0.33), None, "the same value is not sent again");
    assert_eq!(at(&mut stage, 1.3, 300.0, 200.0, true, 0.33), Some(json!(4)), "the bar stays held outside");
    assert_eq!(at(&mut stage, 1.4, 300.0, 200.0, false, 1.0), None);
    assert_eq!(at(&mut stage, 1.5, 300.0, 25.0, true, 1.0), None, "a press beside the bar");
    assert_eq!(at(&mut stage, 1.6, 50.0, 25.0, true, 1.0), None, "does not grab it on the way over");
}

#[test]
fn a_container_query_and_a_pseudo_element_reach_the_screen() {
    let css = "
.panel { width: 300px; height: 100px; container-type: inline-size; }
.chip { width: 100px; height: 40px; background: #ffffff; }
.chip::before { content: ''; width: 7px; height: 7px; background: #ff0000; }
@container (min-width: 200px) { .chip { width: 60px; } }
@container (max-width: 100px) { .chip { height: 10px; } }
";
    let mut stage = Stage::new(css);
    let tree = json!([{"type": "column", "class": "panel", "children": [{"type": "column", "class": "chip"}]}]);
    for step in 0..3 {
        stage.frame(1.0 + f64::from(step), tree.clone());
    }
    let mut sizes: Vec<(f32, f32)> = stage
        .shown
        .values()
        .flatten()
        .filter_map(|(_, node)| match &node.primitive {
            Primitive::Quad { rect, fill: Fill::Solid(_), .. } => Some((rect.w, rect.h)),
            _ => None,
        })
        .collect();
    sizes.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(sizes, [(7.0, 7.0), (60.0, 40.0)]);
}

#[test]
fn a_css_grid_places_its_boxes_and_a_text_gets_a_pseudo_element() {
    let css = "
.page { display: grid; width: 300px; height: 100px; gap: 10px;
    grid-template-columns: 80px 1fr; grid-template-rows: 30px 1fr;
    grid-template-areas: 'head head' 'nav main'; }
.head { grid-area: head; background: #ff0000; }
.nav { grid-area: nav; background: #00ff00; }
.main { grid-column: 2; grid-row: 2; background: #0000ff; }
.label { font-size: 30px; color: #ff00ff; }
.label::before { content: ''; width: 7px; height: 7px; background: #ffffff; }
";
    let mut stage = Stage::new(css);
    let tree = json!([
        {"type": "column", "class": "page", "children": [
            {"type": "column", "class": "head"},
            {"type": "column", "class": "nav"},
            {"type": "column", "class": "main", "children": [
                {"type": "text", "class": "label", "text": "Hello"}
            ]}
        ]}
    ]);
    for step in 0..3 {
        stage.frame(1.0 + f64::from(step), tree.clone());
    }
    let nodes: Vec<_> = stage.shown.values().flatten().map(|(_, node)| &node.primitive).collect();
    let mut boxes: Vec<(f32, f32, f32, f32)> = nodes
        .iter()
        .filter_map(|primitive| match primitive {
            Primitive::Quad { rect, fill: Fill::Solid(_), .. } => Some((rect.x, rect.y, rect.w, rect.h)),
            _ => None,
        })
        .collect();
    boxes.sort_by(|a, b| (a.1, a.0, b.2).partial_cmp(&(b.1, b.0, a.2)).unwrap());
    assert_eq!(boxes[0], (0.0, 0.0, 300.0, 30.0));
    assert_eq!(boxes[1], (0.0, 40.0, 80.0, 60.0));
    assert_eq!(boxes[2], (90.0, 40.0, 210.0, 60.0));
    assert_eq!((boxes[3].2, boxes[3].3), (7.0, 7.0), "{boxes:?}");
    let inks: Vec<_> = nodes
        .iter()
        .filter_map(|primitive| match primitive {
            Primitive::Text { color, shaped, .. } => Some((*color, shaped.height)),
            _ => None,
        })
        .collect();
    let [(color, height)] = inks.as_slice() else {
        panic!("{nodes:?}");
    };
    assert_eq!(*color, fluxa_scene::Rgba([255, 0, 255, 255]));
    assert!(*height > 25.0, "{height}");
}

#[test]
fn a_blur_and_a_drop_shadow_wrap_the_whole_subtree() {
    use fluxa_scene::Filter;
    let css = "
.card { width: 100px; height: 100px; background: #ffffff; filter: blur(4px) drop-shadow(0 6px 8px #000000); }
.dot { width: 10px; height: 10px; background: #ff0000; filter: blur(1px); }
";
    let mut stage = Stage::new(css);
    let tree = json!([{"type": "column", "class": "card", "children": [{"type": "column", "class": "dot"}]}]);
    for step in 0..3 {
        stage.frame(1.0 + f64::from(step), tree.clone());
    }
    let mut paths: Vec<Vec<Filter>> = stage
        .shown
        .values()
        .flatten()
        .filter_map(|(_, node)| node.primitive.layers())
        .map(|effects| effects.iter().map(|effect| effect.filter).collect())
        .collect();
    paths.sort_by_key(Vec::len);
    let card = [
        Filter::Shadow {
            offset: [0.0, 6.0],
            blur: 8.0,
            color: fluxa_scene::Rgba([0, 0, 0, 255]),
        },
        Filter::Blur(4.0),
    ];
    assert_eq!(paths, [card.to_vec(), [card.as_slice(), &[Filter::Blur(1.0)]].concat()]);
}
