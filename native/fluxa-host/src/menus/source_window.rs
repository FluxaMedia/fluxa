//! The window over the list of sources with the videos inside one of them.

use crate::*;
use fluxa_core::source_files::{Kind, SourceFile};
use fluxa_ui::localized;

/// Picks from here on are tabs, the ones before are files of the open tab.
pub(crate) const TAB: usize = 100_000;

const KINDS: [(Kind, &str); 3] = [
    (Kind::Episode, "sources.files_episodes"),
    (Kind::Special, "sources.files_specials"),
    (Kind::Extra, "sources.files_extras"),
];

enum Files {
    Loading,
    Failed,
    Ready(Vec<SourceFile>),
}

pub(crate) struct Window {
    stream: Value,
    files: Files,
    kind: Kind,
}

fn base(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_lowercase()
}

fn size(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1e6;
    if megabytes >= 1000.0 {
        format!("{:.1} GB", megabytes / 1000.0)
    } else {
        format!("{megabytes:.0} MB")
    }
}

impl Window {
    pub(crate) fn new(stream: Value) -> Self {
        Self {
            stream,
            files: Files::Loading,
            kind: Kind::Episode,
        }
    }

    fn all(&self) -> &[SourceFile] {
        match &self.files {
            Files::Ready(files) => files,
            Files::Loading | Files::Failed => &[],
        }
    }

    fn shown(&self) -> impl Iterator<Item = &SourceFile> {
        self.all().iter().filter(|file| file.kind == self.kind)
    }

    fn tabs(&self) -> Vec<(Kind, &'static str)> {
        KINDS
            .into_iter()
            .filter(|(kind, _)| self.all().iter().any(|file| file.kind == *kind))
            .collect()
    }

    pub(crate) fn len(&self) -> usize {
        self.shown().count()
    }

    /// Whether the add-on's own link plays this file.
    fn linked(&self, file: &SourceFile) -> bool {
        self.stream
            .pointer("/behaviorHints/filename")
            .and_then(Value::as_str)
            .is_some_and(|name| base(name) == base(&file.path))
    }

    /// Which file of the open tab to stand on: the add-on's own, else the first.
    fn first(&self) -> usize {
        self.shown()
            .position(|file| self.linked(file))
            .unwrap_or_default()
    }

    pub(crate) fn fill(&mut self, answer: Option<(String, Vec<SourceFile>)>) -> usize {
        let Some((hash, files)) = answer.filter(|(_, files)| !files.is_empty()) else {
            self.files = Files::Failed;
            return 0;
        };
        self.stream["infoHash"] = hash.into();
        self.kind = files
            .iter()
            .find(|file| self.linked(file))
            .unwrap_or(&files[0])
            .kind;
        self.files = Files::Ready(files);
        self.first()
    }

    pub(crate) fn show_tab(&mut self, tab: usize) -> usize {
        if let Some((kind, _)) = self.tabs().get(tab) {
            self.kind = *kind;
        }
        self.first()
    }

    pub(crate) fn next_tab(&mut self, back: bool) -> usize {
        let tabs = self.tabs();
        let open = tabs.iter().position(|(kind, _)| *kind == self.kind);
        let step = if back { tabs.len().saturating_sub(1) } else { 1 };
        self.show_tab((open.unwrap_or_default() + step) % tabs.len().max(1))
    }

    pub(crate) fn picked(&self, index: usize) -> Option<(Value, SourceFile)> {
        let file = self.shown().nth(index)?.clone();
        Some((self.stream.clone(), file))
    }

    pub(crate) fn view(&self, selected: Option<usize>, language: &str) -> Value {
        let mut seasons: Vec<_> = self.shown().filter_map(|file| file.season).collect();
        seasons.dedup();
        let headed = self.kind == Kind::Episode && seasons.len() > 1;
        let mut open = None;
        let rows: Vec<_> = self
            .shown()
            .enumerate()
            .map(|(index, file)| {
                let begins = headed && open != Some(file.season);
                open = Some(file.season);
                let heading = begins.then(|| match file.season {
                    Some(season) => localized("format.season_number", language)
                        .replace("%s", &season.to_string()),
                    None => localized("sources.files_episodes", language),
                });
                json!({
                    "index": index,
                    "heading": heading,
                    "number": file.episode.map(|episode| format!("E{episode}")),
                    "name": file.name(),
                    "size": size(file.size),
                    "linked": self.linked(file),
                    "selected": selected == Some(index),
                })
            })
            .collect();
        let tabs = self.tabs();
        let message = match self.files {
            Files::Loading => Some("sources.files_loading"),
            Files::Failed => Some("sources.files_failed"),
            Files::Ready(_) => None,
        };
        json!({
            "source": crate::menus::stream_menu::title(&self.stream),
            "message": message.map(|key| localized(key, language)),
            "tabbed": tabs.len() > 1,
            "tabs": tabs.iter().enumerate().map(|(tab, (kind, key))| json!({
                "index": TAB + tab,
                "label": format!(
                    "{} ({})",
                    localized(key, language),
                    self.all().iter().filter(|file| file.kind == *kind).count()
                ),
                "open": *kind == self.kind,
            })).collect::<Vec<_>>(),
            "rows": rows,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> Window {
        let file = |path: &str, kind, season, episode| SourceFile {
            path: path.to_owned(),
            size: 1_400_000_000,
            kind,
            season,
            episode,
        };
        let mut window = Window::new(json!({"behaviorHints": {"filename": "s2e1.mkv"}}));
        assert_eq!((window.len(), window.next_tab(false)), (0, 0));
        assert!(window.view(None, "en")["message"].is_string());
        let first = window.fill(Some((
            "ab".repeat(20),
            vec![
                file("P/s1e1.mkv", Kind::Episode, Some(1), Some(1)),
                file("P/s2e1.mkv", Kind::Episode, Some(2), Some(1)),
                file("P/NCOP.mkv", Kind::Extra, None, None),
            ],
        )));
        assert_eq!(first, 1);
        window
    }

    #[test]
    fn it_opens_on_the_addons_file_with_a_heading_for_each_season() {
        let view = window().view(Some(1), "en");
        assert_eq!(view["rows"].as_array().unwrap().len(), 2);
        assert!(view["rows"][0]["heading"].is_string() && view["rows"][1]["heading"].is_string());
        assert_eq!(view["rows"][1]["linked"], true);
        assert_eq!(view["rows"][1]["size"], "1.4 GB");
        assert!(view["message"].is_null() && view["tabbed"] == true);
    }

    #[test]
    fn left_and_right_go_round_the_tabs_that_have_files() {
        let mut window = window();
        window.next_tab(false);
        assert_eq!(window.picked(0).unwrap().1.path, "P/NCOP.mkv");
        assert!(window.picked(1).is_none());
        window.next_tab(false);
        assert_eq!(window.picked(0).unwrap().1.path, "P/s1e1.mkv");
        window.next_tab(true);
        assert_eq!(window.len(), 1);
    }

    #[test]
    fn a_source_without_files_says_so() {
        let mut window = Window::new(json!({}));
        window.fill(None);
        assert!(window.view(None, "en")["message"].is_string() && window.picked(0).is_none());
    }
}
