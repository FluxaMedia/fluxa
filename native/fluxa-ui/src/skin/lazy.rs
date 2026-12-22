use super::*;
use fluxa_skin::LazyList;
use std::ops::Range;

type Realized = Vec<Vec<Resolved>>;
type Realize = dyn Fn(&LazyList, Range<usize>) -> Option<Realized> + Send + Sync;

type Generation = dyn Fn(&LazyList) -> Option<u64> + Send + Sync;

static REALIZER: std::sync::OnceLock<Box<Realize>> = std::sync::OnceLock::new();
static GENERATION: std::sync::OnceLock<Box<Generation>> = std::sync::OnceLock::new();

pub fn set_realizer(
    realize: impl Fn(&LazyList, Range<usize>) -> Option<Realized> + Send + Sync + 'static,
    generation: impl Fn(&LazyList) -> Option<u64> + Send + Sync + 'static,
) {
    let _ = REALIZER.set(Box::new(realize));
    let _ = GENERATION.set(Box::new(generation));
}

pub(super) fn sliced_tag(node: &Resolved) -> Option<&str> {
    node.children
        .iter()
        .filter_map(|child| child.lazy.as_ref())
        .find(|handle| handle.flow())
        .map(|handle| handle.tag())
}

pub(super) fn reusable(node: &Resolved) -> bool {
    node.lazy.as_ref().is_none_or(|handle| handle.carries_data()) && node.children.iter().all(reusable)
}

pub(super) fn realize_all(node: &Resolved) -> Resolved {
    let mut node = node.clone();
    let Some(realize) = REALIZER.get() else {
        return node;
    };
    let mut children = Vec::new();
    for child in node.children.iter() {
        let Some(handle) = &child.lazy else {
            children.push(child.clone());
            continue;
        };
        if let Some(realized) = realize(handle, 0..handle.count()) {
            children.extend(realized.into_iter().flatten());
        }
    }
    node.children = Arc::new(children);
    node
}

pub(super) fn windowable(node: &Resolved) -> Option<&Arc<LazyList>> {
    match node.children.as_slice() {
        [only] => only.lazy.as_ref().filter(|handle| !handle.flow()),
        _ => None,
    }
}

pub(super) fn realize_range(handle: &LazyList, range: Range<usize>) -> Vec<Resolved> {
    REALIZER
        .get()
        .and_then(|realize| realize(handle, range))
        .map(|items| items.into_iter().flatten().collect())
        .unwrap_or_default()
}

pub(super) fn windowed(node: &Resolved, children: Vec<Resolved>) -> Resolved {
    let mut node = node.clone();
    node.children = Arc::new(children);
    node
}
