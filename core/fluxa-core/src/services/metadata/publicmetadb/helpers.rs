use crate::services::request;
use serde_json::{Map, Value, json};

pub(crate) use crate::services::request::{extract_query, plan};

const PUBLICMETADB_API_BASE_URL: &str = "https://publicmetadb.com/api/external";

pub(crate) fn build_url(path: &str, params: &[(String, String)]) -> String {
    request::build_url(PUBLICMETADB_API_BASE_URL, path, params)
}

pub(crate) fn publicmetadb_bearer(api_key: &str) -> String {
    format!("Bearer {api_key}")
}

pub(crate) fn parse_args(args_json: &str) -> Value {
    serde_json::from_str(args_json).unwrap_or(json!({}))
}

// Copies `required` keys verbatim (failing the whole body if any is absent)
// then any present `optional` keys — including explicit JSON `null`, which
// several endpoints here use on purpose (e.g. watched_at: null for "unknown
// date"), so this can't be a plain `Value::is_null` filter.
pub(crate) fn body_from_keys(args: &Value, required: &[&str], optional: &[&str]) -> Option<Value> {
    let mut body = Map::new();
    for &key in required {
        body.insert(key.to_string(), args.get(key)?.clone());
    }
    for &key in optional {
        if let Some(value) = args.get(key) {
            body.insert(key.to_string(), value.clone());
        }
    }
    Some(Value::Object(body))
}
