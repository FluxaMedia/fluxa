use super::*;

pub(super) const REWATCH_INTENT_TTL: i64 = 86_400;

pub(super) fn simkl_account_key(profile_id: &str) -> String {
    format!("simkl_account_{}", sanitize_key(profile_id))
}

pub fn simkl_plan_lacks_rewatch(storage: &Storage, profile_id: &str) -> bool {
    storage
        .read_json(&simkl_account_key(profile_id))
        .ok()
        .flatten()
        .is_some_and(|cached| !matches!(str_field(&cached, "type"), "pro" | "vip"))
}

pub(super) fn simkl_plan_allows_rewatch(storage: &Storage, profile_id: &str) -> bool {
    storage
        .read_json(&simkl_account_key(profile_id))
        .ok()
        .flatten()
        .is_some_and(|cached| matches!(str_field(&cached, "type"), "pro" | "vip"))
}

pub(super) fn rewatch_intent_key(profile_id: &str) -> String {
    format!("simkl_rewatch_intent_{}", sanitize_key(profile_id))
}

pub fn set_simkl_rewatch_intent(storage: &Storage, profile_id: &str, series_id: &str) {
    let key = rewatch_intent_key(profile_id);
    let mut intents = storage
        .read_json(&key)
        .ok()
        .flatten()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    intents[series_id] = json!(unix_seconds());
    let _ = storage.write_json(&key, &intents);
}

pub(super) fn rewatch_intent(storage: &Storage, profile_id: &str, item_id: &str) -> Option<String> {
    let intents = storage
        .read_json(&rewatch_intent_key(profile_id))
        .ok()
        .flatten()?;
    let now = unix_seconds();
    intents.as_object()?.iter().find_map(|(series_id, at)| {
        let belongs = item_id == series_id
            || item_id
                .strip_prefix(series_id.as_str())
                .is_some_and(|rest| rest.starts_with(':'));
        (belongs && at.as_i64().unwrap_or(0) + REWATCH_INTENT_TTL > now).then(|| series_id.clone())
    })
}

pub(super) fn clear_rewatch_intent(storage: &Storage, profile_id: &str, series_id: &str) {
    let key = rewatch_intent_key(profile_id);
    if let Ok(Some(mut intents)) = storage.read_json(&key)
        && let Some(map) = intents.as_object_mut()
    {
        map.remove(series_id);
        let _ = storage.write_json(&key, &intents);
    }
}

impl EffectExecutor {
    pub(super) async fn ensure_simkl_rewatch(
        &self,
        profile: &Value,
        credentials: &Value,
    ) -> Result<(), String> {
        let key = simkl_account_key(str_field(profile, "id"));
        let now = unix_seconds();
        let cached = self
            .storage
            .read_json(&key)
            .ok()
            .flatten()
            .filter(|cached| {
                cached.get("at").and_then(Value::as_i64).unwrap_or(0) + SIMKL_ACCOUNT_TTL > now
            });
        let plan = match cached {
            Some(cached) => str_field(&cached, "type").to_owned(),
            None => {
                let mut args = credentials.clone();
                args["command"] = json!({"type": "simklAccount"});
                let request = core_value("providerWriteRequests", args)
                    .and_then(|requests| requests.get(0).cloned())
                    .ok_or_else(|| "Something went wrong. Please try again.".to_owned())?;
                let body = Self::simkl_get(&http_client()?, &request).await?;
                let plan = body
                    .pointer("/account/type")
                    .and_then(Value::as_str)
                    .unwrap_or("free")
                    .to_owned();
                let _ = self
                    .storage
                    .write_json(&key, &json!({"type": plan, "at": now}));
                plan
            }
        };
        if matches!(plan.as_str(), "pro" | "vip") {
            Ok(())
        } else {
            Err("Simkl rewatch tracking requires Simkl Pro or VIP".to_owned())
        }
    }

    pub(super) fn rewatch_key(profile_id: &str) -> String {
        format!("simkl_rewatch_{}", sanitize_key(profile_id))
    }

    pub(super) fn pinned_rewatch_id(&self, profile_id: &str, item_id: &str) -> Option<i64> {
        self.storage
            .read_json(&Self::rewatch_key(profile_id))
            .ok()
            .flatten()?
            .get(item_id)?
            .as_i64()
    }

    pub(super) fn pin_rewatch_id(&self, profile_id: &str, item_id: &str, rewatch_id: i64) {
        let key = Self::rewatch_key(profile_id);
        let mut pinned = self
            .storage
            .read_json(&key)
            .ok()
            .flatten()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        pinned[item_id] = json!(rewatch_id);
        let _ = self.storage.write_json(&key, &pinned);
    }

    pub(super) fn finish_rewatch_scrobble(&self, profile_id: &str, series_id: &str, body: &Value) {
        let Some(status) = body.get("rewatch_status").and_then(Value::as_str) else {
            return;
        };
        match (status, body.get("rewatch_id").and_then(Value::as_i64)) {
            ("active", Some(id)) => self.pin_rewatch_id(profile_id, series_id, id),
            ("completed" | "closed", _) => self.unpin_rewatch_id(profile_id, series_id),
            ("pro_required", _) => {
                let _ = self.storage.write_json(
                    &simkl_account_key(profile_id),
                    &json!({"type": "free", "at": unix_seconds()}),
                );
            }
            _ => {}
        }
        clear_rewatch_intent(&self.storage, profile_id, series_id);
    }

    pub(super) fn unpin_rewatch_id(&self, profile_id: &str, item_id: &str) {
        let key = Self::rewatch_key(profile_id);
        if let Ok(Some(mut pinned)) = self.storage.read_json(&key)
            && let Some(map) = pinned.as_object_mut()
            && map.remove(item_id).is_some()
        {
            let _ = self.storage.write_json(&key, &pinned);
        }
    }
}
