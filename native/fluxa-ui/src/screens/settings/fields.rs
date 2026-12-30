pub fn setup_accepts(field_key: &str, pref: &str) -> bool {
    let lower = pref.to_lowercase();
    if ["key", "token", "password", "secret", "epoch"]
        .iter()
        .any(|word| lower.contains(word))
    {
        return false;
    }
    match field_key {
        super::STYLE_CODE => {
            pref.starts_with("poster") && pref != "posterUrlTemplate" && pref != super::STYLE_CODE
        }
        "metadatakitSetup" => pref.starts_with("metadatakit") || pref.starts_with("catalog"),
        _ => {
            (pref.starts_with("stream") && !pref.starts_with("streamProxy"))
                || pref.starts_with("debrid")
        }
    }
}

pub fn setup_export(field_key: &str, values: &serde_json::Value) -> String {
    let mut full;
    let values = if field_key == super::STYLE_CODE {
        full = values.as_object().cloned().unwrap_or_default();
        fill_style_defaults(&mut full);
        &serde_json::Value::Object(full)
    } else {
        values
    };
    let picked: serde_json::Map<String, serde_json::Value> = values
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(pref, value)| {
            setup_accepts(field_key, pref) && !value.is_array() && !value.is_object()
        })
        .map(|(pref, value)| (pref.clone(), value.clone()))
        .collect();
    serde_json::Value::Object(picked).to_string()
}

fn fill_style_defaults(values: &mut serde_json::Map<String, serde_json::Value>) {
    for row in super::sections::POSTERS_SETTINGS {
        if let Some(default) = crate::widgets::poster_overlay::setting_default(row.key) {
            values
                .entry(row.key.to_owned())
                .or_insert_with(|| default.clone());
        }
    }
}
