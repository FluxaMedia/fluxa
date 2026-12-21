use super::*;
use fluxa_skin::LazyList;
use std::ops::Range;

type Realized = Vec<Vec<Resolved>>;
type Realize = dyn Fn(&LazyList, Range<usize>) -> Option<Realized> + Send + Sync;

type Generation = dyn Fn(&LazyList) -> Option<u64> + Send + Sync;
type Signature = Vec<(u64, usize, usize)>;

static REALIZER: std::sync::OnceLock<Box<Realize>> = std::sync::OnceLock::new();
static GENERATION: std::sync::OnceLock<Box<Generation>> = std::sync::OnceLock::new();

thread_local! {
    static MEMOS: RefCell<HashMap<String, Arc<Vec<Resolved>>>> = RefCell::new(HashMap::new());
    static FRESH: RefCell<HashMap<String, (String, Signature, Arc<Vec<Resolved>>)>> =
        RefCell::new(HashMap::new());
}

pub fn set_realizer(
    realize: impl Fn(&LazyList, Range<usize>) -> Option<Realized> + Send + Sync + 'static,
    generation: impl Fn(&LazyList) -> Option<u64> + Send + Sync + 'static,
) {
    let _ = REALIZER.set(Box::new(realize));
    let _ = GENERATION.set(Box::new(generation));
}

fn generation(handle: &LazyList) -> Option<u64> {
    GENERATION.get().and_then(|generation| generation(handle))
}

fn fresh(node: &Resolved, tag: &str, signature: &Signature) -> Option<Arc<Vec<Resolved>>> {
    FRESH.with(|fresh| {
        fresh
            .borrow()
            .get(&node.key)
            .filter(|(known, sig, _)| known == tag && sig == signature)
            .map(|(_, _, children)| children.clone())
    })
}

fn remember(node: &Resolved, tag: &str, signature: Signature, children: &Arc<Vec<Resolved>>) {
    FRESH.with(|fresh| {
        fresh.borrow_mut().insert(
            node.key.clone(),
            (tag.to_owned(), signature, children.clone()),
        )
    });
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

pub(super) fn has_flow(node: &Resolved) -> bool {
    node.children
        .iter()
        .any(|child| child.lazy.as_ref().is_some_and(|handle| handle.flow()))
}

fn flow_range(ui: &Ui, shape: &Resolved, count: usize) -> Range<usize> {
    let Some(handle) = &shape.lazy else {
        return 0..count;
    };
    let initial = handle.initial();
    let owner = shape
        .key
        .rsplit_once('.')
        .map_or(shape.key.as_str(), |(owner, _)| owner);
    let ctx = ui.ctx();
    let mut range = 0..initial;
    if let Some((offset, _)) = kit::scroll_state(ctx, "fluxa-skin")
        && let Some(origin) = flow_origin(owner)
    {
        let height = ui.clip_rect().height();
        let (mut first, mut last) = (None, 0);
        let mut top = origin;
        for index in 0..count {
            let bottom = top + flow_height(ctx, &format!("{}.{index}", shape.key));
            if bottom > offset - height && top < offset + height * 2.0 {
                first.get_or_insert(index);
                last = index;
            }
            top = bottom;
        }
        if let Some(first) = first {
            range = first.saturating_sub(1) / 2 * 2..((last + 2).div_ceil(2) * 2).min(count);
        }
    }
    if let Ok(windows) = GRID_WINDOWS.lock()
        && let Some(&(start, end)) = windows.get(owner)
    {
        range = range.start.min(start.min(count))..range.end.max(end.min(count));
    }
    range
}

pub(super) fn expand_flow(ui: &Ui, node: &Resolved) -> Resolved {
    let mut node = node.clone();
    let Some(realize) = REALIZER.get() else {
        return node;
    };
    let mut plan = Vec::new();
    let mut signature = Signature::new();
    let mut tag = String::new();
    for child in node.children.iter() {
        let Some(handle) = child.lazy.as_ref().filter(|handle| handle.flow()) else {
            plan.push((child, None));
            continue;
        };
        let range = flow_range(ui, child, handle.count());
        if tag != handle.tag() {
            tag = handle.tag().to_owned();
        }
        if let Some(generation) = generation(handle) {
            signature.push((generation, range.start, range.end));
        }
        plan.push((child, Some(range)));
    }
    let lazies = node
        .children
        .iter()
        .filter(|child| child.lazy.as_ref().is_some_and(|handle| handle.flow()))
        .count();
    let cacheable = signature.len() == lazies;
    if cacheable && let Some(known) = fresh(&node, &tag, &signature) {
        node.children = known;
        return node;
    }
    let mut children = Vec::new();
    for (child, range) in plan {
        let (Some(handle), Some(range)) = (child.lazy.as_ref().filter(|h| h.flow()), range) else {
            children.push(child.clone());
            continue;
        };
        let count = handle.count();
        let Some(mut realized) = realize(handle, range.clone()) else {
            continue;
        };
        realized.reverse();
        for index in 0..count {
            if range.contains(&index) {
                children.extend(realized.pop().unwrap_or_default());
                continue;
            }
            let key = run_key(&child.key, index);
            let mut far = stub(child, index, 1);
            far.key = key.clone();
            Arc::make_mut(&mut far.props).remove("run");
            Arc::make_mut(&mut far.props).insert("windowed".to_owned(), Value::String(key));
            children.push(far);
        }
    }
    node.children = memoized(&node.key, children);
    if cacheable {
        remember(&node, &tag, signature, &node.children.clone());
    }
    node
}

fn memoized(key: &str, children: Vec<Resolved>) -> Arc<Vec<Resolved>> {
    MEMOS.with(|memos| {
        let mut memos = memos.borrow_mut();
        match memos.get(key) {
            Some(known) if known.as_slice() == children.as_slice() => known.clone(),
            _ => {
                let fresh = Arc::new(children);
                memos.insert(key.to_owned(), fresh.clone());
                fresh
            }
        }
    })
}

pub(super) fn head(node: &Resolved) -> Vec<Resolved> {
    let (Some(realize), Some(handle)) = (REALIZER.get(), &node.lazy) else {
        return Vec::new();
    };
    let rows = if handle.flow() {
        handle.count()
    } else {
        HEAD.min(handle.count())
    };
    realize(handle, 0..rows)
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
    let mut plan = Vec::new();
    let mut signature = Signature::new();
    let mut tag = String::new();
    let mut lazies = 0;
    for child in node.children.iter() {
        let Some(handle) = &child.lazy else {
            plan.push((child, None));
            continue;
        };
        lazies += 1;
        let count = handle.count();
        let range = if alone { pick(child, count) } else { 0..count };
        if tag != handle.tag() {
            tag = handle.tag().to_owned();
        }
        if let Some(generation) = generation(handle) {
            signature.push((generation, range.start, range.end));
        }
        plan.push((child, Some(range)));
    }
    let cacheable = signature.len() == lazies;
    if cacheable && let Some(known) = fresh(&node, &tag, &signature) {
        node.children = known;
        return node;
    }
    let mut children = Vec::new();
    for (child, range) in plan {
        let (Some(handle), Some(range)) = (&child.lazy, range) else {
            children.push(child.clone());
            continue;
        };
        let count = handle.count();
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
    node.children = memoized(&node.key, children);
    if cacheable {
        remember(&node, &tag, signature, &node.children.clone());
    }
    node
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
