use super::css;
use std::collections::BTreeSet;
use std::sync::OnceLock;

const RENAMED: [(&str, &str); 10] = [
    ("color-background", "background"),
    ("color-surface", "surface"),
    ("color-surface-raised", "surface-raised"),
    ("color-text-primary", "text"),
    ("color-text-secondary", "text-soft"),
    ("color-text-muted", "text-muted"),
    ("color-border", "border"),
    ("color-accent", "accent"),
    ("color-accent-foreground", "accent-text"),
    ("color-error", "danger"),
];

pub(crate) fn current(name: &str) -> &str {
    RENAMED
        .iter()
        .find(|(old, _)| *old == name)
        .map_or(name, |(_, new)| new)
}

pub(super) fn modernize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("--") {
        let after = &rest[start + 2..];
        let end = after
            .find(|ch: char| !(ch.is_alphanumeric() || ch == '-' || ch == '_'))
            .unwrap_or(after.len());
        out.push_str(&rest[..start + 2]);
        out.push_str(current(&after[..end]));
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    Color,
    Length,
    Number,
    Ratio,
    Choice(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThemeToken {
    pub name: String,
    pub kind: TokenKind,
    pub group: String,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub presets: Vec<String>,
}

impl ThemeToken {
    pub fn choices(&self) -> &[String] {
        match &self.kind {
            TokenKind::Choice(choices) => choices,
            _ => &self.presets,
        }
    }

    pub fn is_stepped(&self) -> bool {
        matches!(self.kind, TokenKind::Length | TokenKind::Number)
    }

    pub fn nudged(&self, steps: f32) -> Option<String> {
        if !self.is_stepped() {
            return None;
        }
        let now = (crate::vars::px(&self.name).clamp(self.min, self.max) / self.step).round();
        let next = ((now + steps) * self.step).clamp(self.min, self.max);
        let next = (next * 100.0).round() / 100.0;
        Some(match self.kind {
            TokenKind::Length => format!("{next}px"),
            _ => next.to_string(),
        })
    }

    pub fn shown(&self) -> String {
        let value = crate::vars::raw(&self.name).unwrap_or_default();
        match self.kind {
            TokenKind::Number => format!("{:.0}%", crate::vars::px(&self.name) * 100.0),
            TokenKind::Length => format!("{:.0}", crate::vars::px(&self.name).min(self.max)),
            _ => value,
        }
    }

    pub fn check(&self, value: &str) -> Result<(), String> {
        let value = value.trim();
        if value.contains("var(--") {
            return Ok(());
        }
        let math = || super::math::Expr::parse(value).is_some();
        let (fits, wanted) = match &self.kind {
            TokenKind::Color => (
                super::parse_paint(value)
                    .is_some_and(|paint| !matches!(paint, super::Paint::Named(..))),
                "a color like #FFB45C".to_owned(),
            ),
            TokenKind::Length => (math(), "a size like 12px".to_owned()),
            TokenKind::Number => (math(), "a number like 1.2".to_owned()),
            TokenKind::Ratio => (math(), "a shape like 2 / 3".to_owned()),
            TokenKind::Choice(choices) => (
                choices.iter().any(|choice| choice == value),
                choices.join(", "),
            ),
        };
        fits.then_some(())
            .ok_or_else(|| format!("--{}: expected {wanted}, got `{value}`", self.name))
    }
}

pub fn read_theme(code: &str) -> (Vec<(String, String)>, Vec<String>) {
    let code = modernize(code);
    let wrapped = match code.contains('{') {
        true => code,
        false => format!(":root {{ {code} }}"),
    };
    let mut values: Vec<(String, String)> = Vec::new();
    let mut problems = Vec::new();
    for (name, value) in css::root_layers(&wrapped)
        .into_iter()
        .filter(|(queries, _)| queries.is_empty())
        .flat_map(|(_, vars)| vars)
    {
        let Some(token) = registry().token(&name) else {
            let known = registry().tokens.iter().map(|token| token.name.as_str());
            problems.push(format!(
                "--{name} is not a theme variable{}",
                hint(&name, known)
            ));
            continue;
        };
        if let Err(problem) = token.check(&value) {
            problems.push(problem);
            continue;
        }
        values.retain(|(known, _)| *known != name);
        values.push((name, value.trim().to_owned()));
    }
    (values, problems)
}

pub fn theme_code<'a>(values: impl IntoIterator<Item = (&'a String, &'a String)>) -> String {
    values
        .into_iter()
        .map(|(name, value)| format!("--{name}: {value};"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThemePart {
    pub name: String,
    pub matches: Vec<String>,
}

#[derive(Default)]
pub(super) struct Registry {
    pub(super) tokens: Vec<ThemeToken>,
    pub(super) parts: Vec<ThemePart>,
    tags: BTreeSet<String>,
}

pub(super) fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| read(super::DEFAULT_SHEET))
}

fn read(sheet: &str) -> Registry {
    let mut registry = Registry::default();
    for (prelude, fields) in css::definitions(sheet) {
        let field = |name: &str| {
            fields
                .iter()
                .find(|(known, _)| known == name)
                .map(|(_, value)| value.trim_matches('"'))
        };
        let number = |name: &str, fallback: f32| {
            field(name)
                .and_then(|value| value.parse().ok())
                .unwrap_or(fallback)
        };
        if let Some(name) = prelude.strip_prefix("@property --") {
            registry.tokens.push(ThemeToken {
                name: name.trim().to_owned(),
                kind: match field("syntax").unwrap_or_default() {
                    "<color>" => TokenKind::Color,
                    "<length>" => TokenKind::Length,
                    "<number>" => TokenKind::Number,
                    "<ratio>" => TokenKind::Ratio,
                    choices => TokenKind::Choice(
                        choices
                            .split('|')
                            .map(|choice| choice.trim().to_owned())
                            .collect(),
                    ),
                },
                group: field("group").unwrap_or_default().to_owned(),
                min: number("min", 0.0),
                max: number("max", 1.0),
                step: number("step", 1.0),
                presets: super::paint::split_commas(field("presets").unwrap_or_default())
                    .into_iter()
                    .filter(|preset| !preset.is_empty())
                    .map(str::to_owned)
                    .collect(),
            });
        } else if let Some(name) = prelude.strip_prefix("@part ") {
            registry.parts.push(ThemePart {
                name: name.trim().to_owned(),
                matches: super::paint::split_commas(field("match").unwrap_or_default())
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            });
        }
    }
    registry.tags = css::tags(sheet)
        .into_iter()
        .chain(css::KINDS.map(str::to_owned))
        .collect();
    registry
}

impl Registry {
    pub(super) fn defines(&self, prelude: &str) -> bool {
        match prelude.strip_prefix("@property --") {
            Some(name) => self.token(name.trim()).is_some(),
            None => prelude
                .strip_prefix("@part ")
                .is_some_and(|name| self.parts.iter().any(|part| part.name == name.trim())),
        }
    }

    pub(super) fn token(&self, name: &str) -> Option<&ThemeToken> {
        self.tokens.iter().find(|token| token.name == name)
    }

    pub(super) fn part(&self, base: &str) -> Option<(&ThemePart, String)> {
        let exact = |name: &str| self.parts.iter().find(|part| part.name == name);
        if let Some(part) = exact(base) {
            return Some((part, String::new()));
        }
        let (tag, classes) = base.split_once('.')?;
        exact(tag).map(|part| (part, format!(".{classes}")))
    }

    pub(super) fn is_tag(&self, name: &str) -> bool {
        self.tags.contains(name)
    }

    pub(super) fn part_at(
        &self,
        name: &str,
        modifiers: &[&str],
        state: super::State,
    ) -> Option<&str> {
        self.parts
            .iter()
            .flat_map(|part| part.matches.iter().map(move |target| (part, target)))
            .filter_map(|(part, target)| {
                let (wanted, needs) = css::translate_selector(target).ok()?;
                let fits = super::cascade::modifier_met(&wanted.name, name, modifiers)
                    && wanted
                        .modifiers
                        .iter()
                        .all(|class| super::cascade::modifier_met(class, name, modifiers))
                    && needs.is_none_or(|needed| state.is(needed))
                    && super::within_reach(&wanted.ancestors, false);
                fits.then_some((wanted.weight, part.name.as_str()))
            })
            .max_by_key(|(weight, _)| *weight)
            .map(|(_, name)| name)
    }

    pub(super) fn missing_tag(&self, tag: &str) -> Option<&str> {
        if self.tags.contains(tag) || self.part(tag).is_some() {
            return None;
        }
        nearest(
            tag,
            self.parts
                .iter()
                .map(|part| part.name.as_str())
                .chain(self.tags.iter().map(String::as_str)),
            2,
        )
    }

    pub(super) fn mistyped_token(&self, name: &str) -> Option<&str> {
        if self.token(name).is_some() || crate::vars::is_builtin(name) {
            return None;
        }
        nearest(name, self.tokens.iter().map(|token| token.name.as_str()), 1)
    }
}

pub(super) fn nearest<'a>(
    word: &str,
    known: impl Iterator<Item = &'a str>,
    reach: usize,
) -> Option<&'a str> {
    if word.chars().count() < 4 {
        return None;
    }
    known
        .map(|candidate| (distance(word, candidate), candidate))
        .filter(|(far, candidate)| *far <= reach && candidate.len() > 3)
        .min_by_key(|(far, _)| *far)
        .map(|(_, candidate)| candidate)
}

pub(super) fn hint<'a>(word: &str, known: impl Iterator<Item = &'a str>) -> String {
    nearest(word, known, 2)
        .map(|found| format!("; did you mean `{found}`?"))
        .unwrap_or_default()
}

fn distance(from: &str, to: &str) -> usize {
    let to: Vec<char> = to.chars().collect();
    let mut row: Vec<usize> = (0..=to.len()).collect();
    for (line, a) in from.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = line + 1;
        for (at, b) in to.iter().enumerate() {
            let replaced = diagonal + usize::from(a != *b);
            diagonal = row[at + 1];
            row[at + 1] = replaced.min(row[at] + 1).min(diagonal + 1);
        }
    }
    row[to.len()]
}
