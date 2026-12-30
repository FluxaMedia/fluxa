use serde_json::Value;

pub const P2P_DISABLED: &str = "p2p_disabled";

pub fn p2p_allowed(prefs: Option<&Value>) -> bool {
    prefs
        .and_then(|prefs| prefs.get("p2pEnabled"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}
