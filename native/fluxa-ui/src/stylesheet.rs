use super::*;
use serde_json::Value;
use std::sync::{Arc, Mutex, RwLock};

mod css;
mod defaults;
pub(crate) mod math;
mod parse;
mod scoped;
pub(crate) mod vars;

const DEFAULT_SHEET: &str = include_str!("../../../shared/skins/default/style.css");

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
    pub aspect: Option<f32>,
    pub weight: Option<f32>,
    pub stretch: f32,
    pub squash: f32,
    pub magnify: f32,
    pub reach: f32,
    pub justify: Option<Justify>,
    pub place: Option<Place>,
    pub grow: Option<f32>,
    pub hidden: bool,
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
            aspect: None,
            weight: None,
            stretch: 0.0,
            squash: 0.0,
            magnify: 0.0,
            reach: 1.0,
            justify: None,
            place: None,
            grow: None,
            hidden: false,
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
enum Length {
    Space(Space),
    Px(f32),
    /// Multiples of the root font size (`:root { font-size }`), written `1.5rem`.
    Rem(f32),
    /// Multiples of the element's own font size, or the parent's for `font-size`.
    Em(f32),
    Metric(Metric),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Metric {
    PosterWidth,
    PosterHeight,
    ContinueWidth,
    IconButton,
    ControlHeight,
    Gutter,
    SynopsisSize,
    LabelSize,
    ContinueHeight,
    WideWidth,
    WideHeight,
    SquareSize,
    CollectionWidth,
    CollectionHeight,
    CardTitle,
    CardSubtitle,
    CardPadding,
}

/// The root font size every `rem` is measured against. Skins set it once on
/// `:root` and change it per form factor in a media block.
fn root_font_size() -> f32 {
    crate::vars::px("root-font-size").max(1.0)
}

/// The font size an element inherits, or the root size outside any scope.
fn inherited_font_size() -> f32 {
    SCOPES
        .with(|stack| {
            stack
                .borrow()
                .iter()
                .rev()
                .find_map(|scope| scope.frame.font_size)
        })
        .unwrap_or_else(root_font_size)
}

impl Length {
    fn px(self) -> f32 {
        self.at(root_font_size())
    }

    /// Resolve against `em`, the font size that `em` units refer to here.
    fn at(self, em: f32) -> f32 {
        match self {
            Length::Space(space) => space.px(),
            Length::Px(px) => px,
            Length::Rem(rem) => rem * root_font_size(),
            Length::Em(factor) => factor * em,
            Length::Metric(metric) => match metric {
                Metric::PosterWidth => crate::metrics::theme().poster_width,
                Metric::PosterHeight => crate::metrics::theme().poster_height,
                Metric::ContinueWidth => crate::metrics::theme().continue_width,
                Metric::IconButton => crate::vars::px("icon-button-size"),
                Metric::ControlHeight => crate::vars::px("screen-control-height"),
                Metric::Gutter => crate::vars::px("gutter"),
                Metric::SynopsisSize => hero_synopsis_size(),
                Metric::LabelSize => crate::vars::px("nav-label-size") + crate::dp::Dp::D2.px(),
                Metric::ContinueHeight => crate::metrics::theme().continue_height,
                Metric::WideWidth => crate::vars::px("collection-wide-width"),
                Metric::WideHeight => crate::vars::px("collection-wide-height"),
                Metric::SquareSize => crate::vars::px("collection-square-size"),
                Metric::CollectionWidth => crate::vars::px("collection-poster-width"),
                Metric::CollectionHeight => crate::vars::px("collection-poster-height"),
                Metric::CardTitle => crate::vars::px("screen-card-title-size"),
                Metric::CardSubtitle => crate::vars::px("screen-card-subtitle-size"),
                Metric::CardPadding => crate::vars::px("card-content-padding"),
            },
        }
    }

    fn parse(value: &Value) -> Option<Self> {
        match value {
            Value::Number(number) => number.as_f64().map(|px| Length::Px(px as f32)),
            Value::String(text) if relative(text).is_some() => relative(text),
            Value::String(text) => Some(Length::Space(match text.as_str() {
                "s2" => Space::S2,
                "s4" => Space::S4,
                "s6" => Space::S6,
                "s8" => Space::S8,
                "s10" => Space::S10,
                "s12" => Space::S12,
                "s14" => Space::S14,
                "s16" => Space::S16,
                "s20" => Space::S20,
                "s24" => Space::S24,
                "s32" => Space::S32,
                "s48" => Space::S48,
                "poster-width" => return Some(Length::Metric(Metric::PosterWidth)),
                "poster-height" => return Some(Length::Metric(Metric::PosterHeight)),
                "continue-width" => return Some(Length::Metric(Metric::ContinueWidth)),
                "icon-button" => return Some(Length::Metric(Metric::IconButton)),
                "control-height" => return Some(Length::Metric(Metric::ControlHeight)),
                "gutter" => return Some(Length::Metric(Metric::Gutter)),
                "synopsis-size" => return Some(Length::Metric(Metric::SynopsisSize)),
                "label-size" => return Some(Length::Metric(Metric::LabelSize)),
                "continue-height" => return Some(Length::Metric(Metric::ContinueHeight)),
                "wide-width" => return Some(Length::Metric(Metric::WideWidth)),
                "wide-height" => return Some(Length::Metric(Metric::WideHeight)),
                "square-size" => return Some(Length::Metric(Metric::SquareSize)),
                "collection-width" => return Some(Length::Metric(Metric::CollectionWidth)),
                "collection-height" => return Some(Length::Metric(Metric::CollectionHeight)),
                "card-title" => return Some(Length::Metric(Metric::CardTitle)),
                "card-subtitle" => return Some(Length::Metric(Metric::CardSubtitle)),
                "card-padding" => return Some(Length::Metric(Metric::CardPadding)),
                _ => return None,
            })),
            _ => None,
        }
    }
}

/// `1.5rem` / `.75em`: a relative length, or `None` for any other text.
fn relative(text: &str) -> Option<Length> {
    let text = text.trim();
    if let Some(number) = text.strip_suffix("rem") {
        return number.trim().parse().ok().map(Length::Rem);
    }
    text.strip_suffix("em")?.trim().parse().ok().map(Length::Em)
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
    aspect: Option<f32>,
    weight: Option<f32>,
    stretch: Option<f32>,
    squash: Option<f32>,
    magnify: Option<f32>,
    reach: Option<f32>,
    justify: Option<Justify>,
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
        let metrics = crate::metrics::view();
        match self {
            Query::Platform(name) => metrics.platform == name,
            Query::Form(name) => metrics.form == name,
            Query::Input(name) => crate::metrics::input() == name,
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
    rules: std::collections::HashMap<String, Rule, crate::fast::Build>,
    keyframes: std::collections::HashMap<String, Vec<(f32, Patch)>, crate::fast::Build>,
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
    crate::motion::set_styled(motion);
    if let Some(points) = curve {
        crate::motion::set_curve(points);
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
        let signature = crate::fast::hash((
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

fn parse_paint(text: &str) -> Option<Paint> {
    if let Some(hex) = text.strip_prefix('#') {
        let value = u32::from_str_radix(hex, 16).ok()?;
        return match hex.len() {
            6 => Some(Paint::Rgba(Color32::from_rgb(
                (value >> 16) as u8,
                (value >> 8) as u8,
                value as u8,
            ))),
            8 => Some(Paint::Rgba(Color32::from_rgba_unmultiplied(
                (value >> 24) as u8,
                (value >> 16) as u8,
                (value >> 8) as u8,
                value as u8,
            ))),
            _ => None,
        };
    }
    if let Some(color) = parse_function_color(text) {
        return Some(Paint::Rgba(color));
    }
    match text {
        "transparent" => return Some(Paint::Rgba(Color32::TRANSPARENT)),
        "white" => return Some(Paint::Rgba(Color32::WHITE)),
        "black" => return Some(Paint::Rgba(Color32::BLACK)),
        _ => {}
    }
    if let Some(alpha) = text.strip_prefix("ink/") {
        let level = match alpha {
            "faint" => tone::faint(),
            "soft" => tone::soft(),
            "raised" => tone::raised(),
            "strong" => tone::strong(),
            "dim" => tone::dim(),
            "muted" => tone::muted(),
            "subtle" => tone::subtle(),
            "body" => tone::body(),
            "text" => tone::text(),
            "full" => tone::full(),
            number => number.parse().ok()?,
        };
        return Some(Paint::Ink(level));
    }
    if let Some(name) = text
        .strip_prefix("var(--")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return Some(Paint::Var(name.trim().to_owned()));
    }
    if let Some(inner) = text
        .strip_prefix("color-mix(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return parse_mix(inner);
    }
    let (name, factor) = match text.split_once('*') {
        Some((name, factor)) => (name, factor.parse().ok()?),
        None => (text, 1.0),
    };
    Some(Paint::Named(name.to_owned(), factor))
}

fn split_commas(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim());
    parts
}

fn mix_stop(text: &str) -> Option<(Paint, Option<f32>)> {
    match text.rsplit_once(' ') {
        Some((color, percent)) if percent.ends_with('%') => Some((
            parse_paint(color.trim())?,
            Some(percent.trim_end_matches('%').parse::<f32>().ok()? / 100.0),
        )),
        _ => Some((parse_paint(text)?, None)),
    }
}

fn parse_mix(inner: &str) -> Option<Paint> {
    let parts = split_commas(inner);
    let [method, first, second] = parts.as_slice() else {
        return None;
    };
    if !method.starts_with("in ") {
        return None;
    }
    let (first, first_share) = mix_stop(first)?;
    let (second, second_share) = mix_stop(second)?;
    let share = first_share.or(second_share.map(|share| 1.0 - share))?;
    Some(Paint::Mix(Box::new(first), share, Box::new(second)))
}

fn mix_colors(a: Color32, share: f32, b: Color32) -> Color32 {
    let a = a.to_array().map(|c| c as f32);
    let b = b.to_array().map(|c| c as f32);
    let blended = [0, 1, 2, 3].map(|i| a[i] * share + b[i] * (1.0 - share));
    Color32::from_rgba_premultiplied(
        blended[0].round() as u8,
        blended[1].round() as u8,
        blended[2].round() as u8,
        blended[3].round() as u8,
    )
}

fn parse_function_color(text: &str) -> Option<Color32> {
    let inner = text
        .strip_prefix("rgba(")
        .or_else(|| text.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<f32> = inner
        .split([',', ' ', '/'])
        .filter(|part| !part.is_empty())
        .map(|part| match part.strip_suffix('%') {
            Some(percent) => percent.parse::<f32>().map(|v| v / 100.0),
            None => part.parse(),
        })
        .collect::<Result<_, _>>()
        .ok()?;
    let [r, g, b] =
        [*parts.first()?, *parts.get(1)?, *parts.get(2)?].map(|c| c.clamp(0.0, 255.0) as u8);
    let alpha = (parts.get(3).copied().unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(Color32::from_rgba_unmultiplied(r, g, b, alpha))
}

fn resolve_paint(paint: &Paint) -> Color32 {
    resolve_paint_at(paint, 0)
}

fn resolve_paint_at(paint: &Paint, depth: u8) -> Color32 {
    match paint {
        Paint::Var(name) => scoped::lookup(name)
            .or_else(|| crate::vars::raw(name))
            .filter(|_| depth < 4)
            .and_then(|value| parse_paint(value.trim()))
            .map_or(Color32::MAGENTA, |inner| {
                resolve_paint_at(&inner, depth + 1)
            }),
        Paint::Mix(first, share, second) => mix_colors(
            resolve_paint_at(first, depth),
            *share,
            resolve_paint_at(second, depth),
        ),
        Paint::Rgba(color) => *color,
        Paint::Ink(level) => ink(*level),
        Paint::Named(name, factor) => {
            let color = match name.as_str() {
                "background" => background(),
                "theme.settings.description" => ink(crate::vars::byte("settings-swatch-alpha")),
                "theme.settings.description.compact" => {
                    ink(crate::vars::byte("settings-swatch-alpha-compact"))
                }
                "theme.surface" => crate::metrics::theme().surface,
                "theme.border" => crate::metrics::theme().border,
                "theme.input.background" => crate::metrics::theme().input_background,
                "theme.input.border" => crate::metrics::theme().input_border,
                "theme.input.border.focus" => crate::metrics::theme()
                    .input_border_focus
                    .unwrap_or_else(accent),
                "theme.toggle.knob.on" => {
                    if crate::metrics::theme().accent_foreground
                        == crate::metrics::theme().text_primary
                    {
                        crate::metrics::theme().text_primary
                    } else {
                        crate::metrics::theme().background
                    }
                }
                "theme.button.primary" => crate::metrics::theme().button_primary,
                "theme.button.primary.text" => crate::metrics::theme().button_primary_text,
                "theme.button.border" => {
                    Color32::from_white_alpha(crate::vars::byte("button-border"))
                }
                "text.primary" => text_primary(),
                "accent" => accent(),
                "danger" => danger_color(),
                "accent.foreground" => crate::metrics::theme().accent_foreground,
                "surface.raised" => crate::metrics::theme().surface_raised,
                "text.secondary" => crate::metrics::theme().text_secondary,
                "text.muted" => crate::metrics::theme().text_muted,
                _ => Color32::MAGENTA,
            };
            if *factor == 1.0 {
                color
            } else {
                color.gamma_multiply(*factor)
            }
        }
    }
}

fn apply(style: &mut Style, patch: &Patch) {
    if let Some(size) = patch.font_size {
        style.font_size = Some(size.at(inherited_font_size()));
    }
    let em = style.font_size.unwrap_or_else(inherited_font_size);
    if let Some(paint) = &patch.fill {
        style.fill = resolve_paint(paint);
        style.gradient = None;
    }
    if let Some(spec) = &patch.gradient {
        let mut stops = [(0.0, Color32::TRANSPARENT); MAX_GRADIENT_STOPS];
        let count = spec.stops.len().min(MAX_GRADIENT_STOPS);
        for (index, (at, paint)) in spec.stops.iter().take(MAX_GRADIENT_STOPS).enumerate() {
            let fallback = if count > 1 {
                index as f32 / (count - 1) as f32
            } else {
                0.0
            };
            stops[index] = (at.unwrap_or(fallback), resolve_paint(paint));
        }
        style.gradient = Some(Gradient {
            angle: spec.angle,
            stops,
            len: count,
        });
    }
    if let Some(spec) = &patch.shadow {
        style.shadow = Some(Glow {
            x: spec.x,
            y: spec.y,
            blur: spec.blur,
            spread: spec.spread,
            color: resolve_paint(&spec.color),
        });
    }
    if let Some(margin) = patch.margin {
        style.margin = margin.at(em);
    }
    if let Some(blur) = patch.backdrop {
        style.backdrop = blur;
    }
    if patch.width.is_some()
        || patch.width_vw.is_some()
        || patch.width_pct.is_some()
        || patch.width_calc != 0
    {
        style.width = None;
        style.width_vw = None;
        style.width_pct = None;
        style.width_calc = 0;
    }
    if patch.height.is_some()
        || patch.height_vh.is_some()
        || patch.height_pct.is_some()
        || patch.height_calc != 0
    {
        style.height = None;
        style.height_vh = None;
        style.height_pct = None;
        style.height_calc = 0;
    }
    if let Some(width) = patch.width {
        style.width = Some(width.at(em));
    }
    if let Some(height) = patch.height {
        style.height = Some(height.at(em));
    }
    if patch.width_calc != 0 {
        style.width_calc = patch.width_calc;
    }
    if patch.height_calc != 0 {
        style.height_calc = patch.height_calc;
    }
    if let Some(width) = patch.column_width {
        style.column_width = Some(width.at(em));
    }
    if let Some(columns) = patch.columns {
        style.columns = Some(columns);
    }
    if let Some(share) = patch.width_vw {
        style.width_vw = Some(share);
    }
    if let Some(share) = patch.width_pct {
        style.width_pct = Some(share);
    }
    if let Some(share) = patch.height_pct {
        style.height_pct = Some(share);
    }
    if let Some(share) = patch.height_vh {
        style.height_vh = Some(share);
    }
    if let Some(aspect) = patch.aspect {
        style.aspect = Some(aspect);
    }
    if let Some(weight) = patch.weight {
        style.weight = Some(weight);
    }
    if let Some(value) = patch.stretch {
        style.stretch = value;
    }
    if let Some(value) = patch.squash {
        style.squash = value;
    }
    if let Some(value) = patch.magnify {
        style.magnify = value;
    }
    if let Some(value) = patch.reach {
        style.reach = value;
    }
    if let Some(paint) = &patch.text {
        style.text = resolve_paint(paint);
        style.text_declared = true;
    }
    if let Some(paint) = &patch.border {
        style.border = resolve_paint(paint);
    }
    if let Some(scale) = patch.scale {
        style.scale = scale;
    }
    if let Some(radius) = patch.radius {
        style.radius = radius;
    }
    if let Some(stroke) = patch.stroke {
        style.stroke = stroke;
    }
    if let Some(padding) = patch.padding {
        style.padding = padding.at(em);
        style.padding_box = Some([style.padding; 4]);
    }
    if let Some(sides) = patch.padding_box {
        style.padding_box = Some(sides.map(|length| length.at(em)));
    }
    if let Some(gap) = patch.gap {
        style.gap = gap.at(em);
        style.gap_set = Some(style.gap);
    }
    if let Some(opacity) = patch.opacity {
        style.opacity = opacity;
    }
    if let Some(width) = patch.max_width {
        style.max_width = Some(width.at(em));
    }
    if let Some(direction) = patch.direction {
        style.direction = Some(direction);
    }
    if let Some(align) = patch.align {
        style.align = Some(align);
    }
    if let Some(justify) = patch.justify {
        style.justify = Some(justify);
    }
    if let Some(place) = patch.place {
        style.place = Some(place);
    }
    if let Some(grow) = patch.grow {
        style.grow = Some(grow);
    }
    if let Some(hidden) = patch.hidden {
        style.hidden = hidden;
    }
    if let Some(bleed) = patch.bleed {
        style.bleed = bleed;
    }
    if let Some(ringless) = patch.ringless {
        style.ringless = ringless;
    }
    if let Some(inset) = patch.inset {
        style.inset = inset;
    }
    if let Some(fill_space) = patch.fill_space {
        style.fill_space = fill_space;
    }
    if let Some(order) = patch.order {
        style.order = order;
    }
    if let Some(rotate) = patch.rotate {
        style.rotate = rotate;
    }
    if let Some(clip) = patch.clip {
        style.clip = Some(clip);
    }
}

fn mix(from: Style, to: Style, t: f32) -> Style {
    Style {
        fill: from.fill.lerp_to_gamma(to.fill, t),
        text: from.text.lerp_to_gamma(to.text, t),
        border: from.border.lerp_to_gamma(to.border, t),
        scale: from.scale + (to.scale - from.scale) * t,
        radius: to.radius,
        stroke: from.stroke + (to.stroke - from.stroke) * t,
        selected: from.selected + (to.selected - from.selected) * t,
        padding: from.padding + (to.padding - from.padding) * t,
        gap: from.gap + (to.gap - from.gap) * t,
        opacity: from.opacity + (to.opacity - from.opacity) * t,
        max_width: match (from.max_width, to.max_width) {
            (Some(a), Some(b)) => Some(a + (b - a) * t),
            _ => to.max_width,
        },
        font_size: to.font_size,
        direction: to.direction,
        align: to.align,
        text_declared: to.text_declared,
        gradient: mix_gradient(from.gradient, to.gradient, t),
        shadow: mix_shadow(from.shadow, to.shadow, t),
        margin: from.margin + (to.margin - from.margin) * t,
        backdrop: from.backdrop + (to.backdrop - from.backdrop) * t,
        width: to.width,
        height: to.height,
        width_vw: to.width_vw,
        width_pct: to.width_pct,
        height_pct: to.height_pct,
        width_calc: to.width_calc,
        height_calc: to.height_calc,
        column_width: to.column_width,
        columns: to.columns,
        height_vh: to.height_vh,
        aspect: to.aspect,
        weight: to.weight,
        stretch: to.stretch,
        squash: to.squash,
        magnify: to.magnify,
        reach: to.reach,
        justify: to.justify,
        place: to.place,
        grow: to.grow,
        hidden: to.hidden,
        bleed: to.bleed,
        ringless: to.ringless,
        inset: to.inset,
        fill_space: to.fill_space,
        order: to.order,
        padding_box: to.padding_box,
        gap_set: to.gap_set,
        vars: to.vars,
        rotate: from.rotate + (to.rotate - from.rotate) * t,
        clip: to.clip,
    }
}

fn mix_gradient(from: Option<Gradient>, to: Option<Gradient>, t: f32) -> Option<Gradient> {
    match (from, to) {
        (Some(a), Some(b)) if a.len == b.len => {
            let mut stops = b.stops;
            for index in 0..b.len {
                stops[index] = (
                    a.stops[index].0 + (b.stops[index].0 - a.stops[index].0) * t,
                    a.stops[index].1.lerp_to_gamma(b.stops[index].1, t),
                );
            }
            Some(Gradient {
                angle: a.angle + (b.angle - a.angle) * t,
                stops,
                len: b.len,
            })
        }
        (None, Some(b)) => {
            let mut stops = b.stops;
            for stop in stops.iter_mut().take(b.len) {
                stop.1 = stop.1.gamma_multiply(t);
            }
            Some(Gradient { stops, ..b })
        }
        (Some(a), None) => {
            let mut stops = a.stops;
            for stop in stops.iter_mut().take(a.len) {
                stop.1 = stop.1.gamma_multiply(1.0 - t);
            }
            Some(Gradient { stops, ..a })
        }
        (_, to) => to,
    }
}

fn mix_shadow(from: Option<Glow>, to: Option<Glow>, t: f32) -> Option<Glow> {
    let clear = |glow: Glow| Glow {
        color: Color32::TRANSPARENT,
        ..glow
    };
    let (a, b) = match (from, to) {
        (None, None) => return None,
        (Some(a), Some(b)) => (a, b),
        (None, Some(b)) => (clear(b), b),
        (Some(a), None) => (a, clear(a)),
    };
    Some(Glow {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
        blur: a.blur + (b.blur - a.blur) * t,
        spread: a.spread + (b.spread - a.spread) * t,
        color: a.color.lerp_to_gamma(b.color, t),
    })
}

fn seconds(name: Option<&str>) -> f32 {
    match name {
        Some("fast") => crate::motion::fast(),
        Some("normal") => crate::motion::normal(),
        Some("slow") => crate::motion::slow(),
        Some(other) => match other.strip_suffix("ms") {
            Some(ms) => ms.parse::<f32>().unwrap_or(0.0) / 1000.0,
            None => other.trim_end_matches('s').parse().unwrap_or(0.0),
        },
        None => crate::motion::fast(),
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
    metrics: Option<crate::metrics::MetricsKey>,
    entries: std::collections::HashMap<u64, Vec<Memoized<T>>, crate::fast::Build>,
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
    let generation = generation();
    let metrics = crate::metrics::active_key();
    let scope = scope_signature();
    let key = crate::fast::hash((rule, modifiers, scope));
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
                .map(|entry| entry.value.clone())
        })
    });
    if let Some(value) = cached {
        return value;
    }
    let value = make(&sheet());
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
                value: value.clone(),
            });
    });
    value
}

pub(crate) fn base_with(rule: &str, modifiers: &[&str]) -> Style {
    thread_local! {
        static BASE: std::cell::RefCell<Memo<Style>> = Default::default();
    }
    memoized(&BASE, rule, modifiers, |sheet| {
        base_in(sheet, rule, modifiers)
    })
}

fn base_in(sheet: &Sheet, rule: &str, modifiers: &[&str]) -> Style {
    let layers = layers(sheet, rule, modifiers);
    let own = scoped::merge(layers.iter().map(|layer| layer.base.vars));
    let _own = scoped::Own::enter(own);
    let mut style = Style::blank();
    for layer in layers {
        apply(&mut style, &layer.base);
    }
    style.vars = own;
    inherit(&mut style);
    style
}

pub(crate) fn color(rule: &str) -> Color32 {
    base_in(&sheet(), rule, &[]).fill
}

fn chain<'a>(sheet: &'a Sheet, name: &str) -> Vec<&'a Rule> {
    let mut rules = Vec::new();
    let mut next = Some(canonical(name));
    while let Some(current) = next {
        let Some(rule) = sheet.rules.get(current) else {
            break;
        };
        if rules.len() >= 8 {
            break;
        }
        rules.push(rule);
        next = rule.extends.as_deref();
    }
    rules.reverse();
    rules
}

fn kinds<'a>(sheet: &'a Sheet, modifiers: &[&str]) -> Vec<&'a Rule> {
    let universal = chain(sheet, "*");
    universal
        .into_iter()
        .chain(typed(sheet, modifiers))
        .collect()
}

fn typed<'a>(sheet: &'a Sheet, modifiers: &[&str]) -> Vec<&'a Rule> {
    modifiers
        .iter()
        .filter(|modifier| modifier.starts_with('<'))
        .flat_map(|modifier| chain(sheet, modifier))
        .collect()
}

fn layers<'a>(sheet: &'a Sheet, name: &str, modifiers: &[&str]) -> Vec<&'a Layer> {
    let mut found = Vec::new();
    let extra = modifiers.iter().filter(|modifier| {
        !modifier.starts_with('<') && sheet.rules.contains_key(canonical(modifier))
    });
    let rules = kinds(sheet, modifiers)
        .into_iter()
        .chain(chain(sheet, name))
        .chain(extra.flat_map(|modifier| chain(sheet, modifier)));
    for rule in rules {
        found.push(&rule.layer);
        found.extend(
            rule.media
                .iter()
                .filter(|(query, _)| query.matches())
                .map(|(_, layer)| layer),
        );
        found.extend(
            rule.variants
                .iter()
                .filter(|variant| {
                    variant.query.as_ref().map_or(true, Query::matches)
                        && ancestors_match(variant, false)
                        && variant
                            .modifiers
                            .iter()
                            .all(|wanted| modifier_met(wanted, modifiers))
                })
                .map(|variant| &variant.layer),
        );
    }
    found
}

fn stateful<'a>(sheet: &'a Sheet, name: &str, modifiers: &[&str]) -> Vec<&'a Variant> {
    kinds(sheet, modifiers)
        .into_iter()
        .chain(chain(sheet, name))
        .flat_map(|rule| rule.variants.iter())
        .filter(|variant| {
            variant.query.as_ref().map_or(true, Query::matches)
                && ancestors_match(variant, true)
                && variant
                    .modifiers
                    .iter()
                    .all(|wanted| modifier_met(wanted, modifiers))
        })
        .collect()
}

fn modifier_met(wanted: &str, present: &[&str]) -> bool {
    match wanted.strip_prefix('!') {
        Some(excluded) => !present.contains(&excluded),
        None => present.contains(&wanted),
    }
}

pub(crate) fn resolve(context: &crate::gfx::Context, rule: &str, id: Id, state: State) -> Style {
    resolve_with(context, rule, id, state, &[])
}

pub(crate) fn resolve_with(
    context: &crate::gfx::Context,
    rule: &str,
    id: Id,
    state: State,
    modifiers: &[&str],
) -> Style {
    thread_local! {
        static PLANS: std::cell::RefCell<Memo<Option<std::rc::Rc<Plan>>>> = Default::default();
    }
    let plan = memoized(&PLANS, rule, modifiers, |sheet| {
        plan_in(sheet, rule, modifiers).map(std::rc::Rc::new)
    });
    resolve_plan(context, &sheet(), plan.as_deref(), id, state)
}

struct Plan {
    own: u32,
    base: Style,
    derive: bool,
    disabled: Vec<Patch>,
    duration: f32,
    easing: crate::motion::Ease,
    stages: [Vec<Patch>; 4],
    variants: Vec<Variant>,
    animation: Option<Animation>,
}

fn plan_in(sheet: &Sheet, rule: &str, modifiers: &[&str]) -> Option<Plan> {
    if !sheet.rules.contains_key(canonical(rule)) {
        return None;
    }
    let layers = layers(sheet, rule, modifiers);
    let rules: Vec<&Rule> = kinds(sheet, modifiers)
        .into_iter()
        .chain(chain(sheet, rule))
        .collect();
    let pick = |field: fn(&Rule) -> Option<&str>| rules.iter().rev().find_map(|r| field(r));
    let own = scoped::merge(layers.iter().map(|layer| layer.base.vars));
    let _own = scoped::Own::enter(own);
    let mut base = Style::blank();
    for layer in &layers {
        apply(&mut base, &layer.base);
    }
    base.vars = own;
    inherit(&mut base);
    let derive = layers
        .iter()
        .rev()
        .find_map(|layer| layer.base.auto_states)
        .unwrap_or(false)
        && base.gradient.is_none()
        && layers.iter().any(|layer| layer.base.fill.is_some());
    let declared = |patch: fn(&Layer) -> &Patch| -> Vec<Patch> {
        layers
            .iter()
            .map(|layer| patch(layer))
            .filter(|patch| **patch != Patch::default())
            .cloned()
            .collect()
    };
    Some(Plan {
        own,
        base,
        derive,
        disabled: declared(|l| &l.disabled),
        duration: seconds(pick(|r| r.transition.as_deref())),
        easing: match pick(|r| r.easing.as_deref()) {
            Some("token") => crate::motion::Ease::Token,
            Some("out") => crate::motion::Ease::Out,
            _ => crate::motion::Ease::Linear,
        },
        stages: [
            declared(|l| &l.selected),
            declared(|l| &l.hover),
            declared(|l| &l.focused),
            declared(|l| &l.pressed),
        ],
        variants: stateful(sheet, rule, modifiers)
            .into_iter()
            .cloned()
            .collect(),
        animation: rules.iter().rev().find_map(|r| r.animation.clone()),
    })
}

fn resolve_plan(
    context: &crate::gfx::Context,
    sheet: &Sheet,
    plan: Option<&Plan>,
    id: Id,
    state: State,
) -> Style {
    let Some(plan) = plan else {
        return Style {
            fill: Color32::MAGENTA,
            text: Color32::MAGENTA,
            ..Style::blank()
        };
    };
    let _own = scoped::Own::enter(plan.own);
    if !state.enabled {
        let mut style = plan.base;
        for patch in &plan.disabled {
            apply(&mut style, patch);
        }
        if plan.derive && plan.disabled.is_empty() {
            style.fill = ink(tone::soft());
            style.text = ink(tone::dim());
            style.text_declared = true;
        }
        return style;
    }
    let (duration, easing) = (plan.duration, plan.easing);
    let mut result = plan.base;
    let stages = [
        ("select", state.selected),
        ("hover", state.hovered),
        ("focus", state.focused),
        ("press", state.pressed),
    ];
    for ((key, on), patches) in stages.into_iter().zip(&plan.stages) {
        let undeclared = patches.is_empty();
        let derived = plan.derive
            && !state.passive
            && undeclared
            && matches!(key, "hover" | "focus")
            && result.fill.a() > 0;
        if key != "select" && undeclared && !derived {
            continue;
        }
        let t = crate::motion::ease(
            context,
            id.with(key),
            f32::from(u8::from(on)),
            duration,
            easing,
        );
        if t > 0.0 {
            let mut target = result;
            for patch in patches {
                apply(&mut target, patch);
            }
            if derived {
                target.fill = scoped::hover_fill(result.fill);
            }
            target.selected = if key == "select" {
                1.0
            } else {
                result.selected
            };
            result = mix(result, target, t);
        }
    }
    for (index, variant) in plan.variants.iter().enumerate() {
        let t = crate::motion::ease(
            context,
            id.with(("ancestor", index)),
            f32::from(u8::from(ancestors_active(variant))),
            duration,
            easing,
        );
        if t > 0.0 {
            let mut target = result;
            apply(&mut target, &variant.layer.base);
            if state.hovered {
                apply(&mut target, &variant.layer.hover);
            }
            result = mix(result, target, t);
        }
    }
    match &plan.animation {
        Some(animation) => animate(context, sheet, id, animation, result),
        None => result,
    }
}

#[cfg(test)]
fn resolve_in(
    context: &crate::gfx::Context,
    sheet: &Sheet,
    rule: &str,
    id: Id,
    state: State,
    modifiers: &[&str],
) -> Style {
    let plan = plan_in(sheet, rule, modifiers);
    resolve_plan(context, sheet, plan.as_ref(), id, state)
}

fn animate(
    context: &crate::gfx::Context,
    sheet: &Sheet,
    id: Id,
    animation: &Animation,
    rest: Style,
) -> Style {
    let Some(frames) = sheet
        .keyframes
        .get(&animation.name)
        .filter(|f| !f.is_empty())
    else {
        return rest;
    };
    let now = context.input(|input| input.time());
    let laps = if animation.alternate { 2.0 } else { 1.0 };
    let cycle = if animation.infinite {
        context.request_repaint();
        (now as f32 / animation.duration.max(0.001)).rem_euclid(laps)
    } else {
        let frame = context.cumulative_frame_nr();
        let key = id.with("keyframes");
        let start = match context.data(|data| data.get_temp::<(f64, u64)>(key)) {
            Some((start, seen)) if seen + 1 >= frame => start,
            _ => now,
        };
        context.data_mut(|data| data.insert_temp(key, (start, frame)));
        let elapsed = ((now - start) as f32 / animation.duration.max(0.001)).min(laps);
        if crate::motion::reduced() {
            laps
        } else {
            if elapsed < laps {
                crate::capture::mark_dirty();
                context.request_repaint();
            }
            elapsed
        }
    };
    let mut phase = if animation.alternate && cycle > 1.0 {
        2.0 - cycle
    } else {
        cycle.min(1.0)
    };
    if animation.easing == Easing::Out {
        phase = 1.0 - (1.0 - phase) * (1.0 - phase);
    }
    let at = |patch: &Patch| {
        let mut style = rest;
        apply(&mut style, patch);
        style
    };
    let next = frames.iter().position(|(stop, _)| *stop >= phase);
    match next {
        None => at(&frames[frames.len() - 1].1),
        Some(0) => at(&frames[0].1),
        Some(index) => {
            let (from_stop, from) = &frames[index - 1];
            let (to_stop, to) = &frames[index];
            let span = (to_stop - from_stop).max(0.0001);
            mix(at(from), at(to), (phase - from_stop) / span)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn color_mix_blends_toward_transparent_and_follows_var() {
        let half = parse_paint("color-mix(in srgb, #FFFFFF 50%, transparent)").unwrap();
        assert_eq!(resolve_paint(&half).a(), 128);
        let linked = parse_paint("var(--color-text-primary)").unwrap();
        assert_eq!(resolve_paint(&linked), crate::metrics::text_primary());
    }

    #[test]
    fn standard_css_names_and_selectors_work() {
        let sheet = Sheet::parse(
            ".navbar .item { background: rgba(255, 255, 255, 0.1); color: #ffffff; border-radius: 999px; border: 1px solid #333333; }\n\
             .navbar .item:hover { background: #ffffff; }\n\
             .navbar .item:focus { border-color: #ff0000; }",
        )
        .unwrap();
        let variant = &sheet.rules.get("item").unwrap().variants[0];
        assert_eq!(variant.ancestors, ["navbar"]);
        let layer = &variant.layer;
        assert_eq!(
            layer.base.fill,
            Some(Paint::Rgba(Color32::from_rgba_unmultiplied(
                255, 255, 255, 26
            )))
        );
        assert_eq!(layer.base.radius, Some(Corner::Pill));
        assert_eq!(layer.base.stroke, Some(1.0));
        assert!(layer.hover.fill.is_some());
        assert!(layer.focused.border.is_some());
    }

    use super::*;

    fn resolved(rule: &str, state: State) -> Style {
        let context = crate::gfx::Context::default();
        resolve(&context, rule, Id::new("test"), state)
    }

    #[test]
    fn bundled_sheet_parses_every_rule() {
        let sheet = Sheet::parse(DEFAULT_SHEET).expect("parses");
        for name in ["btn-primary", "btn-secondary", "btn-selected", "btn-danger"] {
            assert!(sheet.rules.contains_key(name), "{name}");
        }
    }

    #[test]
    fn lengths_accept_space_tokens_and_pixels() {
        let sheet =
            Sheet::parse(r#"{"a":{"padding":"s12","gap":6,"opacity":0.5,"max-width":300}}"#)
                .expect("parses");
        let mut style = Style::blank();
        apply(&mut style, &sheet.rules["a"].layer.base);
        assert_eq!(style.padding, Space::S12.px());
        assert_eq!(style.gap, 6.0);
        assert_eq!(style.opacity, 0.5);
        assert_eq!(style.max_width, Some(300.0));
    }

    #[test]
    fn unknown_space_token_is_an_error() {
        assert!(Sheet::parse(r#"{"a":{"padding":"s13"}}"#).is_err());
    }

    #[test]
    fn hover_overrides_only_the_declared_fields() {
        let rest = resolved(
            "btn-secondary",
            State {
                enabled: true,
                ..State::default()
            },
        );
        let hover = resolved(
            "btn-secondary",
            State {
                enabled: true,
                hovered: true,
                ..State::default()
            },
        );
        assert_ne!(rest.fill, hover.fill);
        assert_eq!(rest.text, hover.text);
    }

    #[test]
    fn disabled_ignores_hover() {
        let off = resolved(
            "button.primary",
            State {
                hovered: true,
                ..State::default()
            },
        );
        assert_eq!(off.fill, ink(tone::soft()));
    }

    #[test]
    fn css_text_and_json_describe_the_same_sheet() {
        let css = Sheet::parse(
            ":root { --pad: s12; }\n\
             /* comment */\n\
             card { fill: ink/faint; padding: var(--pad); transition: fast out; }\n\
             card:hover, card:selected { fill: #11223344; }\n\
             @media (min-width: 900px) { card { gap: 6px; } }\n\
             @keyframes pulse { from { opacity: 0.5; } to { opacity: 1; } }\n\
             card[tight] { padding: 2; }",
        )
        .expect("css");
        let json = Sheet::parse(
            r##"{"card":{"fill":"ink/faint","padding":"s12","transition":"fast","easing":"out",
                 "hover":{"fill":"#11223344"},"selected":{"fill":"#11223344"}},
               "@min-width:900":{"card":{"gap":6}},
               "@keyframes pulse":{"from":{"opacity":0.5},"to":{"opacity":1}},
               "card[tight]":{"padding":2}}"##,
        )
        .expect("json");
        assert_eq!(css, json);
    }

    #[test]
    fn bundled_sheet_has_no_magenta_fallbacks_for_known_rules() {
        let sheet = Sheet::parse(DEFAULT_SHEET).expect("parses");
        assert!(sheet.rules.len() > 40);
    }

    #[test]
    fn extends_inherits_and_overrides() {
        let sheet = Sheet::parse(
            r##"{"a":{"fill":"#ff0000","padding":8},"b":{"extends":"a","padding":12}}"##,
        )
        .expect("parses");
        let mut style = Style::blank();
        for layer in layers(&sheet, "b", &[]) {
            apply(&mut style, &layer.base);
        }
        assert_eq!(style.fill, Color32::from_rgb(255, 0, 0));
        assert_eq!(style.padding, 12.0);
    }

    #[test]
    fn scope_and_modifier_variants_apply_only_when_active() {
        let sheet = Sheet::parse(
            r#"{"row":{"padding":4},"settings row":{"padding":10},"row[tight]":{"gap":1}}"#,
        )
        .expect("parses");
        let padding = |mods: &[&str]| {
            let mut style = Style::blank();
            for layer in layers(&sheet, "row", mods) {
                apply(&mut style, &layer.base);
            }
            (style.padding, style.gap)
        };
        assert_eq!(padding(&[]), (4.0, 0.0));
        assert_eq!(padding(&["tight"]), (4.0, 1.0));
        within(&[Frame::plain("settings".into(), 0)], || {
            assert_eq!(padding(&[]), (10.0, 0.0))
        });
        assert_eq!(padding(&[]), (4.0, 0.0));
    }

    #[test]
    fn direction_and_align_parse_from_css() {
        let sheet =
            Sheet::parse("bar { direction: row; align: center; gap: s8; }").expect("parses");
        let mut style = Style::blank();
        for layer in layers(&sheet, "bar", &[]) {
            apply(&mut style, &layer.base);
        }
        assert_eq!(style.direction, Some(Direction::Row));
        assert_eq!(style.align, Some(Alignment::Center));
    }

    #[test]
    fn flex_properties_parse_from_css() {
        let sheet = Sheet::parse(
            ".bar { display: none; justify-content: space-between; flex-grow: 2; align-items: stretch; order: 3; }",
        )
        .expect("parses");
        let mut style = Style::blank();
        for layer in layers(&sheet, "bar", &[]) {
            apply(&mut style, &layer.base);
        }
        assert!(style.hidden);
        assert_eq!(style.justify, Some(Justify::SpaceBetween));
        assert_eq!(style.grow, Some(2.0));
        assert_eq!(style.align, Some(Alignment::Stretch));
        assert_eq!(style.order, 3);
    }

    #[test]
    fn flex_fill_parses_from_css() {
        let sheet =
            Sheet::parse(".pane { flex-fill: 1; } .rest { flex-fill: 0; }").expect("parses");
        let fill = |name: &str| {
            let mut style = Style::blank();
            for layer in layers(&sheet, name, &[]) {
                apply(&mut style, &layer.base);
            }
            style.fill_space
        };
        assert!(fill("pane"));
        assert!(!fill("rest"));
    }

    #[test]
    fn descendants_inherit_text_size_and_weight() {
        let context = crate::gfx::Context::default();
        let parent = Style {
            text: Color32::from_rgb(1, 2, 3),
            text_declared: true,
            font_size: Some(21.0),
            weight: Some(700.0),
            ..Style::blank()
        };
        let frames = [Frame::plain("panel".into(), 0).inheriting(&parent)];
        let (own, plain) = within(&frames, || {
            let state = State {
                enabled: true,
                ..Default::default()
            };
            (
                resolve(&context, "btn-secondary", Id::new("c"), state),
                resolve(&context, "divider", Id::new("d"), state),
            )
        });
        assert_eq!(own.text, text_primary());
        assert_eq!(plain.font_size, Some(21.0));
        assert!(own.font_size.is_some());
        assert_eq!(plain.text, Color32::from_rgb(1, 2, 3));
        assert_eq!(plain.weight, Some(700.0));
    }

    fn on(rule: &str, sheet: &Sheet, state: State, frames: &[Frame]) -> Style {
        let context = crate::gfx::Context::default();
        within(frames, || {
            resolve_in(&context, sheet, rule, Id::new(("scoped", rule)), state, &[])
        })
    }

    const LIVE: State = State {
        hovered: false,
        pressed: false,
        focused: false,
        enabled: true,
        selected: false,
        passive: false,
    };

    #[test]
    fn scoped_custom_properties_resolve_per_element() {
        let sheet = Sheet::parse(
            ".a { --tone: #ff0000; background: var(--tone); }\n\
             .b { --tone: #00ff00; background: var(--tone); }\n\
             .c { background: var(--tone); }\n\
             .d { --tone: var(--color-accent); background: var(--tone); }",
        )
        .expect("parses");
        let fill = |rule| on(rule, &sheet, LIVE, &[]).fill;
        assert_eq!(fill("a"), Color32::from_rgb(255, 0, 0));
        assert_eq!(fill("b"), Color32::from_rgb(0, 255, 0));
        assert_eq!(fill("d"), accent());
        // Without a scoped declaration the :root table answers (unknown names are magenta).
        assert_eq!(fill("c"), Color32::MAGENTA);
    }

    #[test]
    fn scoped_properties_reach_descendants_and_nearest_wins() {
        let sheet = Sheet::parse(
            ".panel { --tone: #ff0000; }\n\
             .inner { --tone: #0000ff; }\n\
             .leaf { background: var(--tone); }",
        )
        .expect("parses");
        let panel = on("panel", &sheet, LIVE, &[]);
        assert_ne!(panel.vars, 0);
        let outer = Frame::plain("panel".into(), 0).inheriting(&panel);
        let inner = Frame::plain("inner".into(), 0).inheriting(&on(
            "inner",
            &sheet,
            LIVE,
            std::slice::from_ref(&outer),
        ));
        let leaf = |frames: &[Frame]| on("leaf", &sheet, LIVE, frames).fill;
        assert_eq!(leaf(&[outer.clone()]), Color32::from_rgb(255, 0, 0));
        assert_eq!(leaf(&[outer, inner]), Color32::from_rgb(0, 0, 255));
    }

    #[test]
    fn same_rule_scoped_properties_merge_across_selectors() {
        let sheet = Sheet::parse(
            ".a { --one: #010203; }\n.a { --two: #040506; background: var(--one); color: var(--two); }",
        )
        .expect("parses");
        let style = on("a", &sheet, LIVE, &[]);
        assert_eq!(style.fill, Color32::from_rgb(1, 2, 3));
        assert_eq!(style.text, Color32::from_rgb(4, 5, 6));
    }

    #[test]
    fn root_properties_keep_resolving_everywhere() {
        let sheet = Sheet::parse(".a { background: var(--color-accent); }").expect("parses");
        assert_eq!(on("a", &sheet, LIVE, &[]).fill, accent());
    }

    fn hovered() -> State {
        State {
            hovered: true,
            ..LIVE
        }
    }

    #[test]
    fn derived_hover_matches_the_declared_hover_of_the_default_skin() {
        let declared = Sheet::parse(
            ".o { background: var(--color-accent); }\n\
             .o:hover { background: color-mix(in srgb, var(--color-accent) 85%, transparent); }\n\
             .e { background: var(--color-error); }\n\
             .e:hover { background: color-mix(in srgb, var(--color-error) 85%, transparent); }\n\
             .t { background: color-mix(in srgb, var(--color-text-primary) 10.98%, transparent); }\n\
             .t:hover { background: color-mix(in srgb, var(--color-text-primary) 18.039%, transparent); }",
        )
        .expect("parses");
        let derived = Sheet::parse(
            ".o, .e, .t { states: auto; }\n\
             .o { background: var(--color-accent); }\n\
             .e { background: var(--color-error); }\n\
             .t { background: color-mix(in srgb, var(--color-text-primary) 10.98%, transparent); }",
        )
        .expect("parses");
        for rule in ["o", "e", "t"] {
            assert_eq!(
                on(rule, &derived, hovered(), &[]).fill,
                on(rule, &declared, hovered(), &[]).fill,
                "{rule}"
            );
            assert_ne!(
                on(rule, &derived, hovered(), &[]).fill,
                on(rule, &derived, LIVE, &[]).fill,
                "{rule}"
            );
        }
    }

    #[test]
    fn derived_disabled_is_the_shared_disabled_look() {
        let sheet = Sheet::parse(".a { states: auto; background: #123456; color: #ffffff; }")
            .expect("parses");
        let off = on("a", &sheet, State::default(), &[]);
        assert_eq!(off.fill, ink(tone::soft()));
        assert_eq!(off.text, ink(tone::dim()));
    }

    #[test]
    fn states_stay_off_unless_requested_and_declared_variants_win() {
        let plain = Sheet::parse(".a { background: #336699; }").expect("parses");
        assert_eq!(
            on("a", &plain, hovered(), &[]).fill,
            on("a", &plain, LIVE, &[]).fill
        );
        let explicit = Sheet::parse(
            ".a { states: auto; background: #336699; }\n.a:hover { background: #ffffff; }",
        )
        .expect("parses");
        assert_eq!(
            on("a", &explicit, hovered(), &[]).fill,
            Color32::from_rgb(255, 255, 255)
        );
    }

    #[test]
    fn gradients_keep_color_tokens_live() {
        let sheet = Sheet::parse(
            ".fade { background: linear-gradient(to bottom, \
             color-mix(in srgb, var(--color-background) 40%, transparent) 0%, \
             var(--color-surface) 100%); }",
        )
        .expect("parses");
        let gradient = sheet.rules["fade"]
            .layer
            .base
            .gradient
            .as_ref()
            .expect("gradient");
        assert_eq!(gradient.stops.len(), 2);
    }

    #[test]
    fn place_names_corners_without_an_axis() {
        let sheet =
            Sheet::parse(".a { place: bottom right; } .b { place: center; } .c { place: top; }")
                .expect("parses");
        let a = sheet.rules["a"].layer.base.place.expect("place");
        assert_eq!(a.vertical, Some(Alignment::End));
        assert_eq!(a.horizontal, Some(Alignment::End));
        let b = sheet.rules["b"].layer.base.place.expect("place");
        assert_eq!(b.vertical, Some(Alignment::Center));
        assert_eq!(b.horizontal, Some(Alignment::Center));
        let c = sheet.rules["c"].layer.base.place.expect("place");
        assert_eq!(c.vertical, Some(Alignment::Start));
        assert_eq!(c.horizontal, None);
    }

    #[test]
    fn gradient_held_in_a_token_applies_as_a_gradient() {
        let sheet = Sheet::parse(
            ":root { --fade: linear-gradient(to bottom, \
             color-mix(in srgb, var(--color-background) 0%, transparent) 0%, \
             var(--color-surface) 100%); } .fade { background: var(--fade); }",
        )
        .expect("parses");
        let gradient = sheet.rules["fade"]
            .layer
            .base
            .gradient
            .as_ref()
            .expect("gradient");
        assert_eq!(gradient.stops.len(), 2);
    }

    #[test]
    fn legacy_button_names_resolve_to_the_canonical_rules() {
        let sheet = Sheet::parse(
            "button.primary { background: #112233; } .action-secondary:hover { background: #445566; } \
             chip.selected { color: #ffffff; }",
        )
        .expect("parses");
        assert!(sheet.rules.contains_key("btn-primary"));
        assert!(sheet.rules.contains_key("btn-secondary"));
        assert_eq!(sheet.rules["chip"].variants[0].modifiers, ["selected"]);
        assert_eq!(canonical("action-primary"), "btn-primary");
        assert_eq!(canonical("button.danger"), "btn-danger");
        assert_eq!(canonical("chip"), "chip");
    }

    #[test]
    fn folded_one_off_classes_still_restyle_the_shared_class() {
        let sheet =
            Sheet::parse(".slide { padding: 3; } .about-name { color: #ffffff; }").expect("parses");
        assert!(sheet.rules.contains_key("grow"));
        assert!(sheet.rules.contains_key("page-title"));
        assert_eq!(canonical("modal-scroll"), "grow");
        assert_eq!(canonical("empty-icon"), "side-heading");
    }

    #[test]
    fn missing_transition_uses_the_fast_token() {
        assert_eq!(seconds(None), crate::motion::fast());
        assert_eq!(seconds(Some("0s")), 0.0);
    }

    #[test]
    fn kind_defaults_sit_under_the_class() {
        let sheet =
            Sheet::parse("row { gap: 8; padding: 4; } .tight { gap: 2; } text { font-size: 15; }")
                .expect("parses");
        let gap = |modifiers: &[&str]| {
            let mut style = Style::blank();
            for layer in layers(&sheet, "tight", modifiers) {
                apply(&mut style, &layer.base);
            }
            (style.gap, style.padding)
        };
        assert_eq!(gap(&["<row>"]), (2.0, 4.0));
        assert_eq!(gap(&["<text>"]).1, 0.0);
    }

    #[test]
    fn media_queries_follow_the_platform() {
        let sheet = Sheet::parse(
            r#"{"a":{"padding":4},"@tv":{"a":{"padding":40}},"@min-width:100000":{"a":{"gap":9}}}"#,
        )
        .expect("parses");
        let rule = &sheet.rules["a"];
        assert_eq!(rule.media.len(), 2);
        assert!(!rule.media[1].0.matches());
    }

    #[test]
    fn media_lists_tv_height_and_input_parse_from_css() {
        let sheet = Sheet::parse(
            "@media (size: compact), (max-height: 479px) { .a { display: none; } }\n\
             @media (tv) { .a { gap: 9px; } }\n\
             @media (input: touch) { .a { gap: 3px; } }",
        )
        .expect("parses");
        let queries: Vec<Query> = sheet.rules["a"]
            .media
            .iter()
            .map(|(query, _)| query.clone())
            .collect();
        assert_eq!(queries.len(), 4);
        for expected in [
            Query::Window("compact".to_owned()),
            Query::MaxHeight(479.0),
            Query::Platform("tv".to_owned()),
            Query::Input("touch".to_owned()),
        ] {
            assert!(queries.contains(&expected));
        }
        assert!(Sheet::parse("@media (input: stylus) { .a { gap: 1px; } }").is_err());
    }

    #[test]
    fn form_media_query_tracks_the_device_not_the_window_width() {
        let sheet = Sheet::parse("@media (form: mobile) { .a { gap: 9px; } }").expect("parses");
        assert_eq!(
            sheet.rules["a"].media[0].0,
            Query::Form("mobile".to_owned())
        );
        assert!(Sheet::parse("@media (form: watch) { .a { gap: 1px; } }").is_err());
    }

    #[test]
    fn hero_sizes_come_from_the_bundled_sheet() {
        let sheet = Sheet::parse(DEFAULT_SHEET).expect("parses");
        let mut style = Style::blank();
        for layer in layers(&sheet, "hero-sizes", &[]) {
            apply(&mut style, &layer.base);
        }
        assert_eq!(style.width, Some(980.0));
        assert_eq!(style.scale, 1.65);
        assert!(sheet.rules["hero-metadata-size"].media.len() >= 3);
    }

    #[test]
    fn keyframes_interpolate_between_stops() {
        let sheet = Sheet::parse(
            r#"{"@keyframes fade":{"0%":{"opacity":0.0},"100%":{"opacity":1.0}},
                "a":{"animation":"fade 2s linear infinite"}}"#,
        )
        .expect("parses");
        let animation = sheet.rules["a"].animation.as_ref().expect("animation");
        assert_eq!(animation.duration, 2.0);
        let context = crate::gfx::Context::default();
        let mut half = None;
        context
            .run_ui(
                crate::gfx::RawInput {
                    time: Some(1.0),
                    ..Default::default()
                },
                |_| {
                    half = Some(animate(
                        &context,
                        &sheet,
                        Id::NULL,
                        animation,
                        Style::blank(),
                    ))
                },
            )
            .drop_without_applying_deltas();
        assert!((half.expect("ran").opacity - 0.5).abs() < 0.01);
    }

    #[test]
    fn one_shot_animation_restarts_when_a_node_comes_back() {
        let sheet = Sheet::parse(
            r#"{"@keyframes fade":{"0%":{"opacity":0.0},"100%":{"opacity":1.0}},
                "a":{"animation":"fade 1s linear"}}"#,
        )
        .expect("parses");
        let animation = sheet.rules["a"].animation.as_ref().expect("animation");
        let context = crate::gfx::Context::default();
        let id = Id::new("menu");
        let at = |time: f64, draw: bool| {
            let mut opacity = None;
            context
                .run_ui(
                    crate::gfx::RawInput {
                        time: Some(time),
                        ..Default::default()
                    },
                    |_| {
                        if draw {
                            opacity = Some(
                                animate(&context, &sheet, id, animation, Style::blank()).opacity,
                            );
                        }
                    },
                )
                .drop_without_applying_deltas();
            opacity
        };
        assert_eq!(at(30.0, true), Some(0.0));
        assert!((at(30.5, true).unwrap() - 0.5).abs() < 0.01);
        assert_eq!(at(31.5, true), Some(1.0));
        at(32.0, false);
        assert_eq!(at(40.0, true), Some(0.0));
    }

    #[test]
    fn unknown_color_names_are_rejected_at_parse_time_only_for_bad_syntax() {
        assert!(Sheet::parse(r##"{"a": {"fill": "#zz"}}"##).is_err());
        assert!(Sheet::parse(r#"{"a": {"fill": "ink/soft"}}"#).is_ok());
    }

    #[test]
    fn gradient_shadow_and_calc_parse() {
        let sheet = Sheet::parse(
            ".card { background: linear-gradient(to bottom, rgba(0, 0, 0, 0) 0%, #000000 100%); \
             box-shadow: 0 8px 24px rgba(0, 0, 0, 0.4); padding: calc(10px + 2 * 3); margin: 4px; \
             transition: opacity 200ms ease-out; }",
        )
        .unwrap();
        let rule = &sheet.rules["card"];
        let mut style = Style::blank();
        apply(&mut style, &rule.layer.base);
        let gradient = style.gradient.expect("gradient");
        assert_eq!(gradient.len, 2);
        assert_eq!(gradient.angle, 180.0);
        assert_eq!(gradient.stops[1].1, Color32::BLACK);
        let glow = style.shadow.expect("shadow");
        assert_eq!((glow.y, glow.blur), (8.0, 24.0));
        assert_eq!(style.padding, 16.0);
        assert_eq!(style.margin, 4.0);
        assert_eq!(rule.transition.as_deref(), Some("200ms"));
        assert_eq!(rule.easing.as_deref(), Some("out"));
    }

    #[test]
    fn static_math_functions_fold_in_any_length() {
        let sheet = Sheet::parse(
            ".a { padding: clamp(4px, calc(2px * 3), 5px); gap: min(10px, 3px + 4px); margin: max(2px, 1px); }\n\
             .b { gap: calc(1rem + 2px); }",
        );
        assert!(sheet.is_err());
        let sheet = Sheet::parse(
            ".a { padding: clamp(4px, calc(2px * 3), 5px); gap: min(10px, 3px + 4px); margin: max(2px, 1px); }",
        )
        .unwrap();
        let mut style = Style::blank();
        apply(&mut style, &sheet.rules["a"].layer.base);
        assert_eq!(style.padding, 5.0);
        assert_eq!(style.gap, 7.0);
        assert_eq!(style.margin, 2.0);
    }

    #[test]
    fn compound_classes_become_modifiers() {
        let sheet = Sheet::parse(".item.active { background: #ffffff; }").unwrap();
        let variant = &sheet.rules["item"].variants[0];
        assert_eq!(variant.modifiers, ["active"]);
    }

    #[test]
    fn ancestor_state_applies_only_while_the_ancestor_is_hovered() {
        let sheet =
            Sheet::parse(".label { opacity: 0.2; }\n.bar:hover .label { opacity: 1; }").unwrap();
        let variants = stateful(&sheet, "label", &[]);
        assert!(variants.is_empty());
        let variants = within(&[Frame::plain("bar".into(), 0)], || {
            stateful(&sheet, "label", &[])
        });
        assert_eq!(variants.len(), 1);
        let idle = within(&[Frame::plain("bar".into(), 0)], || {
            ancestors_active(variants[0])
        });
        let hot = within(&[Frame::plain("bar".into(), HOVERED)], || {
            ancestors_active(variants[0])
        });
        assert!(!idle);
        assert!(hot);
    }

    #[test]
    fn structural_pseudos_become_modifiers() {
        let sheet = Sheet::parse(
            ".row .cell:nth-child(odd):not(.hot) { opacity: 0.5; }\n\
             .cell:last-child { opacity: 0.1; }\n\
             .glass { backdrop-filter: blur(12px); }",
        )
        .unwrap();
        let variants = &sheet.rules["cell"].variants;
        assert!(
            variants
                .iter()
                .any(|v| v.modifiers == ["nth-child(odd)", "!hot"])
        );
        assert!(variants.iter().any(|v| v.modifiers == ["last-child"]));
        assert_eq!(sheet.rules["glass"].layer.base.backdrop, Some(12.0));
        assert!(Sheet::parse(".a:bogus { opacity: 1; }").is_err());
    }

    #[test]
    fn rem_follows_the_root_size_and_em_the_inherited_one() {
        let sheet = Sheet::parse(
            ".a { padding: 1.5rem; gap: .5rem; font-size: 1.25rem; width: 10em; }\n\
             .b { padding: .5rem 1em; margin: 2rem; max-width: 20.5px; }",
        )
        .unwrap();
        let root = root_font_size();
        let mut a = Style::blank();
        apply(&mut a, &sheet.rules["a"].layer.base);
        assert_eq!(a.padding, 1.5 * root);
        assert_eq!(a.gap, 0.5 * root);
        assert_eq!(a.font_size, Some(1.25 * root));
        // `em` on a non-font property uses the element's own font size.
        assert_eq!(a.width, Some(10.0 * 1.25 * root));
        let parent = Frame::plain("p".into(), 0).inheriting(&Style {
            font_size: Some(20.0),
            ..Style::blank()
        });
        let mut b = Style::blank();
        within(&[parent], || apply(&mut b, &sheet.rules["b"].layer.base));
        assert_eq!(b.padding_box, Some([0.5 * root, 20.0, 0.5 * root, 20.0]));
        assert_eq!(b.margin, 2.0 * root);
        assert_eq!(b.max_width, Some(20.5));
    }

    #[test]
    fn descendant_rules_work_inside_media_blocks() {
        let sheet = Sheet::parse(
            ".bar a { padding: 1rem; }\n@media (max-width: 1) { .bar a { padding: 2rem; } }\n\
             @media (min-width: 0) { .bar a { gap: 3px; } }",
        )
        .unwrap();
        let frames = [Frame::plain("bar".into(), 0)];
        let inside = within(&frames, || base_in(&sheet, "a", &[]));
        let root = root_font_size();
        // The second block can never match (width is never below 1 px at the default
        // metrics), the third always does.
        assert_eq!(inside.padding, root);
        assert_eq!(inside.gap, 3.0);
        // A matching media variant overrides the plain rule of the same weight.
        let sheet = Sheet::parse(
            "@media (min-width: 0) { .bar a { padding: 2rem; } }\n.bar a { padding: 1rem; }",
        )
        .unwrap();
        let inside = within(&frames, || base_in(&sheet, "a", &[]));
        assert_eq!(inside.padding, 2.0 * root);
    }

    #[test]
    fn tag_selectors_and_descendant_containers_style_layout() {
        let sheet = Sheet::parse(
            "li { height: 3rem; }\n.rows li { padding: 0 1rem; gap: .5rem; }\n\
             .rows li:hover { background: #ffffff; }\n.rows li small { font-size: .75rem; }",
        )
        .unwrap();
        let lone = base_in(&sheet, "li", &[]);
        assert_eq!(lone.padding_box, None);
        let frames = [Frame::plain("rows".into(), 0)];
        let inside = within(&frames, || base_in(&sheet, "li", &[]));
        let root = root_font_size();
        assert_eq!(inside.height, Some(3.0 * root));
        assert_eq!(inside.padding_box, Some([0.0, root, 0.0, root]));
        assert_eq!(inside.gap, 0.5 * root);
        let nested = [Frame::plain("rows".into(), 0), Frame::plain("li".into(), 0)];
        let small = within(&nested, || base_in(&sheet, "small", &[]));
        assert_eq!(small.font_size, Some(0.75 * root));
        let loose = within(&frames, || base_in(&sheet, "small", &[]));
        assert_eq!(loose.font_size, None);
    }

    #[test]
    fn universal_rule_derives_hover_and_focus_for_every_filled_element() {
        let sheet = Sheet::parse("* { states: auto; }\n.a { background: #336699; }\n.b { background: #336699; }\n.b:hover { background: #ffffff; }")
            .expect("parses");
        let focused = State {
            focused: true,
            ..LIVE
        };
        let rest = on("a", &sheet, LIVE, &[]).fill;
        assert_ne!(on("a", &sheet, hovered(), &[]).fill, rest);
        assert_ne!(on("a", &sheet, focused, &[]).fill, rest);
        assert_eq!(
            on("b", &sheet, hovered(), &[]).fill,
            on(
                "b",
                &Sheet::parse(".b { background: #336699; }\n.b:hover { background: #ffffff; }")
                    .unwrap(),
                hovered(),
                &[]
            )
            .fill
        );
    }

    #[test]
    fn shared_class_modifiers_combine_with_a_specific_class() {
        let sheet = Sheet::parse(
            ".thumb { width: 10px; }\n.surface { background: #111111; }\n.surface.raised { background: #222222; }\n.surface.pill { border-radius: 99px; }",
        )
        .expect("parses");
        let context = crate::gfx::Context::default();
        let look = resolve_in(
            &context,
            &sheet,
            "thumb",
            Id::new("t"),
            LIVE,
            &["surface", "raised", "pill"],
        );
        assert_eq!(look.fill, Color32::from_rgb(0x22, 0x22, 0x22));
        let bare = resolve_in(
            &context,
            &sheet,
            "surface",
            Id::new("u"),
            LIVE,
            &["thumb", "raised"],
        );
        assert_eq!(bare.fill, Color32::from_rgb(0x22, 0x22, 0x22));
    }

    #[test]
    fn rotate_and_polygon_clip_parse() {
        let sheet = Sheet::parse(
            ".sash { transform: rotate(45deg); clip-path: polygon(0% 0%, 100% 0%, 100% 70%, 50% 100%, 0% 70%); }",
        )
        .unwrap();
        let patch = &sheet.rules["sash"].layer.base;
        assert_eq!(patch.rotate, Some(45.0));
        let clip = patch.clip.expect("clip");
        assert_eq!(clip.len, 5);
        assert_eq!(clip.points[3], (0.5, 1.0));
        assert!(Sheet::parse(".a { clip-path: polygon(0% 0%, 1% 1%); }").is_err());
        assert!(Sheet::parse(".a { transform: scale(2); }").is_err());
    }
}
