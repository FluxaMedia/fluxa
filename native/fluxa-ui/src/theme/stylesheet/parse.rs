use super::css::{Ancestor, CLASS_WEIGHT, Selector};
use super::*;
use crate::theme::motion::Ease;

impl Sheet {
    pub(super) fn add(
        &mut self,
        selector: Selector,
        query: Option<Query>,
        rank: Rank,
        value: &Value,
        source: Source,
    ) -> Result<(), String> {
        let Selector {
            ancestors,
            name,
            modifiers,
            weight,
        } = selector;
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        };
        let motion = |key: &str| {
            text(key)
                .map(|spec| Animation::parse(&name, &spec))
                .transpose()
        };
        let block = Block {
            query,
            rank: Rank { weight, ..rank },
            source,
            layer: layer_from(&name, value)?,
            transition: text("transition"),
            easing: text("easing")
                .map(|spec| Ease::parse(&spec).ok_or_else(|| format!("{name}.easing: unknown {spec}")))
                .transpose()?,
            animation: motion("animation")?,
            exit: motion("exit")?,
            arrival: text("arrival"),
            reflow: text("reflow"),
            ancestors,
            modifiers,
        };
        let rule = self.rules.entry(name).or_default();
        if block.unconditional()
            && let Some(parent) = text("extends")
        {
            rule.extends = Some(parent);
        }
        rule.blocks.push(block);
        Ok(())
    }

    pub(super) fn add_json(&mut self, root: &Value, problems: &mut Vec<String>) {
        let Some(object) = root.as_object() else {
            problems.push("style sheet must be an object".to_owned());
            return;
        };
        let mut order = 0;
        for (key, value) in object {
            if let Some(name) = key.strip_prefix("@keyframes ") {
                match keyframes(name, value) {
                    Ok(frames) => {
                        self.keyframes.insert(name.trim().to_owned(), frames);
                    }
                    Err(error) => problems.push(error),
                }
                continue;
            }
            let nested = key.starts_with('@').then(|| Query::parse(key)).transpose();
            let query = match nested {
                Ok(query) => query,
                Err(error) => {
                    problems.push(error);
                    continue;
                }
            };
            let single = serde_json::Map::from_iter([(key.clone(), value.clone())]);
            let rules = match (&query, value.as_object()) {
                (Some(_), Some(rules)) => rules,
                (Some(_), None) => {
                    problems.push(format!("{key}: expected an object of rules"));
                    continue;
                }
                (None, _) => &single,
            };
            for (selector, value) in rules {
                let inner = value
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(key, _)| key.starts_with('@'))
                    .map(|(key, value)| (Some(key), value));
                for (key, value) in std::iter::once((None, value)).chain(inner) {
                    order += 1;
                    let rank = Rank {
                        order,
                        ..Rank::default()
                    };
                    let added = Selector::from_key(selector).and_then(|target| {
                        let query =
                            key.map_or(Ok(query.clone()), |key| Query::parse(key).map(Some))?;
                        let source = Source {
                            selector: selector.clone(),
                            ..Source::default()
                        };
                        self.add(target, query, rank, value, source)
                    });
                    if let Err(error) = added {
                        problems.push(error);
                    }
                }
            }
        }
    }
}

impl Selector {
    fn from_key(text: &str) -> Result<Self, String> {
        let mut parts: Vec<&str> = text.split_whitespace().collect();
        let last = parts.pop().ok_or("empty selector")?;
        let (name, modifiers) = match last.split_once('[') {
            Some((name, rest)) => (
                name,
                rest.strip_suffix(']')
                    .ok_or_else(|| format!("{text}: missing ]"))?
                    .split(',')
                    .map(|modifier| modifier.trim().to_owned())
                    .collect(),
            ),
            None => (last, Vec::new()),
        };
        let (name, modifiers) = match name {
            "chip.selected" => ("chip", vec!["selected".to_owned()]),
            other => (super::canonical(other), modifiers),
        };
        let ancestors: Vec<Ancestor> = parts
            .into_iter()
            .map(|part| {
                let (class, state) = match part.split_once(':') {
                    Some((class, state)) => (class, css::known_state(state)),
                    None => (part, None),
                };
                Ancestor {
                    classes: vec![super::canonical(class).to_owned()],
                    state,
                    child: false,
                }
            })
            .collect();
        let weight = (ancestors.len() + modifiers.len() + 1) as u32 * CLASS_WEIGHT;
        Ok(Self {
            ancestors,
            name: name.to_owned(),
            modifiers,
            weight,
        })
    }
}

const PROPERTIES: &[&str] = &[
    "align",
    "align-self",
    "column-gap",
    "flex-shrink",
    "flex-wrap",
    "filter",
    "font-family",
    "font-style",
    "picture",
    "background-size",
    "background-position",
    "background-repeat",
    "letter-spacing",
    "object-fit",
    "text-decoration",
    "text-overflow",
    "visibility",
    "white-space",
    "line-clamp",
    "line-height",
    "row-gap",
    "text-transform",
    "animation",
    "arrival",
    "reflow",
    "aspect",
    "backdrop",
    "bleed",
    "border",
    "bottom",
    "left",
    "position",
    "right",
    "top",
    "z-index",
    "border-top-color",
    "border-top-width",
    "border-right-color",
    "border-right-width",
    "border-bottom-color",
    "border-bottom-width",
    "border-left-color",
    "border-left-width",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
    "column-width",
    "container-type",
    "container-name",
    "grid-template-columns",
    "grid-template-rows",
    "grid-template-areas",
    "grid-auto-columns",
    "grid-auto-rows",
    "grid-auto-flow",
    "grid-column",
    "grid-row",
    "grid-area",
    "justify-items",
    "justify-self",
    "content",
    "dash",
    "flex-basis",
    "columns",
    "direction",
    "display",
    "easing",
    "exit",
    "extends",
    "fill",
    "flex-fill",
    "font-size",
    "gap",
    "gradient",
    "height",
    "inset",
    "justify",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "margin-top",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "opacity",
    "order",
    "outline",
    "overflow",
    "overlap",
    "padding",
    "padding-bottom",
    "padding-left",
    "padding-right",
    "padding-top",
    "place",
    "radius",
    "scale",
    "shadow",
    "states",
    "stroke",
    "text",
    "text-align",
    "transition",
    "translate",
    "width",
];

pub(super) fn property_names() -> impl Iterator<Item = &'static str> {
    PROPERTIES.iter().copied().chain([
        "margin",
        "border-style",
        "flex",
        "border-top",
        "border-right",
        "border-bottom",
        "border-left",
        "-webkit-line-clamp",
        "background",
        "color",
        "border-radius",
        "border-color",
        "border-width",
        "flex-direction",
        "flex-grow",
        "align-items",
        "justify-content",
        "box-shadow",
        "aspect-ratio",
        "font-weight",
        "backdrop-filter",
        "transform",
        "clip-path",
    ])
}

pub(super) fn is_property(name: &str) -> bool {
    PROPERTIES.contains(&name)
}

pub(super) fn check(props: &serde_json::Map<String, Value>) -> Result<(), String> {
    let value = Value::Object(props.clone());
    parse_patch("", &value).map_err(|error| error.trim_start_matches('.').to_owned())?;
    for spec in ["animation", "exit"]
        .iter()
        .filter_map(|key| value.get(*key).and_then(Value::as_str))
    {
        Animation::parse("", spec)?;
    }
    Ok(())
}

impl Query {
    pub(super) fn parse(key: &str) -> Result<Self, String> {
        let body = key.trim_start_matches('@');
        if body.contains('&') {
            return body
                .split('&')
                .map(Query::parse)
                .collect::<Result<_, _>>()
                .map(Query::All);
        }
        if let Some(width) = body.strip_prefix("min-width:") {
            return Ok(Query::MinWidth(number(key, width)?));
        }
        if let Some(width) = body.strip_prefix("max-width:") {
            return Ok(Query::MaxWidth(number(key, width)?));
        }
        if let Some(height) = body.strip_prefix("min-height:") {
            return Ok(Query::MinHeight(number(key, height)?));
        }
        if let Some(height) = body.strip_prefix("max-height:") {
            return Ok(Query::MaxHeight(number(key, height)?));
        }
        if let Some(input) = body.strip_prefix("input:") {
            return match input {
                "touch" | "pointer" | "focus" => Ok(Query::Input(input.to_owned())),
                other => Err(format!("{key}: unknown input {other}")),
            };
        }
        if let Some(form) = body.strip_prefix("form:") {
            return match form {
                "mobile" | "desktop" | "tv" => Ok(Query::Form(form.to_owned())),
                other => Err(format!("{key}: unknown form {other}")),
            };
        }
        if let Some(theme) = body.strip_prefix("theme:") {
            return Ok(Query::Theme(theme.to_owned()));
        }
        if let Some(flag) = body.strip_prefix("pref:") {
            return Ok(Query::Pref(flag.to_owned()));
        }
        if let Some(side) = body.strip_prefix("orientation:") {
            return match side {
                "portrait" | "landscape" => Ok(Query::Orientation(side.to_owned())),
                other => Err(format!("{key}: unknown orientation {other}")),
            };
        }
        if let Some(wanted) = body.strip_prefix("prefers-reduced-motion:") {
            return match wanted {
                "reduce" => Ok(Query::ReducedMotion(true)),
                "no-preference" => Ok(Query::ReducedMotion(false)),
                other => Err(format!("{key}: unknown motion preference {other}")),
            };
        }
        if let Some(scheme) = body.strip_prefix("prefers-color-scheme:") {
            return match scheme {
                "dark" => Ok(Query::Scheme(true)),
                "light" => Ok(Query::Scheme(false)),
                other => Err(format!("{key}: unknown color scheme {other}")),
            };
        }
        match body {
            "mobile" | "desktop" | "tv" => Ok(Query::Platform(body.to_owned())),
            "compact" | "medium" | "expanded" => Ok(Query::Window(body.to_owned())),
            "android" | "ios" => Ok(Query::Os(body.to_owned())),
            _ => Err(format!("{key}: unknown media query")),
        }
    }
}

fn is_math(text: &str) -> bool {
    ["calc(", "min(", "max(", "clamp("]
        .iter()
        .any(|name| text.trim_start().starts_with(name))
}

fn number(key: &str, text: &str) -> Result<f32, String> {
    text.trim()
        .trim_end_matches("px")
        .parse()
        .map_err(|_| format!("{key}: expected a number"))
}

pub(super) fn keyframes(name: &str, value: &Value) -> Result<Vec<(f32, Patch)>, String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("@keyframes {name}: expected an object"))?;
    let mut frames = Vec::new();
    for (stop, patch) in object {
        let at = match stop.as_str() {
            "from" => 0.0,
            "to" => 1.0,
            percent => number(name, percent.trim_end_matches('%'))? / 100.0,
        };
        frames.push((at, parse_patch(name, patch)?));
    }
    frames.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(frames)
}

impl Animation {
    fn parse(rule: &str, spec: &str) -> Result<Self, String> {
        let mut animation = Animation {
            name: String::new(),
            duration: 1.0,
            pace: None,
            delay: 0.0,
            easing: Ease::Token,
            infinite: false,
            alternate: false,
        };
        let mut times = 0;
        if spec.trim() == "none" {
            animation.name = "none".to_owned();
            return Ok(animation);
        }
        for word in top_level(spec, ' ') {
            if let Some(easing) = Ease::parse(&word) {
                animation.easing = easing;
                continue;
            }
            match word.as_str() {
                "infinite" => animation.infinite = true,
                "alternate" => animation.alternate = true,
                "fast" | "normal" | "slow" => animation.pace = Some(word),
                other => {
                    let time = if let Some(ms) = other.strip_suffix("ms") {
                        Some(number(rule, ms)? / 1000.0)
                    } else if let Some(seconds) = other.strip_suffix('s') {
                        Some(number(rule, seconds)?)
                    } else {
                        None
                    };
                    if let Some(time) = time {
                        match times {
                            0 => animation.duration = time,
                            _ => animation.delay = time,
                        }
                        times += 1;
                    } else if animation.name.is_empty() {
                        animation.name = other.to_owned();
                    } else {
                        return Err(format!("{rule}.animation: unexpected {other}"));
                    }
                }
            }
        }
        if animation.name.is_empty() {
            return Err(format!("{rule}.animation: missing keyframes name"));
        }
        Ok(animation)
    }
}

fn layer_from(rule: &str, value: &Value) -> Result<Layer, String> {
    let state = |key: &str| {
        value
            .get(key)
            .map(|nested| parse_patch(rule, nested))
            .transpose()
            .map(Option::unwrap_or_default)
    };
    Ok(Layer {
        base: parse_patch(rule, value)?,
        hover: state("hover")?,
        pressed: state("pressed")?,
        focused: state("focused")?,
        selected: state("selected")?,
        disabled: state("disabled")?,
    })
}

pub(super) fn parse_patch(rule: &str, value: &Value) -> Result<Patch, String> {
    let paint = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(|text| {
                parse_paint(text)
                    .filter(known_paint)
                    .ok_or_else(|| format!("{rule}.{key}: bad color {text}"))
            })
            .transpose()
    };
    let view = |key: &str, unit: &str| -> Option<f32> {
        let text = value.get(key)?.as_str()?.strip_suffix(unit)?;
        text.trim()
            .parse::<f32>()
            .ok()
            .map(|percent| percent / 100.0)
    };
    let length = |key: &str| -> Result<Option<Length>, String> {
        value.get(key).map_or(Ok(None), |raw| {
            if let Some(text) = raw.as_str().filter(|text| {
                text.ends_with("vw") || text.ends_with("vh") || text.ends_with('%') || is_math(text)
            }) {
                let relative = match key {
                    "width" => !text.ends_with("vh"),
                    "height" => !text.ends_with("vw"),
                    "min-width" | "max-width" | "min-height" | "max-height" => !text.ends_with('%'),
                    _ => false,
                };
                return match relative {
                    true => Ok(None),
                    false => Err(format!("{rule}.{key}: {text} is not supported here")),
                };
            }
            Length::parse(raw).map(Some).ok_or_else(|| {
                format!("{rule}.{key}: expected a px number or a space token like \"s12\"")
            })
        })
    };
    let calc = |key: &str| -> Result<u32, String> {
        match value
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| is_math(text))
        {
            Some(text) => super::math::Expr::parse(text)
                .map(super::math::intern)
                .ok_or_else(|| format!("{rule}.{key}: cannot parse {text}")),
            None => Ok(0),
        }
    };
    let bound = |key: &str| -> Result<u32, String> {
        let Some(text) = value.get(key).and_then(Value::as_str) else {
            return Ok(0);
        };
        if !(text.ends_with("vw") || text.ends_with("vh") || is_math(text)) {
            return Ok(0);
        }
        super::math::Expr::parse(text)
            .map(super::math::intern)
            .ok_or_else(|| format!("{rule}.{key}: cannot parse {text}"))
    };
    let gradient = match value.get("gradient").and_then(Value::as_str) {
        Some(text) => Some(parse_gradient(rule, text)?),
        None => None,
    };
    let mut more_shadows: [Option<super::GlowSpec>; 2] = Default::default();
    let shadow = match value.get("shadow").and_then(Value::as_str) {
        Some(text) => {
            let layers = split_commas(text);
            if layers.len() > 3 {
                return Err(format!("{rule}.shadow: at most 3 shadows are drawn"));
            }
            for (slot, layer) in more_shadows.iter_mut().zip(&layers[1..]) {
                *slot = Some(parse_shadow(rule, layer)?);
            }
            Some(parse_shadow(rule, layers[0])?)
        }
        None => None,
    };
    for key in [
        "opacity", "scale", "order", "dash", "z-index", "grow", "flex-shrink", "line-clamp", "flex-fill", "stretch", "squash", "magnify", "reach",
        "backdrop", "rotate", "weight",
    ] {
        if let Some(found) = value.get(key).filter(|found| !found.is_number()) {
            return Err(format!("{rule}.{key}: expected a number, got {found}"));
        }
    }
    if let Some(found) = value
        .get("outline")
        .filter(|found| !matches!(found.as_str(), Some("none" | "auto")))
    {
        return Err(format!("{rule}.outline: expected none or auto, got {found}"));
    }
    let custom: Vec<(String, String)> = value
        .get("vars")
        .and_then(Value::as_object)
        .map(|object| {
            object
                .iter()
                .filter_map(|(name, raw)| Some((name.clone(), raw.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    let clip = match value.get("clip").and_then(Value::as_str) {
        Some(text) => Some(parse_clip(rule, text)?),
        None => None,
    };
    let word = |key: &str| value.get(key).and_then(Value::as_str);
    let unknown = |key: &str, found: &str| format!("{rule}.{key}: unknown {found}");
    let line_height = match value.get("line-height") {
        None => None,
        Some(Value::Number(number)) => number.as_f64().map(|n| super::LineHeight::Times(n as f32)),
        Some(found) => {
            let text = found.as_str().unwrap_or_default();
            let parsed = |suffix: &str| text.strip_suffix(suffix)?.trim().parse::<f32>().ok();
            Some(if text == "normal" {
                super::LineHeight::Times(1.2)
            } else if let Some(px) = parsed("px") {
                super::LineHeight::Px(px)
            } else if let Some(percent) = parsed("%") {
                super::LineHeight::Times(percent / 100.0)
            } else {
                return Err(unknown("line-height", text));
            })
        }
    };
    let casing = match word("text-transform") {
        None => None,
        Some("none") => Some(super::Casing::Keep),
        Some("uppercase") => Some(super::Casing::Upper),
        Some("lowercase") => Some(super::Casing::Lower),
        Some("capitalize") => Some(super::Casing::Title),
        Some(other) => return Err(unknown("text-transform", other)),
    };
    let align_self = match word("align-self") {
        None => None,
        Some("start" | "flex-start") => Some(super::Alignment::Start),
        Some("center") => Some(super::Alignment::Center),
        Some("end" | "flex-end") => Some(super::Alignment::End),
        Some("stretch") => Some(super::Alignment::Stretch),
        Some(other) => return Err(unknown("align-self", other)),
    };
    let wrap = match word("flex-wrap") {
        None => None,
        Some("wrap") => Some(true),
        Some("nowrap") => Some(false),
        Some(other) => return Err(unknown("flex-wrap", other)),
    };
    let flag = |key: &str, off: &str, on: &str| -> Result<Option<bool>, String> {
        match word(key) {
            None => Ok(None),
            Some(found) if found == off => Ok(Some(false)),
            Some(found) if found == on => Ok(Some(true)),
            Some(other) => Err(unknown(key, other)),
        }
    };
    let (mut underline, mut strike) = (None, None);
    if let Some(words) = word("text-decoration") {
        (underline, strike) = (Some(false), Some(false));
        for found in words.split_whitespace() {
            match found {
                "none" | "solid" => {}
                "underline" => underline = Some(true),
                "line-through" => strike = Some(true),
                other => return Err(unknown("text-decoration", other)),
            }
        }
    }
    let fit = match word("object-fit") {
        None => None,
        Some("cover") => Some(super::Fit::Cover),
        Some("contain") => Some(super::Fit::Contain),
        Some("fill") => Some(super::Fit::Fill),
        Some(other) => return Err(unknown("object-fit", other)),
    };
    let tracking = match word("letter-spacing") {
        Some("normal") => Some(Length::Px(0.0)),
        _ => length("letter-spacing")?,
    };
    let italic = match word("font-style") {
        None => None,
        Some("italic" | "oblique") => Some(true),
        Some("normal") => Some(false),
        Some(other) => return Err(unknown("font-style", other)),
    };
    let (tone, layers) = match value.get("filter").and_then(Value::as_str) {
        Some(text) => {
            let (tone, layers) = parse_filter(rule, text)?;
            (Some(tone), Some(layers))
        }
        None => (None, None),
    };
    let letter = super::Lettering {
        italic,
        tone,
        line_height,
        casing,
        tracking: None,
        family: word("font-family").map(super::interned),
        underline,
        strike,
        nowrap: flag("white-space", "normal", "nowrap")?,
        invisible: flag("visibility", "visible", "hidden")?,
    };
    let absolute = match word("position") {
        None => None,
        Some("absolute") => Some(true),
        Some("relative" | "static") => Some(false),
        Some(other) => return Err(unknown("position", other)),
    };
    let picture = match word("picture") {
        None => None,
        Some("none") => Some(""),
        Some(text) => {
            let url = text
                .strip_prefix("url(")
                .and_then(|rest| rest.strip_suffix(')'))
                .map(|url| url.trim_matches(['"', '\'']))
                .filter(|url| url.starts_with("file://"))
                .ok_or_else(|| format!("{rule}.background-image: only a skin's own files, got {text}"))?;
            Some(interned(url))
        }
    };
    let container = match word("container-type") {
        None => None,
        Some("inline-size" | "size") => Some(true),
        Some("normal") => Some(false),
        Some(other) => return Err(unknown("container-type", other)),
    };
    let content = match value.get("content").and_then(Value::as_str) {
        None | Some("none" | "normal") => None,
        Some(text) => {
            let quoted = ['"', '\'']
                .iter()
                .find_map(|&quote| text.strip_prefix(quote)?.strip_suffix(quote))
                .ok_or_else(|| format!("{rule}.content: expected a quoted string, got {text}"))?;
            Some(interned(quoted))
        }
    };
    Ok(Patch {
        container,
        container_name: word("container-name").map(interned),
        layers,
        grid: {
            let rule = |key: &str| word(key).map(interned);
            crate::skin::grid::GridRules {
                display: word("display").map(|display| display == "grid"),
                columns: rule("grid-template-columns"),
                rows: rule("grid-template-rows"),
                areas: rule("grid-template-areas"),
                auto_columns: rule("grid-auto-columns"),
                auto_rows: rule("grid-auto-rows"),
                flow: rule("grid-auto-flow"),
                column: rule("grid-column"),
                row: rule("grid-row"),
                area: rule("grid-area"),
                justify_items: rule("justify-items"),
                justify_self: rule("justify-self"),
            }
        },
        content,
        picture,
        picture_size: word("background-size").map(interned),
        picture_at: word("background-position").map(interned),
        picture_repeat: word("background-repeat").map(interned),
        dash: value.get("dash").and_then(Value::as_f64).map(|dash| dash as f32),
        absolute,
        more_shadows,
        offsets: [
            length("top")?,
            length("right")?,
            length("bottom")?,
            length("left")?,
        ],
        z: value
            .get("z-index")
            .and_then(Value::as_f64)
            .map(|z| z as i32),
        corners: [
            length("border-top-left-radius")?,
            length("border-top-right-radius")?,
            length("border-bottom-right-radius")?,
            length("border-bottom-left-radius")?,
        ],
        side_widths: [
            length("border-top-width")?,
            length("border-right-width")?,
            length("border-bottom-width")?,
            length("border-left-width")?,
        ],
        side_colors: [
            paint("border-top-color")?,
            paint("border-right-color")?,
            paint("border-bottom-color")?,
            paint("border-left-color")?,
        ],
        letter,
        tracking,
        fit,
        ellipsis: flag("text-overflow", "clip", "ellipsis")?,
        align_self,
        wrap,
        lines: value
            .get("line-clamp")
            .and_then(Value::as_f64)
            .map(|lines| lines as u32),
        shrink: value
            .get("flex-shrink")
            .and_then(Value::as_f64)
            .map(|shrink| shrink as f32),
        row_gap: length("row-gap")?,
        column_gap: length("column-gap")?,
        vars: super::scoped::intern(custom),
        deferred: value
            .get("deferred")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|pair| Some((pair[0].as_str()?.to_owned(), pair[1].as_str()?.to_owned())))
            .collect(),
        auto_states: match value.get("states").and_then(Value::as_str) {
            Some("auto") => Some(true),
            Some("none") => Some(false),
            Some(other) => {
                return Err(format!(
                    "{rule}.states: expected auto or none, found {other}"
                ));
            }
            None => None,
        },
        gradient,
        shadow,
        clip,
        clips_children: match value.get("overflow").and_then(Value::as_str) {
            Some("hidden") => Some(true),
            Some("visible") => Some(false),
            Some(other) => {
                return Err(format!(
                    "{rule}.overflow: expected hidden or visible, found {other}"
                ));
            }
            None => None,
        },
        rotate: value
            .get("rotate")
            .and_then(Value::as_f64)
            .map(|degrees| degrees as f32),
        translate: value.get("translate").and_then(Value::as_array).map(|parts| {
            std::array::from_fn(|i| parts.get(i).and_then(Value::as_f64).unwrap_or(0.0) as f32)
        }),
        margin_sides: [
            length("margin-top")?,
            length("margin-right")?,
            length("margin-bottom")?,
            length("margin-left")?,
        ],
        width: length("width")?,
        width_vw: view("width", "vw"),
        width_pct: view("width", "%"),
        height_pct: view("height", "%"),
        width_calc: calc("width")?,
        height_calc: calc("height")?,
        column_width: length("column-width")?,
        basis: length("flex-basis")?,
        columns: value
            .get("columns")
            .and_then(|columns| match columns {
                Value::String(text) => text.trim().parse::<u32>().ok(),
                other => other.as_f64().map(|columns| columns as u32),
            })
            .filter(|columns| *columns > 0),
        height_vh: view("height", "vh"),
        overlap_vh: view("overlap", "vh"),
        height: length("height")?,
        weight: value
            .get("weight")
            .and_then(Value::as_f64)
            .map(|v| v as f32),
        aspect: value
            .get("aspect")
            .and_then(Value::as_f64)
            .filter(|ratio| *ratio > 0.0)
            .map(|v| v as f32),
        stretch: value
            .get("stretch")
            .and_then(Value::as_f64)
            .map(|v| v as f32),
        squash: value
            .get("squash")
            .and_then(Value::as_f64)
            .map(|v| v as f32),
        magnify: value
            .get("magnify")
            .and_then(Value::as_f64)
            .map(|v| v as f32),
        reach: value
            .get("reach")
            .and_then(Value::as_f64)
            .filter(|v| *v > 0.0)
            .map(|v| v as f32),
        backdrop: value
            .get("backdrop")
            .and_then(Value::as_f64)
            .map(|v| v as f32),
        padding: length("padding")?,
        gap: length("gap")?,
        min_width: length("min-width")?,
        max_width: length("max-width")?,
        min_height: length("min-height")?,
        max_height: length("max-height")?,
        bound_calc: [
            bound("min-width")?,
            bound("max-width")?,
            bound("min-height")?,
            bound("max-height")?,
        ],
        font_size: length("font-size")?,
        direction: match value.get("direction").and_then(Value::as_str) {
            Some("row") => Some(super::Direction::Row),
            Some("column") => Some(super::Direction::Column),
            Some(other) => return Err(format!("{rule}.direction: unknown {other}")),
            None => None,
        },
        align: match value.get("align").and_then(Value::as_str) {
            Some("start") => Some(super::Alignment::Start),
            Some("center") => Some(super::Alignment::Center),
            Some("end") => Some(super::Alignment::End),
            Some("stretch") => Some(super::Alignment::Stretch),
            Some(other) => return Err(format!("{rule}.align: unknown {other}")),
            None => None,
        },
        justify: match value.get("justify").and_then(Value::as_str) {
            Some("start") => Some(super::Justify::Start),
            Some("center") => Some(super::Justify::Center),
            Some("end") => Some(super::Justify::End),
            Some("space-between") => Some(super::Justify::SpaceBetween),
            Some("space-around") => Some(super::Justify::SpaceAround),
            Some("space-evenly") => Some(super::Justify::SpaceEvenly),
            Some(other) => return Err(format!("{rule}.justify: unknown {other}")),
            None => None,
        },
        text_center: match value.get("text-align").and_then(Value::as_str) {
            Some("center") => Some(true),
            Some("left" | "start") => Some(false),
            Some(other) => return Err(format!("{rule}.text-align: unknown {other}")),
            None => None,
        },
        place: match value.get("place").and_then(Value::as_str) {
            Some(words) => Some(place(rule, words)?),
            None => None,
        },
        grow: value
            .get("grow")
            .and_then(Value::as_f64)
            .filter(|grow| *grow >= 0.0)
            .map(|grow| grow as f32),
        fill_space: value
            .get("flex-fill")
            .and_then(Value::as_f64)
            .map(|fill| fill > 0.0),
        bleed: value.get("bleed").and_then(Value::as_str).map(side_mask),
        inset: value.get("inset").and_then(Value::as_str).map(side_mask),
        ringless: value
            .get("outline")
            .and_then(Value::as_str)
            .map(|outline| outline == "none"),
        hidden: match value.get("display").and_then(Value::as_str) {
            Some("none" | "hide") => Some(true),
            Some(_) => Some(false),
            None => None,
        },
        padding_box: match value.get("padding_box").and_then(Value::as_array) {
            Some(sides) if sides.len() == 4 => {
                let mut parsed = [Length::Px(0.0); 4];
                for (slot, side) in parsed.iter_mut().zip(sides) {
                    *slot = Length::parse(side)
                        .ok_or_else(|| format!("{rule}.padding: bad value {side}"))?;
                }
                Some(parsed)
            }
            Some(_) => return Err(format!("{rule}.padding: expected 1 to 4 values")),
            None => None,
        },
        padding_sides: [
            length("padding-top")?,
            length("padding-right")?,
            length("padding-bottom")?,
            length("padding-left")?,
        ],
        order: value
            .get("order")
            .and_then(Value::as_f64)
            .map(|order| order as i32),
        opacity: value
            .get("opacity")
            .and_then(Value::as_f64)
            .map(|v| v as f32),
        fill: paint("fill")?,
        text: paint("text")?,
        border: paint("border")?,
        scale: value.get("scale").and_then(Value::as_f64).map(|v| v as f32),
        stroke: match value.get("stroke") {
            Some(Value::String(text)) => Some(match text.as_str() {
                "hairline" => stroke::hairline(),
                "theme.input.focus" => crate::vars::px("input-focus-width"),
                other => return Err(format!("{rule}.stroke: unknown width {other}")),
            }),
            Some(Value::Number(number)) => number.as_f64().map(|width| width as f32),
            Some(_) => return Err(format!("{rule}.stroke: expected a width")),
            None => None,
        },
        radius: match value.get("radius") {
            Some(Value::String(text)) if text == "pill" => Some(Corner::Pill),
            Some(Value::String(text)) if text == "card" => Some(Corner::Card),
            Some(Value::String(text)) if text == "dialog" => Some(Corner::Dialog),
            Some(Value::Number(number)) => number.as_f64().map(|px| Corner::Px(px as f32)),
            Some(_) => return Err(format!("{rule}.radius: expected \"pill\" or a number")),
            None => None,
        },
    })
}

fn top_level(text: &str, separator: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0;
    let mut current = String::new();
    for ch in text.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if c == separator && depth == 0 => {
                parts.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(ch);
    }
    parts.push(current);
    parts
        .into_iter()
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect()
}

fn parse_clip(rule: &str, text: &str) -> Result<Clip, String> {
    let inner = text
        .trim()
        .strip_prefix("polygon(")
        .and_then(|rest| rest.strip_suffix(')'))
        .ok_or_else(|| format!("{rule}.clip-path: expected polygon(...)"))?;
    let mut points = [(0.0, 0.0); MAX_CLIP_POINTS];
    let pairs = top_level(inner, ',');
    if pairs.len() < 3 || pairs.len() > MAX_CLIP_POINTS {
        return Err(format!(
            "{rule}.clip-path: use 3 to {MAX_CLIP_POINTS} points"
        ));
    }
    for (slot, pair) in points.iter_mut().zip(&pairs) {
        let axis = |word: &str| {
            word.strip_suffix('%')
                .unwrap_or(word)
                .parse::<f32>()
                .map(|percent| percent / 100.0)
                .map_err(|_| format!("{rule}.clip-path: bad coordinate {word}"))
        };
        let mut words = pair.split_whitespace();
        let (Some(x), Some(y), None) = (words.next(), words.next(), words.next()) else {
            return Err(format!("{rule}.clip-path: expected \"x% y%\", got {pair}"));
        };
        *slot = (axis(x)?, axis(y)?);
    }
    Ok(Clip {
        points,
        len: pairs.len(),
    })
}

type Filtered = (fluxa_scene::Tone, [Option<super::LayerSpec>; super::LAYERS]);

fn pixels(word: &str) -> Option<f32> {
    word.strip_suffix("px").unwrap_or(word).parse().ok()
}

fn parse_layer(rule: &str, name: &str, argument: &str) -> Result<super::LayerSpec, String> {
    let wrong = || format!("{rule}.filter: bad {name}({argument})");
    if name == "blur" {
        let blur = pixels(argument).filter(|blur| *blur >= 0.0).ok_or_else(wrong)?;
        return Ok(super::LayerSpec {
            offset: [0.0; 2],
            blur,
            shadow: None,
        });
    }
    let mut lengths = Vec::new();
    let mut color = None;
    for word in top_level(argument, ' ') {
        match pixels(&word) {
            Some(length) => lengths.push(length),
            None if color.is_none() => color = Some(parse_paint(&word).ok_or_else(wrong)?),
            None => return Err(wrong()),
        }
    }
    let (Some(color), 2..=3) = (color, lengths.len()) else {
        return Err(wrong());
    };
    Ok(super::LayerSpec {
        offset: [lengths[0], lengths[1]],
        blur: lengths.get(2).copied().unwrap_or(0.0).max(0.0),
        shadow: Some(color),
    })
}

fn parse_filter(rule: &str, text: &str) -> Result<Filtered, String> {
    let mut tone = fluxa_scene::Tone::IDENTITY;
    let mut layers: [Option<super::LayerSpec>; super::LAYERS] = Default::default();
    let mut used = 0;
    if text.trim() == "none" {
        return Ok((tone, layers));
    }
    for call in top_level(text.trim(), ' ') {
        let (name, argument) = call
            .strip_suffix(')')
            .and_then(|call| call.split_once('('))
            .ok_or_else(|| format!("{rule}.filter: expected functions, got {call}"))?;
        let argument = argument.trim();
        if matches!(name, "blur" | "drop-shadow") {
            let slot = layers
                .get_mut(used)
                .ok_or_else(|| format!("{rule}.filter: at most {} blurs and shadows", super::LAYERS))?;
            *slot = Some(parse_layer(rule, name, argument)?);
            used += 1;
            continue;
        }
        let amount = match argument.strip_suffix('%') {
            Some(percent) => percent.parse::<f32>().map(|value| value / 100.0),
            None => argument.strip_suffix("deg").unwrap_or(argument).parse(),
        }
        .map_err(|_| format!("{rule}.filter: bad amount {argument}"))?;
        let step = match name {
            "brightness" => fluxa_scene::Tone::brightness(amount),
            "contrast" => fluxa_scene::Tone::contrast(amount),
            "saturate" => fluxa_scene::Tone::saturate(amount),
            "grayscale" => fluxa_scene::Tone::saturate(1.0 - amount.min(1.0)),
            "sepia" => fluxa_scene::Tone::sepia(amount),
            "invert" => fluxa_scene::Tone::invert(amount),
            "hue-rotate" => fluxa_scene::Tone::hue_rotate(amount),
            "opacity" => fluxa_scene::Tone::opacity(amount),
            other => return Err(format!("{rule}.filter: {other} is not drawn")),
        };
        tone = tone.then(step);
    }
    Ok((tone, layers))
}

fn parse_gradient(rule: &str, text: &str) -> Result<GradientSpec, String> {
    let text = text.trim();
    let (name, inner) = text
        .strip_suffix(')')
        .and_then(|rest| rest.split_once('('))
        .ok_or_else(|| format!("{rule}.gradient: expected a gradient function"))?;
    let mut parts = top_level(inner, ',');
    let mut angle = 180.0;
    let mut sweep = None;
    match name {
        "linear-gradient" => {
            if let Some(first) = parts.first()
                && let Some(direction) = gradient_angle(first)
            {
                angle = direction;
                parts.remove(0);
            }
        }
        "radial-gradient" => {
            sweep = Some(super::Round::Ellipse);
            if let Some(first) = parts.first()
                && matches!(first.trim(), "circle" | "ellipse")
            {
                if first.trim() == "circle" {
                    sweep = Some(super::Round::Circle);
                }
                parts.remove(0);
            }
        }
        "conic-gradient" => {
            sweep = Some(super::Round::Conic);
            angle = 0.0;
            if let Some(first) = parts.first()
                && let Some(from) = first.trim().strip_prefix("from ")
            {
                angle = gradient_angle(from.trim())
                    .ok_or_else(|| format!("{rule}.gradient: bad angle {from}"))?;
                parts.remove(0);
            }
        }
        other => return Err(format!("{rule}.gradient: {other} is not supported")),
    }
    let stops: Vec<_> = parts
        .iter()
        .map(|part| {
            let mut position = None;
            let mut color = None;
            for word in top_level(part, ' ') {
                match word.strip_suffix('%').map(str::parse::<f32>) {
                    Some(Ok(percent)) => position = Some(percent / 100.0),
                    _ => color = Some(word),
                }
            }
            let color = color.ok_or_else(|| format!("{rule}.gradient: stop without a color"))?;
            let paint =
                parse_paint(&color).ok_or_else(|| format!("{rule}.gradient: bad color {color}"))?;
            Ok((position, paint))
        })
        .collect::<Result<_, String>>()?;
    if stops.len() < 2 || stops.len() > super::MAX_GRADIENT_STOPS {
        return Err(format!(
            "{rule}.gradient: use 2 to {} color stops",
            super::MAX_GRADIENT_STOPS
        ));
    }
    Ok(GradientSpec {
        angle,
        sweep,
        stops,
    })
}

fn gradient_angle(word: &str) -> Option<f32> {
    if let Some(degrees) = word.strip_suffix("deg") {
        return degrees.trim().parse().ok();
    }
    let direction = word.strip_prefix("to ")?;
    let mut sorted: Vec<&str> = direction.split_whitespace().collect();
    sorted.sort_unstable();
    Some(match sorted.as_slice() {
        ["top"] => 0.0,
        ["right"] => 90.0,
        ["bottom"] => 180.0,
        ["left"] => 270.0,
        ["right", "top"] => 45.0,
        ["bottom", "right"] => 135.0,
        ["bottom", "left"] => 225.0,
        ["left", "top"] => 315.0,
        _ => return None,
    })
}

fn parse_shadow(rule: &str, text: &str) -> Result<GlowSpec, String> {
    let text = text.trim();
    if text == "none" {
        return Ok(GlowSpec {
            inset: false,
            x: 0.0,
            y: 0.0,
            blur: 0.0,
            spread: 0.0,
            color: Paint::Rgba(Color32::TRANSPARENT),
        });
    }
    let mut lengths = Vec::new();
    let mut color = None;
    let mut inset = false;
    for word in top_level(text, ' ') {
        if word == "inset" {
            inset = true;
            continue;
        }
        match word.trim_end_matches("px").parse::<f32>() {
            Ok(number) => lengths.push(number),
            Err(_) => color = Some(word),
        }
    }
    let color = color.ok_or_else(|| format!("{rule}.shadow: missing color"))?;
    let color = parse_paint(&color).ok_or_else(|| format!("{rule}.shadow: bad color {color}"))?;
    if lengths.len() < 2 || lengths.len() > 4 {
        return Err(format!("{rule}.shadow: expected x y [blur [spread]] color"));
    }
    Ok(GlowSpec {
        inset,
        x: lengths[0],
        y: lengths[1],
        blur: lengths.get(2).copied().unwrap_or(0.0),
        spread: lengths.get(3).copied().unwrap_or(0.0),
        color,
    })
}

fn place(rule: &str, words: &str) -> Result<super::Place, String> {
    let mut place = super::Place {
        vertical: None,
        horizontal: None,
    };
    for word in words.split_whitespace() {
        match word {
            "top" => place.vertical = Some(super::Alignment::Start),
            "bottom" => place.vertical = Some(super::Alignment::End),
            "left" => place.horizontal = Some(super::Alignment::Start),
            "right" => place.horizontal = Some(super::Alignment::End),
            "center" => {
                place.vertical = place.vertical.or(Some(super::Alignment::Center));
                place.horizontal = place.horizontal.or(Some(super::Alignment::Center));
            }
            other => return Err(format!("{rule}.place: unknown {other}")),
        }
    }
    Ok(place)
}

fn side_mask(sides: &str) -> u8 {
    sides.split_whitespace().fold(0, |mask, word| {
        mask | match word {
            "safe" => 0b1111,
            "top" => 0b0001,
            "right" => 0b0010,
            "bottom" => 0b0100,
            "left" => 0b1000,
            _ => 0,
        }
    })
}
