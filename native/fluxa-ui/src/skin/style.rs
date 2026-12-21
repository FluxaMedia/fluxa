use super::*;

pub(super) fn class_name(class: &str) -> std::sync::Arc<str> {
    thread_local! {
        static NAMES: RefCell<HashMap<String, std::sync::Arc<str>, crate::util::fast::Build>> =
            RefCell::new(HashMap::default());
    }
    NAMES.with(|names| {
        let mut names = names.borrow_mut();
        if let Some(found) = names.get(class) {
            return found.clone();
        }
        let name: std::sync::Arc<str> = std::sync::Arc::from(class);
        names.insert(class.to_owned(), name.clone());
        name
    })
}

pub(super) type ClassParts = (&'static str, &'static [&'static str]);

pub(super) fn class_parts(node: &Resolved, position: Option<(usize, usize)>) -> Option<ClassParts> {
    struct Entry {
        class: Box<str>,
        kind: Box<str>,
        position: Option<(usize, usize)>,
        parts: Option<ClassParts>,
    }
    #[derive(Default)]
    struct Cache {
        generation: u64,
        entries: HashMap<u64, Vec<Entry>, crate::util::fast::Build>,
    }
    thread_local! {
        static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
    }
    let class = node.class.as_deref()?;
    let generation = crate::theme::stylesheet::generation();
    let key = crate::util::fast::hash((class, &node.kind, position));
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.generation != generation {
            cache.entries.clear();
            cache.generation = generation;
        }
        let bucket = cache.entries.entry(key).or_default();
        if let Some(found) = bucket.iter().find(|entry| {
            *entry.class == *class && *entry.kind == *node.kind && entry.position == position
        }) {
            return found.parts;
        }
        crate::util::stats::count(&crate::util::stats::CLASS_MISSES);
        let parts = compute_class_parts(class, &node.kind, position);
        bucket.push(Entry {
            class: class.into(),
            kind: node.kind.as_str().into(),
            position,
            parts,
        });
        parts
    })
}

pub(super) fn compute_class_parts(
    class: &str,
    kind: &str,
    position: Option<(usize, usize)>,
) -> Option<ClassParts> {
    let classes: Vec<&str> = class.split_whitespace().collect();
    let index = classes
        .iter()
        .position(|class| crate::theme::stylesheet::has_rule(class))?;
    let mut modifiers: Vec<String> = classes
        .iter()
        .enumerate()
        .filter(|(at, _)| *at != index)
        .map(|(_, class)| (*class).to_owned())
        .collect();
    let default = format!("<{kind}>");
    if crate::theme::stylesheet::has_rule(&default) {
        modifiers.push(default);
    }
    if let Some((at, count)) = position {
        if at == 0 {
            modifiers.push("first-child".to_owned());
        }
        if at + 1 == count {
            modifiers.push("last-child".to_owned());
        }
        if count == 1 {
            modifiers.push("only-child".to_owned());
        }
        modifiers.push(format!("nth-child({})", at + 1));
        modifiers.push(format!(
            "nth-child({})",
            if at % 2 == 0 { "odd" } else { "even" }
        ));
    }
    let leaked: Vec<&'static str> = modifiers
        .into_iter()
        .map(|modifier| &*Box::leak(modifier.into_boxed_str()))
        .collect();
    Some((
        Box::leak(classes[index].to_owned().into_boxed_str()),
        Box::leak(leaked.into_boxed_slice()),
    ))
}
