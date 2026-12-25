use serde_json::Value;

pub const ORDER_KEY: &str = "posterSashOrder";
pub const SASHES: [&str; 9] = [
    "status",
    "trending",
    "awards",
    "watchlist",
    "must_see",
    "true_story",
    "cult",
    "foreign",
    "lifecycle",
];

pub fn toggle_key(sash: &str) -> Option<&'static str> {
    match sash {
        "status" => Some("posterStatusBadge"),
        "trending" => Some("posterTrendingBadge"),
        "awards" => Some("posterAwardBadge"),
        "watchlist" => Some("posterWatchlistSash"),
        "must_see" => Some("posterMustSeeSash"),
        "true_story" => Some("posterTrueStorySash"),
        "cult" => Some("posterCultSash"),
        "foreign" => Some("posterForeignSash"),
        "lifecycle" => Some("posterLifecycleSash"),
        _ => None,
    }
}

fn on_by_default(sash: &str) -> bool {
    matches!(sash, "status" | "trending" | "awards")
}

fn default_order(values: &Value) -> [&'static str; 9] {
    let mut order = SASHES;
    match values.get("posterSashPriority").and_then(Value::as_str) {
        Some("awards_first") => order[..3].copy_from_slice(&["awards", "trending", "status"]),
        Some("trending_first") => order[..3].copy_from_slice(&["trending", "awards", "status"]),
        _ => {}
    }
    order
}

pub fn order(values: &Value) -> Vec<&'static str> {
    let fallback = default_order(values);
    let mut sashes = Vec::with_capacity(SASHES.len());
    let saved = values
        .get(ORDER_KEY)
        .and_then(Value::as_str)
        .unwrap_or_default();
    for name in saved.split(',').map(str::trim) {
        if let Some(known) = fallback.iter().find(|known| **known == name)
            && !sashes.contains(known)
        {
            sashes.push(*known);
        }
    }
    for known in fallback {
        if !sashes.contains(&known) {
            sashes.push(known);
        }
    }
    sashes
}

pub fn enabled(values: &Value, sash: &str) -> bool {
    toggle_key(sash)
        .and_then(|key| values.get(key))
        .and_then(Value::as_bool)
        .unwrap_or_else(|| on_by_default(sash))
}

pub fn rows(values: &Value) -> Vec<(&'static str, bool)> {
    order(values)
        .into_iter()
        .map(|sash| (sash, enabled(values, sash)))
        .collect()
}

pub fn moved(values: &Value, sash: &str, delta: isize) -> Option<String> {
    let mut sashes = order(values);
    let from = sashes.iter().position(|known| *known == sash)?;
    let to = from
        .checked_add_signed(delta)
        .filter(|to| *to < sashes.len())?;
    sashes.swap(from, to);
    Some(sashes.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn saved_priority_preset_seeds_the_order_until_one_is_edited() {
        let values = json!({"posterSashPriority": "awards_first"});
        assert_eq!(&order(&values)[..3], ["awards", "trending", "status"]);
        let edited = json!({"posterSashPriority": "awards_first", ORDER_KEY: "cult,status"});
        assert_eq!(order(&edited)[0], "cult");
    }
}
