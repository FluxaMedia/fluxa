use super::names::{self, registry};
use super::paint::split_commas;
use super::{Query, math};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

pub(super) const KINDS: [&str; 9] = [
    "row", "column", "stack", "grid", "text", "icon", "image", "scroll", "spacer",
];

const STATES: [&'static str; 8] = [
    "hover", "pressed", "focused", "selected", "disabled", "focus", "active", "checked",
];

fn state_name(state: &'static str) -> &'static str {
    match state {
        "focus" => "focused",
        "active" => "pressed",
        "checked" => "selected",
        other => other,
    }
}

fn property_name(name: &str) -> &str {
    match name {
        "background" | "background-color" => "fill",
        "color" => "text",
        "border-radius" => "radius",
        "border-color" => "border",
        "border-width" => "stroke",
        "flex-direction" => "direction",
        "align-items" => "align",
        "justify-content" => "justify",
        "box-shadow" => "shadow",
        other => other,
    }
}

fn property_value(name: &str, value: String) -> String {
    match (name, value.as_str()) {
        ("radius", v) => match v.trim_end_matches("px").parse::<f64>() {
            Ok(px) if px >= 500.0 => "pill".to_owned(),
            _ => value,
        },
        ("align" | "justify", "flex-start") => "start".to_owned(),
        ("align" | "justify", "flex-end") => "end".to_owned(),
        ("direction", "row-reverse" | "column-reverse") => value,
        _ => value,
    }
}

pub(super) type RootLayer = (Vec<String>, Vec<(String, String)>);

pub(super) struct Entry {
    pub(super) at: usize,
    pub(super) query: Option<String>,
    pub(super) selector: Selector,
    pub(super) important: bool,
    pub(super) value: Value,
    pub(super) state: Option<&'static str>,
    pub(super) text: String,
    pub(super) declared: std::sync::Arc<[(String, String)]>,
}

#[derive(Default)]
pub(super) struct Parsed {
    pub(super) entries: Vec<Entry>,
    pub(super) keyframes: Vec<(String, Value, usize)>,
    pub(super) motion: Map<String, Value>,
    pub(super) problems: Vec<(usize, String)>,
}

pub(super) fn root_layers(text: &str) -> Vec<RootLayer> {
    let text = strip_comments(text);
    let mut layers = Vec::new();
    let mut ignored = Vec::new();
    for (prelude, body) in blocks(&text, &text, &mut ignored) {
        if is_root(prelude) {
            layers.push((Vec::new(), custom_properties(&text, body)));
        } else if let Some(query) = prelude.strip_prefix("@media") {
            let Ok(keys) = media_keys(query) else {
                continue;
            };
            for (inner, inner_body) in blocks(&text, body, &mut ignored) {
                if is_root(inner) {
                    layers.push((keys.clone(), custom_properties(&text, inner_body)));
                }
            }
        }
    }
    layers
}

/// `:root` and `html` both address the document root.
fn is_root(prelude: &str) -> bool {
    matches!(prelude, ":root" | "html")
}

/// The root's custom properties, plus its `font-size`, which every `rem`
/// measures against (stored as `--root-font-size`).
fn custom_properties(text: &str, body: &str) -> Vec<(String, String)> {
    declarations(text, body, &mut Vec::new())
        .into_iter()
        .filter_map(|(name, value, _)| match name.strip_prefix("--") {
            Some(custom) => usable_token(custom, &value)
                .is_ok()
                .then(|| (custom.to_owned(), value)),
            None => (name == "font-size").then(|| ("root-font-size".to_owned(), value)),
        })
        .collect()
}

fn usable_token(name: &str, value: &str) -> Result<(), String> {
    if refers_to_itself(name, value) {
        return Err(format!("--{name} refers to itself"));
    }
    match registry().token(name) {
        Some(token) => token.check(value),
        None => Ok(()),
    }
}

fn refers_to_itself(name: &str, value: &str) -> bool {
    value
        .trim()
        .strip_prefix("var(--")
        .and_then(|rest| rest.strip_suffix(')'))
        == Some(name)
}

pub(super) fn definitions(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let text = strip_comments(text);
    let mut ignored = Vec::new();
    blocks(&text, &text, &mut ignored)
        .into_iter()
        .filter(|(prelude, _)| is_definition(prelude))
        .map(|(prelude, body)| {
            let fields = declarations(&text, body, &mut Vec::new())
                .into_iter()
                .map(|(name, value, _)| (name, value))
                .collect();
            (prelude.to_owned(), fields)
        })
        .collect()
}

fn is_definition(prelude: &str) -> bool {
    prelude.starts_with("@property ") || prelude.starts_with("@part ")
}

fn bare_tags(selector: &str) -> impl Iterator<Item = &str> {
    selector
        .split(|ch: char| ch.is_whitespace() || ch == '>')
        .filter(|part| part.starts_with(|ch: char| ch.is_ascii_alphabetic()))
        .map(|part| part.split(['.', ':', '[']).next().unwrap_or_default())
}

pub(super) fn tags(text: &str) -> HashSet<String> {
    let text = strip_comments(text);
    let mut ignored = Vec::new();
    let mut found = HashSet::new();
    let mut note = |selectors: &str| {
        for selector in split_commas(selectors) {
            found.extend(bare_tags(selector).map(str::to_owned));
        }
    };
    for (prelude, body) in blocks(&text, &text, &mut ignored) {
        if prelude.starts_with("@media") {
            for (inner, _) in blocks(&text, body, &mut Vec::new()) {
                note(inner);
            }
        } else if !prelude.starts_with('@') {
            note(prelude);
        }
    }
    found
}

fn expand(selector: &str) -> Vec<String> {
    let spaced = selector.replace('>', " > ");
    let mut whole = vec![String::new()];
    for part in split_top(&spaced) {
        let (base, pseudos) = split_pseudos(part);
        let mut choices = vec![part.to_owned()];
        if let Some((found, classes)) = registry().part(base) {
            let states: String = pseudos.iter().map(|pseudo| format!(":{pseudo}")).collect();
            let plain = classes.is_empty() && states.is_empty();
            choices.extend(
                found
                    .matches
                    .iter()
                    .filter(|target| plain || !target.contains(':'))
                    .map(|target| format!("{target}{classes}{states}"))
                    .filter(|choice| choice != part),
            );
        }
        whole = whole
            .iter()
            .flat_map(|before| {
                choices
                    .iter()
                    .map(move |choice| format!("{before} {choice}").trim_start().to_owned())
            })
            .collect();
    }
    whole
}

#[derive(Default)]
pub(super) struct Variables {
    fixed: HashMap<String, String>,
    dynamic: HashSet<String>,
}

impl Variables {
    pub(super) fn collect(texts: &[&str]) -> Self {
        let mut fixed = HashMap::new();
        let mut dynamic: HashSet<String> = fluxa_theme::user::active_vars()
            .into_iter()
            .map(|(name, _)| names::current(&name).to_owned())
            .collect();
        for text in texts {
            let text = strip_comments(text);
            let mut ignored = Vec::new();
            for (prelude, body) in blocks(&text, &text, &mut ignored) {
                if is_root(prelude) {
                    fixed.extend(custom_properties(&text, body));
                } else if prelude.starts_with("@keyframes") || is_definition(prelude) {
                    continue;
                } else if prelude.starts_with('@') {
                    for (_, inner) in blocks(&text, body, &mut ignored) {
                        dynamic.extend(
                            custom_properties(&text, inner)
                                .into_iter()
                                .map(|(name, _)| name),
                        );
                    }
                } else {
                    dynamic.extend(
                        declarations(&text, body, &mut ignored)
                            .into_iter()
                            .filter_map(|(name, ..)| name.strip_prefix("--").map(str::to_owned)),
                    );
                }
            }
        }
        loop {
            let tainted: Vec<String> = fixed
                .iter()
                .filter(|(name, value)| {
                    !dynamic.contains(*name) && references(value).any(|used| dynamic.contains(used))
                })
                .map(|(name, _)| name.clone())
                .collect();
            if tainted.is_empty() {
                break;
            }
            dynamic.extend(tainted);
        }
        Self { fixed, dynamic }
    }

    fn deferred(&self, value: &str) -> bool {
        references(value).any(|name| {
            self.dynamic.contains(name)
                || !self.fixed.contains_key(name) && crate::vars::raw(name).is_some()
        })
    }
}

fn references(value: &str) -> impl Iterator<Item = &str> {
    value.match_indices("var(--").map(|(at, open)| {
        let name = &value[at + open.len()..];
        name.split([',', ')']).next().unwrap_or_default().trim()
    })
}

pub(super) fn parse(text: &str, vars: &Variables, guest: bool) -> Parsed {
    let text = strip_comments(text);
    let text = text.as_str();
    let mut parsed = Parsed::default();
    let mut problems = Vec::new();
    for (prelude, body) in blocks(text, text, &mut problems) {
        let at = offset(text, prelude);
        if is_root(prelude) {
            root_problems(text, body, guest, &mut problems);
            for (name, value, _) in declarations(text, body, &mut problems) {
                if let Some(pace) = name.strip_prefix("motion-") {
                    parsed.motion.insert(pace.to_owned(), Value::String(value));
                }
            }
        } else if is_definition(prelude) {
            if guest && !registry().defines(prelude) {
                problems.push((at, format!("{prelude}: only the app can define these")));
            }
        } else if let Some(name) = prelude.strip_prefix("@keyframes") {
            let mut frames = Map::new();
            for (stops, frame) in blocks(text, body, &mut problems) {
                let [(props, _), _] = checked(text, frame, vars, &mut problems);
                for stop in stops.split(',') {
                    frames.insert(stop.trim().to_owned(), Value::Object(props.clone()));
                }
            }
            parsed
                .keyframes
                .push((name.trim().to_owned(), Value::Object(frames), at));
        } else if let Some(query) = prelude.strip_prefix("@container") {
            let Some(wanted) = container_keys(query) else {
                problems.push((
                    offset(text, prelude),
                    format!("@container: expected a width or height condition, got {query}"),
                ));
                continue;
            };
            for (selectors, rule) in blocks(text, body, &mut problems) {
                let from = parsed.entries.len();
                add_rule(
                    &mut parsed.entries,
                    text,
                    &[],
                    (selectors, rule),
                    vars,
                    guest,
                    &mut problems,
                );
                for entry in &mut parsed.entries[from..] {
                    entry.selector.modifiers.extend_from_slice(&wanted);
                }
            }
        } else if let Some(condition) = prelude.strip_prefix("@supports") {
            if !supports(condition, vars) {
                continue;
            }
            for (selectors, rule) in blocks(text, body, &mut problems) {
                add_rule(
                    &mut parsed.entries,
                    text,
                    &[],
                    (selectors, rule),
                    vars,
                    guest,
                    &mut problems,
                );
            }
        } else if let Some(query) = prelude.strip_prefix('@') {
            let keys = match media_keys(query.strip_prefix("media").unwrap_or(query)) {
                Ok(keys) => keys,
                Err(error) => {
                    problems.push((at, error));
                    continue;
                }
            };
            for (selectors, rule) in blocks(text, body, &mut problems) {
                if is_root(selectors) {
                    root_problems(text, rule, guest, &mut problems);
                } else {
                    add_rule(
                        &mut parsed.entries,
                        text,
                        &keys,
                        (selectors, rule),
                        vars,
                        guest,
                        &mut problems,
                    );
                }
            }
        } else {
            add_rule(
                &mut parsed.entries,
                text,
                &[],
                (prelude, body),
                vars,
                guest,
                &mut problems,
            );
        }
    }
    parsed.problems = problems;
    parsed
}

fn container_keys(query: &str) -> Option<Vec<String>> {
    let query = query.trim();
    let (name, query) = query.split_at(query.find('(')?);
    let name = name.trim();
    let prefix = if name.is_empty() {
        String::new()
    } else {
        format!("{name}/")
    };
    query
        .split(" and ")
        .map(|part| {
            let inner = part.trim().strip_prefix('(')?.strip_suffix(')')?;
            let (feature, value) = match inner.split_once(':') {
                Some((feature, value)) => (feature.trim().to_owned(), value),
                None => {
                    let (side, sign, value) = [">=", "<=", ">", "<"].iter().find_map(|sign| {
                        let (side, value) = inner.split_once(sign)?;
                        Some((side.trim(), *sign, value))
                    })?;
                    let bound = if sign.starts_with('>') { "min" } else { "max" };
                    (format!("{bound}-{side}"), value)
                }
            };
            if !matches!(
                feature.as_str(),
                "min-width" | "max-width" | "min-height" | "max-height"
            ) {
                return None;
            }
            let px: f32 = value.trim().trim_end_matches("px").parse().ok()?;
            Some(format!("@{prefix}{feature}:{px}"))
        })
        .collect()
}

fn supports(condition: &str, vars: &Variables) -> bool {
    let condition = condition.trim();
    let all = split_words(condition);
    if all.iter().any(|word| word == "or") {
        return all
            .split(|word| word == "or")
            .any(|part| supports(&part.join(" "), vars));
    }
    if all.iter().any(|word| word == "and") {
        return all
            .split(|word| word == "and")
            .all(|part| supports(&part.join(" "), vars));
    }
    if let Some(rest) = condition.strip_prefix("not ") {
        return !supports(rest, vars);
    }
    let Some(inner) = condition
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return false;
    };
    match inner.split_once(':') {
        Some((name, value)) if !name.contains('(') => {
            let pair = (name.trim().to_owned(), value.trim().to_owned());
            properties(std::slice::from_ref(&pair), vars)
                .and_then(|props| super::parse::check(&props))
                .is_ok()
        }
        _ => supports(inner, vars),
    }
}

fn root_problems(text: &str, body: &str, guest: bool, problems: &mut Vec<(usize, String)>) {
    for (name, value, at) in declarations(text, body, &mut Vec::new()) {
        let Some(custom) = name.strip_prefix("--") else {
            continue;
        };
        if let Err(error) = usable_token(custom, &value) {
            if !refers_to_itself(custom, &value) {
                problems.push((at, error));
            }
        } else if guest && let Some(meant) = registry().mistyped_token(custom) {
            problems.push((
                at,
                format!("nothing uses --{custom}; did you mean --{meant}?"),
            ));
        }
    }
}

fn media_keys(query: &str) -> Result<Vec<String>, String> {
    let keys = query
        .split(',')
        .map(|part| {
            Ok(part
                .split(" and ")
                .map(media_key)
                .collect::<Result<Vec<_>, String>>()?
                .join("&"))
        })
        .collect::<Result<Vec<_>, String>>()?;
    for key in &keys {
        Query::parse(key)?;
    }
    Ok(keys)
}

fn media_key(part: &str) -> Result<String, String> {
    let inner = part.trim().trim_start_matches('(').trim_end_matches(')');
    let Some((feature, value)) = inner.split_once(':') else {
        return match inner.trim() {
            "tv" => Ok("tv".to_owned()),
            other => Err(format!("@media {other}: expected (feature: value)")),
        };
    };
    let value = value.trim().trim_end_matches("px");
    match feature.trim() {
        "min-width" | "max-width" | "min-height" | "max-height" | "input" | "theme" | "pref" | "form"
        | "orientation" | "prefers-reduced-motion" | "prefers-color-scheme" => {
            Ok(format!("{}:{}", feature.trim(), value))
        }
        "platform" | "window" | "size" => Ok(value.to_owned()),
        other => Err(format!("@media: unknown feature {other}")),
    }
}

fn add_rule(
    into: &mut Vec<Entry>,
    text: &str,
    queries: &[String],
    (selectors, body): (&str, &str),
    vars: &Variables,
    guest: bool,
    problems: &mut Vec<(usize, String)>,
) {
    let [normal, important] = checked(text, body, vars, problems);
    for selector in split_commas(selectors) {
        let at = offset(text, selector);
        let written = match translate_selector(selector) {
            Ok(found) => found,
            Err(error) => {
                problems.push((at, error));
                continue;
            }
        };
        let weight = written.0.weight;
        let mut targets = vec![written];
        if guest {
            for tag in bare_tags(selector) {
                if let Some(meant) = registry().missing_tag(tag) {
                    problems.push((
                        at,
                        format!("no part named `{tag}`; did you mean `{meant}`?"),
                    ));
                }
            }
            targets.extend(expand(selector).iter().skip(1).filter_map(|target| {
                let (mut parsed, state) = translate_selector(target).ok()?;
                parsed.weight = weight;
                Some((parsed, state))
            }));
        }
        for (parsed, state) in &targets {
            add_entries(
                into,
                at,
                queries,
                selector,
                parsed,
                *state,
                [&normal, &important],
            );
        }
    }
}

type Checked = (Map<String, Value>, std::sync::Arc<[(String, String)]>);

fn add_entries(
    into: &mut Vec<Entry>,
    at: usize,
    queries: &[String],
    text: &str,
    selector: &Selector,
    state: Option<&'static str>,
    declared: [&Checked; 2],
) {
    for ((props, declared), important) in declared.into_iter().zip([false, true]) {
        if important && props.is_empty() {
            continue;
        }
        let value = match state {
            Some(state) => serde_json::json!({ state: props }),
            None => Value::Object(props.clone()),
        };
        let alternatives = queries.iter().map(|query| Some(query.clone()));
        for query in alternatives.chain(queries.is_empty().then_some(None)) {
            into.push(Entry {
                at,
                query,
                selector: selector.clone(),
                important,
                value: value.clone(),
                state,
                text: text.to_owned(),
                declared: declared.clone(),
            });
        }
    }
}

fn checked(
    text: &str,
    body: &str,
    vars: &Variables,
    problems: &mut Vec<(usize, String)>,
) -> [Checked; 2] {
    let (mut normal, mut important) = (Vec::new(), Vec::new());
    for (name, value, at) in declarations(text, body, problems) {
        match value
            .strip_suffix("important")
            .and_then(|rest| rest.trim_end().strip_suffix('!'))
        {
            Some(rest) => important.push((name, rest.trim_end().to_owned(), at)),
            None => normal.push((name, value, at)),
        }
    }
    let mut usable = |declarations: Vec<(String, String, usize)>| {
        let mut good = Vec::with_capacity(declarations.len());
        for (name, value, at) in declarations {
            let pair = (name, value);
            let result = properties(std::slice::from_ref(&pair), vars)
                .and_then(|props| super::parse::check(&props));
            match result {
                Ok(()) => good.push(pair),
                Err(error) => problems.push((at, error)),
            }
        }
        (properties(&good, vars).unwrap_or_default(), good.into())
    };
    [usable(normal), usable(important)]
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ancestor {
    pub(super) classes: Vec<String>,
    pub(super) state: Option<&'static str>,
    pub(super) child: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Selector {
    pub(super) ancestors: Vec<Ancestor>,
    pub(super) name: String,
    pub(super) modifiers: Vec<String>,
    pub(super) weight: u32,
}

pub(super) const CLASS_WEIGHT: u32 = 1 << 8;

fn compound(base: &str) -> (Vec<String>, u32) {
    if let Some((tag, listed)) = base.strip_suffix(']').and_then(|base| base.split_once('[')) {
        if let Some((key, value)) = listed.split_once('=') {
            let (mut names, weight) = compound(tag);
            let value = value.trim_matches(['"', '\'']);
            names.push(format!("[{}={value}]", key.trim()));
            return (names, weight + CLASS_WEIGHT);
        }
        return compound(&format!("{tag}.{listed}"));
    }
    let whole = super::canonical(base);
    if whole != base {
        return (vec![whole.to_owned()], CLASS_WEIGHT);
    }
    let (names, weight) = match base.strip_prefix('.') {
        Some(rest) => (rest, 0),
        None if base == "*" => (base, 0),
        None => (base, 1),
    };
    let names: Vec<String> = names
        .split('.')
        .map(|name| super::canonical(name).to_owned())
        .collect();
    let classes = names.len() as u32 - u32::from(!base.starts_with('.'));
    (names, weight + classes * CLASS_WEIGHT)
}

pub(super) fn known_state(pseudo: &str) -> Option<&'static str> {
    STATES
        .iter()
        .find(|known| **known == pseudo)
        .map(|known| state_name(known))
}

pub(super) fn translate_selector(
    selector: &str,
) -> Result<(Selector, Option<&'static str>), String> {
    let lowered = pseudo_element(selector);
    let selector = lowered.as_str();
    let spaced = spaced_combinators(selector);
    let mut parts = split_top(&spaced);
    let mut weight = 0;
    let mut sibling = None;
    if parts.len() >= 3 && matches!(parts[parts.len() - 2], "+" | "~") {
        let kind = parts[parts.len() - 2];
        let last = parts[parts.len() - 1];
        let (base, pseudos) = split_pseudos(parts[parts.len() - 3]);
        let (classes, own) = compound(base);
        let [class] = classes.as_slice() else {
            return Err(format!("{selector}: the sibling before {kind} needs a single class"));
        };
        if !pseudos.is_empty() {
            return Err(format!("{selector}: the sibling before {kind} cannot have a state"));
        }
        weight += own;
        sibling = Some(format!("{kind}{class}"));
        parts.truncate(parts.len() - 3);
        parts.push(last);
    }
    if parts.iter().any(|part| matches!(*part, "+" | "~")) {
        return Err(format!("{selector}: only one sibling selector, before the last part"));
    }
    let Some((last, before)) = parts.split_last() else {
        return Err("empty selector".to_owned());
    };
    let mut ancestors: Vec<Ancestor> = Vec::new();
    for part in before {
        if *part == ">" {
            let Some(parent) = ancestors.last_mut() else {
                return Err(format!("{selector}: nothing before >"));
            };
            parent.child = true;
            continue;
        }
        let (base, pseudos) = split_pseudos(part);
        let mut state = None;
        for pseudo in &pseudos {
            state = Some(
                known_state(pseudo)
                    .ok_or_else(|| format!("{part}: :{pseudo} works only on the last selector"))?,
            );
            weight += CLASS_WEIGHT;
        }
        let (classes, own) = compound(base);
        weight += own;
        ancestors.push(Ancestor {
            classes,
            state,
            child: false,
        });
    }
    let (base, pseudos) = split_pseudos(last);
    let mut state = None;
    let mut modifiers: Vec<String> = Vec::new();
    for pseudo in &pseudos {
        weight += CLASS_WEIGHT;
        if let Some(known) = known_state(pseudo) {
            state = Some(known);
        } else if matches!(pseudo.as_str(), "first-child" | "last-child" | "only-child") {
            modifiers.push(pseudo.clone());
        } else if let Some(arg) = functional(pseudo, "nth-child") {
            if !(arg == "odd" || arg == "even" || arg.parse::<u32>().is_ok()) {
                return Err(format!("{last}: nth-child takes a number, odd or even"));
            }
            modifiers.push(format!("nth-child({arg})"));
        } else if let Some(arg) = functional(pseudo, "not") {
            if let Some(class) = arg.strip_prefix('.') {
                modifiers.push(format!("!{class}"));
            } else if let Some(name) = arg.strip_prefix(':') {
                modifiers.push(format!("!{name}"));
            } else {
                return Err(format!(
                    "{last}: :not() takes a class or :first-child style pseudo"
                ));
            }
        } else {
            return Err(format!("{last}: unsupported pseudo-class :{pseudo}"));
        }
    }
    let (mut names, own) = compound(base);
    weight += own;
    let mut name = names.remove(0);
    modifiers.splice(0..0, names);
    modifiers.extend(sibling);
    if !base.starts_with('.') && KINDS.contains(&name.as_str()) {
        name = format!("<{name}>");
    }
    if name.is_empty() || name == ">" || modifiers.iter().any(String::is_empty) {
        return Err(format!("{last}: a selector needs a class or rule name"));
    }
    Ok((
        Selector {
            ancestors,
            name,
            modifiers,
            weight,
        },
        state,
    ))
}

fn pseudo_element(selector: &str) -> String {
    let selector = selector.trim();
    for name in ["before", "after"] {
        let Some(owner) = selector
            .strip_suffix(name)
            .and_then(|rest| rest.strip_suffix(':'))
            .map(|rest| rest.strip_suffix(':').unwrap_or(rest))
        else {
            continue;
        };
        let last = owner
            .rsplit([' ', '>', '+', '~'])
            .next()
            .unwrap_or_default();
        let (base, _) = split_pseudos(last);
        if let Some(class) = base.strip_prefix('.').and_then(|base| base.split('.').next()) {
            return format!("{owner} .{class}__{name}");
        }
    }
    selector.to_owned()
}

fn spaced_combinators(selector: &str) -> String {
    let mut depth = 0;
    let mut out = String::with_capacity(selector.len());
    for ch in selector.chars() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            '>' | '+' | '~' if depth == 0 => {
                out.extend([' ', ch, ' ']);
                continue;
            }
            _ => {}
        }
        out.push(ch);
    }
    out
}

fn functional<'a>(pseudo: &'a str, name: &str) -> Option<&'a str> {
    pseudo
        .strip_prefix(name)?
        .strip_prefix('(')?
        .strip_suffix(')')
        .map(str::trim)
}

fn split_top(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0;
    let mut start = None;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if ch.is_whitespace() && depth == 0 {
            if let Some(from) = start.take() {
                parts.push(&text[from..index]);
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if let Some(from) = start {
        parts.push(&text[from..]);
    }
    parts
}

fn split_pseudos(part: &str) -> (&str, Vec<String>) {
    let mut depth = 0;
    let mut cuts = Vec::new();
    for (index, ch) in part.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ':' if depth == 0 => cuts.push(index),
            _ => {}
        }
    }
    let Some(first) = cuts.first().copied() else {
        return (part, Vec::new());
    };
    let mut pseudos = Vec::new();
    for (at, cut) in cuts.iter().enumerate() {
        let end = cuts.get(at + 1).copied().unwrap_or(part.len());
        pseudos.push(part[cut + 1..end].to_owned());
    }
    (&part[..first], pseudos)
}

fn properties(
    declarations: &[(String, String)],
    vars: &Variables,
) -> Result<Map<String, Value>, String> {
    let mut props = Map::new();
    let mut scoped = Map::new();
    let mut deferred = Vec::new();
    for (name, raw) in declarations {
        if let Some(custom) = name.strip_prefix("--") {
            if !refers_to_itself(custom, raw) {
                scoped.insert(custom.to_owned(), Value::String(raw.trim().to_owned()));
            }
            continue;
        }
        let colour = matches!(
            name.as_str(),
            "background" | "background-color" | "color" | "border-color"
        ) || name.starts_with("border-") && name.ends_with("-color");
        let token = raw
            .trim()
            .strip_prefix("var(--")
            .and_then(|rest| rest.strip_suffix(')'));
        let background = matches!(name.as_str(), "background" | "background-image");
        let is_gradient = is_gradient_text;
        let raw = match token.and_then(|token| vars.fixed.get(token)) {
            Some(value) if background && is_gradient(value) => value.clone(),
            _ => raw.clone(),
        };
        let paint = colour || background && is_gradient(&raw);
        let late = if paint {
            has_fallback(&raw) && vars.deferred(&raw)
        } else {
            vars.deferred(&raw)
        };
        if late {
            deferred.push(serde_json::json!([name, raw]));
            continue;
        }
        let value = if paint && raw.contains("var(--") && !has_fallback(&raw) {
            if let Some(unknown) = references(&raw).find(|name| {
                !vars.fixed.contains_key(*name)
                    && !vars.dynamic.contains(*name)
                    && crate::vars::raw(name).is_none()
            }) {
                return Err(format!("unknown variable --{unknown}"));
            }
            raw.trim().to_owned()
        } else {
            calc(
                &substitute(&raw, &|name| vars.fixed.get(name).cloned())?,
                matches!(
                    name.as_str(),
                    "width" | "height" | "min-width" | "max-width" | "min-height" | "max-height"
                ),
            )?
        };
        if name == "line-height" {
            let parsed = match value.trim().parse::<f64>() {
                Ok(factor) => serde_json::json!(factor),
                Err(_) => Value::String(value.trim().to_owned()),
            };
            props.insert(name.clone(), parsed);
            continue;
        }
        if name == "-webkit-line-clamp" || name == "line-clamp" {
            let lines = match value.trim() {
                "none" => 0.0,
                other => plain_number(name, other)?,
            };
            props.insert("line-clamp".to_owned(), serde_json::json!(lines));
            continue;
        }
        if name == "gap" {
            props.remove("row-gap");
            props.remove("column-gap");
            if let [row, column] = split_words(&value).as_slice() {
                for (side, word) in [("row-gap", row), ("column-gap", column)] {
                    let side_value = match word.trim_end_matches("px").parse::<f64>() {
                        Ok(px) => serde_json::json!(px),
                        Err(_) => Value::String(word.clone()),
                    };
                    props.insert(side.to_owned(), side_value);
                }
                continue;
            }
        }
        if name == "flex" {
            let (grow, shrink, basis) = match split_words(&value).as_slice() {
                [word] if word == "none" => ("0".to_owned(), "0".to_owned(), None),
                [word] if word == "auto" => ("1".to_owned(), "1".to_owned(), None),
                [grow] => (grow.clone(), "1".to_owned(), Some("0".to_owned())),
                [grow, shrink] => (grow.clone(), shrink.clone(), Some("0".to_owned())),
                [grow, shrink, basis] => (grow.clone(), shrink.clone(), Some(basis.clone())),
                _ => return Err(format!("flex: expected grow shrink basis, got {value}")),
            };
            props.insert("grow".to_owned(), serde_json::json!(plain_number(name, &grow)?));
            props.insert("flex-shrink".to_owned(), serde_json::json!(plain_number(name, &shrink)?));
            props.remove("flex-basis");
            if let Some(basis) = basis.filter(|basis| basis != "auto") {
                props.insert("flex-basis".to_owned(), length_value(&basis));
            }
            continue;
        }
        let grid_rule = name.starts_with("grid-") || matches!(name.as_str(), "justify-items" | "justify-self");
        if grid_rule && crate::skin::grid::known(name, &value) {
            if name == "grid-template-columns" {
                props.remove("columns");
                props.remove("column-width");
                if let Some((key, columns)) = grid_columns(&value) {
                    props.insert(key.to_owned(), columns);
                }
            }
            props.insert(name.clone(), Value::String(value));
            continue;
        }
        if grid_rule && crate::theme::stylesheet::parse::is_property(name) {
            return Err(format!("{name}: cannot read {value}"));
        }
        if name == "transition" {
            for word in split_words(&value.replace(',', " ")) {
                let timed = word.ends_with("ms")
                    || word.ends_with('s') && word.trim_end_matches('s').parse::<f32>().is_ok();
                if timed && props.contains_key("transition") {
                    return Err(format!("transition: a delay is not supported, got {word}"));
                }
                if timed {
                    props.insert("transition".to_owned(), Value::String(word));
                } else if crate::theme::motion::Ease::parse(&word).is_some() {
                    props.insert("easing".to_owned(), Value::String(word));
                } else if matches!(word.as_str(), "fast" | "normal" | "slow") {
                    props.insert("transition".to_owned(), Value::String(word));
                }
            }
            continue;
        }
        if background && (value.starts_with("url(") || name == "background-image" && value == "none") {
            props.insert("picture".to_owned(), Value::String(value));
            continue;
        }
        if matches!(name.as_str(), "background-size" | "background-position" | "background-repeat") {
            if !crate::skin::tiles::known(name, &value) {
                return Err(format!("{name}: cannot read {value}"));
            }
            props.insert(name.clone(), Value::String(value));
            continue;
        }
        if background && is_gradient_text(&value) {
            props.insert("gradient".to_owned(), Value::String(value));
            continue;
        }
        if matches!(name.as_str(), "backdrop-filter" | "-webkit-backdrop-filter") {
            let blur = value
                .split_once("blur(")
                .and_then(|(_, rest)| rest.split_once(')'))
                .map(|(inner, _)| inner.trim().trim_end_matches("px"))
                .and_then(|inner| inner.parse::<f64>().ok())
                .or((value == "none").then_some(0.0))
                .ok_or_else(|| format!("{name}: expected blur(<n>px), got {value}"))?;
            props.insert("backdrop".to_owned(), serde_json::json!(blur));
            continue;
        }
        if name == "transform" {
            transform(&value, &mut props)?;
            continue;
        }
        if name == "translate" {
            let words = split_words(&value);
            let offset = translation(&words)
                .ok_or_else(|| format!("translate: expected px or %, got {value}"))?;
            props.insert("translate".to_owned(), serde_json::json!(offset));
            continue;
        }
        if name == "clip-path" {
            props.insert("clip".to_owned(), Value::String(value));
            continue;
        }
        if name == "font-weight" {
            let weight = match value.trim() {
                "bold" => 700.0,
                "normal" => 400.0,
                other => plain_number(name, other)?,
            };
            props.insert("weight".to_owned(), serde_json::json!(weight));
            continue;
        }
        if matches!(
            name.as_str(),
            "stretch" | "squash" | "magnify" | "magnify-span"
        ) {
            let key = if name == "magnify-span" {
                "reach"
            } else {
                name.as_str()
            };
            let number = plain_number(name, &value)?;
            props.insert(key.to_owned(), serde_json::json!(number));
            continue;
        }
        if matches!(name.as_str(), "flex-grow" | "flex-shrink" | "order") {
            let key = if name == "flex-grow" { "grow" } else { name.as_str() };
            let number = plain_number(name, &value)?;
            props.insert(key.to_owned(), serde_json::json!(number));
            continue;
        }
        if name == "aspect-ratio" {
            let ratio = match value.split_once('/') {
                Some((width, height)) => {
                    let width = width.trim().parse::<f64>().unwrap_or(0.0);
                    let height = height.trim().parse::<f64>().unwrap_or(0.0);
                    if height > 0.0 { width / height } else { 0.0 }
                }
                None if value.trim() == "auto" => 0.0,
                None => plain_number(name, &value)?,
            };
            if ratio <= 0.0 && value.trim() != "auto" {
                return Err(format!("aspect-ratio: expected a ratio like 2 / 3, got {value}"));
            }
            props.insert("aspect".to_owned(), serde_json::json!(ratio));
            continue;
        }
        if name == "padding" {
            let words = split_words(&value);
            for replaced in [
                "padding",
                "padding_box",
                "padding-top",
                "padding-right",
                "padding-bottom",
                "padding-left",
            ] {
                props.remove(replaced);
            }
            if words.len() > 1 {
                let side = |index: usize| {
                    let word = &words[index];
                    match word.trim_end_matches("px").parse::<f64>() {
                        Ok(px) => serde_json::json!(px),
                        Err(_) => Value::String(word.clone()),
                    }
                };
                let sides = match words.len() {
                    2 => [side(0), side(1), side(0), side(1)],
                    3 => [side(0), side(1), side(2), side(1)],
                    _ => [side(0), side(1), side(2), side(3)],
                };
                props.insert("padding_box".to_owned(), Value::Array(sides.to_vec()));
                continue;
            }
        }
        if name == "margin" {
            let words = split_words(&value);
            let [top, right, bottom, left] = match words.as_slice() {
                [all] => [all, all, all, all],
                [vertical, horizontal] => [vertical, horizontal, vertical, horizontal],
                [top, horizontal, bottom] => [top, horizontal, bottom, horizontal],
                [top, right, bottom, left] => [top, right, bottom, left],
                _ => return Err(format!("margin: expected 1 to 4 values, got {value}")),
            };
            for (side, word) in ["top", "right", "bottom", "left"]
                .iter()
                .zip([top, right, bottom, left])
            {
                let side_value = match word.trim_end_matches("px").parse::<f64>() {
                    Ok(px) => serde_json::json!(px),
                    Err(_) => Value::String(word.clone()),
                };
                props.insert(format!("margin-{side}"), side_value);
            }
            continue;
        }
        if name == "border" {
            for side in SIDES {
                props.remove(&format!("border-{side}-width"));
                props.remove(&format!("border-{side}-color"));
            }
            let (width, color, dash) = outline(&value)?;
            props.insert("dash".to_owned(), serde_json::json!(dash));
            if let Some(width) = width {
                props.insert("stroke".to_owned(), serde_json::json!(width));
            }
            if let Some(color) = color {
                props.insert("border".to_owned(), Value::String(color));
            }
            continue;
        }
        if let Some(side) = name.strip_prefix("border-").filter(|side| SIDES.contains(side)) {
            let (width, color, dash) = outline(&value)?;
            if dash > 0.0 {
                props.insert("dash".to_owned(), serde_json::json!(dash));
            }
            if let Some(width) = width {
                props.insert(format!("border-{side}-width"), serde_json::json!(width));
            }
            if let Some(color) = color {
                props.insert(format!("border-{side}-color"), Value::String(color));
            }
            continue;
        }
        if name == "border-style" {
            let dash = dash_of(value.trim())
                .ok_or_else(|| format!("border-style: expected solid, dashed or dotted, got {value}"))?;
            props.insert("dash".to_owned(), serde_json::json!(dash));
            continue;
        }
        let words = split_words(&value);
        if matches!(name.as_str(), "border-radius" | "border-width") && words.len() > 1 {
            let [first, second, third, fourth] = match words.as_slice() {
                [a, b] => [a, b, a, b],
                [a, b, c] => [a, b, c, b],
                [a, b, c, d] => [a, b, c, d],
                _ => return Err(format!("{name}: expected 1 to 4 values, got {value}")),
            };
            let keys = match name.as_str() {
                "border-radius" => CORNERS.map(|corner| format!("border-{corner}-radius")),
                _ => SIDES.map(|side| format!("border-{side}-width")),
            };
            for (key, word) in keys.into_iter().zip([first, second, third, fourth]) {
                let part = match word.trim_end_matches("px").parse::<f64>() {
                    Ok(px) => serde_json::json!(px),
                    Err(_) => Value::String(word.clone()),
                };
                props.insert(key, part);
            }
            continue;
        }
        if name == "border-radius" {
            for corner in CORNERS {
                props.remove(&format!("border-{corner}-radius"));
            }
        }
        if !super::parse::is_property(property_name(name)) {
            return Err(format!(
                "unknown property {name}{}",
                names::hint(name, super::parse::property_names())
            ));
        }
        let name = &property_name(name).to_owned();
        let value = property_value(name, value);
        let number = value.trim_end_matches("px").parse::<f64>().ok();
        let parsed = match (name.as_str(), number) {
            ("animation" | "exit" | "arrival" | "reflow", _) | (_, None) => Value::String(value),
            (_, Some(number)) => serde_json::json!(number),
        };
        props.insert(name.clone(), parsed);
    }
    if !deferred.is_empty() {
        props.insert("deferred".to_owned(), Value::Array(deferred));
    }
    if !scoped.is_empty() {
        props.insert("vars".to_owned(), Value::Object(scoped));
    }
    Ok(props)
}

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
const CORNERS: [&str; 4] = ["top-left", "top-right", "bottom-right", "bottom-left"];

fn is_gradient_text(text: &str) -> bool {
    ["linear-gradient(", "radial-gradient(", "conic-gradient("]
        .iter()
        .any(|function| text.trim_start().starts_with(function))
}

fn dash_of(style: &str) -> Option<f64> {
    match style {
        "solid" | "none" => Some(0.0),
        "dashed" => Some(3.0),
        "dotted" => Some(1.0),
        _ => None,
    }
}

fn outline(value: &str) -> Result<(Option<f64>, Option<String>, f64), String> {
    let (mut width, mut color, mut dash) = (None, None, 0.0);
    for word in split_words(value) {
        if let Ok(px) = word.trim_end_matches("px").parse::<f64>() {
            width = Some(px);
        } else if word == "none" {
            width = Some(0.0);
        } else if let Some(style) = dash_of(&word) {
            dash = style;
        } else if word == "double" {
            return Err("border: double is not drawn".to_owned());
        } else {
            color = Some(word);
        }
    }
    Ok((width, color, dash))
}

fn length_value(word: &str) -> Value {
    match word.trim_end_matches("px").parse::<f64>() {
        Ok(px) => serde_json::json!(px),
        Err(_) => Value::String(word.to_owned()),
    }
}

fn grid_columns(value: &str) -> Option<(&'static str, Value)> {
    let value = value.trim();
    let Some(inner) = value
        .strip_prefix("repeat(")
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        let tracks = split_words(value);
        return (!tracks.is_empty() && tracks.iter().all(|track| track == "1fr"))
            .then(|| ("columns", serde_json::json!(tracks.len())));
    };
    let (count, track) = inner.split_once(',')?;
    let (count, track) = (count.trim(), track.trim());
    if matches!(count, "auto-fill" | "auto-fit") {
        let (low, high) = track
            .strip_prefix("minmax(")?
            .strip_suffix(')')?
            .split_once(',')?;
        return (high.trim() == "1fr").then(|| ("column-width", length_value(low.trim())));
    }
    (track == "1fr")
        .then(|| count.parse::<u32>().ok())
        .flatten()
        .map(|count| ("columns", serde_json::json!(count)))
}

fn translation(words: &[String]) -> Option<[f64; 4]> {
    let mut offset = [0.0; 4];
    if words.is_empty() || words.len() > 2 {
        return None;
    }
    for (axis, word) in words.iter().enumerate() {
        match word.strip_suffix('%') {
            Some(share) => offset[axis + 2] = share.trim().parse::<f64>().ok()? / 100.0,
            None if word == "none" => {}
            None => offset[axis] = word.trim_end_matches("px").trim().parse().ok()?,
        }
    }
    Some(offset)
}

fn transform(value: &str, props: &mut Map<String, Value>) -> Result<(), String> {
    let wrong = || {
        format!("transform: expected translate(), translateX(), translateY(), scale() or rotate(<n>deg), got {value}")
    };
    if value.trim() == "none" {
        props.insert("rotate".to_owned(), serde_json::json!(0.0));
        props.insert("scale".to_owned(), serde_json::json!(1.0));
        props.insert("translate".to_owned(), serde_json::json!([0.0, 0.0, 0.0, 0.0]));
        return Ok(());
    }
    for call in split_words(value) {
        let (kind, inner) = call
            .strip_suffix(')')
            .and_then(|call| call.split_once('('))
            .ok_or_else(wrong)?;
        let words = split_words(&inner.replace(',', " "));
        let zero = || "0".to_owned();
        match (kind, words.as_slice()) {
            ("rotate", [angle]) => {
                let degrees: f64 = angle.trim_end_matches("deg").parse().map_err(|_| wrong())?;
                props.insert("rotate".to_owned(), serde_json::json!(degrees));
            }
            ("scale", [factor]) => {
                let factor: f64 = factor.parse().map_err(|_| wrong())?;
                props.insert("scale".to_owned(), serde_json::json!(factor));
            }
            ("translate" | "translateX" | "translateY", [first, rest @ ..]) => {
                let words = match kind {
                    "translateX" if rest.is_empty() => vec![first.clone()],
                    "translateY" if rest.is_empty() => vec![zero(), first.clone()],
                    "translate" => words.clone(),
                    _ => return Err(wrong()),
                };
                let offset = translation(&words).ok_or_else(wrong)?;
                props.insert("translate".to_owned(), serde_json::json!(offset));
            }
            _ => return Err(wrong()),
        }
    }
    Ok(())
}

fn plain_number(name: &str, value: &str) -> Result<f64, String> {
    value
        .trim()
        .parse()
        .map_err(|_| format!("{name}: expected a number, got {value}"))
}

pub(super) fn late(name: &str, value: &str) -> Result<Map<String, Value>, String> {
    properties(
        &[(name.to_owned(), value.to_owned())],
        &Variables::default(),
    )
}

fn has_fallback(value: &str) -> bool {
    value.match_indices("var(--").any(|(at, open)| {
        let after = &value[at + open.len()..];
        closing(after).is_some_and(|end| after[..end].contains(','))
    })
}

fn split_words(value: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut depth = 0;
    let mut current = String::new();
    for ch in value.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if c.is_whitespace() && depth == 0 => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
                continue;
            }
            _ => {}
        }
        current.push(ch);
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

const MATH: [&str; 4] = ["calc(", "min(", "max(", "clamp("];

pub(super) fn calc(value: &str, keep_dynamic: bool) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = value;
    while let Some((start, open)) = next_call(rest) {
        out.push_str(&rest[..start]);
        let after = &rest[start + open..];
        let end = closing(after).ok_or_else(|| format!("{value}: unclosed math function"))?;
        let call = &rest[start..start + open + end + 1];
        let expr = math::Expr::parse(call)
            .ok_or_else(|| format!("{value}: cannot parse the math function"))?;
        if let Some(single) = expr.single_unit() {
            out.push_str(&single);
        } else if expr.needs_env() {
            if !keep_dynamic {
                return Err(format!(
                    "{value}: math functions here support + - * / on numbers and px values"
                ));
            }
            out.push_str(call);
        } else {
            let result = expr.eval(&math::Env::default()).unwrap_or(0.0);
            out.push_str(&format!("{result}"));
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn next_call(text: &str) -> Option<(usize, usize)> {
    MATH.iter()
        .flat_map(|name| {
            text.match_indices(name).filter_map(move |(at, _)| {
                let word_start = !text[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| ch.is_alphanumeric() || ch == '-' || ch == '_');
                word_start.then_some((at, name.len()))
            })
        })
        .min_by_key(|(at, _)| *at)
}

fn closing(after: &str) -> Option<usize> {
    let mut depth = 1;
    for (index, ch) in after.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

pub(super) fn substitute(value: &str, vars: Lookup) -> Result<String, String> {
    let mut resolved = value.trim().to_owned();
    for _ in 0..8 {
        if !resolved.contains("var(--") {
            return Ok(resolved);
        }
        resolved = substitute_once(&resolved, vars)?;
    }
    Err(format!("{value}: variables refer to each other"))
}

fn substitute_once(value: &str, vars: Lookup) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find("var(--") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 6..];
        let end = closing(after).ok_or_else(|| format!("{value}: unclosed var("))?;
        let (name, fallback) = match after[..end].split_once(',') {
            Some((name, fallback)) => (name.trim(), Some(fallback.trim().to_owned())),
            None => (after[..end].trim(), None),
        };
        out.push_str(
            &vars(name)
                .or(fallback)
                .ok_or_else(|| format!("unknown variable --{name}"))?,
        );
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out.trim().to_owned())
}

pub(super) fn without(css: &str, known: &str) -> String {
    let squeeze = |(prelude, body): (&str, &str)| -> String {
        format!("{prelude}{{{body}").split_whitespace().collect()
    };
    let (text, known) = (strip_comments(css), strip_comments(known));
    let mut ignored = Vec::new();
    let known: HashSet<String> = blocks(&known, &known, &mut ignored)
        .into_iter()
        .map(squeeze)
        .collect();
    let rules = blocks(&text, &text, &mut ignored);
    if !rules.iter().any(|rule| known.contains(&squeeze(*rule))) {
        return css.to_owned();
    }
    rules
        .into_iter()
        .filter(|rule| !known.contains(&squeeze(*rule)))
        .map(|(prelude, body)| format!("{prelude} {{{body}}}\n"))
        .collect()
}

fn offset(text: &str, part: &str) -> usize {
    (part.as_ptr() as usize).saturating_sub(text.as_ptr() as usize)
}

fn find_outside(text: &str, wanted: &[char]) -> Option<usize> {
    let mut quote = None;
    let mut depth = 0;
    for (index, ch) in text.char_indices() {
        match (quote, ch) {
            (Some(open), _) => {
                if ch == open || ch == '\n' {
                    quote = None;
                }
            }
            (None, '"' | '\'') => quote = Some(ch),
            (None, '(') => depth += 1,
            (None, ')') => depth = (depth - 1).max(0),
            (None, '{' | '}') if wanted.contains(&ch) => return Some(index),
            (None, _) if depth == 0 && wanted.contains(&ch) => return Some(index),
            _ => {}
        }
    }
    None
}

fn declarations(
    text: &str,
    body: &str,
    problems: &mut Vec<(usize, String)>,
) -> Vec<(String, String, usize)> {
    let mut found = Vec::new();
    let mut rest = body;
    while !rest.trim().is_empty() {
        let end = find_outside(rest, &[';']).unwrap_or(rest.len());
        let part = rest[..end].trim();
        rest = rest.get(end + 1..).unwrap_or_default();
        if part.is_empty() {
            continue;
        }
        let at = offset(text, part);
        match part.split_once(':') {
            Some((name, value)) if !part.contains('{') => {
                found.push((name.trim().to_owned(), value.trim().to_owned(), at));
            }
            _ => problems.push((at, format!("expected `name: value`, found `{part}`"))),
        }
    }
    found
}

fn blocks<'a>(
    text: &str,
    body: &'a str,
    problems: &mut Vec<(usize, String)>,
) -> Vec<(&'a str, &'a str)> {
    let mut found = Vec::new();
    let mut rest = body;
    while !rest.trim().is_empty() {
        let start = rest.trim_start();
        let Some(open) = find_outside(rest, &['{', '}', ';']) else {
            problems.push((
                offset(text, start),
                format!("expected `{{` after `{}`", start.trim_end()),
            ));
            break;
        };
        let prelude = rest[..open].trim();
        if !rest[open..].starts_with('{') {
            let message = match prelude.split_whitespace().next() {
                Some(word) if word.starts_with('@') => format!("{word} is not supported"),
                Some(_) => format!("expected `{{` after `{prelude}`"),
                None => "nothing to close here".to_owned(),
            };
            problems.push((offset(text, start), message));
            rest = &rest[open + 1..];
            continue;
        }
        let inner = &rest[open + 1..];
        let mut depth = 1;
        let mut cursor = 0;
        let mut close = None;
        while let Some(next) = find_outside(&inner[cursor..], &['{', '}']) {
            let index = cursor + next;
            depth += if inner[index..].starts_with('{') {
                1
            } else {
                -1
            };
            if depth == 0 {
                close = Some(index);
                break;
            }
            cursor = index + 1;
        }
        if close.is_none() {
            problems.push((offset(text, start), format!("{prelude}: missing `}}`")));
        }
        let end = close.unwrap_or(inner.len());
        found.push((prelude, &inner[..end]));
        rest = inner.get(end + 1..).unwrap_or_default();
    }
    found
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let end = rest[start + 2..]
            .find("*/")
            .map_or(rest.len(), |end| start + end + 4);
        out.extend(
            rest[start..end]
                .bytes()
                .map(|byte| if byte == b'\n' { '\n' } else { ' ' }),
        );
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}
