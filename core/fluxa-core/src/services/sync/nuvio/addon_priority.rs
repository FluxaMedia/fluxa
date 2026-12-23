use super::helpers::parse;
use serde_json::{Value, json};

pub(crate) fn addon_snapshot_plan_json(args_json: &str) -> Option<String> {
    let args = parse(args_json)?;
    let mut rows = args.get("rows")?.as_array()?.clone();
    rows.sort_by_key(|row| row.get("sort_order").and_then(Value::as_i64).unwrap_or(0));
    let cached = args.get("snapshot").unwrap_or(&Value::Null);
    let cached_addon = |url: &str| {
        cached
            .get("addons")
            .and_then(Value::as_array)?
            .iter()
            .find(|addon| addon.get("transportUrl").and_then(Value::as_str) == Some(url))
    };
    let manifests = args.get("manifests").unwrap_or(&Value::Null);
    let mut fetch = Vec::new();
    let mut addons = Vec::new();
    for row in &rows {
        let Some(url) = row
            .get("url")
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
        else {
            continue;
        };
        let manifest = manifests
            .get(url)
            .or_else(|| cached_addon(url).and_then(|addon| addon.get("manifest")));
        let mut addon = json!({
            "transportUrl": url,
            "name": row.get("name").cloned().unwrap_or(Value::Null),
            "enabled": row.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        });
        match manifest {
            Some(manifest) => addon["manifest"] = manifest.clone(),
            None => fetch.push(url.to_owned()),
        }
        addons.push(addon);
    }
    serde_json::to_string(&json!({
        "changed": cached.get("rows") != Some(&Value::Array(rows.clone())),
        "rows": rows,
        "fetch": fetch,
        "addons": addons,
    }))
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unreachable_manifest_keeps_its_addon_and_is_fetched_again() {
        let rows = json!([{"url": "https://down.test/manifest.json", "name": "Down"}]);
        let plan = |snapshot: &Value| -> Value {
            let args = json!({"rows": rows, "snapshot": snapshot, "manifests": {}});
            serde_json::from_str(&addon_snapshot_plan_json(&args.to_string()).unwrap()).unwrap()
        };
        let first = plan(&Value::Null);
        assert_eq!(
            first["addons"][0]["transportUrl"],
            "https://down.test/manifest.json"
        );
        assert_eq!(plan(&first)["fetch"][0], "https://down.test/manifest.json");
    }
}
