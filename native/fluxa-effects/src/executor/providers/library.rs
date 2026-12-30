use super::*;

const MAX_PAGES: u64 = 20;

pub(super) fn next_page(
    url: &str,
    page: u64,
    last: &Value,
    headers: &PageHeaders,
) -> Option<String> {
    let mut url = reqwest::Url::parse(url).ok()?;
    let (key, value) = if headers.page_count.is_some_and(|count| page <= count) {
        ("page", page.to_string())
    } else if let Some(cursor) = last
        .pointer("/pagination/next_cursor")
        .or_else(|| last.get("next_cursor"))
        .and_then(Value::as_str)
        .or(headers.next_cursor.as_deref())
        .filter(|cursor| !cursor.is_empty())
    {
        ("cursor", cursor.to_owned())
    } else if last.get("has_more").and_then(Value::as_bool) == Some(true) {
        let limit = last.get("limit").and_then(Value::as_u64)?;
        ("offset", (limit * (page - 1)).to_string())
    } else {
        return None;
    };
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(name, _)| name != key)
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    url.query_pairs_mut()
        .clear()
        .extend_pairs(kept)
        .append_pair(key, &value);
    Some(url.into())
}

pub(super) fn next_chunk(plan: &Value, page: u64, last: &Value) -> Option<Value> {
    let more = |path: &str| last.pointer(path) == Some(&Value::Bool(true));
    let variable = if more("/data/MediaListCollection/hasNextChunk") {
        "/body/variables/chunk"
    } else if more("/data/Page/pageInfo/hasNextPage") {
        "/body/variables/page"
    } else {
        return None;
    };
    let mut request = plan.clone();
    *request.pointer_mut(variable)? = json!(page);
    Some(request)
}

pub(super) fn append_page(body: &mut Value, page: &Value) {
    match (body, page) {
        (Value::Array(items), Value::Array(more)) => items.extend(more.iter().cloned()),
        (Value::Object(body), Value::Object(page)) => {
            for (key, more) in page {
                if let Some(value) = body.get_mut(key) {
                    append_page(value, more);
                }
            }
        }
        _ => {}
    }
}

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
        let requests = core_value("providerLibraryRequests", credentials.clone())
            .and_then(|requests| requests.as_array().cloned())
            .ok_or_else(|| "Something went wrong. Please try again.".to_owned())?;
        let responses = if provider == "trakt" {
            match self
                .read_trakt_library(profile_id, &credentials, &requests)
                .await
            {
                Ok(Value::Object(responses)) => responses,
                Ok(_) => Map::new(),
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
                        Self::provider_get_all(client, request, provider).await,
                    )
                }
            }))
            .await;
            let mut responses = Map::new();
            let mut failures = Vec::new();
            for (key, result) in results {
                match result {
                    Ok(body) => {
                        responses.insert(key, body);
                    }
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
        Self::provider_page(client, plan, name)
            .await
            .map(|(body, _)| body)
    }

    pub(super) async fn provider_get_all(
        client: &Client,
        plan: &Value,
        name: &str,
    ) -> Result<Value, String> {
        let (mut body, mut headers) = Self::provider_page(client, plan, name).await?;
        let mut last = body.clone();
        for page in 2..=MAX_PAGES {
            let request = next_chunk(plan, page, &last).or_else(|| {
                let next = next_page(str_field(plan, "url"), page, &last, &headers)?;
                let mut request = plan.clone();
                request["url"] = json!(next);
                Some(request)
            });
            let Some(request) = request else {
                break;
            };
            (last, headers) = Self::provider_page(client, &request, name).await?;
            append_page(&mut body, &last);
        }
        Ok(body)
    }

    async fn provider_page(
        client: &Client,
        plan: &Value,
        name: &str,
    ) -> Result<(Value, PageHeaders), String> {
        let mut delay = 1;
        for attempt in 0..4 {
            let (status, body, headers) = send_paged(client, plan).await?;
            match status {
                200..=299 => return Ok((body, headers)),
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
        let Some(plan) = core_value("providerCalendarPlan", credentials.clone()) else {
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
            let mut expected = 0;
            let mut complete = true;
            if let Ok(client) = http_client() {
                let mut pending = plan.as_array().cloned().unwrap_or_default();
                let mut followed = false;
                while !pending.is_empty() {
                    for request in std::mem::take(&mut pending) {
                        match Self::provider_get_all(&client, &request, provider).await {
                            Ok(body) => {
                                fetched.insert(str_field(&request, "key").to_owned(), body);
                                expected += 1;
                            }
                            Err(error) => {
                                complete = false;
                                crate::report!(
                                    "[fluxa-native] {provider} calendar failed: {error}"
                                );
                            }
                        }
                    }
                    if complete && !followed {
                        let mut args = credentials.clone();
                        args["responses"] = Value::Object(fetched.clone());
                        pending = core_value("providerCalendarFollowUp", args)
                            .and_then(|requests| requests.as_array().cloned())
                            .unwrap_or_default();
                        followed = true;
                    }
                }
            }
            responses = if complete && expected > 0 {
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
        if matches!(provider, "trakt" | "mdblist") {
            self.use_imdb_ids(&mut command).await?;
        }
        if provider == "trakt" {
            self.remap_trakt_episodes(&args, &mut command).await;
        }
        if provider == "mdblist"
            && str_field(&command, "type") == "markWatched"
            && let Some(video_ids) = self
                .remap_mdblist_video_ids(&args, &command["videoIds"], &command["addonEpisodes"])
                .await
        {
            command["videoIds"] = video_ids;
        }
        if rewatch {
            self.ensure_simkl_rewatch(profile, &args).await?;
            command["rewatchId"] = self
                .pinned_rewatch_id(str_field(profile, "id"), str_field(&command, "seriesId"))
                .map_or(Value::Null, |id| json!(id));
        }
        let client = http_client()?;
        if provider == "anilist"
            && matches!(
                str_field(&command, "type"),
                "toggleWatchlist" | "markWatched"
            )
        {
            return self.anilist_write_change(&client, args, &command).await;
        }
        args["command"] = command.clone();
        let requests = if provider == "simkl"
            && str_field(&command, "type") == "toggleWatchlist"
            && command["remove"] == true
        {
            Some(Self::simkl_watchlist_removal(&client, args, &command["item"]).await?)
        } else {
            core_value("providerWriteRequests", args)
        };
        let Some(requests) = requests else {
            return Ok(());
        };
        for request in requests.as_array().into_iter().flatten() {
            let (status, body) = send(&client, request).await?;
            if !(200..300).contains(&status) {
                return Err(format!("{provider} rejected the change ({status}): {body}"));
            }
            if unknown_titles(&body) {
                return Err(format!("{provider} could not find this title"));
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
