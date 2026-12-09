use super::*;

impl EffectExecutor {
    pub(super) fn provider_cache_key(provider: &str, profile_id: &str) -> String {
        format!("provider_library_{provider}_{}", sanitize_key(profile_id))
    }

    pub(in super::super) fn cached_provider_library(
        &self,
        provider: &str,
        profile_id: &str,
    ) -> Option<Value> {
        self.storage
            .read_json(&Self::provider_cache_key(provider, profile_id))
            .ok()
            .flatten()
    }

    pub(in super::super) fn store_provider_library(
        &self,
        provider: &str,
        profile_id: &str,
        library: &Value,
    ) {
        let _ = self
            .storage
            .write_json(&Self::provider_cache_key(provider, profile_id), library);
    }

    pub(in super::super) async fn read_provider_library(
        &self,
        provider: &str,
        profile_id: &str,
        profile: &Value,
    ) -> Result<Value, String> {
        let profile = self
            .refreshed_profile(provider, profile.clone(), false)
            .await?;
        let credentials = self
            .provider_credentials(provider, &profile)
            .ok_or_else(|| format!("{provider} is not connected to the active profile"))?;
        if provider == "simkl" {
            return self.read_simkl_library(profile_id, credentials).await;
        }
        let requests = core_value("providerLibraryRequests", credentials)
            .and_then(|requests| requests.as_array().cloned())
            .ok_or_else(|| "Something went wrong. Please try again.".to_owned())?;
        let responses = if provider == "trakt" {
            match self.read_trakt_library(&requests).await {
                Ok(responses) => responses,
                Err(error) => {
                    crate::report!("[fluxa-native] trakt library sync failed: {error}");
                    return self
                        .cached_provider_library(provider, profile_id)
                        .ok_or(error);
                }
            }
        } else {
            let client = http_client()?;
            let results = futures::future::join_all(requests.iter().map(|request| {
                let client = &client;
                async move {
                    (
                        str_field(request, "key").to_owned(),
                        send(client, request).await,
                    )
                }
            }))
            .await;
            let mut responses = Map::new();
            let mut failures = Vec::new();
            for (key, result) in results {
                match result {
                    Ok((status, body)) if (200..300).contains(&status) => {
                        responses.insert(key, body);
                    }
                    Ok((status, _)) => failures.push(format!("{key}: {status}")),
                    Err(error) => failures.push(format!("{key}: {error}")),
                }
            }
            if !failures.is_empty() {
                crate::report!("[fluxa-native] {provider} library requests failed: {failures:?}");
            }
            if responses.is_empty() {
                return self
                    .cached_provider_library(provider, profile_id)
                    .ok_or_else(|| format!("{provider} library could not be loaded"));
            }
            responses
        };
        let snapshot = core_value(
            "providerLibrarySnapshot",
            json!({"provider": provider, "responses": responses, "nowSeconds": unix_seconds()}),
        )
        .ok_or_else(|| "Something went wrong. Please try again.".to_owned())?;
        self.store_provider_library(provider, profile_id, &snapshot);
        Ok(snapshot)
    }

    pub(super) async fn provider_get(
        client: &Client,
        plan: &Value,
        name: &str,
    ) -> Result<Value, String> {
        let mut delay = 1;
        for attempt in 0..4 {
            let (status, body) = send(client, plan).await?;
            match status {
                200..=299 => return Ok(body),
                401 => return Err(format!("{name} access was revoked, sign in again")),
                429 | 500 | 502 | 503 | 504 if attempt < 3 => {
                    #[cfg(not(target_arch = "wasm32"))]
                    tokio::time::sleep(Duration::from_secs(delay)).await;
                    delay *= 2;
                }
                _ => return Err(format!("{name} request failed ({status})")),
            }
        }
        Err(format!("{name} request failed"))
    }

    pub(in super::super) async fn provider_calendar_items(
        &self,
        provider: &str,
        profile: &Value,
        year: i64,
        month: i64,
    ) -> Value {
        let Some(mut credentials) = self.provider_credentials(provider, profile) else {
            return json!([]);
        };
        credentials["year"] = json!(year);
        credentials["month"] = json!(month);
        credentials["provider"] = json!(provider);
        let Some(plan) = core_value("providerCalendarPlan", credentials) else {
            return json!([]);
        };
        let cache_key = format!(
            "{provider}_calendar_{}_{year}_{month}",
            sanitize_key(str_field(profile, "id"))
        );
        let cached = self.storage.read_json(&cache_key).ok().flatten();
        let fresh = cached.as_ref().is_some_and(|cached| {
            unix_seconds() - cached["fetchedAt"].as_i64().unwrap_or(0) < 3 * 60 * 60
        });
        let mut responses = cached
            .as_ref()
            .map(|cached| cached["responses"].clone())
            .filter(|_| fresh);
        if responses.is_none() {
            let mut fetched = Map::new();
            if let Ok(client) = http_client() {
                for request in plan.as_array().into_iter().flatten() {
                    match Self::provider_get(&client, request, provider).await {
                        Ok(body) => {
                            fetched.insert(str_field(request, "key").to_owned(), body);
                        }
                        Err(error) => {
                            crate::report!("[fluxa-native] {provider} calendar failed: {error}");
                            break;
                        }
                    }
                }
            }
            responses = if fetched.len() == plan.as_array().map_or(0, Vec::len) {
                let fetched = Value::Object(fetched);
                let _ = self.storage.write_json(
                    &cache_key,
                    &json!({"fetchedAt": unix_seconds(), "responses": fetched}),
                );
                Some(fetched)
            } else {
                cached.map(|cached| cached["responses"].clone())
            };
        }
        let Some(responses) = responses else {
            return json!([]);
        };
        core_value(
            "providerCalendarItems",
            json!({
                "provider": provider,
                "shows": responses["shows"],
                "movies": responses["movies"],
                "events": responses["events"]["events"],
                "anilist": responses,
                "year": year,
                "month": month,
            }),
        )
        .unwrap_or_else(|| json!([]))
    }

    pub(in super::super) async fn push_provider_command(
        &self,
        provider: &str,
        profile: &Value,
        command: &Value,
    ) -> Result<(), String> {
        let Some(mut args) = self.provider_credentials(provider, profile) else {
            return Err(format!("{provider} is not connected to the active profile"));
        };
        let rewatch =
            provider == "simkl" && command.get("rewatch").and_then(Value::as_bool) == Some(true);
        let mut command = command.clone();
        if provider == "trakt" {
            self.remap_trakt_episodes(&args, &mut command).await;
        }
        if rewatch {
            self.ensure_simkl_rewatch(profile, &args).await?;
            command["rewatchId"] = self
                .pinned_rewatch_id(str_field(profile, "id"), str_field(&command, "seriesId"))
                .map_or(Value::Null, |id| json!(id));
        }
        args["command"] = command.clone();
        let Some(requests) = core_value("providerWriteRequests", args) else {
            return Ok(());
        };
        let client = http_client()?;
        for request in requests.as_array().into_iter().flatten() {
            let (status, body) = send(&client, request).await?;
            if !(200..300).contains(&status) {
                return Err(format!("{provider} rejected the change ({status}): {body}"));
            }
            if rewatch && let Some(id) = find_key(&body, "rewatch_id").and_then(Value::as_i64) {
                self.pin_rewatch_id(
                    str_field(profile, "id"),
                    str_field(&command, "seriesId"),
                    id,
                );
            }
        }
        Ok(())
    }
}
