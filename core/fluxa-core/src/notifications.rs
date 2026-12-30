use serde_json::Value;

pub fn notifications_allowed(prefs: Option<&Value>) -> bool {
    prefs
        .and_then(|prefs| prefs.get("notificationsEnabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}
