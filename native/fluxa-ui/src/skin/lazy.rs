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
