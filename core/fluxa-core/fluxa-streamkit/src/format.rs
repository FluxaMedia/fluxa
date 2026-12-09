mod parse;
use parse::*;
mod modifiers;
use modifiers::*;
mod lookup;
use lookup::*;
pub use lookup::{FormatInput, UserLists, lookup, track_item};

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use std::cell::Cell;

use crate::tracks::{self, UnknownField};
use crate::types::{ParsedStream, RequestContext, Track};
use crate::vocab;

const MAX_DEPTH: usize = 5;
const REMOVE_LINE: char = '\u{1}';
const EACH_LIMIT: usize = 256;

thread_local! {
    static EACH_BUDGET: Cell<usize> = const { Cell::new(EACH_LIMIT) };
    static IN_EACH: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Missing,
    Str(String),
    Num(f64),
    Bool(bool),
    List(Vec<Val>),
    Items(Vec<HashMap<String, Val>>),
}

impl Val {
    fn type_name(&self) -> &'static str {
        match self {
            Val::Missing => "missing",
            Val::Str(_) => "string",
            Val::Num(_) => "number",
            Val::Bool(_) => "boolean",
            Val::List(_) => "array",
            Val::Items(_) => "objects",
        }
    }

    fn render(&self) -> String {
        match self {
            Val::Missing => String::new(),
            Val::Str(s) => s.clone(),
            Val::Num(n) => num_text(*n),
            Val::Bool(b) => b.to_string(),
            Val::List(l) => l.iter().map(Val::render).collect::<Vec<_>>().join(", "),
            Val::Items(_) => String::new(),
        }
    }

    fn is_missing(&self) -> bool {
        matches!(self, Val::Missing)
    }
}

fn num_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        let s = format!("{n:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

#[derive(Clone, Debug)]
enum Arg {
    Text(String),
    Reference(String),
}

#[derive(Clone, Debug)]
struct Call {
    name: String,
    args: Vec<Arg>,
}

#[derive(Clone, Debug)]
enum Source {
    Var(String),
    Literal(String),
}

#[derive(Clone, Debug)]
struct Group {
    op: Option<String>,
    source: Source,
    steps: Vec<Call>,
}

#[derive(Clone, Debug)]
struct Branches {
    when_true: Vec<Node>,
    when_false: Option<Vec<Node>>,
    when_missing: Option<Vec<Node>>,
}

#[derive(Clone, Debug)]
enum Node {
    Text(String),
    Ref {
        groups: Vec<Group>,
        branches: Option<Branches>,
    },
    Optional(Vec<Node>),
}

#[derive(Clone, Debug)]
pub struct Template {
    nodes: Vec<Node>,
}

static CACHE: LazyLock<Mutex<HashMap<String, Template>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

impl Template {
    pub fn compile(text: &str) -> Template {
        if let Ok(mut cache) = CACHE.lock() {
            if let Some(t) = cache.get(text) {
                return t.clone();
            }
            let t = Template {
                nodes: parse_nodes(text, 0),
            };
            cache.insert(text.to_string(), t.clone());
            return t;
        }
        Template {
            nodes: parse_nodes(text, 0),
        }
    }

    pub fn render(&self, vars: &dyn Fn(&str) -> Val) -> String {
        EACH_BUDGET.with(|b| b.set(EACH_LIMIT));
        let (raw, _) = render_nodes(&self.nodes, vars);
        raw.lines()
            .filter(|l| !l.contains(REMOVE_LINE) && !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn render_nodes(nodes: &[Node], vars: &dyn Fn(&str) -> Val) -> (String, bool) {
    let mut out = String::new();
    let mut all_present = true;
    for node in nodes {
        match node {
            Node::Text(t) => out.push_str(t),
            Node::Optional(inner) => {
                let (text, present) = render_nodes(inner, vars);
                if present {
                    out.push_str(&text);
                }
            }
            Node::Ref { groups, branches } => {
                let (text, present) = render_ref(groups, branches.as_ref(), vars);
                if !present {
                    all_present = false;
                }
                out.push_str(&text);
            }
        }
    }
    (out, all_present)
}

fn base_value(source: &Source, vars: &dyn Fn(&str) -> Val) -> Val {
    match source {
        Source::Literal(s) => Val::Str(s.clone()),
        Source::Var(name) => match name.as_str() {
            "tools.newline" => Val::Str("\n".into()),
            "tools.removeline" => Val::Str(REMOVE_LINE.to_string()),
            other => vars(other),
        },
    }
}

fn render_ref(
    groups: &[Group],
    branches: Option<&Branches>,
    vars: &dyn Fn(&str) -> Val,
) -> (String, bool) {
    let evaluated: Vec<(Option<&str>, Val, bool)> = groups
        .iter()
        .map(|g| {
            let base = base_value(&g.source, vars);
            let present = !base.is_missing();
            (g.op.as_deref(), apply_steps(base, &g.steps, vars), present)
        })
        .collect();
    let first_present = evaluated.first().is_none_or(|e| e.2);
    let Some(b) = branches else {
        let text = evaluated.first().map(|e| e.1.render()).unwrap_or_default();
        return (text, first_present);
    };
    let truthy = |v: &Val| match v {
        Val::Bool(b) => Some(*b),
        Val::Missing => None,
        Val::Str(s) => Some(!s.is_empty()),
        Val::Num(n) => Some(*n != 0.0),
        Val::List(l) => Some(!l.is_empty()),
        Val::Items(l) => Some(!l.is_empty()),
    };
    let mut acc: Option<bool> = None;
    let mut any_missing = false;
    for (i, (op, val, _)) in evaluated.iter().enumerate() {
        let cur = truthy(val);
        if cur.is_none() {
            any_missing = true;
        }
        let cur = cur.unwrap_or(false);
        acc = Some(match (i, acc, *op) {
            (0, _, _) | (_, None, _) => cur,
            (_, Some(a), Some("and")) => a && cur,
            (_, Some(a), Some("or")) => a || cur,
            (_, Some(a), Some("xor")) => a ^ cur,
            (_, Some(_), _) => cur,
        });
    }
    let all_missing = evaluated.iter().all(|e| e.1.is_missing());
    let chosen = if all_missing && any_missing {
        b.when_missing.as_ref()
    } else if acc == Some(true) {
        Some(&b.when_true)
    } else {
        b.when_false.as_ref()
    };
    match chosen {
        Some(nodes) => (render_nodes(nodes, vars).0, true),
        None => (String::new(), true),
    }
}

fn resolve_arg(arg: &Arg, vars: &dyn Fn(&str) -> Val) -> Vec<String> {
    match arg {
        Arg::Text(t) => vec![t.clone()],
        Arg::Reference(name) => match vars(name) {
            Val::List(l) => l.iter().map(Val::render).collect(),
            Val::Missing => Vec::new(),
            other => vec![other.render()],
        },
    }
}

fn apply_steps(mut value: Val, steps: &[Call], vars: &dyn Fn(&str) -> Val) -> Val {
    for call in steps {
        value = apply(value, call, vars);
    }
    value
}

pub struct Formatted {
    pub name: String,
    pub description: String,
}

pub fn format_stream(
    name_template: &str,
    description_template: &str,
    input: &FormatInput,
) -> Formatted {
    let vars = |path: &str| lookup(input, path);
    Formatted {
        name: Template::compile(name_template).render(&vars),
        description: Template::compile(description_template).render(&vars),
    }
}

#[cfg(test)]
mod tests;
