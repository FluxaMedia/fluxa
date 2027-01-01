use std::collections::BTreeSet;
use std::sync::Arc;

use crate::package::Files;

const IMPORT_DEPTH: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub family: String,
    pub weight: Option<f32>,
    pub data: Arc<Vec<u8>>,
}

pub(crate) fn theme_files(
    files: &dyn Files,
    listed: &[String],
    problems: &mut Vec<String>,
) -> Vec<(String, String)> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for file in listed {
        include(files, file, 0, &mut seen, &mut out, problems);
    }
    out
}

fn include(
    files: &dyn Files,
    file: &str,
    depth: usize,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<(String, String)>,
    problems: &mut Vec<String>,
) {
    if !seen.insert(file.to_owned()) {
        return;
    }
    let Ok(css) = files.read(file) else {
        problems.push(format!("theme {file:?} is missing"));
        return;
    };
    let mut kept = String::with_capacity(css.len());
    for line in css.split_inclusive('\n') {
        let Some(rest) = line.trim().strip_prefix("@import ") else {
            kept.push_str(line);
            continue;
        };
        let target = rest.trim_end_matches(';').trim();
        let target = target
            .strip_prefix("url(")
            .and_then(|inner| inner.strip_suffix(')'))
            .unwrap_or(target)
            .trim_matches(['"', '\'']);
        match beside(file, target) {
            Some(path) if depth < IMPORT_DEPTH => {
                include(files, &path, depth + 1, seen, out, problems);
            }
            Some(path) => problems.push(format!("{file}: {path} is imported too deeply")),
            None => problems.push(format!("{file}: only skin files can be imported, got {target}")),
        }
        if line.ends_with('\n') {
            kept.push('\n');
        }
    }
    out.push((file.to_owned(), kept));
}

fn beside(file: &str, target: &str) -> Option<String> {
    if target.contains(':') || target.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = file.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

pub(crate) fn link(
    files: &dyn Files,
    file: &str,
    css: &str,
    fonts: &mut Vec<Font>,
    problems: &mut Vec<String>,
) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(at) = rest.find("@font-face") {
        let (before, from) = rest.split_at(at);
        out.push_str(&pictures(files, file, before, problems));
        let end = from.find('}').map_or(from.len(), |end| end + 1);
        match font(files, file, &from[..end]) {
            Ok(found) => fonts.push(found),
            Err(problem) => problems.push(format!("{file}: @font-face {problem}")),
        }
        out.extend(from[..end].matches('\n'));
        rest = &from[end..];
    }
    out.push_str(&pictures(files, file, rest, problems));
    out
}

fn pictures(files: &dyn Files, file: &str, css: &str, problems: &mut Vec<String>) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(at) = rest.find("url(") {
        let (before, from) = rest.split_at(at + "url(".len());
        out.push_str(before);
        let Some((inner, after)) = from.split_once(')') else {
            rest = from;
            break;
        };
        let target = inner.trim().trim_matches(['"', '\'']);
        match beside(file, target).ok_or_else(|| format!("only skin files, got {target}")) {
            Ok(path) => match files.locate(&path) {
                Ok(url) => out.push_str(&format!("\"{url}\"")),
                Err(problem) => problems.push(format!("{file}: {problem}")),
            },
            Err(problem) => problems.push(format!("{file}: url() takes {problem}")),
        }
        out.push(')');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn font(files: &dyn Files, file: &str, block: &str) -> Result<Font, String> {
    let body = block
        .split_once('{')
        .and_then(|(_, body)| body.strip_suffix('}'))
        .ok_or("needs a block")?;
    let value = |wanted: &str| {
        body.split(';').find_map(|declaration| {
            let (name, value) = declaration.split_once(':')?;
            (name.trim() == wanted).then(|| value.trim())
        })
    };
    let family = value("font-family")
        .ok_or("needs font-family")?
        .trim_matches(['"', '\''])
        .to_owned();
    let source = value("src")
        .and_then(|src| src.split_once("url("))
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(inner, _)| inner.trim().trim_matches(['"', '\'']))
        .ok_or("needs src: url(...)")?;
    let path = beside(file, source).ok_or_else(|| format!("src must be a skin file, got {source}"))?;
    let weight = match value("font-weight") {
        None => None,
        Some("normal") => Some(400.0),
        Some("bold") => Some(700.0),
        Some(other) => Some(other.parse().map_err(|_| format!("bad font-weight {other}"))?),
    };
    Ok(Font {
        family,
        weight,
        data: Arc::new(files.bytes(&path)?),
    })
}
