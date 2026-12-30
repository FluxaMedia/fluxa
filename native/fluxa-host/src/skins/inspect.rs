use super::*;
use fluxa_ui::{Inspected, StyleOrigin, StyleProblem};

const LISTED: usize = 12;

static PROBLEMS: Mutex<Vec<StyleProblem>> = Mutex::new(Vec::new());

pub(crate) fn toggle_inspector() {
    fluxa_ui::set_inspecting(!fluxa_ui::inspecting());
    super::theme::refresh_manager();
}

pub(crate) fn close_inspector() -> bool {
    let open = fluxa_ui::inspecting();
    if open {
        toggle_inspector();
    }
    open
}

fn place(origin: StyleOrigin, line: usize, language: &str) -> String {
    let skin = match origin {
        StyleOrigin::App => &DEFAULT,
        StyleOrigin::Skin => &ACTIVE,
        StyleOrigin::User => {
            return format!("{}:{line}", fluxa_ui::localized("inspector.own", language));
        }
    };
    let skin = skin.read().ok().and_then(|slot| slot.clone());
    let Some((file, line)) = skin.as_ref().and_then(|skin| skin.theme_place(line)) else {
        return format!("{line}");
    };
    let file = file.rsplit('/').next().unwrap_or(file);
    match origin {
        StyleOrigin::App => format!("Fluxa, {file}:{line}"),
        _ => format!("{file}:{line}"),
    }
}

pub(crate) fn inspector_data(found: &Inspected, language: &str) -> Value {
    let rect = found.rect;
    let styles: Vec<Value> = found
        .styles
        .iter()
        .rev()
        .take(LISTED)
        .map(|style| {
            json!({
                "text": format!("{}: {}", style.name, style.value),
                "from": format!(
                    "{}  {}",
                    style.selector,
                    place(style.origin, style.line, language)
                ),
            })
        })
        .collect();
    let tokens: Vec<Value> = found
        .tokens
        .iter()
        .map(|(name, value)| json!({"text": format!("--{name}: {value}")}))
        .collect();
    json!({
        "part": found.part.or(found.inside).unwrap_or(&found.selector),
        "inside": found.part.is_none() && found.inside.is_some(),
        "selector": found.selector,
        "size": format!("{:.0} × {:.0}", rect.width(), rect.height()),
        "x": rect.left(),
        "y": rect.top(),
        "width": rect.width(),
        "height": rect.height(),
        "left": rect.center().x > found.screen / 2.0,
        "styles": styles,
        "more": found.styles.len().saturating_sub(LISTED),
        "tokens": tokens,
    })
}

pub(super) fn keep_problems(problems: Vec<StyleProblem>) {
    if let Ok(mut kept) = PROBLEMS.lock() {
        *kept = problems;
    }
}

pub(super) fn problem_lines(own: bool, language: &str) -> Vec<String> {
    PROBLEMS
        .lock()
        .map(|kept| {
            kept.iter()
                .filter(|problem| {
                    problem.origin != StyleOrigin::App
                        && own == (problem.origin == StyleOrigin::User)
                })
                .map(|problem| {
                    format!(
                        "{}  {}",
                        place(problem.origin, problem.line, language),
                        problem.message
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}
