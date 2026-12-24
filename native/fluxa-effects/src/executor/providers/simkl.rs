use super::*;

pub(super) fn simkl_wanted(items: &Value) -> Vec<(i64, &'static str)> {
    items
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item.get("simklId")?.as_i64()?;
            let kind = if item.get("isAnime").and_then(Value::as_bool) == Some(true) {
                "anime"
            } else if str_field(item, "type") == "movie" {
                "movie"
            } else {
                "series"
            };
            Some((id, kind))
        })
        .collect()
}

pub(super) async fn fetch_simkl_meta(
    mut args: Value,
    id: i64,
    kind: &'static str,
    now: i64,
) -> Option<(i64, Value)> {
    args["simklId"] = json!(id);
    args["kind"] = json!(kind);
    let requests = core_value("simklItemMetaPlan", args)?;
    let client = http_client().ok()?;
    let mut responses = Map::new();
    let requests: Vec<Value> = requests.as_array()?.clone();
    for request in requests {
        let key = str_field(&request, "key").to_owned();
        let (status, body) = send(&client, &request).await.ok()?;
        if (200..300).contains(&status) {
            responses.insert(key, body);
        }
    }
    let mut slim = core_value(
        "simklSlimItemMeta",
        json!({"detail": responses.get("detail")?, "episodes": responses.get("episodes")}),
    )?;
    slim["at"] = json!(now);
    Some((id, slim))
}

pub(super) const SIMKL_ACCOUNT_TTL: i64 = 86_400;

pub(super) const SIMKL_META_TTL: i64 = 24 * 60 * 60;

pub(super) const SIMKL_META_CONCURRENCY: usize = 6;

impl EffectExecutor {
    pub(in super::super) async fn enrich_simkl_items(&self, profile: Value, items: Value) -> Value {
        let Some(credentials) = self.provider_credentials("simkl", &profile) else {
            return items;
        };
        let wanted = simkl_wanted(&items);
        let now = unix_seconds();
        let stale = self.stale_simkl_metas(&wanted, now);
        let mut fetched: Vec<(i64, Value)> = Vec::new();
        for chunk in stale.chunks(SIMKL_META_CONCURRENCY) {
            let batch = futures::future::join_all(
                chunk
                    .iter()
                    .map(|(id, kind)| fetch_simkl_meta(credentials.clone(), *id, *kind, now)),
            )
            .await;
            fetched.extend(batch.into_iter().flatten());
        }
        self.simkl_enriched(wanted, fetched, items)
    }

    pub(super) fn stale_simkl_metas(
        &self,
        wanted: &[(i64, &'static str)],
        now: i64,
    ) -> Vec<(i64, &'static str)> {
        wanted
            .iter()
            .filter(|(id, _)| {
                self.storage
                    .read_json(&format!("simkl_meta_{id}"))
                    .ok()
                    .flatten()
                    .and_then(|meta| meta["at"].as_i64())
                    .is_none_or(|at| now - at > SIMKL_META_TTL)
            })
            .copied()
            .collect()
    }

    pub(super) fn simkl_enriched(
        &self,
        wanted: Vec<(i64, &'static str)>,
        fetched: Vec<(i64, Value)>,
        items: Value,
    ) -> Value {
        for (id, meta) in fetched {
            let _ = self.storage.write_json(&format!("simkl_meta_{id}"), &meta);
        }
        let metas: Map<String, Value> = wanted
            .iter()
            .filter_map(|(id, _)| {
                let meta = self.storage.read_json(&format!("simkl_meta_{id}")).ok()??;
                Some((id.to_string(), meta))
            })
            .collect();
        core_value("simklEnrichItems", json!({"items": items, "metas": metas})).unwrap_or(items)
    }

    pub(super) async fn simkl_get(client: &Client, plan: &Value) -> Result<Value, String> {
        Self::provider_get(client, plan, "Simkl").await
    }

    pub(super) async fn simkl_pull(
        &self,
        profile_id: &str,
        state_key: &str,
        credentials: &Value,
        state: Option<Value>,
    ) -> Result<Option<Value>, String> {
        let client = http_client()?;
        let plan_for = |activities: Option<&Value>| {
            let mut args = credentials.clone();
            args["state"] = state.clone().unwrap_or(Value::Null);
            args["nowSeconds"] = json!(unix_seconds());
            args["rewatch"] = json!(simkl_plan_allows_rewatch(&self.storage, profile_id));
            if let Some(activities) = activities {
                args["activities"] = activities.clone();
            }
            core_value("simklSyncPlan", args)
                .ok_or_else(|| "Something went wrong. Please try again.".to_owned())
        };
        let first = plan_for(None)?;
        let request = first["requests"][0].clone();
        let activities = Self::simkl_get(&client, &request).await?;
        let plan = plan_for(Some(&activities))?;
        let mode = str_field(&plan, "mode").to_owned();
        if mode == "cached" {
            return Ok(None);
        }
        let mut responses = Map::new();
        for request in plan["requests"].as_array().into_iter().flatten() {
            let body = Self::simkl_get(&client, request).await?;
            responses.insert(str_field(request, "key").to_owned(), body);
        }
        let applied = core_value(
            "simklSyncApply",
            json!({
                "mode": mode,
                "nowSeconds": unix_seconds(),
                "state": state.unwrap_or(Value::Null),
                "activities": activities,
                "responses": responses,
            }),
        )
        .ok_or_else(|| "Something went wrong. Please try again.".to_owned())?;
        let _ = self.storage.write_json(state_key, &applied["state"]);
        for session in applied["state"]["rewatches"]
            .as_object()
            .into_iter()
            .flat_map(|sessions| sessions.values())
        {
            let Some(imdb) = session.get("imdb").and_then(Value::as_str) else {
                continue;
            };
            match (
                str_field(session, "status"),
                session.get("rewatchId").and_then(Value::as_i64),
            ) {
                ("active", Some(id)) => self.pin_rewatch_id(profile_id, imdb, id),
                _ => self.unpin_rewatch_id(profile_id, imdb),
            }
        }
        Ok(applied.get("snapshot").cloned())
    }

    pub(in super::super) async fn simkl_calendar_items(
        &self,
        profile_id: &str,
        profile: &Value,
        year: i64,
        month: i64,
    ) -> Value {
        let Some(credentials) = self.provider_credentials("simkl", profile) else {
            return json!([]);
        };
        let now = jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::UTC);
        let Some(plan) = core_value(
            "simklCalendarPlan",
            json!({
                "clientId": str_field(&credentials, "clientId"),
                "year": year,
                "month": month,
                "nowYear": now.year(),
                "nowMonth": now.month(),
            }),
        ) else {
            return json!([]);
        };
        let cache_key = format!("simkl_calendar_{year}_{month}");
        let cached = self.storage.read_json(&cache_key).ok().flatten();
        let fresh = cached.as_ref().is_some_and(|cached| {
            unix_seconds() - cached["fetchedAt"].as_i64().unwrap_or(0) < 3 * 60 * 60
        });
        let mut responses = cached
            .as_ref()
            .map(|cached| cached["responses"].clone())
            .filter(|_| fresh)
            .unwrap_or(Value::Null);
        if responses.is_null() && plan.as_array().is_some_and(|plan| !plan.is_empty()) {
            let mut fetched = Map::new();
            if let Ok(client) = http_client() {
                for request in plan.as_array().into_iter().flatten() {
                    match Self::simkl_get(&client, request).await {
                        Ok(body) => {
                            fetched.insert(str_field(request, "key").to_owned(), body);
                        }
                        Err(error) => {
                            crate::report!("[fluxa-native] simkl calendar failed: {error}");
                            break;
                        }
                    }
                }
            }
            if fetched.len() == 3 {
                let _ = self.storage.write_json(
                    &cache_key,
                    &json!({"fetchedAt": unix_seconds(), "responses": fetched}),
                );
                responses = Value::Object(fetched);
            } else if let Some(cached) = cached {
                responses = cached["responses"].clone();
            }
        }
        let Some(mut args) = responses.as_object().cloned() else {
            return json!([]);
        };
        let library = self
            .cached_provider_library("simkl", profile_id)
            .unwrap_or(Value::Null);
        let allowed: Vec<Value> = ["watchlist", "continueWatching", "onHold"]
            .iter()
            .filter_map(|list| library.get(list).and_then(Value::as_array))
            .flatten()
            .filter_map(|item| item.get("id").cloned())
            .collect();
        args.insert("provider".into(), json!("simkl"));
        args.insert("allowedContentIds".into(), json!(allowed));
        core_value("providerCalendarItems", Value::Object(args)).unwrap_or_else(|| json!([]))
    }

    pub(super) async fn simkl_watchlist_removal(
        client: &Client,
        mut args: Value,
        item: &Value,
    ) -> Result<Value, String> {
        let failed = || "Something went wrong. Please try again.".to_owned();
        args["item"] = item.clone();
        let lookup = core_value("simklWatchlistRemoval", args.clone()).ok_or_else(failed)?;
        let (status, found) = send(client, &lookup[0]).await?;
        if !(200..300).contains(&status) {
            return Err(format!("simkl rejected the change ({status}): {found}"));
        }
        args["lookup"] = found;
        core_value("simklWatchlistRemoval", args).ok_or_else(failed)
    }

    pub(super) async fn read_simkl_library(
        &self,
        profile_id: &str,
        credentials: Value,
    ) -> Result<Value, String> {
        let state_key = format!("simkl_sync_{}", sanitize_key(profile_id));
        let cached = self.cached_provider_library("simkl", profile_id);
        let state = cached
            .as_ref()
            .and_then(|_| self.storage.read_json(&state_key).ok().flatten());
        match self
            .simkl_pull(profile_id, &state_key, &credentials, state)
            .await
        {
            Ok(Some(snapshot)) => {
                self.store_provider_library("simkl", profile_id, &snapshot);
                Ok(snapshot)
            }
            Ok(None) => cached.ok_or_else(|| "Simkl library could not be loaded".to_owned()),
            Err(error) => {
                crate::report!("[fluxa-native] simkl library sync failed: {error}");
                cached.ok_or(error)
            }
        }
    }
}
