use super::*;

impl EffectExecutor {
    pub(in super::super) async fn remove_provider_continue_watching(
        &self,
        provider: &str,
        profile_id: &str,
        profile: &Value,
        content_id: &str,
    ) -> Result<(), String> {
        let failed = || "Something went wrong. Please try again.".to_owned();
        let profile = self
            .refreshed_profile(provider, profile.clone(), false)
            .await?;
        let mut args = self
            .provider_credentials(provider, &profile)
            .ok_or_else(|| format!("{provider} is not connected to the active profile"))?;
        args["provider"] = json!(provider);
        args["contentId"] = json!(content_id);
        let client = http_client()?;
        let lookup = core_value("providerPlaybackRemoval", args.clone()).ok_or_else(failed)?;
        if let Some(request) = lookup.get(0) {
            args["sessions"] = Self::provider_get(&client, request, provider).await?;
            let removals = core_value("providerPlaybackRemoval", args).ok_or_else(failed)?;
            for request in removals.as_array().into_iter().flatten() {
                let (status, body) = send(&client, request).await?;
                if !(200..300).contains(&status) && status != 404 {
                    return Err(format!("{provider} rejected the change ({status}): {body}"));
                }
            }
        }
        let key = Self::dismissed_key(provider, profile_id);
        let mut dismissed = self.storage.read_json(&key)?.unwrap_or_else(|| json!({}));
        dismissed[content_id] = json!(jiff::Timestamp::now().to_string());
        self.storage.write_json(&key, &dismissed)
    }

    pub(in super::super) fn without_dismissed(
        &self,
        provider: &str,
        profile_id: &str,
        items: Value,
    ) -> Value {
        let key = Self::dismissed_key(provider, profile_id);
        let Some(dismissed) = self.storage.read_json(&key).ok().flatten() else {
            return items;
        };
        core_value(
            "providerHideDismissed",
            json!({"items": items, "dismissed": dismissed}),
        )
        .unwrap_or(items)
    }

    fn dismissed_key(provider: &str, profile_id: &str) -> String {
        format!("cw_dismissed_{provider}_{}", sanitize_key(profile_id))
    }
}
