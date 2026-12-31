pub mod continue_shelf;
pub mod look;
pub mod transfers;

use serde_json::Value;

fn choice<'a>(values: &'a Value, key: &str) -> Option<&'a str> {
    values
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

fn flag(values: &Value, key: &str, default: bool) -> bool {
    values.get(key).and_then(Value::as_bool).unwrap_or(default)
}
