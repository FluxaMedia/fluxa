use super::*;

pub(super) const LINT_SLACK: f32 = 0.5;

pub(super) const PAN_SLACK: f32 = 2.0;

pub(super) fn report(placed: &Placed) {
    if MUTED.with(std::cell::Cell::get) {
        return;
    }
    static SINK: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let Some(path) = SINK.get_or_init(|| std::env::var("FLUXA_LAYOUT_LINT").ok()) else {
        return;
    };
    let found = placed.lint();
    if found.is_empty() {
        return;
    }
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        for line in found {
            let _ = writeln!(file, "{line}");
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Placed {
    pub id: Option<usize>,
    pub rect: Rect,
    pub children: Vec<Placed>,
    pub layered: bool,
    pub bleeds: bool,
    pub pan: Option<Pan>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Pan {
    pub key: u64,
    pub viewport: Rect,
    pub content: f32,
}

impl Placed {
    pub fn find(&self, id: usize) -> Option<Rect> {
        if self.id == Some(id) {
            return Some(self.rect);
        }
        self.children.iter().find_map(|child| child.find(id))
    }

    pub fn rects_by_id(&self) -> std::collections::HashMap<usize, Rect> {
        let mut rects = std::collections::HashMap::new();
        self.collect_ids(&mut rects);
        rects
    }

    pub(super) fn collect_ids(&self, rects: &mut std::collections::HashMap<usize, Rect>) {
        if let Some(id) = self.id {
            rects.entry(id).or_insert(self.rect);
        }
        for child in &self.children {
            child.collect_ids(rects);
        }
    }

    pub fn lint(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.lint_into("root", &mut out);
        out
    }

    pub(super) fn label(&self, path: &str, index: usize) -> String {
        match self.children[index].id {
            Some(id) => format!("{path}/#{id}"),
            None => format!("{path}/{index}"),
        }
    }

    pub(super) fn lint_into(&self, path: &str, out: &mut Vec<String>) {
        let room = self.rect.expand(LINT_SLACK);
        let hollow = self.rect.width() <= LINT_SLACK || self.rect.height() <= LINT_SLACK;
        for (index, child) in self.children.iter().enumerate() {
            let name = self.label(path, index);
            let visible = child.rect.width() > LINT_SLACK && child.rect.height() > LINT_SLACK;
            if visible
                && !hollow
                && !child.bleeds
                && self.pan.is_none()
                && !room.contains_rect(child.rect)
            {
                out.push(format!(
                    "{name} overflows its parent: {:?} not inside {:?}",
                    child.rect, self.rect
                ));
            }
            if !self.layered {
                for (other, sibling) in self.children.iter().enumerate().skip(index + 1) {
                    let shared = child.rect.intersect(sibling.rect);
                    if shared.width() > LINT_SLACK && shared.height() > LINT_SLACK {
                        out.push(format!(
                            "{name} overlaps {}: {:?} and {:?}",
                            self.label(path, other),
                            child.rect,
                            sibling.rect
                        ));
                    }
                }
            }
            child.lint_into(&name, out);
        }
    }

    pub fn tagged(&self) -> Vec<(usize, Rect)> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out.sort_by_key(|(id, _)| *id);
        out
    }

    pub(super) fn collect(&self, out: &mut Vec<(usize, Rect)>) {
        if let Some(id) = self.id {
            out.push((id, self.rect));
        }
        for child in &self.children {
            child.collect(out);
        }
    }
}
