use crate::gfx::Rect;
use crate::theme::stylesheet::{self, StyleOrigin};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

static ON: AtomicBool = AtomicBool::new(false);
static SEEN: Mutex<Seen> = Mutex::new(Seen {
    found: None,
    shown: None,
});

struct Seen {
    found: Option<Inspected>,
    shown: Option<Inspected>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InspectedStyle {
    pub name: String,
    pub value: String,
    pub selector: String,
    pub origin: StyleOrigin,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Inspected {
    pub selector: String,
    pub part: Option<&'static str>,
    pub inside: Option<&'static str>,
    pub rect: Rect,
    pub screen: f32,
    pub styles: Vec<InspectedStyle>,
    pub tokens: Vec<(String, String)>,
}

pub fn inspecting() -> bool {
    ON.load(Ordering::Relaxed)
}

pub fn set_inspecting(on: bool) {
    ON.store(on, Ordering::Relaxed);
    if let Ok(mut seen) = SEEN.lock() {
        seen.found = None;
        seen.shown = None;
    }
}

pub fn inspected() -> Option<Inspected> {
    SEEN.lock().ok()?.shown.clone()
}

pub fn settle_inspected() -> bool {
    let Ok(mut seen) = SEEN.lock() else {
        return false;
    };
    let Some(found) = seen.found.take() else {
        return false;
    };
    let changed = seen.shown.as_ref() != Some(&found);
    seen.shown = Some(found);
    changed
}

fn written(name: &str, modifiers: &[&str]) -> String {
    let bare = name.trim_matches(['<', '>']);
    let mut out = if bare != name || stylesheet::is_tag(name) {
        bare.to_owned()
    } else {
        format!(".{name}")
    };
    for class in modifiers.iter().filter(|class| {
        !class.starts_with('<') && !class.contains("-child") && !class.contains('(')
    }) {
        out.push('.');
        out.push_str(class);
    }
    out
}

pub(super) fn record(
    (name, modifiers): (&str, &[&str]),
    state: stylesheet::State,
    frames: &[stylesheet::Frame],
    rect: Rect,
    screen: f32,
) {
    let (part, rules) = stylesheet::within(frames, || {
        (
            stylesheet::part_at(name, modifiers, state),
            stylesheet::applied(name, modifiers, state),
        )
    });
    let mut styles: Vec<InspectedStyle> = Vec::new();
    for rule in rules {
        for (name, value) in rule.declared.iter() {
            styles.retain(|known| known.name != *name);
            styles.push(InspectedStyle {
                name: name.clone(),
                value: value.clone(),
                selector: rule.selector.clone(),
                origin: rule.origin,
                line: rule.line,
            });
        }
    }
    let tokens = stylesheet::theme_tokens()
        .iter()
        .filter(|token| {
            styles.iter().any(|style| {
                style.value.split("--").skip(1).any(|rest| {
                    rest.strip_prefix(token.name.as_str()).is_some_and(|rest| {
                        !rest.starts_with(|ch: char| ch.is_alphanumeric() || ch == '-')
                    })
                })
            })
        })
        .map(|token| (token.name.clone(), stylesheet::theme_value(&token.name)))
        .collect();
    let found = Inspected {
        selector: written(name, modifiers),
        part,
        inside: enclosing(frames),
        rect,
        screen,
        styles,
        tokens,
    };
    if let Ok(mut seen) = SEEN.lock() {
        let holds = seen.found.as_ref().is_some_and(|kept| {
            kept.part.is_some() && found.part.is_none() && found.inside == kept.part
        });
        if !holds {
            seen.found = Some(found);
        }
    }
}

fn enclosing(frames: &[stylesheet::Frame]) -> Option<&'static str> {
    let mut end = frames.len();
    while end > 0 {
        let start = frames[..end].iter().rposition(|frame| frame.head)?;
        let classes: Vec<&str> = frames[start..end]
            .iter()
            .map(|frame| &*frame.name)
            .collect();
        let found = stylesheet::within(&frames[..start], || {
            stylesheet::part_at(classes[0], &classes[1..], stylesheet::State::default())
        });
        if found.is_some() {
            return found;
        }
        end = start;
    }
    None
}
