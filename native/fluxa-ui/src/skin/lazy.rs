use super::*;
use fluxa_skin::LazyList;
use std::ops::Range;

type Realized = Vec<Vec<Resolved>>;
type Realize = dyn Fn(&LazyList, Range<usize>) -> Option<Realized> + Send + Sync;

static REALIZER: std::sync::OnceLock<Box<Realize>> = std::sync::OnceLock::new();

thread_local! {
    static MEMOS: RefCell<HashMap<String, Arc<Vec<Resolved>>>> = RefCell::new(HashMap::new());
}

pub fn set_realizer(
    realize: impl Fn(&LazyList, Range<usize>) -> Option<Realized> + Send + Sync + 'static,
) {
    let _ = REALIZER.set(Box::new(realize));
}

fn run_key(key: &str, index: usize) -> String {
    format!("{key}.{index}")
}

fn stub(shape: &Resolved, index: usize, count: usize) -> Resolved {
    let mut far = Resolved::far_run(run_key(&shape.key, index), count);
    far.class = shape.class.clone();
    far.style = shape.style.clone();
    far.width = shape.width;
    far.height = shape.height;
    far.width_vw = shape.width_vw;
    far.height_vh = shape.height_vh;
    far.grow = shape.grow;
    far.fill = shape.fill;
    far
}

fn wanted<A: HomeAssets>(
    node: &Resolved,
    shape: &Resolved,
    count: usize,
    gap: f32,
    offset: f32,
    reach: f32,
    env: &Env<'_, A>,
) -> Range<usize> {
    let width = (node.children.len() == 1)
        .then(|| card_width(shape, env))
        .flatten();
    let Some(width) = width else {
        return 0..count;
    };
    let pitch = width + gap;
    let lo = ((offset - reach - width) / pitch).ceil().max(0.0) as usize;
    let hi = (((offset + reach * 2.0) / pitch).floor().max(0.0) as usize).min(count - 1);
    let mut start = (lo / 4 * 4).min(count);
    let mut end = ((hi + 1).div_ceil(4) * 4).min(count);
    if let Ok(windows) = GRID_WINDOWS.lock()
        && let Some(&(first, last)) = windows.get(&node.key)
    {
        start = start.min(first.min(count));
        end = end.max(last.min(count));
    }
    start..end.max(start)
}

const HEAD: usize = 10;

pub(super) fn head(node: &Resolved) -> Vec<Resolved> {
    let (Some(realize), Some(handle)) = (REALIZER.get(), &node.lazy) else {
        return Vec::new();
    };
    realize(handle, 0..HEAD.min(handle.count()))
        .map(|items| items.into_iter().flatten().collect())
        .unwrap_or_default()
}

pub(super) fn expand<A: HomeAssets>(
    node: &Resolved,
    gap: f32,
    offset: f32,
    reach: f32,
    env: &Env<'_, A>,
) -> Resolved {
    expand_with(node, |child, count| {
        wanted(node, child, count, gap, offset, reach, env)
    })
}

pub(super) fn expand_with(
    node: &Resolved,
    pick: impl Fn(&Resolved, usize) -> Range<usize>,
) -> Resolved {
    let mut node = node.clone();
    let Some(realize) = REALIZER.get() else {
        return node;
    };
    if !node.children.iter().any(|child| child.lazy.is_some()) {
        return node;
    }
    let alone = node.children.len() == 1;
    let mut children = Vec::new();
    for child in node.children.iter() {
        let Some(handle) = &child.lazy else {
            children.push(child.clone());
            continue;
        };
        let count = handle.count();
        let range = if alone { pick(child, count) } else { 0..count };
        let Some(realized) = realize(handle, range.clone()) else {
            continue;
        };
        if range.start > 0 {
            children.push(stub(child, 0, range.start));
        }
        children.extend(realized.into_iter().flatten());
        if range.end < count {
            children.push(stub(child, range.end, count - range.end));
        }
    }
    let key = node.key.clone();
    node.children = MEMOS.with(|memos| {
        let mut memos = memos.borrow_mut();
        match memos.get(&key) {
            Some(known) if known.as_slice() == children.as_slice() => known.clone(),
            _ => {
                let fresh = Arc::new(children);
                memos.insert(key, fresh.clone());
                fresh
            }
        }
    });
    node
}
