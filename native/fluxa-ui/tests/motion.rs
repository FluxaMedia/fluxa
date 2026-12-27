use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use fluxa_scene::{Fill, Node, Primitive};
use fluxa_ui::gfx::{Context, FrameInput, TextureId};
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
";

struct Blank;

impl HomeAssets for Blank {
    fn texture(&mut self, _: Option<&str>) -> Option<TextureId> {
        None
    }
}

struct Stage {
    skin: MountedSkin,
    context: Context,
    shaper: SharedShaper,
    shown: HashMap<u64, Vec<(u32, Node)>>,
    requested: Vec<serde_json::Value>,
    _turn: MutexGuard<'static, ()>,
}

static STYLES: Mutex<()> = Mutex::new(());

impl Stage {
    fn new(css: &str) -> Self {
        let turn = STYLES.lock().unwrap_or_else(|lock| lock.into_inner());
        fluxa_ui::set_reduce_motion(false);
        assert!(fluxa_ui::reload_styles(css).is_empty());
        Self {
            skin: MountedSkin::default(),
            context: Context::default(),
            shaper: SharedShaper::new(Mutex::new(fluxa_text::Shaper::new())),
            shown: HashMap::new(),
            requested: Vec::new(),
            _turn: turn,
        }
    }

    fn frame(&mut self, time: f64, children: serde_json::Value) {
        self.root(time, json!({"type": "stack", "children": children}));
    }

    fn root(&mut self, time: f64, root: serde_json::Value) {
        let node: fluxa_skin::Node = serde_json::from_value(root).expect("node");
        let tree = fluxa_skin::resolve(&node, &BTreeMap::new(), &json!({}), &mut Default::default())
            .expect("resolves");
        let viewport = Viewport::new(400, 300, UiFormFactor::Desktop);
        let mut next = HashMap::new();
        let Self { skin, context, shaper, shown, requested, .. } = self;
        let input = FrameInput { time, ..Default::default() };
        context.run(input, |context| {
            skin.arrange(&Arc::new(tree.clone()), viewport, shaper, 1.0, 1.0);
            let input = PaintInput { context, pointer: None, down: false, opacity: 1.0 };
            let frame = skin.paint(shaper, 1.0, None, None, &mut Blank, input, |id, parts| {
                let parts = parts.or_else(|| shown.remove(&id)).expect("known node");
                next.insert(id, parts);
            });
            *requested = frame.layout.load_more;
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
