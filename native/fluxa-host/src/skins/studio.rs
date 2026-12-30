use super::*;
use fluxa_ui::TokenKind;

pub fn default_files() -> BTreeMap<&'static str, &'static str> {
    DEFAULT_FILES.iter().copied().collect()
}

pub fn unpack(
    css: &str,
    beside: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, Vec<String>> {
    let script = |name: &str| {
        beside
            .get(name)
            .cloned()
            .ok_or_else(|| format!("{name} is not in this file, choose the zip"))
    };
    fluxa_skin::files_from_css(css, None, &script).map(|(_, files)| files.into_iter().collect())
}

pub fn wear(files: &BTreeMap<String, String>) -> Vec<String> {
    if DEFAULT.read().is_ok_and(|slot| slot.is_none()) {
        load_default();
    }
    let default = DEFAULT.read().ok().and_then(|slot| slot.clone());
    let skin = if files.is_empty() {
        None
    } else {
        let files: Vec<_> = files
            .iter()
            .map(|(name, text)| (name.as_str(), text.as_str()))
            .collect();
        match fluxa_skin::load_files(&files, default.as_deref()) {
            Ok(skin) => Some(Arc::new(skin)),
            Err(problems) => return problems,
        }
    };
    put_on(skin, default.as_deref());
    super::inspect::problem_lines(false, "en")
}

pub fn read_theme(code: &str) -> BTreeMap<String, String> {
    fluxa_ui::read_theme(code).0.into_iter().collect()
}

pub fn tokens() -> Value {
    let word = |key: &str| fluxa_ui::localized(key, "en");
    fluxa_ui::theme_tokens()
        .iter()
        .map(|token| {
            let choices: Vec<Value> = token
                .choices()
                .iter()
                .map(|choice| match token.kind {
                    TokenKind::Choice(_) => {
                        json!({"value": choice, "label": word(&format!("theme.choice.{choice}"))})
                    }
                    _ => json!({"value": choice, "label": choice}),
                })
                .collect();
            json!({
                "name": token.name,
                "label": word(&format!("theme.{}", token.name)),
                "group": word(&format!("theme.group.{}", token.group)),
                "kind": match token.kind {
                    TokenKind::Color => "color",
                    TokenKind::Length => "length",
                    TokenKind::Number => "number",
                    TokenKind::Ratio => "ratio",
                    TokenKind::Choice(_) => "choice",
                },
                "min": token.min,
                "max": token.max,
                "step": token.step,
                "choices": choices,
                "value": fluxa_ui::theme_value(&token.name),
                "shown": token.shown(),
            })
        })
        .collect()
}
