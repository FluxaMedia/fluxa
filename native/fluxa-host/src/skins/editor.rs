use super::*;
use fluxa_ui::{ThemeToken, TokenKind};
use std::collections::BTreeMap;

const UNDO_DEPTH: usize = 50;
pub(super) const FIELD: &str = "theme:";

type Values = BTreeMap<String, String>;

#[derive(Default)]
struct Editor {
    values: Values,
    past: Vec<Values>,
    typing: Option<String>,
    problem: Option<String>,
}

static EDITOR: LazyLock<Mutex<Editor>> = LazyLock::new(Default::default);

fn path() -> Option<PathBuf> {
    let manager = MANAGER.lock().ok()?;
    Some(manager.data_dir.as_ref()?.join("theme.css"))
}

pub(super) fn sheet() -> String {
    EDITOR
        .lock()
        .ok()
        .filter(|editor| !editor.values.is_empty())
        .map(|editor| format!(":root {{ {} }} ", fluxa_ui::theme_code(&editor.values)))
        .unwrap_or_default()
}

pub(super) fn open(data_dir: &Path) {
    let code = std::fs::read_to_string(data_dir.join("theme.css")).unwrap_or_default();
    let (values, problems) = fluxa_ui::read_theme(&code);
    for problem in problems {
        crate::host_log(format!("theme.css: {problem}"));
    }
    if let Ok(mut editor) = EDITOR.lock() {
        let values = values.into_iter().collect();
        if editor.values != values {
            *editor = Editor {
                values,
                ..Editor::default()
            };
        }
    }
}

fn change(typed: Option<&str>, edit: impl FnOnce(&mut Values)) {
    let Ok(mut editor) = EDITOR.lock() else {
        return;
    };
    editor.problem = None;
    let before = editor.values.clone();
    edit(&mut editor.values);
    if editor.values != before {
        if typed.is_none() || editor.typing.as_deref() != typed {
            editor.past.push(before);
            let extra = editor.past.len().saturating_sub(UNDO_DEPTH);
            editor.past.drain(..extra);
        }
        editor.typing = typed.map(str::to_owned);
    }
    drop(editor);
    store();
    show_fields(typed);
}

fn store() {
    if let Some(path) = path() {
        let sheet = sheet();
        let saved = if sheet.is_empty() {
            match std::fs::remove_file(path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        } else {
            std::fs::write(path, sheet.trim_end())
        };
        if let Err(error) = saved {
            fail(error.to_string());
        }
    }
    restyle();
}

fn fail(problem: String) {
    if let Ok(mut editor) = EDITOR.lock() {
        editor.problem = Some(problem);
    }
    refresh_manager();
}

pub(super) fn show_fields(except: Option<&str>) {
    for token in fluxa_ui::theme_tokens() {
        if token.kind == TokenKind::Color && except != Some(token.name.as_str()) {
            set_field(
                &format!("{FIELD}{}", token.name),
                fluxa_ui::theme_value(&token.name),
            );
        }
    }
}

fn token(name: &str) -> Option<&'static ThemeToken> {
    fluxa_ui::theme_tokens()
        .iter()
        .find(|token| token.name == name)
}

pub(super) fn typed(field: &str, value: &str) -> bool {
    let Some(token) = field.strip_prefix(FIELD).and_then(token) else {
        return false;
    };
    match token.check(value) {
        Ok(()) => change(Some(&token.name), |values| {
            values.insert(token.name.clone(), value.trim().to_owned());
        }),
        Err(problem) => fail(problem),
    }
    true
}

pub(crate) fn theme_op(op: &str, name: &str, value: &str) -> Option<String> {
    let put = |value: String| {
        change(None, |values| {
            values.insert(name.to_owned(), value);
        });
    };
    match op {
        "theme_set" => match token(name).map(|token| token.check(value)) {
            Some(Ok(())) => put(value.to_owned()),
            Some(Err(problem)) => fail(problem),
            None => {}
        },
        "theme_up" | "theme_down" => {
            let steps = if op == "theme_up" { 1.0 } else { -1.0 };
            if let Some(next) = token(name).and_then(|token| token.nudged(steps)) {
                put(next);
            }
        }
        "theme_reset" => change(None, |values| {
            values.remove(name);
        }),
        "theme_clear" => change(None, Values::clear),
        "theme_undo" => undo(),
        "theme_paste" => paste(&field_value("themeCode").unwrap_or_default()),
        "theme_copy" => {
            let editor = EDITOR.lock().ok()?;
            return Some(fluxa_ui::theme_code(&editor.values)).filter(|code| !code.is_empty());
        }
        _ => {}
    }
    None
}

fn undo() {
    let Ok(mut editor) = EDITOR.lock() else {
        return;
    };
    let Some(last) = editor.past.pop() else {
        return;
    };
    editor.values = last;
    editor.typing = None;
    editor.problem = None;
    drop(editor);
    store();
    show_fields(None);
}

fn paste(code: &str) {
    let (values, problems) = fluxa_ui::read_theme(code);
    if !values.is_empty() {
        change(None, |current| *current = values.into_iter().collect());
        set_field("themeCode", String::new());
    }
    if !problems.is_empty() {
        fail(problems.join("; "));
    }
}

pub(super) fn data(language: &str, fields: &HashMap<String, String>) -> Value {
    let Ok(editor) = EDITOR.lock() else {
        return Value::Null;
    };
    let word = |key: &str| fluxa_ui::localized(key, language).to_owned();
    let mut groups: Vec<Value> = Vec::new();
    for token in fluxa_ui::theme_tokens() {
        let now = fluxa_ui::theme_value(&token.name);
        let field = format!("{FIELD}{}", token.name);
        let choices: Vec<Value> = token
            .choices()
            .iter()
            .map(|choice| {
                let label = match token.kind {
                    TokenKind::Choice(_) => word(&format!("theme.choice.{choice}")),
                    _ => choice.clone(),
                };
                json!({
                    "value": choice,
                    "label": label,
                    "selected": choice.eq_ignore_ascii_case(now.trim()),
                })
            })
            .collect();
        let color = token.kind == TokenKind::Color;
        let row = json!({
            "id": token.name,
            "label": word(&format!("theme.{}", token.name)),
            "shown": token.shown(),
            "color": color,
            "stepped": token.is_stepped(),
            "picks": !color && !choices.is_empty(),
            "choices": choices,
            "field": field,
            "typed": fields.get(&field).unwrap_or(&now),
            "changed": editor.values.contains_key(&token.name),
        });
        match groups.last_mut().filter(|group| group["id"] == token.group) {
            Some(group) => group["rows"].as_array_mut().expect("rows").push(row),
            None => groups.push(json!({
                "id": token.group,
                "title": word(&format!("theme.group.{}", token.group)),
                "rows": [row],
            })),
        }
    }
    json!({
        "groups": groups,
        "changed": !editor.values.is_empty(),
        "undo": !editor.past.is_empty(),
        "problem": editor.problem,
        "code": fluxa_ui::theme_code(&editor.values),
    })
}
