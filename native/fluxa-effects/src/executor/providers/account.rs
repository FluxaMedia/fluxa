use super::*;

pub(super) const TRACKER_PROFILE_TTL: i64 = 86_400;

pub(super) const TRACKER_PROFILE_PROVIDERS: [&str; 4] = ["trakt", "simkl", "anilist", "mdblist"];

pub(super) fn tracker_profile_key(provider: &str, profile_id: &str) -> String {
    format!("tracker_profile_{provider}_{}", sanitize_key(profile_id))
}

pub(super) fn token_fingerprint(credentials: &Value) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    str_field(credentials, "token").hash(&mut hasher);
    str_field(credentials, "apiKey").hash(&mut hasher);
    format!("{:x}", hasher.finish())
}

impl EffectExecutor {
    pub(in super::super) async fn fetch_mdblist_ratings(
        &self,
        profile: &Value,
        content_type: &str,
        id: &str,
    ) -> Value {
        let key = self.provider_api_key(profile);
        let imdb_id = id.split(':').next().unwrap_or_default();
        if key.is_empty() || !imdb_id.starts_with("tt") {
            return Value::Null;
        }
        let Some(url) = core_value(
            "mdblistMediaRatingsPlan",
            json!({"contentType": content_type, "id": imdb_id}),
        )
        .and_then(|plan| plan.get("url").and_then(Value::as_str).map(str::to_owned)) else {
            return Value::Null;
        };
        let Ok(client) = Client::builder()
            .bundled_roots()
            .native_timeout(Duration::from_secs(8))
            .build()
        else {
            return Value::Null;
        };
        let Ok(response) = super::super::fetch_json(&client, &format!("{url}?apikey={key}")).await
        else {
            return Value::Null;
        };
        core_value("mdblistMediaRatings", json!({"response": response})).unwrap_or(Value::Null)
    }

    pub fn fetch_mdblist_lists(&self, profile: Value) -> std::sync::mpsc::Receiver<Vec<Value>> {
        let executor = self.clone();
        super::super::detached(async move {
            let Some(credentials) = executor.provider_credentials("mdblist", &profile) else {
                return Vec::new();
            };
            let Some(plan) = core_value("mdblistUserListsPlan", credentials) else {
                return Vec::new();
            };
            let Ok(client) = http_client() else {
                return Vec::new();
            };
            let Ok((status, response)) = send(&client, &plan).await else {
                return Vec::new();
            };
            if !(200..300).contains(&status) {
                return Vec::new();
            }
            core_value("mdblistUserLists", json!({"response": response}))
                .and_then(|lists| lists.as_array().cloned())
                .unwrap_or_default()
        })
    }

    pub fn fetch_tracker_profiles(&self, profile: Value) -> std::sync::mpsc::Receiver<Vec<Value>> {
        let executor = self.clone();
        super::super::detached(async move {
            let profile_id = str_field(&profile, "id").to_owned();
            let now = unix_seconds();
            let mut found = Vec::new();
            for provider in TRACKER_PROFILE_PROVIDERS {
                let profile = executor
                    .refreshed_profile(provider, profile.clone(), false)
                    .await
                    .unwrap_or_else(|_| profile.clone());
                let Some(credentials) = executor.provider_credentials(provider, &profile) else {
                    continue;
                };
                let key = tracker_profile_key(provider, &profile_id);
                let fingerprint = token_fingerprint(&credentials);
                let cached = executor
                    .storage
                    .read_json(&key)
                    .ok()
                    .flatten()
                    .filter(|cached| {
                        str_field(cached, "fingerprint") == fingerprint
                            && cached.get("at").and_then(Value::as_i64).unwrap_or(0)
                                + TRACKER_PROFILE_TTL
                                > now
                    });
                let profile = match cached {
                    Some(cached) => cached,
                    None => {
                        let Some(fetched) =
                            executor.fetch_tracker_profile(provider, &credentials).await
                        else {
                            crate::log!("[fluxa-native] {provider} profile could not be fetched");
                            continue;
                        };
                        if fetched["expired"] == true {
                            found.push(json!({"provider": provider, "name": ""}));
                            continue;
                        }
                        let record = json!({
                            "at": now,
                            "fingerprint": fingerprint,
                            "name": fetched["name"],
                            "avatarUrl": fetched["avatarUrl"],
                        });
                        let _ = executor.storage.write_json(&key, &record);
                        record
                    }
                };
                found.push(json!({
                    "provider": provider,
                    "name": profile["name"],
                    "avatarUrl": profile["avatarUrl"],
                }));
            }
            found
        })
    }

    pub(super) async fn fetch_tracker_profile(
        &self,
        provider: &str,
        credentials: &Value,
    ) -> Option<Value> {
        let mut args = credentials.clone();
        args["command"] = json!({"type": "profile"});
        let Some(plan) =
            core_value("providerWriteRequests", args).and_then(|plans| plans.get(0).cloned())
        else {
            crate::log!("[fluxa-native] {provider} profile check has no request plan");
            return None;
        };
        let client = http_client().ok()?;
        let (status, body) = match send(&client, &plan).await {
            Ok(response) => response,
            Err(error) => {
                crate::report!("[fluxa-native] {provider} profile check failed to send: {error}");
                return None;
            }
        };
        if status == 401 {
            crate::log!("[fluxa-native] {provider} profile check returned 401");
            return Some(json!({"expired": true}));
        }
        let profile = core_value(
            "providerProfile",
            json!({"provider": provider, "status": status, "body": body}),
        )
        .filter(|profile| profile.get("name").is_some());
        if profile.is_none() {
            crate::log!(
                "[fluxa-native] {provider} profile check returned status {status} without a profile"
            );
        }
        profile
    }

    pub(super) fn provider_credentials(&self, provider: &str, profile: &Value) -> Option<Value> {
        let token = str_field(profile, &token_field(provider));
        let api_key = self.provider_api_key(profile);
        let connected = match provider {
            "mdblist" => !token.is_empty() || !api_key.is_empty(),
            _ => !token.is_empty() && !client_id(provider).is_empty(),
        };
        connected.then(|| {
            let mut credentials = json!({
                "provider": provider,
                "token": token,
                "clientId": client_id(provider),
                "apiKey": api_key,
            });
            if provider == "mdblist" {
                credentials["listId"] = json!(self.provider_pref(profile, "mdblistLibraryListId"));
            }
            credentials
        })
    }
}
