use fluxa_aggmeta::search::encode_component;
use serde_json::{Value, json};

pub(crate) fn build_url(base: &str, path: &str, params: &[(String, String)]) -> String {
    let mut url = format!("{base}{path}");
    let mut first = true;
    for (key, value) in params {
        if value.is_empty() {
            continue;
        }
        url.push(if first { '?' } else { '&' });
        first = false;
        url.push_str(key);
        url.push('=');
        url.push_str(&encode_component(value));
    }
    url
}

pub(crate) fn plan(method: &str, url: String, body: Option<Value>) -> Option<String> {
    serde_json::to_string(&json!({ "method": method, "url": url, "body": body })).ok()
}

fn value_to_query_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub(crate) fn extract_query(args: &Value, keys: &[&str]) -> Vec<(String, String)> {
    keys.iter()
        .filter_map(|&key| {
            let raw = args.get(key)?;
            Some((key.to_string(), value_to_query_string(raw)?))
        })
        .collect()
}
