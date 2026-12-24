use super::*;

pub(in super::super) fn client_id(provider: &str) -> &'static str {
    match provider {
        "trakt" => option_env!("FLUXA_TRAKT_CLIENT_ID").unwrap_or(""),
        "simkl" => option_env!("FLUXA_SIMKL_CLIENT_ID").unwrap_or(""),
        "mdblist" => option_env!("FLUXA_MDBLIST_CLIENT_ID").unwrap_or(""),
        "anilist" => option_env!("FLUXA_ANILIST_CLIENT_ID").unwrap_or(""),
        _ => "",
    }
}

pub(super) fn browser_client_id(provider: &str) -> &'static str {
    match provider {
        _ => client_id(provider),
    }
}

pub(super) fn auth_client_ids(provider: &str, operation: &str) -> Vec<&'static str> {
    let device = client_id(provider);
    let browser = browser_client_id(provider);
    let ids = match operation {
        "exchange" => vec![browser],
        "refresh" => vec![browser, device],
        _ => vec![device],
    };
    let mut ids: Vec<_> = ids.into_iter().filter(|id| !id.is_empty()).collect();
    ids.dedup();
    ids
}

pub(super) fn client_secret(provider: &str) -> &'static str {
    match provider {
        "trakt" => option_env!("FLUXA_TRAKT_CLIENT_SECRET").unwrap_or(""),
        "simkl" => option_env!("FLUXA_SIMKL_CLIENT_SECRET").unwrap_or(""),
        "anilist" => option_env!("FLUXA_ANILIST_CLIENT_SECRET").unwrap_or(""),
        _ => "",
    }
}

pub(in super::super) fn token_field(provider: &str) -> String {
    registry_entry(provider)
        .and_then(|entry| entry["tokenField"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
pub(in super::super) fn random_hex() -> Option<String> {
    use aes_gcm::aead::Generate;
    use aes_gcm::{Aes256Gcm, Key};
    let key = Key::<Aes256Gcm>::generate();
    Some(key.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(target_arch = "wasm32")]
pub(in super::super) fn random_hex() -> Option<String> {
    let mut bytes = [0u8; 32];
    web_sys::window()?
        .crypto()
        .ok()?
        .get_random_values_with_u8_array(&mut bytes)
        .ok()?;
    Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

impl EffectExecutor {
    pub(in super::super) fn save_profile(&self, profile: &Value) {
        let profiles = self
            .storage
            .read_json("profiles")
            .ok()
            .flatten()
            .unwrap_or_else(|| json!([]));
        match core_value(
            "profileMutationPlan",
            json!({"operation": "save", "profiles": profiles, "profile": profile}),
        ) {
            Some(next) => {
                if let Err(error) = self.storage.write_json("profiles", &next) {
                    crate::report!("[fluxa-native] saving profiles failed: {error}");
                }
            }
            None => crate::report!("[fluxa-native] profile save plan failed"),
        }
    }

    pub(super) fn drop_tokens(&self, provider: &str, profile: &Value) {
        let _saving = PROFILE_SAVE
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut stored = self.stored_profile(str_field(profile, "id"));
        let Some(fields) = stored
            .as_object_mut()
            .filter(|fields| fields.contains_key("id"))
        else {
            return;
        };
        fields.retain(|key, _| !(key.starts_with(provider) && key.contains("Token")));
        self.save_profile(&stored);
        crate::report!("[fluxa-native] {provider} tokens removed after a rejected refresh");
    }

    pub(super) fn merge_auth(
        &self,
        provider: &str,
        profile: &Value,
        auth: &Value,
    ) -> Result<Value, String> {
        let _saving = PROFILE_SAVE
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let stored = Some(self.stored_profile(str_field(profile, "id")))
            .filter(|stored| stored.get("id").is_some());
        let base = stored.as_ref().unwrap_or(profile);
        let merged = core_value(
            "tokenMergePlan",
            json!({"provider": provider, "profile": base, "authResult": auth}),
        )
        .and_then(|plan| plan.get("mergedProfile").cloned())
        .ok_or_else(|| {
            crate::report!("[fluxa-native] {provider} token merge plan failed");
            "Something went wrong. Please try again.".to_owned()
        })?;
        crate::log!(
            "[fluxa-native] {provider} tokens saved (stored profile found: {}, refresh token: {}, expires at: {:?})",
            stored.is_some(),
            auth.get("refreshToken")
                .or_else(|| auth.get("refresh_token"))
                .is_some(),
            auth.get("expiresAt")
                .or_else(|| auth.get("expires_at"))
                .and_then(Value::as_i64),
        );
        self.save_profile(&merged);
        Ok(merged)
    }

    pub(super) async fn auth_call(
        &self,
        provider: &str,
        operation: &str,
        extra: Value,
    ) -> Result<Value, String> {
        let ids = auth_client_ids(provider, operation);
        let mut last = Err(format!("{provider} is not configured in this build"));
        for id in ids {
            let mut args = json!({
                "provider": provider,
                "operation": operation,
                "clientId": id,
                "clientSecret": client_secret(provider),
            });
            if let (Some(args), Some(extra)) = (args.as_object_mut(), extra.as_object()) {
                args.extend(extra.clone());
            }
            let plan = core_value("providerAuthRequest", args)
                .ok_or_else(|| format!("{provider} sign-in is not available"))?;
            let (status, body) = send(&http_client()?, &plan).await?;
            let outcome = core_value(
                "providerAuthOutcome",
                json!({
                    "provider": provider,
                    "operation": operation,
                    "status": status,
                    "body": body,
                    "nowSeconds": unix_seconds(),
                }),
            )
            .ok_or_else(|| "Something went wrong. Please try again.".to_owned());
            let done = outcome
                .as_ref()
                .is_ok_and(|outcome| str_field(outcome, "state") != "error");
            last = outcome.map(|mut outcome| {
                outcome["status"] = json!(status);
                outcome
            });
            if done {
                break;
            }
        }
        last
    }

    pub(in super::super) async fn run_auth_flow(&self, payload: &Value) -> Result<Value, String> {
        let provider = str_field(payload, "provider");
        if super::super::mediaserver::is_kind(provider) {
            return self.media_auth_start(provider).await;
        }
        let pkce = str_field(payload, "mode") == "pkce" && !browser_client_id(provider).is_empty();
        if !pkce && client_id(provider).is_empty() {
            return Err(format!("{provider} is not configured in this build"));
        }
        if pkce {
            let verifier = random_hex().ok_or("secure randomness is unavailable")?;
            let oauth_state = random_hex().ok_or("secure randomness is unavailable")?;
            let authorize = core_value(
                "providerAuthorizeUrl",
                json!({
                    "provider": provider,
                    "clientId": browser_client_id(provider),
                    "codeVerifier": verifier,
                    "state": oauth_state,
                }),
            )
            .ok_or_else(|| format!("{provider} does not support browser sign-in"))?;
            return Ok(json!({
                "provider": provider,
                "state": "redirect",
                "url": authorize.get("url"),
                "codeVerifier": verifier,
                "oauthState": oauth_state,
            }));
        }
        let outcome = self.auth_call(provider, "start", json!({})).await?;
        if str_field(&outcome, "state") != "pending" {
            return Err(format!("{provider} did not return a device code"));
        }
        Ok(json!({"provider": provider, "state": "pending", "device": outcome.get("device")}))
    }

    pub(in super::super) async fn exchange_auth_code(
        &self,
        payload: &Value,
    ) -> Result<Value, String> {
        let provider = str_field(payload, "provider");
        if super::super::mediaserver::is_kind(provider) {
            return self.media_auth_exchange(payload).await;
        }
        let verifier = str_field(payload, "codeVerifier");
        let (operation, extra) = if verifier.is_empty() {
            ("poll", json!({"code": str_field(payload, "code")}))
        } else {
            (
                "exchange",
                json!({"code": str_field(payload, "code"), "codeVerifier": verifier}),
            )
        };
        let outcome = self.auth_call(provider, operation, extra).await?;
        match str_field(&outcome, "state") {
            "success" => {
                let profile = self.merge_auth(
                    provider,
                    payload.get("profile").unwrap_or(&Value::Null),
                    outcome.get("auth").unwrap_or(&Value::Null),
                )?;
                Ok(json!({"provider": provider, "state": "success", "profile": profile}))
            }
            state @ ("pending" | "slow_down") => Ok(json!({"provider": provider, "state": state})),
            state => {
                let status = outcome["status"].as_u64().unwrap_or_default();
                crate::log!("[fluxa-native] {provider} sign-in ended as {state} (status {status})");
                Err(format!("{provider} sign-in failed: {state}"))
            }
        }
    }

    pub(in super::super) async fn refresh_auth_token(
        &self,
        payload: &Value,
    ) -> Result<Value, String> {
        let provider = str_field(payload, "provider");
        let profile = payload.get("profile").cloned().unwrap_or(Value::Null);
        let profile = self.refreshed_profile(provider, profile, true).await?;
        Ok(json!({"provider": provider, "profile": profile}))
    }

    pub(super) async fn refreshed_profile(
        &self,
        provider: &str,
        profile: Value,
        force: bool,
    ) -> Result<Value, String> {
        let Some([refresh_field, expires_field]) = registry_entry(provider).and_then(|entry| {
            serde_json::from_value::<[String; 2]>(entry["refreshFields"].clone()).ok()
        }) else {
            return Ok(profile);
        };
        if str_field(&profile, &refresh_field).is_empty() {
            return Ok(profile);
        }
        let _refreshing = TOKEN_REFRESH.lock().await;
        let stored = self.stored_profile(str_field(&profile, "id"));
        if stored.get("id").is_some()
            && str_field(&stored, &refresh_field) != str_field(&profile, &refresh_field)
        {
            return Ok(stored);
        }
        let refresh_token = str_field(&profile, &refresh_field);
        let expires_at = profile
            .get(&expires_field)
            .and_then(Value::as_i64)
            .unwrap_or(i64::MAX);
        let due = force || expires_at < unix_seconds() + 86_400;
        if !due {
            return Ok(profile);
        }
        let remaining = expires_at.checked_sub(unix_seconds());
        crate::log!(
            "[fluxa-native] {provider} token refresh started (forced: {force}, expires in {remaining:?}s)"
        );
        let outcome = self
            .auth_call(provider, "refresh", json!({"refreshToken": refresh_token}))
            .await
            .inspect_err(|error| {
                crate::report!("[fluxa-native] {provider} token refresh did not complete: {error}");
            })?;
        if str_field(&outcome, "state") != "success" {
            let status = outcome["status"].as_u64().unwrap_or_default();
            crate::report!("[fluxa-native] {provider} token refresh rejected with status {status}");
            if matches!(status, 400 | 401 | 403) {
                self.drop_tokens(provider, &profile);
            }
            return Err(format!("{provider} session expired, sign in again"));
        }
        crate::log!("[fluxa-native] {provider} token refresh succeeded");
        self.merge_auth(
            provider,
            &profile,
            outcome.get("auth").unwrap_or(&Value::Null),
        )
    }
}
