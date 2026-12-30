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
    ordered(values, ORDER_KEY, &default_order(values))
}

pub(crate) fn ordered(values: &Value, key: &str, fallback: &[&'static str]) -> Vec<&'static str> {
    let saved = values.get(key).and_then(Value::as_str).unwrap_or_default();
    let mut picked = Vec::with_capacity(fallback.len());
    for name in saved.split(',').map(str::trim) {
        if let Some(known) = fallback.iter().find(|known| **known == name)
            && !picked.contains(known)
        {
            picked.push(*known);
        }
    }
    for known in fallback {
        if !picked.contains(known) {
            picked.push(*known);
        }
    }
    picked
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
    swapped(order(values), sash, delta)
}

pub(crate) fn swapped(mut names: Vec<&'static str>, name: &str, delta: isize) -> Option<String> {
    let from = names.iter().position(|known| *known == name)?;
    let to = from
        .checked_add_signed(delta)
        .filter(|to| *to < names.len())?;
    names.swap(from, to);
    Some(names.join(","))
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
