use super::*;
use std::collections::HashSet;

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

fn relational() -> std::rc::Rc<[String]> {
    thread_local! {
        static WANTED: RefCell<(u64, std::rc::Rc<[String]>)> = RefCell::new((u64::MAX, [].into()));
    }
    let generation = crate::theme::stylesheet::generation();
    WANTED.with(|wanted| {
        let mut wanted = wanted.borrow_mut();
        if wanted.0 != generation {
            let names = crate::theme::stylesheet::places()
                .into_iter()
                .filter(|name| name.starts_with(['+', '~', '[', '@']))
                .collect();
            *wanted = (generation, names);
        }
        wanted.1.clone()
    })
}

#[derive(Clone)]
pub(super) struct Container {
    pub(super) name: Option<&'static str>,
    pub(super) size: Vec2,
}

fn queried(query: &str, containers: &[Container]) -> bool {
    let (name, query) = match query.split_once('/') {
        Some((name, query)) => (Some(name), query),
        None => (None, query),
    };
    let Some(container) = containers
        .iter()
        .rev()
        .find(|container| name.is_none_or(|name| container.name == Some(name)))
    else {
        return false;
    };
    let Some((feature, px)) = query.split_once(':') else {
        return false;
    };
    let side = if feature.ends_with("width") {
        container.size.x
    } else {
        container.size.y
    };
    px.parse().is_ok_and(|px: f32| {
        side > 0.0
            && if feature.starts_with("min") {
                side >= px
            } else {
                side <= px
            }
    })
}

pub(super) fn related_to(
    node: &Resolved,
    before: &[Resolved],
    containers: &[Container],
) -> Vec<String> {
    let has = |node: &Resolved, class: &str| {
        node.class
            .as_deref()
            .is_some_and(|all| all.split_whitespace().any(|known| known == class))
    };
    relational()
        .iter()
        .filter(|name| {
            if let Some(class) = name.strip_prefix('+') {
                before.last().is_some_and(|node| has(node, class))
            } else if let Some(class) = name.strip_prefix('~') {
                before.iter().any(|node| has(node, class))
            } else if let Some(query) = name.strip_prefix('@') {
                queried(query, containers)
            } else {
                name.strip_prefix('[')
                    .and_then(|rest| rest.strip_suffix(']'))
                    .and_then(|rest| rest.split_once('='))
                    .is_some_and(|(key, value)| {
                        node.props.contains_key(key) && prop(node, key) == value
                    })
            }
        })
        .cloned()
        .collect()
}

pub(super) fn with_pseudo(node: &Resolved) -> std::borrow::Cow<'_, [Resolved]> {
    let leaf = matches!(node.kind.as_str(), "text" | "image" | "icon" | "input" | "qr")
        && !node.key.ends_with(".__words");
    let classes = node.class.as_deref().filter(|_| !leaf).unwrap_or_default();
    let made = |suffix: &str| {
        let named: Vec<(String, &'static str)> = classes
            .split_whitespace()
            .filter_map(|class| {
                let name = format!("{class}{suffix}");
                let content = crate::theme::stylesheet::content_of(&name)?;
                Some((name, content))
            })
            .collect();
        let (_, content) = *named.first()?;
        let class: Vec<&str> = named.iter().map(|(name, _)| name.as_str()).collect();
        Some(Resolved {
            kind: if content.is_empty() { "box" } else { "text" }.to_owned(),
            key: format!("{}.{suffix}", node.key),
            style: None,
            class: Some(class.join(" ")),
            i18n: None,
            text: (!content.is_empty()).then(|| content.to_owned()),
            src: None,
            props: Default::default(),
            action: None,
            width: None,
            height: None,
            width_vw: None,
            height_vh: None,
            grow: None,
            fill: false,
            gap: None,
            padding: None,
            align: None,
            justify: None,
            children: Default::default(),
            lazy: None,
        })
    };
    let (before, after) = (made("__before"), made("__after"));
    let inline = node.children.iter().any(|child| decorated(child));
    if before.is_none() && after.is_none() && !inline {
        return node.children.as_slice().into();
    }
    before
        .into_iter()
        .chain(node.children.iter().map(|child| {
            if decorated(child) {
                wrapped(child)
            } else {
                child.clone()
            }
        }))
        .chain(after)
        .collect::<Vec<_>>()
        .into()
}

fn decorated(node: &Resolved) -> bool {
    node.kind == "text"
        && !node.key.ends_with(".__words")
        && node.class.as_deref().is_some_and(|classes| {
            classes.split_whitespace().any(|class| {
                ["__before", "__after"].iter().any(|suffix| {
                    crate::theme::stylesheet::content_of(&format!("{class}{suffix}")).is_some()
                })
            })
        })
}

fn wrapped(text: &Resolved) -> Resolved {
    let mut words = text.clone();
    words.key = format!("{}.__words", text.key);
    words.class = None;
    words.action = None;
    let mut row = text.clone();
    row.kind = "row".to_owned();
    row.text = None;
    row.i18n = None;
    row.children = std::sync::Arc::new(vec![words]);
    row
}

pub(super) fn class_parts(
    node: &Resolved,
    position: Option<(usize, usize)>,
    related: &[String],
) -> Option<ClassParts> {
    struct Entry {
        class: Box<str>,
        kind: Box<str>,
        place: Place,
        parts: Option<ClassParts>,
    }
    #[derive(Default)]
    struct Cache {
        generation: u64,
        places: HashSet<String>,
        entries: HashMap<u64, Vec<Entry>, crate::util::fast::Build>,
    }
    thread_local! {
        static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
    }
    let class = node.class.as_deref()?;
    let generation = crate::theme::stylesheet::generation();
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.generation != generation {
            cache.entries.clear();
            cache.places = crate::theme::stylesheet::places();
            cache.generation = generation;
        }
        let mut place = place_in(&cache.places, position);
        place.extend_from_slice(related);
        let key = crate::util::fast::hash((class, &node.kind, &place));
        let bucket = cache.entries.entry(key).or_default();
        if let Some(found) = bucket.iter().find(|entry| {
            *entry.class == *class && *entry.kind == *node.kind && entry.place == place
        }) {
            return found.parts;
        }
        crate::util::stats::count(&crate::util::stats::CLASS_MISSES);
        let parts = compute_class_parts(class, &node.kind, &place);
        bucket.push(Entry {
            class: class.into(),
            kind: node.kind.as_str().into(),
            place,
            parts,
        });
        parts
    })
}

type Place = Vec<String>;

fn place_in(places: &HashSet<String>, position: Option<(usize, usize)>) -> Place {
    let Some((at, count)) = position.filter(|_| !places.is_empty()) else {
        return Vec::new();
    };
    let edges = [
        (at == 0, "first-child"),
        (at + 1 == count, "last-child"),
        (count == 1, "only-child"),
        (at % 2 == 0, "nth-child(odd)"),
        (at % 2 == 1, "nth-child(even)"),
    ];
    edges
        .into_iter()
        .filter(|(met, _)| *met)
        .map(|(_, name)| name.to_owned())
        .chain([format!("nth-child({})", at + 1)])
        .filter(|name| places.contains(name))
        .collect()
}

pub(super) fn compute_class_parts(
    class: &str,
    kind: &str,
    place: &[String],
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
    modifiers.extend_from_slice(place);
    let leaked: Vec<&'static str> = modifiers
        .into_iter()
        .map(|modifier| &*Box::leak(modifier.into_boxed_str()))
        .collect();
    Some((
        Box::leak(classes[index].to_owned().into_boxed_str()),
        Box::leak(leaked.into_boxed_slice()),
    ))
}
