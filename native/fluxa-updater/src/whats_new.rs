use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const KINDS: [(&str, usize); 3] = [("feat", 3), ("fix", 3), ("perf", 2)];

#[derive(Serialize, Deserialize)]
struct Pending {
    version: String,
    notes: String,
}

pub struct WhatsNew {
    pub version: String,
    pub sections: Vec<(&'static str, Vec<String>)>,
    pub url: String,
}

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join("whats-new.json")
}

pub(crate) fn remember(data_dir: &Path, version: &str, notes: &str) {
    let pending = Pending {
        version: version.to_owned(),
        notes: notes.to_owned(),
    };
    if let Ok(text) = serde_json::to_string(&pending) {
        let _ = fs::write(path(data_dir), text);
    }
}

pub fn whats_new(data_dir: &Path) -> Option<WhatsNew> {
    let text = fs::read_to_string(path(data_dir)).ok()?;
    let pending: Pending = serde_json::from_str(&text).ok()?;
    (pending.version == crate::CURRENT_VERSION).then(|| summarize(&pending.version, &pending.notes))
}

pub fn dismiss_whats_new(data_dir: &Path) {
    let _ = fs::remove_file(path(data_dir));
}

pub fn summarize(version: &str, notes: &str) -> WhatsNew {
    let changes: Vec<(&str, String)> = notes.lines().filter_map(change).collect();
    let sections = KINDS
        .into_iter()
        .filter_map(|(kind, limit)| {
            let lines: Vec<String> = changes
                .iter()
                .filter(|(found, _)| *found == kind)
                .map(|(_, line)| line.clone())
                .take(limit)
                .collect();
            (!lines.is_empty()).then_some((kind, lines))
        })
        .collect();
    WhatsNew {
        version: version.to_owned(),
        sections,
        url: format!("https://github.com/FluxaMedia/fluxa/releases/tag/v{version}"),
    }
}

fn change(line: &str) -> Option<(&str, String)> {
    let (prefix, subject) = line.trim().strip_prefix("- ")?.split_once(':')?;
    let kind = prefix.split(['(', '!']).next()?;
    let subject = subject.split(" (`").next()?;
    let subject = subject.split(" by @").next()?.trim();
    let mut letters = subject.chars();
    let first = letters.next()?.to_uppercase();
    Some((kind, first.chain(letters).collect()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn commit_list_becomes_short_readable_sections() {
        let notes = "## What's Changed\n\n- fix(tv): keep focus (`abc123`)\n- feat: add a thing by @someone in #4\n- chore: bump\n**Full Changelog**: https://example.com";
        let summary = super::summarize("1.2.0", notes);
        assert_eq!(
            summary.sections,
            vec![
                ("feat", vec!["Add a thing".to_owned()]),
                ("fix", vec!["Keep focus".to_owned()]),
            ]
        );
    }
}
