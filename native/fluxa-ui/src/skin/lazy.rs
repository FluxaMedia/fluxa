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

pub(super) fn tag(node: &Resolved) -> Option<&str> {
    node.children
        .iter()
        .find_map(|child| child.lazy.as_ref())
        .map(|handle| handle.tag())
}

pub(super) fn reusable(node: &Resolved) -> bool {
    node.lazy.as_ref().is_none_or(|handle| handle.carries_data()) && node.children.iter().all(reusable)
}

pub(super) fn realize_items(handle: &LazyList, range: Range<usize>) -> Vec<Vec<Resolved>> {
    REALIZER
        .get()
        .and_then(|realize| realize(handle, range))
        .unwrap_or_default()
}
