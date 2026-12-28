use crate::expr::{
    Expr, Held, Origin, Scope, Segment, Template, extend_origin, origin_name, resolve_origin, truthy,
    within,
};
use crate::layout::{Align, Justify, MAX_DEPTH, Node, Pad, Size};
use serde_json::Value;
use std::hash::{Hash, Hasher};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Arc;

const MAX_NODES: usize = 12000;
const DEFAULT_LIST_LIMIT: usize = 200;
const AUTO_LAZY_MIN: usize = 12;
const AUTO_FLOW_MIN: usize = 8;
const FLOW_INITIAL: usize = 6;
const DEFAULT_WINDOW: (usize, usize) = (0, 80);

pub type Windows = BTreeMap<String, (usize, usize)>;

struct CachedItem {
    signature: u64,
    stamp: u64,
    windows: crate::expr::Reads,
    reads: crate::expr::Reads,
    sources: Sources,
    nodes: Vec<Resolved>,
}

type Sources = Option<Arc<[Arc<str>]>>;

struct ItemSignature {
    value: u64,
    sources: Sources,
}

#[derive(Default)]
pub struct ResolveCache {
    pub windows: Windows,
    pub data_stamp: u64,
    signatures: BTreeMap<String, ItemSignature>,
    signature_stamp: u64,
    known: std::cell::RefCell<crate::expr::Known>,
    pub language: String,
    pub lazy: bool,
    pub tag: String,
    reached: BTreeMap<String, (usize, usize)>,
    shelf: BTreeMap<usize, bool>,
    pub translate: Option<fn(&str, &str) -> String>,
    items: BTreeMap<String, CachedItem>,
    warmed: bool,
}

impl ResolveCache {
    pub const fn new() -> Self {
        Self {
            windows: BTreeMap::new(),
            data_stamp: 0,
            signatures: BTreeMap::new(),
            signature_stamp: 0,
            known: std::cell::RefCell::new(std::collections::HashMap::with_hasher(
                crate::expr::FxBuild::new(),
            )),
            language: String::new(),
            lazy: false,
            tag: String::new(),
            reached: BTreeMap::new(),
            shelf: BTreeMap::new(),
            translate: None,
            items: BTreeMap::new(),
            warmed: false,
        }
    }

    pub fn clear_items(&mut self) {
        self.items.clear();
        self.shelf.clear();
        self.signatures.clear();
        self.known.get_mut().clear();
        self.warmed = false;
    }

    pub fn update_data_paths(&mut self, previous: u64, next: u64, paths: &[&str]) {
        if self.signature_stamp != previous || self.data_stamp != previous {
            return;
        }
        let apart = |source: &str| {
            paths
                .iter()
                .all(|path| !within(source, path) && !within(path, source))
        };
        let unmoved = |sources: &Sources| {
            sources
                .as_ref()
                .is_some_and(|sources| sources.iter().all(|source| apart(source)))
        };
        self.signatures
            .retain(|_, signature| unmoved(&signature.sources));
        self.known.get_mut().retain(|name, _| apart(name));
        self.signature_stamp = next;
        for item in self.items.values_mut() {
            if item.stamp == previous
                && unmoved(&item.sources)
                && item.reads.iter().all(|(name, _)| apart(name))
            {
                item.stamp = next;
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Resolved {
    pub kind: String,
    pub key: String,
    pub style: Option<String>,
    pub class: Option<String>,
    pub i18n: Option<String>,
    pub text: Option<String>,
    pub src: Option<String>,
    pub props: std::sync::Arc<BTreeMap<String, Value>>,
    pub action: Option<std::sync::Arc<ResolvedAction>>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub width_vw: Option<f32>,
    pub height_vh: Option<f32>,
    pub grow: Option<f32>,
    pub fill: bool,
    pub gap: Option<f32>,
    pub padding: Option<[f32; 4]>,
    pub align: Option<Align>,
    pub justify: Option<Justify>,
    pub children: std::sync::Arc<Vec<Resolved>>,
    pub lazy: Option<Arc<LazyList>>,
}

impl PartialEq for Resolved {
    fn eq(&self, other: &Self) -> bool {
        self.same_node(other)
            && (std::sync::Arc::ptr_eq(&self.children, &other.children)
                || self.children == other.children)
    }
}

impl Resolved {
    pub fn is_shared(&self) -> bool {
        self.key.starts_with(SHARED_KEY) && !self.key.contains('.')
    }

    pub fn same_node(&self, other: &Self) -> bool {
        self.key == other.key
            && self.kind == other.kind
            && self.width == other.width
            && self.height == other.height
            && self.grow == other.grow
            && self.fill == other.fill
            && self.text == other.text
            && self.src == other.src
            && self.class == other.class
            && self.style == other.style
            && self.i18n == other.i18n
            && self.width_vw == other.width_vw
            && self.height_vh == other.height_vh
            && self.gap == other.gap
            && self.padding == other.padding
            && self.align == other.align
            && self.justify == other.justify
            && self.action == other.action
            && (std::sync::Arc::ptr_eq(&self.props, &other.props) || self.props == other.props)
            && self.lazy == other.lazy
    }
}

impl Resolved {
    pub fn far_run(key: String, count: usize) -> Self {
        let mut node = Self::far(key);
        std::sync::Arc::make_mut(&mut node.props).insert("run".to_owned(), Value::from(count));
        node
    }

    pub fn run(&self) -> usize {
        self.props
            .get("run")
            .and_then(Value::as_u64)
            .map_or(1, |count| count as usize)
    }

    pub fn far(key: String) -> Self {
        Self {
            kind: "far".to_owned(),
            key,
            style: None,
            class: None,
            i18n: None,
            text: None,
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
        }
    }
}

#[derive(Debug)]
pub struct LazyList {
    node: Node,
    vars: Vec<(String, Held)>,
    key: String,
    depth: usize,
    count: usize,
    tag: String,
    flow: bool,
    revision: u64,
}

impl PartialEq for LazyList {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
            && self.count == other.count
            && self.revision == other.revision
            && self.node.each == other.node.each
            && self.vars == other.vars
    }
}

impl LazyList {
    pub fn count(&self) -> usize {
        self.count
    }

    pub fn tag(&self) -> &str {
        &self.tag
    }

    pub fn flow(&self) -> bool {
        self.flow
    }

    pub fn source(&self) -> &str {
        self.node.each.as_deref().unwrap_or_default()
    }

    pub fn carries_data(&self) -> bool {
        !self.vars.is_empty()
    }

    pub fn initial(&self) -> usize {
        self.node.initial.unwrap_or(FLOW_INITIAL).min(self.count)
    }

    pub fn realize(
        &self,
        includes: &BTreeMap<String, Node>,
        data: &Value,
        cache: &mut ResolveCache,
        range: std::ops::Range<usize>,
    ) -> Result<Vec<Vec<Resolved>>, ResolveError> {
        let mut resolver = Resolver {
            includes,
            cache,
            scope: Scope::new(data),
            nodes: 0,
            ahead: None,
            lazy_ok: false,
            vertical_ok: false,
        };
        for (name, held) in &self.vars {
            match held {
                Held::Value(value) => resolver.scope.push(name, Cow::Borrowed(value)),
                Held::Path { path, .. } => match resolve_origin(data, path) {
                    Some(value) => {
                        resolver
                            .scope
                            .push_from(name, Cow::Borrowed(value), Some(path.clone()))
                    }
                    None => resolver.scope.push(name, Cow::Owned(Value::Null)),
                },
            }
        }
        let source = self.node.each.as_deref().unwrap_or_default();
        let expr = Expr::parse_shared(source)
            .map_err(|error| ResolveError(format!("{}: {error}", self.key)))?;
        let (items, origin): (Cow<'_, [Value]>, Option<Origin>) =
            match expr.borrow_from(&resolver.scope) {
                Some((Value::Array(items), origin)) => (Cow::Borrowed(items.as_slice()), origin),
                Some(_) => return Ok(Vec::new()),
                None => match expr.eval(&resolver.scope) {
                    Value::Array(items) => (Cow::Owned(items), None),
                    _ => return Ok(Vec::new()),
                },
            };
        let template = self
            .node
            .template
            .as_deref()
            .ok_or_else(|| ResolveError(format!("{}: each needs a template", self.key)))?;
        let list = List {
            node: &self.node,
            template,
            alias: self.node.item.as_deref().unwrap_or("item"),
            items: &items,
            key: &self.key,
            depth: self.depth,
            source_path: resolver.scope.root_path(&expr).map(Arc::from),
            origin,
            sources: Default::default(),
            flow: self.flow,
        };
        let end = range.end.min(self.count).min(items.len());
        resolver
            .cache
            .reached
            .insert(self.key.clone(), (range.start, end));
        let mut realized = Vec::with_capacity(end.saturating_sub(range.start));
        for index in range.start..end {
            let mut nodes = Vec::new();
            resolver.nodes = 0;
            resolver.windowed_item(&list, index, &mut nodes)?;
            realized.push(nodes);
        }
        Ok(realized)
    }
}

/// A node's tag sorts before its classes so classes override it.
fn with_tag(tag: Option<&str>, class: Option<String>) -> Option<String> {
    match (tag.filter(|tag| !tag.is_empty()), class) {
        (Some(tag), Some(class)) => Some(format!("{tag} {class}")),
        (Some(tag), None) => Some(tag.to_owned()),
        (None, class) => class,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedAction {
    pub name: String,
    pub args: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolveError(pub String);

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn has_strip<'n>(
    node: &'n Node,
    includes: &'n BTreeMap<String, Node>,
    seen: &mut Vec<&'n str>,
    depth: usize,
) -> bool {
    if depth > 24 {
        return false;
    }
    if node.kind == "scroll" && node.props.get("axis").and_then(Value::as_str) != Some("y") {
        return true;
    }
    if let Some(name) = node.include.as_deref().filter(|name| !name.contains('{'))
        && !seen.contains(&name)
    {
        seen.push(name);
        if let Some(target) = includes.get(name)
            && has_strip(target, includes, seen, depth + 1)
        {
            return true;
        }
    }
    node.children
        .iter()
        .chain(node.template.as_deref())
        .any(|child| has_strip(child, includes, seen, depth + 1))
}

fn window_read(owner: &str, initial: Option<usize>) -> String {
    match initial {
        Some(initial) => format!("@window|{initial}|{owner}"),
        None => format!("@window|-|{owner}"),
    }
}

fn window_hash(window: (usize, usize)) -> u64 {
    (window.0 as u64) << 32 ^ window.1 as u64
}

fn child_key(key: &str, index: usize) -> String {
    let digits = index.checked_ilog10().unwrap_or(0) as usize + 1;
    let mut out = String::with_capacity(key.len() + 1 + digits);
    out.push_str(key);
    out.push('.');
    let _ = write!(out, "{index}");
    out
}

pub fn resolve(
    root: &Node,
    includes: &BTreeMap<String, Node>,
    data: &Value,
    cache: &mut ResolveCache,
) -> Result<Vec<Resolved>, ResolveError> {
    if cache.signature_stamp != cache.data_stamp {
        cache.signatures.clear();
        cache.known.get_mut().clear();
        cache.signature_stamp = cache.data_stamp;
    }
    cache.warmed = false;
    let mut resolver = Resolver {
        includes,
        cache,
        scope: Scope::new(data),
        nodes: 0,
        ahead: None,
        lazy_ok: false,
        vertical_ok: false,
    };
    let mut out = Vec::new();
    resolver.expand(root, "0", 0, &mut out)?;
    Ok(out)
}

pub fn warm(
    root: &Node,
    includes: &BTreeMap<String, Node>,
    data: &Value,
    cache: &mut ResolveCache,
    budget: usize,
) -> Result<(), ResolveError> {
    if cache.warmed || cache.signature_stamp != cache.data_stamp {
        return Ok(());
    }
    let mut resolver = Resolver {
        includes,
        cache,
        scope: Scope::new(data),
        nodes: 0,
        ahead: Some(budget),
        lazy_ok: false,
        vertical_ok: false,
    };
    resolver.expand(root, "0", 0, &mut Vec::new())?;
    resolver.cache.warmed = resolver.ahead.is_some_and(|left| left > 0);
    Ok(())
}

const SHARED_KEY: char = '@';

struct List<'l, 'a> {
    node: &'l Node,
    template: &'l Node,
    alias: &'l str,
    items: &'l Cow<'a, [Value]>,
    key: &'l str,
    depth: usize,
    source_path: Option<Arc<str>>,
    origin: Option<Origin>,
    sources: std::cell::OnceCell<Sources>,
    flow: bool,
}

struct Resolver<'a> {
    includes: &'a BTreeMap<String, Node>,
    cache: &'a mut ResolveCache,
    scope: Scope<'a>,
    nodes: usize,
    ahead: Option<usize>,
    lazy_ok: bool,
    vertical_ok: bool,
}

impl<'a> Resolver<'a> {
    fn expand(
        &mut self,
        node: &Node,
        key: &str,
        depth: usize,
        out: &mut Vec<Resolved>,
    ) -> Result<(), ResolveError> {
        if depth > MAX_DEPTH {
            return Err(ResolveError(format!("{key}: nested too deeply")));
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(ResolveError(format!("more than {MAX_NODES} nodes")));
        }
        let shared = node.key.as_ref().map(|name| format!("{SHARED_KEY}{name}"));
        let key = shared.as_deref().unwrap_or(key);
        if let Some(source) = &node.when
            && !truthy(&self.eval(source, key)?)
        {
            return Ok(());
        }
        if let Some(source) = &node.each {
            return self.expand_each(node, source, key, depth, out);
        }
        if let Some(name) = &node.include {
            let target = self
                .includes
                .get(name)
                .ok_or_else(|| ResolveError(format!("{key}: unknown include {name:?}")))?;
            let mut bound = Vec::new();
            for (param, source) in &node.with {
                let expr = Expr::parse_shared(source)
                    .map_err(|error| ResolveError(format!("{key}: {error}")))?;
                match expr.borrow_from(&self.scope) {
                    Some((value, origin)) => {
                        self.scope.push_from(param, Cow::Borrowed(value), origin)
                    }
                    None => {
                        self.scope.begin_reads(None);
                        let value = expr.eval(&self.scope);
                        let reads = self.scope.end_reads();
                        self.scope.push_computed(param, Cow::Owned(value), reads);
                    }
                }
                bound.push(param);
            }
            let from = out.len();
            let inner = match &shared {
                Some(shared) => shared.clone(),
                None => format!("{key}.{name}"),
            };
            let result = self.included(target, &inner, depth + 1, out);
            for _ in bound {
                self.scope.pop();
            }
            if let Some(extra) = node
                .class
                .as_deref()
                .and_then(Template::parse_shared)
                .map(|template| template.render(&self.scope))
            {
                for resolved in &mut out[from..] {
                    resolved.class = Some(match resolved.class.take() {
                        Some(own) => format!("{own} {extra}"),
                        None => extra.clone(),
                    });
                }
            }
            return result;
        }
        let resolved = self.build(node, key, depth)?;
        out.push(resolved);
        Ok(())
    }

    fn expand_each(
        &mut self,
        node: &Node,
        source: &str,
        key: &str,
        depth: usize,
        out: &mut Vec<Resolved>,
    ) -> Result<(), ResolveError> {
        let template = node
            .template
            .as_deref()
            .ok_or_else(|| ResolveError(format!("{key}: each needs a template")))?;
        let expr =
            Expr::parse_shared(source).map_err(|error| ResolveError(format!("{key}: {error}")))?;
        let found = expr.borrow_from(&self.scope);
        if let Some((value, _)) = &found {
            self.scope.note_list(&expr, value);
        }
        let (items, origin): (Cow<'a, [Value]>, Option<Origin>) =
            match found {
                Some((Value::Array(items), origin)) => (Cow::Borrowed(items.as_slice()), origin),
                Some(_) => return Ok(()),
                None => match expr.eval(&self.scope) {
                    Value::Array(items) => (Cow::Owned(items), None),
                    _ => return Ok(()),
                },
            };
        let alias = node.item.as_deref().unwrap_or("item");
        let limit = node.limit.unwrap_or(DEFAULT_LIST_LIMIT);
        let owner = key.rsplit_once('.').map_or(key, |(owner, _)| owner);
        let window = node.window.unwrap_or(node.flow).then(|| {
            let window = self.window_of(owner, node.initial);
            self.scope
                .note(window_read(owner, node.initial).into(), window_hash(window));
            window
        });
        let first = out.len();
        let count = items.len().min(limit);
        out.reserve(count);
        let filtered = template.when.as_deref().is_some_and(|when| {
            when.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
                .any(|word| word.split('.').next() == Some(alias))
        });
        let auto = self.cache.lazy && (node.window == Some(true) || node.window.is_none() && !filtered);
        let flow = node.flow
            || auto
                && self.vertical_ok
                && (node.window == Some(true)
                    || count > AUTO_FLOW_MIN
                    || self.shelf_like(template));
        let strip =
            auto && !flow && self.lazy_ok && (node.window == Some(true) || count > AUTO_LAZY_MIN);
        let lazy = auto && (flow || strip);
        let list = List {
            node,
            template,
            alias,
            items: &items,
            key,
            depth,
            source_path: self.scope.root_path(&expr).map(Arc::from),
            origin,
            sources: Default::default(),
            flow,
        };
        if lazy {
            if self.ahead.is_some() {
                let reached = self.cache.reached.get(key).copied();
                return match reached {
                    Some(window) => self.prepare(&list, window, count),
                    None => Ok(()),
                };
            }
            return self.lazy(&list, count, out);
        }
        if self.ahead.is_some()
            && let Some(window) = window
        {
            return self.prepare(&list, window, count);
        }
        let mut index = 0;
        while index < count {
            if let Some((start, end)) = window {
                if !flow && index < start {
                    let stop = start.min(count);
                    out.push(Resolved::far_run(child_key(key, index), stop - index));
                    index = stop;
                    continue;
                }
                if !flow && index >= end {
                    out.push(Resolved::far_run(child_key(key, index), count - index));
                    break;
                }
                if !(start..end).contains(&index) {
                    let mut far = Resolved::far(child_key(key, index));
                    std::sync::Arc::make_mut(&mut far.props)
                        .insert("windowed".to_owned(), Value::String(far.key.clone()));
                    out.push(far);
                    index += 1;
                    continue;
                }
                self.windowed_item(&list, index, out)?;
            } else {
                self.item(&list, index, out)?;
            }
            index += 1;
        }
        if window.is_some() {
            let shape = out[first..].iter().find(|node| node.kind != "far").cloned();
            if let Some(shape) = shape {
                for node in out[first..].iter_mut().filter(|node| node.kind == "far") {
                    node.class = shape.class.clone();
                    node.style = shape.style.clone();
                    node.width = shape.width;
                    node.height = shape.height;
                    node.width_vw = shape.width_vw;
                    node.height_vh = shape.height_vh;
                    node.grow = shape.grow;
                    node.fill = shape.fill;
                }
            }
        }
        Ok(())
    }

    fn sources(&self, list: &List<'_, 'a>) -> Sources {
        list.sources.get_or_init(|| self.trace(list)).clone()
    }

    fn trace(&self, list: &List<'_, 'a>) -> Sources {
        let items = list
            .origin
            .as_deref()
            .and_then(origin_name)
            .map(Arc::from)
            .or_else(|| list.source_path.clone())?;
        let mut sources: Vec<Arc<str>> =
            self.scope.dependencies()?.into_iter().map(Arc::from).collect();
        sources.push(items);
        Some(sources.into())
    }

    fn revision(&mut self, list: &List<'_, 'a>) -> u64 {
        if self.cache.data_stamp != 0
            && let Some(known) = self.cache.signatures.get(list.key)
        {
            return known.value;
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for item in list.items.iter() {
            self.scope.signature(item).hash(&mut hasher);
        }
        let value = hasher.finish();
        self.cache.signatures.insert(
            list.key.to_owned(),
            ItemSignature {
                value,
                sources: self.sources(list),
            },
        );
        value
    }

    fn lazy(
        &mut self,
        list: &List<'_, 'a>,
        count: usize,
        out: &mut Vec<Resolved>,
    ) -> Result<(), ResolveError> {
        let mut shape = Resolved::far(list.key.to_owned());
        if count > 0 {
            let mut first = Vec::new();
            self.windowed_item(list, 0, &mut first)?;
            if let Some(head) = first.first() {
                shape.class = head.class.clone();
                shape.style = head.style.clone();
                shape.width = head.width;
                shape.height = head.height;
                shape.width_vw = head.width_vw;
                shape.height_vh = head.height_vh;
                shape.grow = head.grow;
                shape.fill = head.fill;
            }
        }
        self.scope.note_vars();
        let revision = self.revision(list);
        shape.kind = "lazy".to_owned();
        shape.lazy = Some(Arc::new(LazyList {
            node: list.node.clone(),
            vars: self.scope.owned_vars(),
            key: list.key.to_owned(),
            depth: list.depth,
            count,
            tag: self.cache.tag.clone(),
            flow: list.flow,
            revision,
        }));
        out.push(shape);
        Ok(())
    }

    fn prepare(
        &mut self,
        list: &List<'_, 'a>,
        (start, end): (usize, usize),
        count: usize,
    ) -> Result<(), ResolveError> {
        let span = (end.saturating_sub(start) / 4).max(8);
        let after = end.min(count)..(end + span).min(count);
        let before = start.saturating_sub(span)..start.min(count);
        let budget = self.ahead.take();
        let mut left = budget.unwrap_or(0);
        let mut scratch = Vec::new();
        for index in after.chain(before.rev()) {
            if left == 0 {
                break;
            }
            if self.windowed_item(list, index, &mut scratch)? {
                left -= 1;
            }
            scratch.clear();
        }
        self.ahead = Some(left);
        Ok(())
    }

    fn included(
        &mut self,
        target: &Node,
        key: &str,
        depth: usize,
        out: &mut Vec<Resolved>,
    ) -> Result<(), ResolveError> {
        if self.cache.data_stamp == 0 || self.ahead.is_some() || self.scope.tracking() {
            return self.expand(target, key, depth, out);
        }
        if self.recall_stamped(key, out) {
            return Ok(());
        }
        let signature = self.scope.signature(&Value::Null);
        if self.recall(key, signature, out) {
            return Ok(());
        }
        let from = out.len();
        self.scope.begin_reads(None);
        let result = self.expand(target, key, depth, out);
        let reads = self.scope.end_reads();
        result?;
        let sources = self
            .scope
            .dependencies()
            .map(|paths| paths.into_iter().map(Arc::from).collect());
        self.keep(key.to_owned(), signature, reads, sources, out[from..].to_vec());
        Ok(())
    }

    fn recall_stamped(&self, key: &str, out: &mut Vec<Resolved>) -> bool {
        if self.cache.data_stamp != 0
            && let Some(hit) = self.cache.items.get(key)
            && hit.stamp == self.cache.data_stamp
            && self.windows_unchanged(&hit.windows)
        {
            self.scope.note_reads(&hit.reads);
            out.extend(hit.nodes.iter().cloned());
            return true;
        }
        false
    }

    fn recall(&mut self, key: &str, signature: u64, out: &mut Vec<Resolved>) -> bool {
        let stamp = self.cache.data_stamp;
        if let Some(hit) = self.cache.items.get(key)
            && hit.signature == signature
            && self.reads_unchanged(&hit.reads, hit.stamp)
            && let Some(hit) = self.cache.items.get_mut(key)
        {
            hit.stamp = stamp;
            self.scope.note_reads(&hit.reads);
            out.extend(hit.nodes.iter().cloned());
            return true;
        }
        false
    }

    fn keep(
        &mut self,
        key: String,
        signature: u64,
        reads: crate::expr::Reads,
        sources: Sources,
        nodes: Vec<Resolved>,
    ) {
        self.cache.items.insert(
            key,
            CachedItem {
                signature,
                stamp: self.cache.data_stamp,
                windows: reads
                    .iter()
                    .filter(|(name, _)| name.starts_with("@window|"))
                    .cloned()
                    .collect(),
                reads,
                sources,
                nodes,
            },
        );
    }

    fn windowed_item(
        &mut self,
        list: &List<'_, 'a>,
        index: usize,
        out: &mut Vec<Resolved>,
    ) -> Result<bool, ResolveError> {
        let item_key = child_key(list.key, index);
        if self.recall_stamped(&item_key, out) {
            return Ok(false);
        }
        let signature = match self.cache.signatures.get(&item_key) {
            Some(signature) if self.cache.data_stamp != 0 => signature.value,
            _ => {
                let signature = self.scope.signature(&list.items[index]);
                self.cache.signatures.insert(
                    item_key.clone(),
                    ItemSignature {
                        value: signature,
                        sources: self.sources(list),
                    },
                );
                signature
            }
        };
        if self.recall(&item_key, signature, out) {
            return Ok(false);
        }
        let from = out.len();
        let origin = list.origin.as_ref().and_then(|origin| {
            origin_name(&extend_origin(origin, &[Segment::Index(index)]))
        });
        self.scope.begin_reads(origin.map(Arc::from));
        let result = self.item(list, index, out);
        let reads = self.scope.end_reads();
        result?;
        if list.flow {
            for node in &mut out[from..] {
                std::sync::Arc::make_mut(&mut node.props)
                    .insert("windowed".to_owned(), Value::String(item_key.clone()));
            }
        }
        let sources = self.sources(list);
        self.keep(item_key, signature, reads, sources, out[from..].to_vec());
        Ok(true)
    }

    fn item(
        &mut self,
        list: &List<'_, 'a>,
        index: usize,
        out: &mut Vec<Resolved>,
    ) -> Result<(), ResolveError> {
        match list.items {
            Cow::Borrowed(items) => {
                let items: &'a [Value] = items;
                let origin = list
                    .origin
                    .as_ref()
                    .map(|origin| extend_origin(origin, &[Segment::Index(index)]));
                self.scope
                    .push_from(list.alias, Cow::Borrowed(&items[index]), origin);
            }
            Cow::Owned(items) => self
                .scope
                .push(list.alias, Cow::Owned(items[index].clone())),
        }
        self.scope
            .push_computed("index", Cow::Owned(Value::from(index)), Vec::new());
        let ahead = self.ahead.take();
        let outer = (
            std::mem::replace(&mut self.lazy_ok, false),
            std::mem::replace(&mut self.vertical_ok, false),
        );
        let result = self.expand(
            list.template,
            &child_key(list.key, index),
            list.depth + 1,
            out,
        );
        self.ahead = ahead;
        (self.lazy_ok, self.vertical_ok) = outer;
        self.scope.pop();
        self.scope.pop();
        result
    }

    fn shelf_like(&mut self, template: &Node) -> bool {
        let id = template as *const Node as usize;
        if let Some(&known) = self.cache.shelf.get(&id) {
            return known;
        }
        let found = has_strip(template, self.includes, &mut Vec::new(), 0);
        self.cache.shelf.insert(id, found);
        found
    }

    fn window_of(&self, owner: &str, initial: Option<usize>) -> (usize, usize) {
        self.cache
            .windows
            .get(owner)
            .copied()
            .unwrap_or((0, initial.unwrap_or(DEFAULT_WINDOW.1)))
    }

    fn windows_unchanged(&self, reads: &crate::expr::Reads) -> bool {
        reads
            .iter()
            .all(|(name, hash)| match name.strip_prefix("@window|") {
                Some(spec) => {
                    let mut parts = spec.splitn(2, '|');
                    let initial = parts.next().and_then(|part| part.parse::<usize>().ok());
                    let owner = parts.next().unwrap_or_default();
                    window_hash(self.window_of(owner, initial)) == *hash
                }
                None => true,
            })
    }

    fn reads_unchanged(&self, reads: &crate::expr::Reads, stamp: u64) -> bool {
        if !self.windows_unchanged(reads) {
            return false;
        }
        let mut known = self.cache.known.borrow_mut();
        if self.cache.data_stamp == 0 {
            known.clear();
        } else if stamp == self.cache.data_stamp {
            return true;
        }
        self.scope.reads_unchanged(reads, &mut known)
    }

    fn build(&mut self, node: &Node, key: &str, depth: usize) -> Result<Resolved, ResolveError> {
        let mut children = Vec::with_capacity(node.children.len());
        let axis_y = node.props.get("axis").and_then(Value::as_str) == Some("y");
        let outer = (
            std::mem::replace(
                &mut self.lazy_ok,
                node.kind == "scroll" && !axis_y || node.kind == "grid",
            ),
            std::mem::replace(
                &mut self.vertical_ok,
                matches!(node.kind.as_str(), "column" | "page") || node.kind == "scroll" && axis_y,
            ),
        );
        for (index, child) in node.children.iter().enumerate() {
            if let Err(error) = self.expand(child, &child_key(key, index), depth + 1, &mut children)
            {
                (self.lazy_ok, self.vertical_ok) = outer;
                return Err(error);
            }
        }
        (self.lazy_ok, self.vertical_ok) = outer;
        let render = |source: &Option<String>, scope: &Scope| {
            source
                .as_deref()
                .and_then(Template::parse_shared)
                .map(|template| template.render(scope))
        };
        let props: BTreeMap<_, _> = node
            .props
            .iter()
            .map(|(name, value)| (name.clone(), self.value(value)))
            .collect();
        let action = node.action.as_ref().map(|action| {
            std::sync::Arc::new(ResolvedAction {
                name: action.name.clone(),
                args: action
                    .args
                    .iter()
                    .map(|(name, value)| (name.clone(), self.value(value)))
                    .collect(),
            })
        });
        let width = self.size(node.width.as_ref());
        let height = self.size(node.height.as_ref());
        let i18n = render(&node.i18n, &self.scope);
        let text = match (&i18n, self.cache.translate) {
            (Some(key), Some(translate)) => Some(translate(key, &self.cache.language)),
            _ => render(&node.text, &self.scope),
        };
        Ok(Resolved {
            kind: node.kind.clone(),
            key: key.to_owned(),
            style: render(&node.style, &self.scope),
            class: with_tag(node.tag.as_deref(), render(&node.class, &self.scope)),
            i18n,
            text,
            src: render(&node.src, &self.scope),
            props: std::sync::Arc::new(props),
            action,
            width: width.as_ref().and_then(Size::px),
            height: height.as_ref().and_then(Size::px),
            width_vw: width.as_ref().and_then(|size| size.view("vw")),
            height_vh: height.as_ref().and_then(|size| size.view("vh")),
            grow: node.grow,
            fill: node.fill,
            gap: self.size(node.gap.as_ref()).and_then(|size| size.px()),
            padding: self.pad(node.padding.as_ref()),
            align: node.align,
            justify: node.justify,
            children: children.into(),
            lazy: None,
        })
    }

    fn pad(&self, pad: Option<&Pad>) -> Option<[f32; 4]> {
        match pad? {
            Pad::Text(text) if text.contains('{') => {
                let rendered = Template::parse_shared(text)?.render(&self.scope);
                Pad::Text(rendered).sides()
            }
            other => other.sides(),
        }
    }

    fn size(&self, size: Option<&Size>) -> Option<Size> {
        match size {
            Some(Size::Text(text)) if text.contains('{') => {
                let rendered = Template::parse_shared(text)?.render(&self.scope);
                Some(match rendered.trim().parse::<f32>() {
                    Ok(value) => Size::Px(value),
                    Err(_) => Size::Text(rendered),
                })
            }
            other => other.cloned(),
        }
    }

    fn eval(&self, source: &str, key: &str) -> Result<Value, ResolveError> {
        Expr::parse_shared(source)
            .map(|expr| expr.eval(&self.scope))
            .map_err(|error| ResolveError(format!("{key}: {error}")))
    }

    fn value(&self, value: &Value) -> Value {
        match value {
            Value::String(source) => Template::parse_shared(source)
                .map(|template| template.value(&self.scope))
                .unwrap_or_else(|| value.clone()),
            other => other.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(layout: Value, includes: Value, data: Value) -> Vec<Resolved> {
        let root: Node = serde_json::from_value(layout).unwrap();
        let includes: BTreeMap<String, Node> = serde_json::from_value(includes).unwrap();
        resolve(&root, &includes, &data, &mut ResolveCache::default()).unwrap()
    }

    #[test]
    fn card_follows_the_row_fields_it_shows() {
        let root: Node = serde_json::from_value(json!({
            "each": "rows", "as": "row", "window": true, "template": {
                "each": "row.cards", "as": "card", "window": true,
                "template": {"type": "text", "text": "{row.title}:{card.name}"}
            }
        }))
        .unwrap();
        let mut cache = ResolveCache::default();
        let mut texts = |stamp: u64, data: Value| -> Vec<String> {
            cache.data_stamp = stamp;
            resolve(&root, &BTreeMap::new(), &data, &mut cache)
                .unwrap()
                .iter()
                .map(|node| node.text.clone().unwrap())
                .collect()
        };
        let row = |title: &str, names: &[&str]| {
            let cards: Vec<_> = names.iter().map(|name| json!({"name": name})).collect();
            json!({"rows": [{"title": title, "cards": cards}]})
        };
        assert_eq!(texts(1, row("a", &["x"])), ["a:x"]);
        assert_eq!(texts(2, row("a", &["x", "y"])), ["a:x", "a:y"]);
        assert_eq!(texts(3, row("b", &["x", "y"])), ["b:x", "b:y"]);
    }

    #[test]
    fn lists_expand_with_alias_and_index() {
        let out = run(
            json!({"each": "rows", "as": "row", "template": {"type": "text", "text": "{index}:{row.title}"}}),
            json!({}),
            json!({"rows": [{"title": "a"}, {"title": "b"}]}),
        );
        let texts: Vec<_> = out.iter().map(|n| n.text.clone().unwrap()).collect();
        assert_eq!(texts, ["0:a", "1:b"]);
        assert_ne!(out[0].key, out[1].key);
    }

    #[test]
    fn when_filters_nodes() {
        let layout = json!({"type": "column", "children": [
            {"type": "text", "text": "shown", "when": "flag"},
            {"type": "text", "text": "hidden", "when": "!flag"},
            {"include": "note", "class": "extra"}
        ]});
        let includes = json!({"note": {"type": "text", "text": "included", "class": "own"}});
        let out = run(layout, includes, json!({"flag": true}));
        let texts: Vec<_> = out[0]
            .children
            .iter()
            .map(|n| n.text.clone().unwrap())
            .collect();
        assert_eq!(texts, ["shown", "included"]);
        assert_eq!(out[0].children[1].class.as_deref(), Some("own extra"));
    }

    #[test]
    fn tag_sorts_before_the_classes() {
        let out = run(
            json!({"type": "column", "children": [
                {"type": "text", "tag": "h1", "class": "wide", "text": "a"},
                {"type": "text", "tag": "small", "text": "b"},
                {"type": "text", "class": "own", "text": "c"}
            ]}),
            json!({}),
            json!({}),
        );
        let classes: Vec<_> = out[0].children.iter().map(|n| n.class.as_deref()).collect();
        assert_eq!(classes, [Some("h1 wide"), Some("small"), Some("own")]);
    }

    #[test]
    fn includes_receive_parameters() {
        let out = run(
            json!({"include": "label", "with": {"name": "profile.name"}}),
            json!({"label": {"type": "text", "text": "Hi {name}"}}),
            json!({"profile": {"name": "Sam"}}),
        );
        assert_eq!(out[0].text.as_deref(), Some("Hi Sam"));
    }

    #[test]
    fn action_arguments_keep_their_types() {
        let out = run(
            json!({"type": "button", "action": {"name": "set_setting", "args": {"key": "autoplay", "value": "{flag}"}}}),
            json!({}),
            json!({"flag": true}),
        );
        let action = out[0].action.as_ref().unwrap();
        assert_eq!(action.args["value"], json!(true));
        assert_eq!(action.args["key"], json!("autoplay"));
    }

    #[test]
    fn recursive_include_fails_instead_of_looping() {
        let root: Node = serde_json::from_value(json!({"include": "a"})).unwrap();
        let includes: BTreeMap<String, Node> =
            serde_json::from_value(json!({"a": {"include": "a"}})).unwrap();
        assert!(resolve(&root, &includes, &json!({}), &mut ResolveCache::default()).is_err());
    }

    #[test]
    fn list_limit_caps_expansion() {
        let rows: Vec<Value> = (0..500).map(|n| json!({"n": n})).collect();
        let out = run(
            json!({"each": "rows", "limit": 3, "template": {"type": "spacer"}}),
            json!({}),
            json!({"rows": rows}),
        );
        assert_eq!(out.len(), 3);
    }

    #[test]
    fn node_budget_stops_runaway_nesting_of_lists() {
        let rows: Vec<Value> = (0..200).map(|n| json!(n)).collect();
        let root: Node = serde_json::from_value(json!({
            "each": "rows", "template": {"each": "rows", "template": {"each": "rows", "template": {"type": "spacer"}}}
        }))
        .unwrap();
        let result = resolve(
            &root,
            &BTreeMap::new(),
            &json!({"rows": rows}),
            &mut ResolveCache::default(),
        );
        assert!(result.is_err());
    }

    #[test]
    fn windowed_lists_stub_items_outside_the_window() {
        let rows: Vec<Value> = (0..10).map(|n| json!(n)).collect();
        let root: Node = serde_json::from_value(json!({
            "each": "rows", "window": true, "limit": 100, "template": {"type": "text", "text": "{item}"}
        }))
        .unwrap();
        let mut cache = ResolveCache::default();
        cache.windows.insert("0".to_owned(), (2, 4));
        let out = resolve(&root, &BTreeMap::new(), &json!({"rows": rows}), &mut cache).unwrap();
        let kinds: Vec<_> = out.iter().map(|node| node.kind.as_str()).collect();
        assert_eq!(kinds, ["far", "text", "text", "far"]);
        assert_eq!(out[0].run(), 2);
        assert_eq!(out[3].run(), 6);
        assert_eq!(out[1].text.as_deref(), Some("2"));
    }

    #[test]
    fn warmed_items_match_a_cold_resolve_after_the_window_moves() {
        let rows: Vec<Value> = (0..40).map(|n| json!(n)).collect();
        let data = json!({"rows": rows, "total": 40});
        let root: Node = serde_json::from_value(json!({
            "each": "rows", "window": true, "limit": 100,
            "template": {"type": "text", "text": "{item}/{total}"}
        }))
        .unwrap();
        let includes = BTreeMap::new();
        let mut cache = ResolveCache {
            data_stamp: 1,
            ..Default::default()
        };
        cache.windows.insert("0".to_owned(), (0, 16));
        resolve(&root, &includes, &data, &mut cache).unwrap();
        warm(&root, &includes, &data, &mut cache, 5).unwrap();
        assert_eq!(cache.items.len(), 21);
        warm(&root, &includes, &data, &mut cache, 50).unwrap();
        assert_eq!(cache.items.len(), 24);
        cache.windows.insert("0".to_owned(), (8, 24));
        let moved = resolve(&root, &includes, &data, &mut cache).unwrap();
        let mut cold = ResolveCache::default();
        cold.windows.insert("0".to_owned(), (8, 24));
        assert_eq!(moved, resolve(&root, &includes, &data, &mut cold).unwrap());
    }

    #[test]
    fn cached_items_follow_root_data_they_read() {
        let root: Node = serde_json::from_value(json!({
            "each": "rows", "window": true, "limit": 100,
            "template": {"type": "text", "text": "{item}/{total}"}
        }))
        .unwrap();
        let mut cache = ResolveCache::default();
        cache.windows.insert("0".to_owned(), (0, 3));
        let run = |cache: &mut ResolveCache, total: u32| {
            resolve(
                &root,
                &BTreeMap::new(),
                &json!({"rows": [1, 2, 3], "total": total}),
                cache,
            )
            .unwrap()
        };
        assert_eq!(run(&mut cache, 3)[1].text.as_deref(), Some("2/3"));
        assert_eq!(run(&mut cache, 3)[1].text.as_deref(), Some("2/3"));
        assert_eq!(run(&mut cache, 6)[1].text.as_deref(), Some("2/6"));
    }

    #[test]
    fn focus_change_reuses_shelf_nodes_and_updates_items_that_read_the_hero() {
        let root: Node = serde_json::from_value(json!({
            "type": "column", "children": [
                {"each": "home.rows", "window": true, "template": {
                    "type": "column", "children": [{"type": "text", "text": "{item}"}]
                }},
                {"each": "home.focusHero.ratings", "window": true, "template": {
                    "type": "text", "text": "{home.focusHero.title}: {item}"
                }}
            ]
        }))
        .unwrap();
        let mut cache = ResolveCache {
            data_stamp: 1,
            ..ResolveCache::default()
        };
        let mut data = json!({"home": {"rows": ["Shelf"], "focusHero": {
            "title": "First", "ratings": [3]
        }}});
        let initial = resolve(&root, &BTreeMap::new(), &data, &mut cache).unwrap();
        data["home"]["focusHero"] = json!({"title": "Second", "ratings": [4]});
        cache.update_data_paths(1, 2, &["home.focusHero"]);
        cache.data_stamp = 2;
        let resolved = resolve(&root, &BTreeMap::new(), &data, &mut cache).unwrap();
        assert!(Arc::ptr_eq(
            &initial[0].children[0].children,
            &resolved[0].children[0].children
        ));
        assert_eq!(resolved[0].children[1].text.as_deref(), Some("Second: 4"));
    }

    #[test]
    fn nested_windows_keep_the_node_count_flat() {
        let rows: Vec<Value> = (0..600)
            .map(|row| json!({"cards": (0..30).map(|card| json!(format!("{row}-{card}"))).collect::<Vec<_>>()}))
            .collect();
        let root: Node = serde_json::from_value(json!({
            "each": "rows", "as": "row", "limit": 100000, "window": true, "initial": 4, "flow": true,
            "template": {"type": "column", "children": [{
                "each": "row.cards", "window": true, "initial": 5, "as": "card",
                "template": {"type": "text", "text": "{card}"}
            }]}
        }))
        .unwrap();
        let mut cache = ResolveCache::default();
        let out = resolve(&root, &BTreeMap::new(), &json!({"rows": rows}), &mut cache).unwrap();
        assert_eq!(out.len(), 600);
        assert_eq!(out.iter().filter(|node| node.kind == "far").count(), 596);
        let strip = &out[0].children;
        assert_eq!(strip.iter().filter(|node| node.kind == "text").count(), 5);
        assert_eq!(strip.iter().map(Resolved::run).sum::<usize>(), 30);
        assert_eq!(strip[5].kind, "far");
        assert_eq!(strip[5].run(), 25);

        cache.windows.insert("0.0".to_owned(), (2, 6));
        let out = resolve(
            &root,
            &BTreeMap::new(),
            &json!({"rows": (0..600).map(|row| json!({"cards": (0..30).map(|card| json!(format!("{row}-{card}"))).collect::<Vec<_>>()})).collect::<Vec<_>>()}),
            &mut cache,
        )
        .unwrap();
        let strip = &out[0].children;
        assert_eq!(strip[0].run(), 2);
        assert_eq!(strip[1].kind, "text");
        assert_eq!(strip[4].kind, "text");
        assert_eq!(strip[5].run(), 24);
    }

    #[test]
    fn a_long_list_filtered_to_one_item_is_not_virtualized() {
        let data = json!({"options": (0..20).collect::<Vec<_>>(), "chosen": 3});
        let root: Node = serde_json::from_value(json!({"type": "column", "children": [{
            "each": "options", "as": "opt",
            "template": {"type": "text", "text": "{opt}", "when": "opt == chosen"}
        }]}))
        .unwrap();
        let mut cache = ResolveCache {
            lazy: true,
            ..Default::default()
        };
        let out = resolve(&root, &BTreeMap::new(), &data, &mut cache).unwrap();
        assert_eq!(out[0].children.len(), 1);
        assert_eq!(out[0].children[0].kind, "text");
    }

    #[test]
    fn realized_items_match_the_eager_window() {
        let rows: Vec<Value> = (0..40)
            .map(|row| json!({"cards": (0..30).map(|card| json!(format!("{row}-{card}"))).collect::<Vec<_>>()}))
            .collect();
        let data = json!({"rows": rows, "total": 7});
        let root: Node = serde_json::from_value(json!({
            "each": "rows", "as": "row", "limit": 100, "window": true, "flow": true, "initial": 40,
            "template": {"type": "column", "children": [{"type": "scroll", "children": [{
                "each": "row.cards", "window": true, "as": "card", "initial": 30,
                "template": {"type": "text", "text": "{card}/{total}/{index}"}
            }]}]}
        }))
        .unwrap();
        let includes = BTreeMap::new();
        let mut eager = ResolveCache::default();
        let expected = resolve(&root, &includes, &data, &mut eager).unwrap();
        let mut lazy = ResolveCache {
            lazy: true,
            ..Default::default()
        };
        let out = resolve(&root, &includes, &data, &mut lazy).unwrap();
        assert_eq!(out[0].kind, "lazy");
        let rows = out[0]
            .lazy
            .as_ref()
            .unwrap()
            .realize(&includes, &data, &mut lazy, 5..6)
            .unwrap();
        let strip = &rows[0][0].children[0].children[0];
        assert_eq!(strip.kind, "lazy");
        let handle = strip.lazy.as_ref().unwrap();
        assert_eq!(handle.count(), 30);
        let nodes = handle.realize(&includes, &data, &mut lazy, 4..9).unwrap();
        let want: Vec<_> = expected[5].children[0]
            .children
            .iter()
            .skip(4)
            .take(5)
            .cloned()
            .collect();
        let got: Vec<_> = nodes.into_iter().flatten().collect();
        assert_eq!(got, want);
    }

    #[test]
    fn realized_items_follow_root_data_changes() {
        let root: Node = serde_json::from_value(json!({"type": "scroll", "children": [{
            "each": "rows", "window": true, "limit": 100,
            "template": {"type": "text", "text": "{item}/{total}"}
        }]}))
        .unwrap();
        let includes = BTreeMap::new();
        let mut cache = ResolveCache {
            lazy: true,
            ..Default::default()
        };
        let data = json!({"rows": [1, 2, 3], "total": 3});
        let out = resolve(&root, &includes, &data, &mut cache).unwrap();
        let handle = out[0].children[0].lazy.clone().unwrap();
        let first = handle.realize(&includes, &data, &mut cache, 0..3).unwrap();
        assert_eq!(first[1][0].text.as_deref(), Some("2/3"));
        let data = json!({"rows": [1, 2, 3], "total": 6});
        let second = handle.realize(&includes, &data, &mut cache, 0..3).unwrap();
        assert_eq!(second[1][0].text.as_deref(), Some("2/6"));
    }

    #[test]
    fn warming_a_lazy_strip_reaches_past_what_was_realized() {
        let rows: Vec<Value> = (0..60).map(|n| json!(n)).collect();
        let data = json!({"rows": rows});
        let root: Node = serde_json::from_value(json!({"type": "scroll", "children": [{
            "each": "rows", "window": true, "limit": 100,
            "template": {"type": "text", "text": "{item}"}
        }]}))
        .unwrap();
        let includes = BTreeMap::new();
        let mut cache = ResolveCache {
            data_stamp: 1,
            lazy: true,
            ..Default::default()
        };
        let out = resolve(&root, &includes, &data, &mut cache).unwrap();
        let handle = out[0].children[0].lazy.clone().unwrap();
        handle
            .realize(&includes, &data, &mut cache, 10..20)
            .unwrap();
        let before = cache.items.len();
        warm(&root, &includes, &data, &mut cache, 4).unwrap();
        assert_eq!(cache.items.len(), before + 4);
        assert!(cache.items.contains_key("0.0.20"));
    }

    #[test]
    fn long_strips_go_lazy_without_any_flag() {
        let root: Node = serde_json::from_value(json!({"type": "scroll", "children": [{
            "each": "rows", "template": {"type": "text", "text": "{item}"}
        }]}))
        .unwrap();
        let run = |count: usize| {
            let rows: Vec<Value> = (0..count).map(|n| json!(n)).collect();
            let mut cache = ResolveCache::default();
            cache.lazy = true;
            resolve(&root, &BTreeMap::new(), &json!({"rows": rows}), &mut cache).unwrap()
        };
        assert_eq!(run(6)[0].children.len(), 6);
        assert_eq!(run(40)[0].children[0].kind, "lazy");
    }

    #[test]
    fn window_false_keeps_a_long_strip_eager() {
        let root: Node = serde_json::from_value(json!({"type": "scroll", "children": [{
            "each": "rows", "window": false, "template": {"type": "text", "text": "{item}"}
        }]}))
        .unwrap();
        let rows: Vec<Value> = (0..40).map(|n| json!(n)).collect();
        let mut cache = ResolveCache::default();
        cache.lazy = true;
        let out = resolve(&root, &BTreeMap::new(), &json!({"rows": rows}), &mut cache).unwrap();
        assert_eq!(out[0].children.len(), 40);
    }

    #[test]
    fn vertical_lists_pick_flow_by_length_or_by_holding_strips() {
        let strip_include: BTreeMap<String, Node> = serde_json::from_value(json!({
            "shelf": {"type": "column", "children": [{"type": "scroll", "children": []}]}
        }))
        .unwrap();
        let resolve_with = |template: Value, count: usize| {
            let root: Node = serde_json::from_value(json!({"type": "column", "children": [{
                "each": "rows", "template": template
            }]}))
            .unwrap();
            let rows: Vec<Value> = (0..count).map(|n| json!(n)).collect();
            let mut cache = ResolveCache::default();
            cache.lazy = true;
            resolve(&root, &strip_include, &json!({"rows": rows}), &mut cache).unwrap()
        };
        let plain = json!({"type": "text", "text": "{item}"});
        assert_eq!(resolve_with(plain.clone(), 5)[0].children.len(), 5);
        let long = resolve_with(plain, 30);
        assert_eq!(long[0].children[0].kind, "lazy");
        assert!(long[0].children[0].lazy.as_ref().unwrap().flow());
        let shelf = resolve_with(json!({"include": "shelf"}), 3);
        assert_eq!(shelf[0].children[0].kind, "lazy");
    }

    #[test]
    fn nested_list_signatures_survive_a_focus_stamp_change() {
        let root: Node = serde_json::from_value(json!({"type": "column", "children": [{
            "each": "rows", "as": "row",
            "template": {"type": "scroll", "children": [{
                "each": "row.cards", "window": true,
                "template": {"type": "text", "text": "{item}"}
            }]}
        }]}))
        .unwrap();
        let cards: Vec<Value> = (0..20).map(|n| json!(n)).collect();
        let data = json!({"rows": [{"cards": cards}], "home": {"focusHero": {"title": "a"}}});
        let mut cache = ResolveCache::default();
        cache.lazy = true;
        cache.data_stamp = 1;
        resolve(&root, &BTreeMap::new(), &data, &mut cache).unwrap();
        let held = cache.signatures.len();
        assert!(held > 0);
        cache.update_data_paths(1, 2, &["home.focusHero"]);
        assert_eq!(cache.signatures.len(), held);
        cache.update_data_paths(1, 2, &["rows[0]"]);
        cache.data_stamp = 2;
        cache.update_data_paths(2, 3, &["rows[0]"]);
        assert!(cache.signatures.is_empty());
    }

    #[test]
    fn items_survive_a_focus_stamp_change_without_rehashing() {
        let root: Node = serde_json::from_value(json!({"type": "scroll", "children": [{
            "each": "cards", "window": true,
            "template": {"type": "text", "text": "{item.title}"}
        }]}))
        .unwrap();
        let data = json!({
            "cards": (0..20).map(|n| json!({"title": format!("card {n}")})).collect::<Vec<_>>(),
            "home": {"focusHero": {"title": "a"}}
        });
        let mut cache = ResolveCache::default();
        cache.lazy = true;
        cache.data_stamp = 1;
        let tree = resolve(&root, &BTreeMap::new(), &data, &mut cache).unwrap();
        let list = tree[0].children[0].lazy.clone().unwrap();
        let first = list
            .realize(&BTreeMap::new(), &data, &mut cache, 0..5)
            .unwrap();
        cache.update_data_paths(1, 2, &["home.focusHero"]);
        cache.data_stamp = 2;
        cache.signatures.clear();
        let again = list
            .realize(&BTreeMap::new(), &data, &mut cache, 0..5)
            .unwrap();
        assert_eq!(first.len(), again.len());
        assert!(cache.items.values().all(|item| item.stamp == 2));
        assert!(cache.signatures.is_empty());
    }
}
