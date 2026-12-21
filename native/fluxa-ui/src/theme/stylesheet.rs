mod length;
use length::*;
mod paint;
use paint::*;
mod apply;
use apply::*;
mod blend;
use blend::*;
mod cascade;
#[cfg(test)]
use cascade::*;
pub(crate) use cascade::{base_read, base_with, color, resolve, resolve_with};

use crate::*;
use serde_json::Value;
use std::sync::{Arc, Mutex, RwLock};

mod css;
mod defaults;
pub(crate) mod math;
mod parse;
mod scoped;
pub(crate) mod vars;

const DEFAULT_SHEET: &str = include_str!("../../../../shared/skins/default/style.css");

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
    pub max_width: Option<f32>,
    pub font_size: Option<f32>,
    pub direction: Option<Direction>,
    pub align: Option<Alignment>,
    pub text_declared: bool,
    pub gradient: Option<Gradient>,
    pub shadow: Option<Glow>,
    pub margin: f32,
    pub backdrop: f32,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub width_vw: Option<f32>,
    pub width_pct: Option<f32>,
    pub height_pct: Option<f32>,
    pub width_calc: u32,
    pub height_calc: u32,
    pub column_width: Option<f32>,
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
    pub clip: Option<Clip>,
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
    pub stops: [(f32, Color32); MAX_GRADIENT_STOPS],
    pub len: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Glow {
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
    pub(crate) fn perceptual_gradient(&self) -> bool {
        let _own = scoped::Own::enter(self.vars);
        scoped::lookup("gradient-curve").as_deref() == Some("perceptual")
    }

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
            max_width: None,
            font_size: None,
            direction: None,
            align: None,
            text_declared: false,
            gradient: None,
            shadow: None,
            margin: 0.0,
            backdrop: 0.0,
            width: None,
            height: None,
            width_vw: None,
            width_pct: None,
            height_pct: None,
            width_calc: 0,
            height_calc: 0,
            column_width: None,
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
            clip: None,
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

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct State {
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
    pub selected: bool,
    pub enabled: bool,
    pub passive: bool,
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
    max_width: Option<Length>,
    font_size: Option<Length>,
    direction: Option<Direction>,
    align: Option<Alignment>,
    gradient: Option<GradientSpec>,
    shadow: Option<GlowSpec>,
    margin: Option<Length>,
    backdrop: Option<f32>,
    width: Option<Length>,
    height: Option<Length>,
    width_vw: Option<f32>,
    width_pct: Option<f32>,
    height_pct: Option<f32>,
    width_calc: u32,
    height_calc: u32,
    column_width: Option<Length>,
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
    vars: u32,
    auto_states: Option<bool>,
    rotate: Option<f32>,
    clip: Option<Clip>,
}

#[derive(Clone, Debug, PartialEq)]
struct GradientSpec {
    angle: f32,
    stops: Vec<(Option<f32>, Paint)>,
}

#[derive(Clone, Debug, PartialEq)]
struct GlowSpec {
    x: f32,
    y: f32,
    blur: f32,
    spread: f32,
    color: Paint,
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

#[derive(Clone, Debug, PartialEq)]
enum Query {
    Platform(String),
    Form(String),
    Input(String),
    Theme(String),
    Window(String),
    MinWidth(f32),
    MaxWidth(f32),
    MinHeight(f32),
    MaxHeight(f32),
}

impl Query {
    fn matches(&self) -> bool {
        let metrics = crate::geometry::metrics::view();
        match self {
            Query::Platform(name) => metrics.platform == name,
            Query::Form(name) => metrics.form == name,
            Query::Input(name) => crate::geometry::metrics::input() == name,
            Query::Theme(id) => fluxa_theme::theme::selected_theme_id() == *id,
            Query::Window(name) => metrics.window_class == name,
            Query::MinWidth(width) => metrics.width >= *width,
            Query::MaxWidth(width) => metrics.width <= *width,
            Query::MinHeight(height) => metrics.height >= *height,
            Query::MaxHeight(height) => metrics.height <= *height,
        }
    }
}

struct Selector {
    ancestors: Vec<String>,
    name: String,
    modifiers: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Variant {
    ancestors: Vec<String>,
    modifiers: Vec<String>,
    /// Set for a descendant rule written inside an `@media` block.
    query: Option<Query>,
    layer: Layer,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Easing {
    Linear,
    Out,
}

#[derive(Clone, Debug, PartialEq)]
struct Animation {
    name: String,
    duration: f32,
    easing: Easing,
    infinite: bool,
    alternate: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Rule {
    layer: Layer,
    extends: Option<String>,
    transition: Option<String>,
    easing: Option<String>,
    animation: Option<Animation>,
    media: Vec<(Query, Layer)>,
    variants: Vec<Variant>,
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

pub fn reload_styles(text: &str) -> Result<(), String> {
    vars::load(text)?;
    let (parsed, motion, curve) = Sheet::parse_with_motion(text)?;
    crate::theme::motion::set_styled(motion);
    if let Some(points) = curve {
        crate::theme::motion::set_curve(points);
    }
    if let Ok(mut slot) = SHEET.write() {
        *slot = Some(Arc::new(parsed));
        GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

impl Sheet {
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        Self::parse_inner(text, false).map(|(sheet, ..)| sheet)
    }

    pub(crate) fn parse_with_motion(
        text: &str,
    ) -> Result<(Self, [Option<f32>; 3], Option<[f32; 4]>), String> {
        Self::parse_inner(text, true)
    }

    fn parse_inner(
        text: &str,
        lenient: bool,
    ) -> Result<(Self, [Option<f32>; 3], Option<[f32; 4]>), String> {
        let mut root: Value = if text.trim_start().starts_with('{') {
            serde_json::from_str(text).map_err(|error| error.to_string())?
        } else {
            css::to_value(text)?
        };
        let motion = root.as_object_mut().and_then(|map| map.remove("@motion"));
        let sheet = parse::sheet_from_value(&root, lenient)?;
        let seconds = |name: &str| {
            let text = motion.as_ref()?.get(name)?.as_str()?.trim();
            match text.strip_suffix("ms") {
                Some(ms) => ms.trim().parse::<f32>().ok().map(|ms| ms / 1000.0),
                None => text.trim_end_matches('s').trim().parse::<f32>().ok(),
            }
        };
        let curve = motion
            .as_ref()
            .and_then(|map| map.get("curve")?.as_str())
            .and_then(|text| {
                let points: Vec<f32> = text
                    .split(|c: char| c.is_whitespace() || c == ',')
                    .filter(|part| !part.is_empty())
                    .filter_map(|part| part.parse().ok())
                    .collect();
                <[f32; 4]>::try_from(points).ok()
            });
        Ok((
            sheet,
            [seconds("fast"), seconds("normal"), seconds("slow")],
            curve,
        ))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Frame {
    pub name: std::sync::Arc<str>,
    pub states: u8,
    pub text: Option<Color32>,
    pub font_size: Option<f32>,
    pub weight: Option<f32>,
    pub vars: u32,
}

impl Frame {
    pub(crate) fn plain(name: std::sync::Arc<str>, states: u8) -> Self {
        Self {
            name,
            states,
            text: None,
            font_size: None,
            weight: None,
            vars: 0,
        }
    }

    pub(crate) fn inheriting(mut self, style: &Style) -> Self {
        self.text = style.text_declared.then_some(style.text);
        self.font_size = style.font_size;
        self.weight = style.weight;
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
            frame.vars,
            frame.states,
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
    });
}

fn in_scope(name: &str) -> bool {
    SCOPES.with(|stack| {
        stack
            .borrow()
            .iter()
            .any(|scope| *scope.frame.name == *name)
    })
}

fn in_scope_with(name: &str, flag: u8) -> bool {
    SCOPES.with(|stack| {
        stack
            .borrow()
            .iter()
            .any(|scope| *scope.frame.name == *name && scope.frame.states & flag != 0)
    })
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

fn ancestors_match(variant: &Variant, stateful: bool) -> bool {
    let has_state = variant.ancestors.iter().any(|name| name.contains(':'));
    if has_state != stateful {
        return false;
    }
    variant
        .ancestors
        .iter()
        .all(|ancestor| match ancestor.split_once(':') {
            Some((name, _)) => in_scope(name),
            None => in_scope(ancestor),
        })
}

fn ancestors_active(variant: &Variant) -> bool {
    variant
        .ancestors
        .iter()
        .all(|ancestor| match ancestor.split_once(':') {
            Some((name, state)) => in_scope_with(name, ancestor_flag(state)),
            None => in_scope(ancestor),
        })
}

fn seconds(name: Option<&str>) -> f32 {
    match name {
        Some("fast") => crate::theme::motion::fast(),
        Some("normal") => crate::theme::motion::normal(),
        Some("slow") => crate::theme::motion::slow(),
        Some(other) => match other.strip_suffix("ms") {
            Some(ms) => ms.parse::<f32>().unwrap_or(0.0) / 1000.0,
            None => other.trim_end_matches('s').parse().unwrap_or(0.0),
        },
        None => crate::theme::motion::fast(),
    }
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
    ("sources-list", "grow"),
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

pub(crate) fn has_rule(rule: &str) -> bool {
    sheet().rules.contains_key(canonical(rule))
}

pub fn reload_styles_with(extra: &str) -> Result<(), String> {
    if extra.trim() == DEFAULT_SHEET.trim() {
        return reload_styles(DEFAULT_SHEET);
    }
    reload_styles(&format!("{DEFAULT_SHEET}\n{extra}"))
}

pub(crate) fn base(rule: &str) -> Style {
    base_with(rule, &[])
}

pub(crate) fn uses_order() -> bool {
    static CACHE: Mutex<(u64, bool)> = Mutex::new((0, false));
    let generation = generation();
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if cache.0 != generation {
        let sheet = sheet();
        let declared = |layer: &Layer| layer.base.order.is_some();
        let used = sheet.rules.values().any(|rule| {
            declared(&rule.layer) || rule.media.iter().any(|(_, layer)| declared(layer))
        });
        *cache = (generation, used);
    }
    cache.1
}

pub(crate) fn uses_position() -> bool {
    static CACHE: Mutex<(u64, bool)> = Mutex::new((0, false));
    let generation = generation();
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if cache.0 != generation {
        let positional = |name: &String| name.contains("-child");
        let used = sheet().rules.values().any(|rule| {
            rule.variants.iter().any(|variant| {
                variant.modifiers.iter().any(positional) || variant.ancestors.iter().any(positional)
            })
        });
        *cache = (generation, used);
    }
    cache.1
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
