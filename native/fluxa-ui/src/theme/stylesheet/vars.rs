use super::{Query, css, math, names};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

const SHEET: &str = super::DEFAULT_SHEET;

struct Layer {
    personal: bool,
    queries: Vec<Query>,
    vars: Vec<(String, String)>,
}

#[derive(Default)]
struct Table {
    layers: Vec<Layer>,
}

static TABLE: RwLock<Option<Arc<Table>>> = RwLock::new(None);
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Default)]
struct Resolved {
    generation: u64,
    key: Option<crate::geometry::metrics::MetricsKey>,
    values: Arc<Values>,
}

static RESOLVED: Mutex<Option<Resolved>> = Mutex::new(None);

fn build(texts: &[&str], personal: &str) -> Result<Table, String> {
    let mut table = Table::default();
    for (key, vars) in super::defaults::layers() {
        let queries = match key {
            Some(key) => vec![Query::parse(&format!("@{key}"))?],
            None => Vec::new(),
        };
        table.layers.push(Layer {
            personal: false,
            queries,
            vars,
        });
    }
    let texts = texts.iter().map(|text| (false, *text));
    for (personal, text) in texts.chain([(true, personal)]) {
        for (keys, vars) in css::root_layers(&names::modernize(text)) {
            let queries = keys
                .iter()
                .map(|key| Query::parse(&format!("@{key}")))
                .collect::<Result<Vec<_>, _>>()?;
            table.layers.push(Layer {
                personal,
                queries,
                vars,
            });
        }
    }
    Ok(table)
}

pub(crate) fn load(texts: &[&str], personal: &str) {
    let texts: Vec<&str> = std::iter::once(SHEET)
        .chain(
            texts
                .iter()
                .copied()
                .filter(|text| text.trim() != SHEET.trim()),
        )
        .collect();
    let table = match build(&texts, personal) {
        Ok(table) => table,
        Err(_) => return,
    };
    if let Ok(mut slot) = TABLE.write() {
        *slot = Some(Arc::new(table));
    }
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

fn table() -> Arc<Table> {
    if let Some(table) = TABLE.read().ok().and_then(|slot| slot.clone()) {
        return table;
    }
    let table = Arc::new(build(&[SHEET], "").expect("bundled sheet"));
    if let Ok(mut slot) = TABLE.write() {
        *slot = Some(table.clone());
    }
    table
}

fn resolved() -> Arc<Values> {
    let generation = GENERATION.load(std::sync::atomic::Ordering::Relaxed);
    let key = crate::geometry::metrics::active_key();
    let mut slot = RESOLVED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(hit) = slot.as_ref()
        && hit.generation == generation
        && hit.key == key
    {
        return hit.values.clone();
    }
    let table = table();
    let mut values: Values = Default::default();
    for personal in [false, true] {
        if personal {
            for (name, value) in fluxa_theme::user::active_vars() {
                values.insert(names::current(&name).to_owned(), value);
            }
        }
        for layer in table
            .layers
            .iter()
            .filter(|layer| layer.personal == personal)
        {
            if layer.queries.is_empty() || layer.queries.iter().any(Query::matches) {
                values.extend(layer.vars.iter().cloned());
            }
        }
    }
    let values = Arc::new(expand_references(values));
    *slot = Some(Resolved {
        generation,
        key,
        values: values.clone(),
    });
    values
}

type Values = HashMap<String, String, crate::util::fast::Build>;

fn expand_references(values: Values) -> Values {
    values
        .iter()
        .map(|(name, value)| {
            if !value.contains("var(--") && !value.contains("calc(") {
                return (name.clone(), value.clone());
            }
            let plain = css::substitute(value, &|used| values.get(used).cloned())
                .and_then(|text| css::calc(&text, true))
                .unwrap_or_else(|_| value.clone());
            (name.clone(), plain)
        })
        .collect()
}

pub(crate) fn is_builtin(name: &str) -> bool {
    static NAMES: std::sync::OnceLock<std::collections::HashSet<String>> =
        std::sync::OnceLock::new();
    NAMES
        .get_or_init(|| {
            build(&[SHEET], "")
                .map(|table| {
                    table
                        .layers
                        .into_iter()
                        .flat_map(|layer| layer.vars)
                        .map(|(name, _)| name)
                        .collect()
                })
                .unwrap_or_default()
        })
        .contains(name)
}

pub(crate) fn generation() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn color(name: &str) -> Option<crate::gfx::Color32> {
    let values = resolved();
    match super::parse_paint(values.get(name)?.trim())? {
        super::Paint::Named(..) => None,
        paint => Some(super::resolve_paint(&paint)),
    }
}

pub(crate) fn paint(name: &str) -> crate::gfx::Color32 {
    color(name).unwrap_or(crate::gfx::Color32::TRANSPARENT)
}

pub(crate) fn raw(name: &str) -> Option<String> {
    resolved().get(name).cloned()
}

pub(crate) fn px(name: &str) -> f32 {
    let values = resolved();
    let value = values.get(name);
    debug_assert!(value.is_some(), "missing metric --{name}");
    value
        .and_then(|value| {
            let value = value.trim();
            match value.strip_suffix("rem") {
                Some(rem) => Some(rem.parse::<f32>().ok()? * px("root-font-size")),
                None => value.trim_end_matches("px").parse::<f32>().ok(),
            }
        })
        .unwrap_or(0.0)
}

pub(crate) fn byte(name: &str) -> u8 {
    px(name).round().clamp(0.0, 255.0) as u8
}

pub(crate) fn scaled(name: &str, basis: f32) -> f32 {
    let values = resolved();
    let value = values.get(name);
    debug_assert!(value.is_some(), "missing metric --{name}");
    value.map_or(0.0, |value| evaluate(value, basis))
}

fn evaluate(value: &str, basis: f32) -> f32 {
    let env = math::Env {
        percent: Some(basis),
        view: None,
        rem: px("root-font-size").max(1.0),
    };
    math::Expr::parse(value)
        .and_then(|expr| expr.eval(&env))
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::{Query, build, evaluate};

    #[test]
    fn clamp_follows_basis_between_bounds() {
        assert_eq!(evaluate("clamp(14px, 13%, 28px)", 100.0), 14.0);
        assert_eq!(evaluate("clamp(14px, 13%, 28px)", 150.0), 19.5);
        assert_eq!(evaluate("clamp(14px, 13%, 28px)", 900.0), 28.0);
        assert_eq!(evaluate("clamp(0px, 50% + 20px, 500px)", 100.0), 70.0);
    }

    #[test]
    fn rem_and_percent_mix_inside_a_clamp() {
        crate::geometry::metrics::reset();
        assert_eq!(evaluate("clamp(1rem, 50% + 2px, 40px)", 20.0), 16.0);
        assert_eq!(evaluate("clamp(1rem, 50% + 2px, 40px)", 40.0), 22.0);
    }

    #[test]
    fn root_font_size_is_a_root_layer_and_html_is_an_alias() {
        let table = build(
            &[":root { font-size: 18px; }\n@media (size: compact) { html { font-size: 12px; } }"],
            "",
        )
        .expect("table");
        let sizes: Vec<_> = table
            .layers
            .iter()
            .flat_map(|layer| {
                layer
                    .vars
                    .iter()
                    .filter(|(name, _)| name == "root-font-size")
                    .map(|(_, value)| (layer.queries.first().cloned(), value.as_str()))
            })
            .collect();
        assert_eq!(sizes.first(), Some(&(None, "16px")));
        assert!(sizes.contains(&(None, "18px")));
        assert_eq!(
            sizes.last(),
            Some(&(Some(Query::Window("compact".to_owned())), "12px"))
        );
    }

    #[test]
    fn skin_declarations_override_engine_defaults() {
        let table = build(&[":root { --button-border: 30px; }"], "").expect("table");
        let last = |name: &str| {
            table
                .layers
                .iter()
                .flat_map(|layer| layer.vars.iter())
                .filter(|(key, _)| key == name)
                .last()
                .map(|(_, value)| value.clone())
        };
        assert_eq!(last("button-border").as_deref(), Some("30px"));
        assert_eq!(last("pill-ratio").as_deref(), Some("0.5"));
    }
}
