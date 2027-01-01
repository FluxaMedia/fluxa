mod length;
use length::*;
mod paint;
use paint::*;
mod apply;
use apply::*;
mod blend;
mod cascade;
mod color;
#[cfg(test)]
use cascade::*;
pub(crate) use cascade::{applied, base_with, color, leave, resolve, resolve_with};
pub(crate) use blend::mix;

use crate::*;
use serde_json::Value;
use std::sync::{Arc, RwLock};

mod css;
pub(crate) mod math;
mod names;
mod parse;
mod scoped;
pub(crate) mod vars;
pub use names::{ThemePart, ThemeToken, TokenKind, read_theme, theme_code};

pub const DEFAULT_SHEET: &str = concat!(
    include_str!("../../../../shared/skins/default/styles/metrics.css"),
    "\n",
    include_str!("../../../../shared/skins/default/styles/tokens.css"),
    "\n",
    include_str!("../../../../shared/skins/default/styles/base.css"),
    "\n",
    include_str!("../../../../shared/skins/default/styles/components.css"),
    "\n",
    include_str!("../../../../shared/skins/default/styles/screens.css"),
    "\n",
    include_str!("../../../../shared/skins/default/styles/player.css"),
    "\n",
    include_str!("../../../../shared/skins/default/styles/desktop.css"),
    "\n",
    include_str!("../../../../shared/skins/default/styles/phone.css"),
    "\n",
    include_str!("../../../../shared/skins/default/styles/tv.css"),
    "\n",
);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Style {
    pub fill: Color32,
    pub text: Color32,
    pub border: Color32,
    pub scale: f32,
    pub radius: Corner,
    pub stroke: f32,
    pub selected: f32,
    pub padding: f32,
    pub gap: f32,
    pub opacity: f32,
    pub min_width: Option<f32>,
    pub max_width: Option<f32>,
    pub min_height: Option<f32>,
    pub max_height: Option<f32>,
    pub absolute: Option<bool>,
    pub offsets: [Option<f32>; 4],
    pub z: Option<i32>,
    pub more_shadows: [Option<Glow>; 2],
    pub content: Option<&'static str>,
    pub container: Option<bool>,
    pub container_name: Option<&'static str>,
    pub grid: crate::skin::grid::GridRules,
    pub layers: [Option<fluxa_scene::Filter>; LAYERS],
    pub picture: Option<&'static str>,
    pub picture_size: Option<&'static str>,
    pub picture_at: Option<&'static str>,
    pub picture_repeat: Option<&'static str>,
    pub dash: Option<f32>,
    pub corners: [Option<f32>; 4],
    pub side_widths: [Option<f32>; 4],
    pub side_colors: [Option<Color32>; 4],
    pub letter: Lettering,
    pub ellipsis: Option<bool>,
    pub fit: Option<Fit>,
    pub lines: Option<u32>,
    pub align_self: Option<Alignment>,
    pub shrink: Option<f32>,
    pub wrap: Option<bool>,
    pub row_gap: Option<f32>,
    pub column_gap: Option<f32>,
    pub bound_calc: [u32; 4],
    pub font_size: Option<f32>,
    pub direction: Option<Direction>,
    pub align: Option<Alignment>,
    pub text_declared: bool,
    pub gradient: Option<Gradient>,
    pub shadow: Option<Glow>,
    pub margin: [f32; 4],
    pub backdrop: f32,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub width_vw: Option<f32>,
    pub width_pct: Option<f32>,
    pub height_pct: Option<f32>,
    pub width_calc: u32,
    pub height_calc: u32,
    pub column_width: Option<f32>,
    pub basis: Option<f32>,
    pub columns: Option<u32>,
    pub height_vh: Option<f32>,
    pub overlap_vh: f32,
    pub aspect: Option<f32>,
    pub weight: Option<f32>,
    pub stretch: f32,
    pub squash: f32,
    pub magnify: f32,
    pub reach: f32,
    pub justify: Option<Justify>,
    pub text_center: bool,
    pub place: Option<Place>,
    pub grow: Option<f32>,
    pub hidden: bool,
    pub looping: bool,
    pub bleed: u8,
    pub ringless: bool,
    pub inset: u8,
    pub fill_space: bool,
    pub order: i32,
    pub padding_box: Option<[f32; 4]>,
    pub gap_set: Option<f32>,
    pub vars: u32,
    pub rotate: f32,
    pub translate: [f32; 4],
    pub transition: f32,
    pub easing: crate::theme::motion::Ease,
    pub arrival: f32,
    pub reflow: f32,
    pub exit: u32,
    pub clip: Option<Clip>,
    pub clips_children: bool,
}

pub(crate) const MAX_CLIP_POINTS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Clip {
    pub points: [(f32, f32); MAX_CLIP_POINTS],
    pub len: usize,
}

pub(crate) const MAX_GRADIENT_STOPS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Gradient {
    pub angle: f32,
    pub sweep: Option<Round>,
    pub stops: [(f32, Color32); MAX_GRADIENT_STOPS],
    pub len: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Round {
    Ellipse,
    Circle,
    Conic,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Glow {
    pub inset: bool,
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Alignment {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub vertical: Option<Alignment>,
    pub horizontal: Option<Alignment>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Justify {
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

impl Style {
    pub(crate) fn blank() -> Self {
        Self {
            fill: Color32::TRANSPARENT,
            text: text_primary(),
            border: Color32::TRANSPARENT,
            scale: 1.0,
            radius: Corner::Px(0.0),
            stroke: 0.0,
            selected: 0.0,
            padding: 0.0,
            gap: 0.0,
            opacity: 1.0,
            min_width: None,
            max_width: None,
            min_height: None,
            max_height: None,
            absolute: None,
            offsets: [None; 4],
            z: None,
            more_shadows: [None; 2],
            content: None,
            container: None,
            container_name: None,
            grid: Default::default(),
            layers: [None; LAYERS],
            picture: None,
            picture_size: None,
            picture_at: None,
            picture_repeat: None,
            dash: None,
            corners: [None; 4],
            side_widths: [None; 4],
            side_colors: [None; 4],
            letter: Lettering::default(),
            ellipsis: None,
            fit: None,
            lines: None,
            align_self: None,
            shrink: None,
            wrap: None,
            row_gap: None,
            column_gap: None,
            bound_calc: [0; 4],
            font_size: None,
            direction: None,
            align: None,
            text_declared: false,
            gradient: None,
            shadow: None,
            margin: [0.0; 4],
            backdrop: 0.0,
            width: None,
            height: None,
            width_vw: None,
            width_pct: None,
            height_pct: None,
            width_calc: 0,
            height_calc: 0,
            column_width: None,
            basis: None,
            columns: None,
            height_vh: None,
            overlap_vh: 0.0,
            aspect: None,
            weight: None,
            stretch: 0.0,
            squash: 0.0,
            magnify: 0.0,
            reach: 1.0,
            justify: None,
            text_center: false,
            place: None,
            grow: None,
            hidden: false,
            looping: false,
            bleed: 0,
            ringless: false,
            inset: 0,
            fill_space: false,
            order: 0,
            padding_box: None,
            gap_set: None,
            vars: 0,
            rotate: 0.0,
            translate: [0.0; 4],
            transition: 0.0,
            easing: crate::theme::motion::Ease::Token,
            arrival: 0.0,
            reflow: 0.0,
            exit: 0,
            clip: None,
            clips_children: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Corner {
    Pill,
    Card,
    Dialog,
    Px(f32),
}

impl Corner {
    pub(crate) fn of(self, height: f32) -> f32 {
        match self {
            Corner::Pill => height * crate::vars::px("pill-ratio"),
            Corner::Card => crate::vars::px("card-radius"),
            Corner::Dialog => crate::vars::px("dialog-radius"),
            Corner::Px(px) => px,
        }
    }
}

impl Style {
    pub(crate) fn radii(&self, height: f32) -> [f32; 4] {
        let all = self.radius.of(height);
        self.corners.map(|corner| corner.unwrap_or(all))
    }

    pub(crate) fn sides(&self) -> Option<[(f32, Color32); 4]> {
        let uneven = self.side_widths != [None; 4]
            || self.side_colors != [None; 4]
            || self.dash.is_some();
        uneven.then(|| {
            std::array::from_fn(|side| {
                (
                    self.side_widths[side].unwrap_or(self.stroke),
                    self.side_colors[side].unwrap_or(self.border),
                )
            })
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct State {
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
    pub selected: bool,
    pub enabled: bool,
    pub passive: bool,
}

impl State {
    fn is(self, name: &str) -> bool {
        match name {
            "hover" => self.hovered,
            "pressed" => self.pressed,
            "focused" => self.focused,
            "selected" => self.selected,
            "disabled" => !self.enabled,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Paint {
    Rgba(Color32),
    Ink(u8),
    Named(String, f32),
    Var(String),
    Mix(Box<Paint>, f32, Box<Paint>),
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Patch {
    fill: Option<Paint>,
    text: Option<Paint>,
    border: Option<Paint>,
    scale: Option<f32>,
    radius: Option<Corner>,
    stroke: Option<f32>,
    padding: Option<Length>,
    gap: Option<Length>,
    opacity: Option<f32>,
    min_width: Option<Length>,
    max_width: Option<Length>,
    min_height: Option<Length>,
    max_height: Option<Length>,
    absolute: Option<bool>,
    offsets: [Option<Length>; 4],
    z: Option<i32>,
    more_shadows: [Option<GlowSpec>; 2],
    content: Option<&'static str>,
    container: Option<bool>,
    container_name: Option<&'static str>,
    grid: crate::skin::grid::GridRules,
    layers: Option<[Option<LayerSpec>; LAYERS]>,
    picture: Option<&'static str>,
    picture_size: Option<&'static str>,
    picture_at: Option<&'static str>,
    picture_repeat: Option<&'static str>,
    dash: Option<f32>,
    corners: [Option<Length>; 4],
    side_widths: [Option<Length>; 4],
    side_colors: [Option<Paint>; 4],
    letter: Lettering,
    tracking: Option<Length>,
    ellipsis: Option<bool>,
    fit: Option<Fit>,
    lines: Option<u32>,
    align_self: Option<Alignment>,
    shrink: Option<f32>,
    wrap: Option<bool>,
    row_gap: Option<Length>,
    column_gap: Option<Length>,
    bound_calc: [u32; 4],
    font_size: Option<Length>,
    direction: Option<Direction>,
    align: Option<Alignment>,
    gradient: Option<GradientSpec>,
    shadow: Option<GlowSpec>,
    margin_sides: [Option<Length>; 4],
    backdrop: Option<f32>,
    width: Option<Length>,
    height: Option<Length>,
    width_vw: Option<f32>,
    width_pct: Option<f32>,
    height_pct: Option<f32>,
    width_calc: u32,
    height_calc: u32,
    column_width: Option<Length>,
    basis: Option<Length>,
    columns: Option<u32>,
    height_vh: Option<f32>,
    overlap_vh: Option<f32>,
    aspect: Option<f32>,
    weight: Option<f32>,
    stretch: Option<f32>,
    squash: Option<f32>,
    magnify: Option<f32>,
    reach: Option<f32>,
    justify: Option<Justify>,
    text_center: Option<bool>,
    place: Option<Place>,
    grow: Option<f32>,
    hidden: Option<bool>,
    bleed: Option<u8>,
    ringless: Option<bool>,
    inset: Option<u8>,
    fill_space: Option<bool>,
    order: Option<i32>,
    padding_box: Option<[Length; 4]>,
    padding_sides: [Option<Length>; 4],
    vars: u32,
    deferred: Vec<(String, String)>,
    auto_states: Option<bool>,
    rotate: Option<f32>,
    translate: Option<[f32; 4]>,
    clip: Option<Clip>,
    clips_children: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
struct GradientSpec {
    angle: f32,
    sweep: Option<Round>,
    stops: Vec<(Option<f32>, Paint)>,
}

#[derive(Clone, Debug, PartialEq)]
struct GlowSpec {
    inset: bool,
    x: f32,
    y: f32,
    blur: f32,
    spread: f32,
    color: Paint,
}

pub(crate) const LAYERS: usize = 3;

#[derive(Clone, Debug, PartialEq)]
struct LayerSpec {
    offset: [f32; 2],
    blur: f32,
    shadow: Option<Paint>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Layer {
    base: Patch,
    hover: Patch,
    pressed: Patch,
    focused: Patch,
    selected: Patch,
    disabled: Patch,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum LineHeight {
    Times(f32),
    Px(f32),
}

impl LineHeight {
    pub(crate) fn factor(self, size: f32) -> f32 {
        match self {
            Self::Times(factor) => factor,
            Self::Px(px) => px / size.max(1.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Casing {
    Keep,
    Upper,
    Lower,
    Title,
}

impl Casing {
    pub(crate) fn apply(self, text: String) -> String {
        match self {
            Self::Keep => text,
            Self::Upper => text.to_uppercase(),
            Self::Lower => text.to_lowercase(),
            Self::Title => {
                let mut start = true;
                text.chars()
                    .flat_map(|ch| {
                        let first = std::mem::replace(&mut start, ch.is_whitespace());
                        let upper = first.then(|| ch.to_uppercase());
                        let same = (!first).then_some(ch);
                        upper.into_iter().flatten().chain(same)
                    })
                    .collect()
            }
        }
    }
}

pub(crate) fn interned(text: &str) -> &'static str {
    static KNOWN: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(found) = known.iter().find(|known| **known == text) {
        return found;
    }
    let leaked: &'static str = Box::leak(text.into());
    known.push(leaked);
    leaked
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Fit {
    Cover,
    Contain,
    Fill,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Lettering {
    pub line_height: Option<LineHeight>,
    pub casing: Option<Casing>,
    pub tracking: Option<f32>,
    pub family: Option<&'static str>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub nowrap: Option<bool>,
    pub invisible: Option<bool>,
    pub italic: Option<bool>,
    pub tone: Option<fluxa_scene::Tone>,
}

impl Lettering {
    pub(crate) fn or(self, parent: Self) -> Self {
        Self {
            line_height: self.line_height.or(parent.line_height),
            casing: self.casing.or(parent.casing),
            tracking: self.tracking.or(parent.tracking),
            family: self.family.or(parent.family),
            underline: self.underline.or(parent.underline),
            strike: self.strike.or(parent.strike),
            nowrap: self.nowrap.or(parent.nowrap),
            invisible: self.invisible.or(parent.invisible),
            italic: self.italic.or(parent.italic),
            tone: self.tone.or(parent.tone),
        }
    }
}

impl std::hash::Hash for Lettering {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.line_height
            .map(|line| match line {
                LineHeight::Times(factor) => (0u8, factor.to_bits()),
                LineHeight::Px(px) => (1u8, px.to_bits()),
            })
            .hash(state);
        self.casing.map(|casing| casing as u8).hash(state);
        self.tracking.map(f32::to_bits).hash(state);
        self.family.hash(state);
        (self.underline, self.strike, self.nowrap, self.invisible, self.italic).hash(state);
        self.tone.map(|tone| tone.bits()).hash(state);
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Query {
    Platform(String),
    Form(String),
    Os(String),
    Input(String),
    Theme(String),
    Pref(String),
    Orientation(String),
    ReducedMotion(bool),
    Scheme(bool),
    Window(String),
    MinWidth(f32),
    MaxWidth(f32),
    MinHeight(f32),
    MaxHeight(f32),
    All(Vec<Query>),
}

impl Query {
    fn matches(&self) -> bool {
        let metrics = crate::geometry::metrics::view();
        match self {
            Query::Platform(name) => metrics.platform == name,
            Query::Form(name) => metrics.form == name,
            Query::Os(name) => metrics.os == name,
            Query::Input(name) => crate::geometry::metrics::input() == name,
            Query::Theme(id) => fluxa_theme::theme::selected_theme_id() == *id,
            Query::Pref(flag) => fluxa_theme::theme::style_flag(flag),
            Query::Orientation(name) => (metrics.height >= metrics.width) == (name == "portrait"),
            Query::ReducedMotion(wanted) => crate::theme::motion::reduced() == *wanted,
            Query::Scheme(dark) => {
                let [r, g, b, _] = crate::geometry::metrics::theme().background.to_array();
                let light = 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b);
                (light < 128_000) == *dark
            }
            Query::Window(name) => metrics.window_class == name,
            Query::MinWidth(width) => metrics.width >= *width,
            Query::MaxWidth(width) => metrics.width <= *width,
            Query::MinHeight(height) => metrics.height >= *height,
            Query::MaxHeight(height) => metrics.height <= *height,
            Query::All(queries) => queries.iter().all(Query::matches),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum StyleOrigin {
    #[default]
    App,
    Skin,
    User,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StyleProblem {
    pub origin: StyleOrigin,
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for StyleProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sheet = match self.origin {
            StyleOrigin::App => "app style",
            StyleOrigin::Skin => "skin style",
            StyleOrigin::User => "custom CSS",
        };
        write!(f, "{sheet}, line {}: {}", self.line, self.message)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    important: bool,
    origin: StyleOrigin,
    weight: u32,
    order: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Source {
    line: usize,
    state: Option<&'static str>,
    selector: String,
    declared: Arc<[(String, String)]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppliedRule {
    pub origin: StyleOrigin,
    pub line: usize,
    pub selector: String,
    pub declared: Arc<[(String, String)]>,
}

#[derive(Clone, Debug, PartialEq)]
struct Block {
    ancestors: Vec<css::Ancestor>,
    modifiers: Vec<String>,
    query: Option<Query>,
    rank: Rank,
    source: Source,
    layer: Layer,
    transition: Option<String>,
    easing: Option<crate::theme::motion::Ease>,
    animation: Option<Animation>,
    exit: Option<Animation>,
    arrival: Option<String>,
    reflow: Option<String>,
}

impl Block {
    fn unconditional(&self) -> bool {
        self.ancestors.is_empty() && self.modifiers.is_empty() && self.query.is_none()
    }

    fn stateful(&self) -> bool {
        self.ancestors
            .iter()
            .any(|ancestor| ancestor.state.is_some())
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Animation {
    name: String,
    duration: f32,
    pace: Option<String>,
    delay: f32,
    easing: crate::theme::motion::Ease,
    infinite: bool,
    alternate: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Rule {
    extends: Option<String>,
    blocks: Vec<Block>,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Sheet {
    rules: std::collections::HashMap<String, Rule, crate::util::fast::Build>,
    keyframes: std::collections::HashMap<String, Vec<(f32, Patch)>, crate::util::fast::Build>,
}

static SHEET: RwLock<Option<Arc<Sheet>>> = RwLock::new(None);
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(crate) fn generation() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn sheet() -> Arc<Sheet> {
    if let Some(sheet) = SHEET.read().ok().and_then(|slot| slot.clone()) {
        return sheet;
    }
    let parsed = Arc::new(Sheet::parse(DEFAULT_SHEET).expect("bundled fluxa.css"));
    if let Ok(mut slot) = SHEET.write() {
        *slot = Some(parsed.clone());
    }
    parsed
}

fn install(sources: &[(StyleOrigin, &str)]) -> Vec<StyleProblem> {
    let texts = |own: bool| {
        sources
            .iter()
            .filter(|(origin, _)| (*origin == StyleOrigin::User) == own)
            .map(|(_, text)| *text)
            .collect::<Vec<_>>()
    };
    vars::load(&texts(false), &texts(true).join("\n"));
    let (parsed, motion, problems) = Sheet::read(sources);
    let (paces, curve) = pacing(&motion);
    crate::theme::motion::set_styled(paces);
    if let Some(points) = curve {
        crate::theme::motion::set_curve(points);
    }
    if let Ok(mut slot) = SHEET.write() {
        *slot = Some(Arc::new(parsed));
        GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    problems
}

pub(crate) fn invalidate() {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

pub fn reload_styles(text: &str) -> Vec<StyleProblem> {
    install(&[(StyleOrigin::App, text)])
}

type Motion = serde_json::Map<String, Value>;

fn pacing(motion: &Motion) -> ([Option<f32>; 3], Option<[f32; 4]>) {
    let seconds = |name: &str| {
        let text = motion.get(name)?.as_str()?.trim();
        match text.strip_suffix("ms") {
            Some(ms) => ms.trim().parse::<f32>().ok().map(|ms| ms / 1000.0),
            None => text.trim_end_matches('s').trim().parse::<f32>().ok(),
        }
    };
    let curve = motion
        .get("curve")
        .and_then(Value::as_str)
        .and_then(|text| {
            let points: Vec<f32> = text
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|part| !part.is_empty())
                .filter_map(|part| part.parse().ok())
                .collect();
            <[f32; 4]>::try_from(points).ok()
        });
    ([seconds("fast"), seconds("normal"), seconds("slow")], curve)
}

impl Sheet {
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let (sheet, _, problems) = Self::read(&[(StyleOrigin::App, text)]);
        match problems.into_iter().next() {
            Some(problem) => Err(problem.message),
            None => Ok(sheet),
        }
    }

    #[cfg(test)]
    pub(crate) fn parse_with_motion(
        text: &str,
    ) -> Result<(Self, [Option<f32>; 3], Option<[f32; 4]>), String> {
        let (sheet, motion, _) = Self::read(&[(StyleOrigin::App, text)]);
        let (paces, curve) = pacing(&motion);
        Ok((sheet, paces, curve))
    }

    fn read(sources: &[(StyleOrigin, &str)]) -> (Self, Motion, Vec<StyleProblem>) {
        let sources: Vec<(StyleOrigin, String)> = sources
            .iter()
            .map(|(origin, text)| (*origin, names::modernize(text)))
            .collect();
        let mut sheet = Sheet::default();
        let mut motion = Motion::new();
        let mut found = Vec::new();
        let sheets: Vec<&str> = sources
            .iter()
            .map(|(_, text)| text.as_str())
            .filter(|text| !is_json(text))
            .collect();
        let variables = css::Variables::collect(&sheets);
        let mut order = 0;
        for (origin, text) in &sources {
            let breaks: Vec<usize> = text.match_indices('\n').map(|(at, _)| at).collect();
            let line_of = |at: usize| breaks.partition_point(|line| *line < at) + 1;
            let mut report = |at: usize, message: String| {
                found.push(StyleProblem {
                    origin: *origin,
                    line: line_of(at),
                    message,
                });
            };
            if is_json(text) {
                let mut problems = Vec::new();
                match serde_json::from_str::<Value>(text) {
                    Ok(mut root) => {
                        if let Some(Value::Object(paces)) =
                            root.as_object_mut().and_then(|root| root.remove("@motion"))
                        {
                            motion.extend(paces);
                        }
                        sheet.add_json(&root, &mut problems);
                    }
                    Err(error) => problems.push(error.to_string()),
                }
                problems.into_iter().for_each(|problem| report(0, problem));
                continue;
            }
            let parsed = css::parse(text, &variables, *origin != StyleOrigin::App);
            motion.extend(parsed.motion);
            for (at, problem) in parsed.problems {
                report(at, problem);
            }
            for (name, frames, at) in parsed.keyframes {
                match parse::keyframes(&name, &frames) {
                    Ok(frames) => {
                        sheet.keyframes.insert(name, frames);
                    }
                    Err(error) => report(at, error),
                }
            }
            for entry in parsed.entries {
                order += 1;
                let rank = Rank {
                    important: entry.important,
                    origin: *origin,
                    weight: 0,
                    order,
                };
                let query = entry.query.as_deref().map(Query::parse).transpose();
                let source = Source {
                    line: line_of(entry.at),
                    selector: entry.text,
                    state: entry.state,
                    declared: entry.declared,
                };
                let added = query
                    .and_then(|query| sheet.add(entry.selector, query, rank, &entry.value, source));
                if let Err(error) = added {
                    report(entry.at, error);
                }
            }
        }
        found.sort_by_key(|problem| (problem.origin, problem.line));
        (sheet, motion, found)
    }
}

fn is_json(text: &str) -> bool {
    text.trim_start().starts_with('{')
}

#[derive(Clone, Debug)]
pub(crate) struct Frame {
    pub name: std::sync::Arc<str>,
    pub states: u8,
    pub text: Option<Color32>,
    pub font_size: Option<f32>,
    pub weight: Option<f32>,
    pub letter: Lettering,
    pub vars: u32,
    pub head: bool,
}

impl Frame {
    pub(crate) fn plain(name: std::sync::Arc<str>, states: u8) -> Self {
        Self {
            name,
            states,
            head: true,
            text: None,
            font_size: None,
            weight: None,
            letter: Lettering::default(),
            vars: 0,
        }
    }

    pub(crate) fn beside(self) -> Self {
        Self {
            head: false,
            ..self
        }
    }

    pub(crate) fn inheriting(mut self, style: &Style) -> Self {
        self.text = style.text_declared.then_some(style.text);
        self.font_size = style.font_size;
        self.weight = style.weight;
        self.letter = style.letter;
        self.vars = style.vars;
        self
    }
}

struct Scope {
    frame: Frame,
    signature: u64,
}

impl Scope {
    fn new(parent: u64, frame: Frame) -> Self {
        let signature = crate::util::fast::hash((
            parent,
            &frame.name,
            frame.text.map(|color| color.to_array()),
            frame.font_size.map(f32::to_bits),
            frame.weight.map(f32::to_bits),
            frame.letter,
            frame.vars,
            frame.states,
            frame.head,
        ));
        Self { frame, signature }
    }
}

pub(crate) fn chain_signature(parent: u64, frame: &Frame) -> u64 {
    Scope::new(parent, frame.clone()).signature
}

fn scope_signature() -> u64 {
    SCOPES.with(|stack| stack.borrow().last().map_or(0, |scope| scope.signature))
}

pub(crate) const HOVERED: u8 = 1;
pub(crate) const FOCUSED: u8 = 2;
pub(crate) const PRESSED: u8 = 4;
pub(crate) const SELECTED: u8 = 8;

thread_local! {
    static SCOPES: std::cell::RefCell<Vec<Scope>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn inherit(style: &mut Style) {
    SCOPES.with(|stack| {
        let stack = stack.borrow();
        if !style.text_declared
            && let Some(text) = stack.iter().rev().find_map(|scope| scope.frame.text)
        {
            style.text = text;
            style.text_declared = true;
        }
        if style.font_size.is_none() {
            style.font_size = stack.iter().rev().find_map(|scope| scope.frame.font_size);
        }
        if style.weight.is_none() {
            style.weight = stack.iter().rev().find_map(|scope| scope.frame.weight);
        }
        for scope in stack.iter().rev() {
            style.letter = style.letter.or(scope.frame.letter);
        }
    });
}

pub(crate) fn within<R>(frames: &[Frame], body: impl FnOnce() -> R) -> R {
    SCOPES.with(|stack| {
        let mut stack = stack.borrow_mut();
        for frame in frames {
            let parent = stack.last().map_or(0, |scope| scope.signature);
            stack.push(Scope::new(parent, frame.clone()));
        }
    });
    let result = body();
    SCOPES.with(|stack| {
        let mut stack = stack.borrow_mut();
        let keep = stack.len().saturating_sub(frames.len());
        stack.truncate(keep);
    });
    result
}

fn ancestor_flag(state: &str) -> u8 {
    match state {
        "hover" => HOVERED,
        "focus" | "focused" => FOCUSED,
        "active" | "pressed" => PRESSED,
        "checked" | "selected" => SELECTED,
        _ => 0,
    }
}

fn within_reach(ancestors: &[css::Ancestor], live: bool) -> bool {
    fn climb(ancestors: &[css::Ancestor], stack: &[Scope], live: bool) -> bool {
        let Some((wanted, rest)) = ancestors.split_last() else {
            return true;
        };
        let mut above = stack;
        while !above.is_empty() {
            let start = above
                .iter()
                .rposition(|scope| scope.frame.head)
                .unwrap_or(0);
            let element = &above[start..];
            above = &above[..start];
            let fits = wanted
                .classes
                .iter()
                .all(|class| element.iter().any(|scope| *scope.frame.name == **class))
                && (!live
                    || wanted
                        .state
                        .is_none_or(|state| element[0].frame.states & ancestor_flag(state) != 0));
            if fits && climb(rest, above, live) {
                return true;
            }
            if wanted.child {
                return false;
            }
        }
        false
    }
    ancestors.is_empty() || SCOPES.with(|stack| climb(ancestors, &stack.borrow(), live))
}

fn ancestors_match(block: &Block, stateful: bool) -> bool {
    block.stateful() == stateful && within_reach(&block.ancestors, false)
}

fn ancestors_active(block: &Block) -> bool {
    within_reach(&block.ancestors, true)
}

fn motion_scale() -> f32 {
    vars::px("motion").clamp(0.0, 4.0)
}

fn seconds(name: Option<&str>) -> f32 {
    let written = match name {
        Some("fast") => crate::theme::motion::fast(),
        Some("normal") => crate::theme::motion::normal(),
        Some("slow") => crate::theme::motion::slow(),
        Some(other) => match other.strip_suffix("ms") {
            Some(ms) => ms.parse::<f32>().unwrap_or(0.0) / 1000.0,
            None => other.trim_end_matches('s').parse().unwrap_or(0.0),
        },
        None => crate::theme::motion::fast(),
    };
    written * motion_scale()
}

pub(crate) fn look(context: &crate::gfx::Context, rule: &str) -> Style {
    resolve(
        context,
        rule,
        Id::new(("fluxa-style-look", rule)),
        State {
            enabled: true,
            ..State::default()
        },
    )
}

/// Rule names older skins used for the canonical button names. They keep
/// parsing and matching, so a third-party sheet that styles `.action-primary`
/// or `button.primary` still restyles `btn-primary` nodes and widgets. The
/// same holds for one-off classes the default skin folded into a shared one
/// (`.slide` is `.grow`, `.about-name` is `.page-title`, ...).
const ALIASES: &[(&str, &str)] = &[
    ("button.primary", "btn-primary"),
    ("btn-label", "span"),
    ("setting-row", "li"),
    ("profile-row", "profile"),
    ("hub-row", "hub"),
    ("side-item", "a"),
    ("back-link", "back"),
    ("side-label", "span"),
    ("side-panel", "nav"),
    ("settings-page", "main"),
    ("profile-name", "h3"),
    ("setting-danger", "danger"),
    ("setting-danger-note", "danger"),
    ("btn-secondary", "btn-secondary"),
    ("button.selected", "btn-selected"),
    ("button.danger", "btn-danger"),
    ("action-primary", "btn-primary"),
    ("action-secondary", "btn-secondary"),
    ("menu-title", "hero-meta"),
    ("slide", "grow"),
    ("search-fill", "grow"),
    ("modal-scroll", "grow"),
    ("center", "fill-space"),
    ("empty-hint", "page-hint"),
    ("about-name", "page-title"),
    ("welcome-code", "welcome-title"),
    ("welcome-or", "group-heading"),
    ("welcome-label", "group-heading"),
    ("sources-season", "welcome-subtitle"),
    ("sources-synopsis", "welcome-subtitle"),
    ("thumb-strip", "page-snug"),
    ("card-strip", "shelf-row"),
    ("sources", "shelf-row"),
    ("folder-tabs", "day-grid"),
    ("player-black", "slider-chapter"),
    ("empty-icon", "side-heading"),
];

fn canonical(name: &str) -> &str {
    ALIASES
        .iter()
        .find(|(legacy, _)| *legacy == name)
        .map_or(name, |(_, canonical)| canonical)
}

pub(crate) fn reveals(rule: &str, modifiers: &[&str]) -> bool {
    thread_local! {
        static REVEALS: std::cell::RefCell<Memo<bool>> = Default::default();
    }
    memoized(&REVEALS, rule, modifiers, |sheet| {
        cascade::stateful(sheet, rule, modifiers)
            .iter()
            .any(|block| block.layer.base.opacity.is_some_and(|opacity| opacity > 0.0))
    })
}

pub(crate) fn places() -> std::collections::HashSet<String> {
    sheet()
        .rules
        .values()
        .flat_map(|rule| &rule.blocks)
        .flat_map(|block| &block.modifiers)
        .map(|wanted| wanted.trim_start_matches('!'))
        .filter(|wanted| {
            wanted.ends_with("-child")
                || wanted.starts_with("nth-child(")
                || wanted.starts_with(['+', '~', '[', '@'])
        })
        .map(str::to_owned)
        .collect()
}

pub(crate) fn content_of(rule: &str) -> Option<&'static str> {
    sheet()
        .rules
        .get(rule)?
        .blocks
        .iter()
        .find_map(|block| block.layer.base.content)
}

pub(crate) fn has_rule(rule: &str) -> bool {
    sheet().rules.contains_key(canonical(rule))
}

pub fn reload_styles_with(skin: &str, user: &str) -> Vec<StyleProblem> {
    install(&[
        (StyleOrigin::App, DEFAULT_SHEET),
        (StyleOrigin::Skin, skin),
        (StyleOrigin::User, user),
    ])
}

pub fn theme_tokens() -> &'static [ThemeToken] {
    &names::registry().tokens
}

pub fn theme_parts() -> &'static [ThemePart] {
    &names::registry().parts
}

pub(crate) fn part_at(name: &str, modifiers: &[&str], state: State) -> Option<&'static str> {
    names::registry().part_at(name, modifiers, state)
}

pub(crate) fn is_tag(name: &str) -> bool {
    names::registry().is_tag(name)
}

pub fn theme_value(token: &str) -> String {
    vars::raw(token).unwrap_or_default()
}

pub fn own_rules(css: &str) -> String {
    css::without(css, DEFAULT_SHEET)
}

pub(crate) fn base(rule: &str) -> Style {
    base_with(rule, &[])
}

pub(crate) fn hero_synopsis_size() -> f32 {
    base_with("hero-synopsis-size", &[])
        .font_size
        .unwrap_or(16.0)
        .max(14.0)
}

struct Memo<T> {
    generation: u64,
    metrics: Option<crate::geometry::metrics::MetricsKey>,
    entries: std::collections::HashMap<u64, Vec<Memoized<T>>, crate::util::fast::Build>,
}

struct Memoized<T> {
    rule: Box<str>,
    modifiers: Box<[Box<str>]>,
    scope: u64,
    value: T,
}

impl<T> Default for Memo<T> {
    fn default() -> Self {
        Self {
            generation: 0,
            metrics: None,
            entries: Default::default(),
        }
    }
}

fn memoized<T: Clone>(
    cell: &'static std::thread::LocalKey<std::cell::RefCell<Memo<T>>>,
    rule: &str,
    modifiers: &[&str],
    make: impl FnOnce(&Sheet) -> T,
) -> T {
    memoized_read(cell, rule, modifiers, make, T::clone)
}

fn memoized_read<T: Clone, R>(
    cell: &'static std::thread::LocalKey<std::cell::RefCell<Memo<T>>>,
    rule: &str,
    modifiers: &[&str],
    make: impl FnOnce(&Sheet) -> T,
    read: impl FnOnce(&T) -> R,
) -> R {
    let generation = generation();
    let metrics = crate::geometry::metrics::active_key();
    let scope = scope_signature();
    let key = crate::util::fast::hash((rule, modifiers, scope));
    let mut read = Some(read);
    let cached = cell.with(|memo| {
        let mut memo = memo.borrow_mut();
        if memo.generation != generation || memo.metrics != metrics {
            memo.entries.clear();
            memo.generation = generation;
            memo.metrics = metrics;
        }
        memo.entries.get(&key).and_then(|bucket| {
            bucket
                .iter()
                .find(|entry| {
                    entry.scope == scope
                        && *entry.rule == *rule
                        && entry.modifiers.len() == modifiers.len()
                        && entry
                            .modifiers
                            .iter()
                            .zip(modifiers)
                            .all(|(known, wanted)| **known == **wanted)
                })
                .and_then(|entry| read.take().map(|read| read(&entry.value)))
        })
    });
    if let Some(value) = cached {
        return value;
    }
    let value = make(&sheet());
    let result = (read.take().expect("read unused on a miss"))(&value);
    cell.with(|memo| {
        memo.borrow_mut()
            .entries
            .entry(key)
            .or_default()
            .push(Memoized {
                rule: rule.into(),
                modifiers: modifiers
                    .iter()
                    .map(|modifier| (*modifier).into())
                    .collect(),
                scope,
                value,
            });
    });
    result
}

#[cfg(test)]
mod tests;
