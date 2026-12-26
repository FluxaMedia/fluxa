use super::*;

const REMOTE_CHECK_SECONDS: i64 = 30;
const LIBRARY_PAGE: usize = 500;
const WATCHED_PAGE: usize = 900;
const PENDING_WRITES_MAX: usize = 500;
const HOME_CATALOG_PLATFORMS: [&str; 3] = ["home_catalog_shared", "mobile", "tv"];

pub(super) struct NuvioSession {
    pub client: Client,
    pub base_url: &'static str,
    pub api_key: &'static str,
    pub token: String,
    pub profile_index: i64,
}

enum WriteError {
    Offline(String),
    Unauthorized(String),
    Rejected(String),
}

fn nuvio_write_lock() -> &'static futures::lock::Mutex<()> {
    static LOCK: std::sync::OnceLock<futures::lock::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| futures::lock::Mutex::new(()))
}

pub(super) fn nuvio_profile_index(profile: &Value) -> i64 {
    profile
        .get("nuvioProfileIndex")
        .and_then(Value::as_i64)
        .filter(|index| *index > 0)
        .unwrap_or(1)
}

fn nuvio_queue_key(profile: &Value, profile_index: i64) -> String {
    let user = profile
        .get("nuvioUserId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    format!("nuvio_pending_writes_{user}_{profile_index}")
}

async fn send_nuvio_write(
    session: &NuvioSession,
    action: &Value,
    at: i64,
) -> Result<(), WriteError> {
    let requests = core_value(
        "nuvioWriteRequests",
        json!({
            "profileIndex": session.profile_index,
            "action": action,
            "nowMs": at,
        }),
    )
    .unwrap_or_else(|| json!([]));
    for request in requests.as_array().into_iter().flatten() {
        let rpc = request
            .get("rpc")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let response = session
            .rpc(rpc)
            .json(request.get("body").unwrap_or(&Value::Null))
            .send()
            .await
            .map_err(|error| WriteError::Offline(error.to_string()))?;
        let status = response.status();
        if status.is_success() {
            continue;
        }
        let body = response.text().await.unwrap_or_default();
        let message = format!("Nuvio rejected the change ({status}): {body}");
        return Err(match status.as_u16() {
            401 => WriteError::Unauthorized(message),
            408 | 429 => WriteError::Offline(message),
            _ if status.is_server_error() => WriteError::Offline(message),
            _ => WriteError::Rejected(message),
        });
    }
    Ok(())
}

fn nuvio_refresh_lock() -> &'static futures::lock::Mutex<()> {
    static LOCK: std::sync::OnceLock<futures::lock::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| futures::lock::Mutex::new(()))
}

impl NuvioSession {
    pub fn rpc(&self, name: &str) -> reqwest::RequestBuilder {
        self.client
            .post(format!(
                "{}/rest/v1/rpc/{name}",
                self.base_url.trim_end_matches('/')
            ))
            .header("apikey", self.api_key)
            .bearer_auth(&self.token)
    }

    pub fn rest(&self, path: &str) -> reqwest::RequestBuilder {
        self.client
            .get(format!(
                "{}/rest/v1/{path}",
                self.base_url.trim_end_matches('/')
            ))
            .header("apikey", self.api_key)
            .bearer_auth(&self.token)
    }
}

impl EffectExecutor {
    pub(super) fn active_profile(&self) -> Result<(String, Value, Value), String> {
        let profiles = self
            .storage
            .read_json("profiles")?
            .unwrap_or_else(|| json!([]));
        let active_id = self
            .current_profile_id()?
            .unwrap_or_else(|| "guest".to_owned());
        let profile = find_profile(&profiles, &active_id);
        Ok((active_id, profile, profiles))
    }

    pub(super) async fn nuvio_session(
        &self,
        profile: &Value,
    ) -> Result<Option<NuvioSession>, String> {
        self.open_nuvio_session(profile, false).await
    }

    async fn open_nuvio_session(
        &self,
        profile: &Value,
        force_refresh: bool,
    ) -> Result<Option<NuvioSession>, String> {
        let (Some(base_url), Some(api_key)) = (
            option_env!("FLUXA_NUVIO_SUPABASE_URL"),
            option_env!("FLUXA_NUVIO_SUPABASE_KEY"),
        ) else {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                crate::log!(
                    "[fluxa-native] This build has no Nuvio Supabase credentials; Nuvio sync is disabled"
                )
            });
            return Ok(None);
        };
        let _refreshing = nuvio_refresh_lock().lock().await;
        let profile = &self.with_stored_nuvio_tokens(profile);
        let Some(mut token) = profile
            .get("nuvioAccessToken")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
        else {
            crate::log!("[fluxa-native] Nuvio session skipped: profile has no access token");
            return Ok(None);
        };
        let client = Client::builder()
            .bundled_roots()
            .user_agent("Fluxa/1.0")
            .native_timeout(Duration::from_secs(20))
            .build()
            .map_err(|error| error.to_string())?;
        let expires_at = profile
            .get("nuvioTokenExpiresAt")
            .and_then(Value::as_i64)
            .map(|value| {
                if value > 100_000_000_000 {
                    value / 1000
                } else {
                    value
                }
            })
            .unwrap_or_default();
        if (force_refresh || expires_at <= unix_seconds() + 60)
            && let Some(refresh_token) = profile
                .get("nuvioRefreshToken")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
        {
            crate::log!(
                "[fluxa-native] Nuvio session refresh started (expires in {}s)",
                expires_at - unix_seconds()
            );
            let refreshed = client
                .post(format!(
                    "{}/auth/v1/token?grant_type=refresh_token",
                    base_url.trim_end_matches('/')
                ))
                .header("apikey", api_key)
                .json(&json!({"refresh_token": refresh_token}))
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|error| format!("Nuvio session refresh failed: {error}"))
                .inspect_err(|error| crate::log!("[fluxa-native] {error}"))?
                .json::<Value>()
                .await
                .map_err(|error| format!("Nuvio session refresh response was invalid: {error}"))
                .inspect_err(|error| crate::log!("[fluxa-native] {error}"))?;
            if let Some(access_token) = refreshed.get("access_token").and_then(Value::as_str) {
                token = access_token.to_owned();
                self.store_nuvio_tokens(profile, &refreshed)?;
                crate::log!("[fluxa-native] Nuvio session refresh succeeded");
            } else {
                crate::log!("[fluxa-native] Nuvio session refresh returned no access token");
            }
        }
        let profile_index = nuvio_profile_index(profile);
        Ok(Some(NuvioSession {
            client,
            base_url,
            api_key,
            token,
            profile_index,
        }))
    }

    fn with_stored_nuvio_tokens(&self, profile: &Value) -> Value {
        let mut merged = profile.clone();
        let stored = self
            .storage
            .read_json("profiles")
            .ok()
            .flatten()
            .map(|profiles| {
                find_profile(
                    &profiles,
                    profile
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                )
            });
        let expiry = |value: &Value| {
            let at = value
                .get("nuvioTokenExpiresAt")
                .and_then(Value::as_i64)
                .unwrap_or_default();
            if at > 100_000_000_000 { at / 1000 } else { at }
        };
        if let Some(stored) = stored.filter(|stored| expiry(stored) > expiry(profile))
            && let Some(fields) = merged.as_object_mut()
        {
            crate::log!("[fluxa-native] Nuvio session took newer tokens from stored profile");
            for key in [
                "nuvioAccessToken",
                "nuvioRefreshToken",
                "nuvioTokenExpiresAt",
            ] {
                if let Some(value) = stored.get(key) {
                    fields.insert(key.into(), value.clone());
                }
            }
        }
        merged
    }

    fn store_nuvio_tokens(&self, profile: &Value, refreshed: &Value) -> Result<(), String> {
        let text = |value: &Value, key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(ToOwned::to_owned)
        };
        let id = text(profile, "id");
        let account = text(profile, "nuvioUserId").or_else(|| text(profile, "nuvioEmail"));
        let mut profiles = self
            .storage
            .read_json("profiles")?
            .unwrap_or_else(|| json!([]));
        let expires_in = refreshed
            .get("expires_in")
            .and_then(Value::as_i64)
            .unwrap_or(3600);
        let mut matched = 0;
        for stored in profiles.as_array_mut().into_iter().flatten() {
            let same_profile = id.is_some() && text(stored, "id") == id;
            let same_account = account.is_some()
                && (text(stored, "nuvioUserId") == account
                    || text(stored, "nuvioEmail") == account);
            let Some(fields) = stored
                .as_object_mut()
                .filter(|_| same_profile || same_account)
            else {
                continue;
            };
            matched += 1;
            fields.insert("nuvioAccessToken".into(), refreshed["access_token"].clone());
            if let Some(refresh) = refreshed.get("refresh_token") {
                fields.insert("nuvioRefreshToken".into(), refresh.clone());
            }
            fields.insert(
                "nuvioTokenExpiresAt".into(),
                json!(unix_seconds() + expires_in),
            );
        }
        crate::log!("[fluxa-native] Nuvio tokens stored on {matched} profile(s)");
        self.storage
            .write_json("profiles", &profiles)
            .inspect_err(|error| {
                crate::report!("[fluxa-native] saving Nuvio tokens failed: {error}")
            })
    }

    pub(super) fn kit_prefs(&self, profile_id: &str) -> Value {
        let mut prefs = self
            .profile_prefs(profile_id)
            .ok()
            .flatten()
            .unwrap_or(Value::Null);
        let token = self
            .storage
            .read_json("profiles")
            .ok()
            .flatten()
            .map(|profiles| find_profile(&profiles, profile_id))
            .and_then(|profile| {
                profile
                    .get(super::providers::token_field("anilist").as_str())
                    .and_then(Value::as_str)
                    .filter(|token| !token.is_empty())
                    .map(str::to_owned)
            });
        if let (Some(token), Some(map)) = (token, prefs.as_object_mut()) {
            map.insert("anilistToken".to_owned(), json!(token));
        }
        prefs
    }

    pub(super) async fn account_addons(&self) -> Result<Value, String> {
        let (active_id, profile, profiles) = self.active_profile()?;
        self.addons_for_profile(&profiles, &active_id, &profile)
            .await
    }

    pub(super) async fn addons_for_profile(
        &self,
        profiles: &Value,
        active_id: &str,
        profile: &Value,
    ) -> Result<Value, String> {
        self.profile_addons(profiles, active_id, profile, false)
            .await
    }

    pub(super) async fn profile_addons(
        &self,
        profiles: &Value,
        active_id: &str,
        profile: &Value,
        keep_disabled: bool,
    ) -> Result<Value, String> {
        let source = account_source(profile, "addons");
        let addons = match source.get("backend").and_then(Value::as_str) {
            Some("nuvio") => self.nuvio_addons(profile, &source).await?,
            _ => self.local_addons(profiles, active_id)?,
        };
        let mut addons = addons;
        if let Some(list) = addons.as_array_mut() {
            list.retain(|addon| !fluxa_core::kits::is_virtual(addon));
            list.extend(super::mediaserver::addons(&self.storage, active_id));
            list.extend(fluxa_core::kits::addons(
                &self.kit_prefs(active_id),
                active_id,
            ));
        }
        normalize_addons(addons, keep_disabled)
    }

    fn local_addons(&self, profiles: &Value, active_id: &str) -> Result<Value, String> {
        let owner = core_value(
            "effectiveAddonsOwnerId",
            json!({"profiles": profiles, "activeProfileId": active_id}),
        )
        .and_then(|value| value.as_str().map(ToOwned::to_owned))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| active_id.to_owned());
        Ok(self
            .storage
            .read_json(&Storage::addons_key(&owner))?
            .or_else(|| {
                self.storage
                    .read_json(&Storage::addons_key(active_id))
                    .ok()
                    .flatten()
            })
            .filter(Value::is_array)
            .unwrap_or_else(|| json!([])))
    }

    async fn nuvio_addons(&self, profile: &Value, source: &Value) -> Result<Value, String> {
        let Some(key) = source.get("snapshotKey").and_then(Value::as_str) else {
            return Ok(json!([]));
        };
        let snapshot = self.storage.read_json(key)?.unwrap_or(Value::Null);
        let checked_at = snapshot
            .get("checkedAt")
            .and_then(Value::as_i64)
            .unwrap_or_default();
        if unix_seconds() - checked_at < REMOTE_CHECK_SECONDS {
            return Ok(snapshot_addons(&snapshot));
        }
        if snapshot.is_object() {
            let mut checked = snapshot.clone();
            checked["checkedAt"] = json!(unix_seconds());
            self.storage.write_json(key, &checked)?;
            let executor = self.clone();
            let profile = profile.clone();
            let key = key.to_owned();
            let stale = snapshot.clone();
            let task = async move {
                match executor.refresh_nuvio_addons(&profile, &stale).await {
                    Ok(fresh) => {
                        let _ = executor.storage.write_json(&key, &fresh);
                    }
                    Err(error) => {
                        crate::report!("[fluxa-native] Nuvio add-on refresh failed: {error}")
                    }
                }
            };
            #[cfg(target_arch = "wasm32")]
            wasm_bindgen_futures::spawn_local(task);
            #[cfg(not(target_arch = "wasm32"))]
            super::runtime().spawn(task);
            return Ok(snapshot_addons(&snapshot));
        }
        match self.refresh_nuvio_addons(profile, &snapshot).await {
            Ok(fresh) => {
                self.storage.write_json(key, &fresh)?;
                Ok(snapshot_addons(&fresh))
            }
            Err(error) => {
                crate::report!("[fluxa-native] Nuvio add-on refresh failed: {error}");
                let mut stale = snapshot.clone();
                stale["checkedAt"] = json!(unix_seconds());
                self.storage.write_json(key, &stale)?;
                Ok(snapshot_addons(&snapshot))
            }
        }
    }

    pub fn cache_nuvio_addons(&self, installed: &[Value]) -> Result<(), String> {
        let (_, profile, _) = self.active_profile()?;
        let source = account_source(&profile, "addons");
        if source.get("backend").and_then(Value::as_str) != Some("nuvio")
            || follows_primary(&profile, "usesPrimaryAddons")
        {
            return Ok(());
        }
        if let Some(key) = source.get("snapshotKey").and_then(Value::as_str) {
            self.storage.write_json(
                key,
                &json!({"checkedAt": unix_seconds(), "addons": installed}),
            )?;
        }
        Ok(())
    }

    pub async fn push_nuvio_addons(&self, installed: Vec<Value>) -> Result<(), String> {
        let (_, profile, _) = self.active_profile()?;
        let source = account_source(&profile, "addons");
        if source.get("backend").and_then(Value::as_str) != Some("nuvio")
            || follows_primary(&profile, "usesPrimaryAddons")
        {
            return Ok(());
        }
        let key = source.get("snapshotKey").and_then(Value::as_str);
        self.cache_nuvio_addons(&installed)?;
        let rows = installed
            .iter()
            .enumerate()
            .filter_map(|(index, addon)| {
                let (url, name, enabled) = addon_row(addon)?;
                Some(json!({"url": url, "name": name, "enabled": enabled, "sort_order": index}))
            })
            .collect::<Vec<_>>();
        self.push_nuvio_replacement(
            &profile,
            "sync_push_addons",
            json!({"p_profile_id": nuvio_profile_index(&profile), "p_addons": rows}),
        )
        .await?;
        if let Some(key) = key
            && !self.nuvio_write_pending(&profile, "sync_push_addons")
        {
            let snapshot = self.storage.read_json(key)?.unwrap_or(Value::Null);
            let fresh = self.refresh_nuvio_addons(&profile, &snapshot).await?;
            self.storage.write_json(key, &fresh)?;
        }
        Ok(())
    }

    pub(super) async fn push_nuvio_replacement(
        &self,
        profile: &Value,
        rpc: &str,
        body: Value,
    ) -> Result<(), String> {
        if profile
            .get("nuvioAccessToken")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
        {
            return Ok(());
        }
        self.push_nuvio_write(profile, &json!({"kind": "replace", "rpc": rpc, "body": body}))
            .await
    }

    pub(super) async fn settle_nuvio_writes(&self, profile: &Value, rpc: &str) -> bool {
        if self.nuvio_write_pending(profile, rpc)
            && let Ok(Some(session)) = self.nuvio_session(profile).await
        {
            let _ = self.flush_nuvio_writes(&session, profile).await;
        }
        !self.nuvio_write_pending(profile, rpc)
    }

    fn nuvio_write_pending(&self, profile: &Value, rpc: &str) -> bool {
        let key = nuvio_queue_key(profile, nuvio_profile_index(profile));
        matches!(
            self.storage.read_json(&key),
            Ok(Some(Value::Array(queue))) if queue.iter().any(|entry| entry["action"]["rpc"] == rpc)
        )
    }

    async fn refresh_nuvio_addons(
        &self,
        profile: &Value,
        snapshot: &Value,
    ) -> Result<Value, String> {
        if !self.settle_nuvio_writes(profile, "sync_push_addons").await {
            let mut pending = snapshot.clone();
            pending["checkedAt"] = json!(unix_seconds());
            return Ok(pending);
        }
        let session = self
            .nuvio_session(profile)
            .await?
            .ok_or_else(|| "no Nuvio session".to_owned())?;
        let scope = self.nuvio_profile_scope(&session, "addons").await;
        let rows = session
            .rest(&format!(
                "addons?select=*&profile_id=eq.{scope}&order=sort_order"
            ))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| format!("add-on list request failed: {error}"))?
            .json::<Value>()
            .await
            .map_err(|error| format!("add-on list response invalid: {error}"))?;
        let plan = |manifests: &Value| {
            core_value(
                "nuvioAddonSnapshotPlan",
                json!({"rows": rows, "snapshot": snapshot, "manifests": manifests}),
            )
            .ok_or_else(|| "Something went wrong. Please try again.".to_owned())
        };
        let mut result = plan(&Value::Null)?;
        let fetch = result
            .get("fetch")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !fetch.is_empty() {
            let client = &session.client;
            let fetched = futures::future::join_all(fetch.iter().filter_map(Value::as_str).map(
                |url| async move {
                    let manifest = client
                        .get(url)
                        .send()
                        .await
                        .and_then(reqwest::Response::error_for_status)
                        .map_err(|error| error.to_string())?
                        .json::<Value>()
                        .await
                        .map_err(|error| error.to_string());
                    if let Err(error) = &manifest {
                        crate::log!(
                            "[fluxa-native] Nuvio add-on manifest failed for {}: {error}",
                            url_without_query(url)
                        );
                    }
                    manifest.map(|manifest| (url.to_owned(), manifest))
                },
            ))
            .await;
            let manifests = fetched
                .into_iter()
                .flatten()
                .collect::<serde_json::Map<_, _>>();
            result = plan(&Value::Object(manifests))?;
        }
        Ok(json!({
            "checkedAt": unix_seconds(),
            "rows": result["rows"],
            "addons": result["addons"],
        }))
    }

    pub(super) async fn nuvio_synced(
        &self,
        session: &NuvioSession,
        profile: &Value,
        resource: &str,
    ) -> Result<Value, String> {
        let source = account_source(profile, resource);
        let key = source
            .get("snapshotKey")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("no Nuvio snapshot for {resource}"))?;
        let state = self.storage.read_json(key)?.unwrap_or(Value::Null);
        let checked_at = state
            .get("checkedAt")
            .and_then(Value::as_i64)
            .unwrap_or_default();
        if unix_seconds() - checked_at < REMOTE_CHECK_SECONDS {
            return Ok(state);
        }
        let _ = self.flush_nuvio_writes(session, profile).await;
        let initialized = state.get("initialized") == Some(&Value::Bool(true));
        let mut pulled = self
            .pull_nuvio_delta(session, resource, &state, false)
            .await;
        if pulled.is_err() && initialized {
            crate::report!("[fluxa-native] Nuvio {resource} delta failed, pulling a full snapshot");
            pulled = self.pull_nuvio_delta(session, resource, &state, true).await;
        }
        match pulled {
            Ok(mut fresh) => {
                fresh["checkedAt"] = json!(unix_seconds());
                self.storage.write_json(key, &fresh)?;
                Ok(fresh)
            }
            Err(error) if initialized => {
                crate::report!("[fluxa-native] Nuvio {resource} refresh failed: {error}");
                let mut stale = state.clone();
                stale["checkedAt"] = json!(unix_seconds());
                self.storage.write_json(key, &stale)?;
                Ok(state)
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn expire_nuvio_snapshot(&self, profile: &Value, resource: &str) {
        if let Some(mut recent) = self.recent_library.try_lock() {
            *recent = None;
        }
        let source = account_source(profile, resource);
        let Some(key) = source.get("snapshotKey").and_then(Value::as_str) else {
            return;
        };
        if let Ok(Some(mut state)) = self.storage.read_json(key) {
            state["checkedAt"] = json!(0);
            let _ = self.storage.write_json(key, &state);
        }
    }

    pub(super) async fn push_nuvio_write(
        &self,
        profile: &Value,
        action: &Value,
    ) -> Result<(), String> {
        let _writing = nuvio_write_lock().lock().await;
        let at = jiff::Timestamp::now().as_millisecond();
        self.discard_replaced_writes(profile, action)?;
        let Ok(Some(session)) = self.nuvio_session(profile).await else {
            return self.queue_nuvio_write(profile, action, at);
        };
        if self.drain_nuvio_writes(&session, profile).await.is_err() {
            return self.queue_nuvio_write(profile, action, at);
        }
        match self.send_refreshing(&session, profile, action, at).await {
            Ok(()) => {}
            Err(WriteError::Offline(_) | WriteError::Unauthorized(_)) => {
                return self.queue_nuvio_write(profile, action, at);
            }
            Err(WriteError::Rejected(message)) => return Err(message),
        }
        self.expire_nuvio_snapshots(profile);
        Ok(())
    }

    pub(super) async fn flush_nuvio_writes(
        &self,
        session: &NuvioSession,
        profile: &Value,
    ) -> Result<(), String> {
        let _writing = nuvio_write_lock().lock().await;
        self.drain_nuvio_writes(session, profile).await
    }

    async fn send_refreshing(
        &self,
        session: &NuvioSession,
        profile: &Value,
        action: &Value,
        at: i64,
    ) -> Result<(), WriteError> {
        match send_nuvio_write(session, action, at).await {
            Err(WriteError::Unauthorized(message)) => {
                match self.open_nuvio_session(profile, true).await {
                    Ok(Some(fresh)) => send_nuvio_write(&fresh, action, at).await,
                    _ => Err(WriteError::Unauthorized(message)),
                }
            }
            result => result,
        }
    }

    async fn drain_nuvio_writes(
        &self,
        session: &NuvioSession,
        profile: &Value,
    ) -> Result<(), String> {
        let key = nuvio_queue_key(profile, session.profile_index);
        let Some(Value::Array(mut queue)) = self.storage.read_json(&key)? else {
            return Ok(());
        };
        if queue.is_empty() {
            return Ok(());
        }
        while let Some(entry) = queue.first() {
            let at = entry.get("at").and_then(Value::as_i64).unwrap_or_default();
            let action = entry.get("action").unwrap_or(&Value::Null);
            match self.send_refreshing(session, profile, action, at).await {
                Ok(()) => {}
                Err(WriteError::Offline(message) | WriteError::Unauthorized(message)) => {
                    self.storage.write_json(&key, &Value::Array(queue))?;
                    return Err(message);
                }
                Err(WriteError::Rejected(message)) => {
                    crate::report!(
                        "[fluxa-native] dropping a rejected queued Nuvio write: {message}"
                    );
                }
            }
            queue.remove(0);
        }
        self.storage.write_json(&key, &Value::Array(queue))?;
        self.expire_nuvio_snapshots(profile);
        Ok(())
    }

    fn discard_replaced_writes(&self, profile: &Value, action: &Value) -> Result<(), String> {
        if action["kind"] != "replace" {
            return Ok(());
        }
        let key = nuvio_queue_key(profile, nuvio_profile_index(profile));
        if let Some(Value::Array(mut queue)) = self.storage.read_json(&key)? {
            queue.retain(|entry| entry["action"]["rpc"] != action["rpc"]);
            self.storage.write_json(&key, &Value::Array(queue))?;
        }
        Ok(())
    }

    fn queue_nuvio_write(&self, profile: &Value, action: &Value, at: i64) -> Result<(), String> {
        let key = nuvio_queue_key(profile, nuvio_profile_index(profile));
        let mut queue = match self.storage.read_json(&key)? {
            Some(Value::Array(queue)) => queue,
            _ => Vec::new(),
        };
        queue.push(json!({"action": action, "at": at}));
        if queue.len() > PENDING_WRITES_MAX {
            queue.remove(0);
        }
        self.storage.write_json(&key, &Value::Array(queue))
    }

    fn expire_nuvio_snapshots(&self, profile: &Value) {
        for resource in ["library", "progress", "history"] {
            if let Some(key) = account_source(profile, resource)
                .get("snapshotKey")
                .and_then(Value::as_str)
                && let Ok(Some(mut state)) = self.storage.read_json(key)
            {
                state["checkedAt"] = json!(0);
                let _ = self.storage.write_json(key, &state);
            }
        }
    }

    async fn pull_nuvio_delta(
        &self,
        session: &NuvioSession,
        resource: &str,
        state: &Value,
        bootstrap: bool,
    ) -> Result<Value, String> {
        let rpc_name = match resource {
            "library" => "library",
            "progress" => "watch_progress",
            _ => "watched_items",
        };
        let call = |name: String, body: Value| async move {
            session
                .rpc(&name)
                .json(&body)
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|error| format!("Nuvio {name} failed: {error}"))?
                .json::<Value>()
                .await
                .map_err(|error| format!("Nuvio {name} response was invalid: {error}"))
        };
        let profile_id = session.profile_index;
        let plan = core_value("nuvioDeltaSyncRequestPlan", json!({"state": state}))
            .unwrap_or_else(|| json!({"mode": "bootstrap", "cursor": 0}));
        let mut request = json!({"resource": resource, "state": state});
        let mut cursor = plan.get("cursor").and_then(Value::as_i64).unwrap_or(0);
        let delta_page = match resource {
            "library" => LIBRARY_PAGE,
            _ => WATCHED_PAGE,
        };
        if bootstrap || plan.get("mode").and_then(Value::as_str) != Some("delta") {
            cursor = call(
                format!("sync_get_{rpc_name}_delta_cursor"),
                json!({"p_profile_id": profile_id}),
            )
            .await?
            .as_i64()
            .unwrap_or(0);
            let mut snapshot = Vec::new();
            match resource {
                "progress" => {
                    let rows = call(
                        "sync_pull_watch_progress".to_owned(),
                        json!({"p_profile_id": profile_id}),
                    )
                    .await?;
                    snapshot.extend(rows.as_array().cloned().unwrap_or_default());
                }
                _ => {
                    let size = if resource == "library" {
                        LIBRARY_PAGE
                    } else {
                        WATCHED_PAGE
                    };
                    for page in 0.. {
                        let body = if resource == "library" {
                            json!({"p_profile_id": profile_id, "p_limit": size, "p_offset": page * size})
                        } else {
                            json!({"p_profile_id": profile_id, "p_page": page + 1, "p_page_size": size})
                        };
                        let rows = call(format!("sync_pull_{rpc_name}"), body)
                            .await?
                            .as_array()
                            .cloned()
                            .unwrap_or_default();
                        let full = rows.len() == size;
                        snapshot.extend(rows);
                        if !full {
                            break;
                        }
                    }
                }
            }
            request["snapshot"] = Value::Array(snapshot);
            request["snapshotCursor"] = json!(cursor);
        }
        let mut events = Vec::new();
        loop {
            let page = call(
                format!("sync_pull_{rpc_name}_delta"),
                json!({"p_profile_id": profile_id, "p_since_event_id": cursor, "p_limit": delta_page}),
            )
            .await?
            .as_array()
            .cloned()
            .unwrap_or_default();
            let full = page.len() == delta_page;
            let next = page
                .iter()
                .filter_map(|event| event.get("event_id").and_then(Value::as_i64))
                .max()
                .unwrap_or(cursor);
            events.extend(page);
            if !full || next <= cursor {
                break;
            }
            cursor = next;
        }
        request["events"] = Value::Array(events);
        let method = if resource == "progress" {
            "nuvioApplyProgressSync"
        } else {
            "nuvioApplyDeltaSync"
        };
        core_value(method, request)
            .ok_or_else(|| format!("Something went wrong. Please try again."))
    }

    pub(super) async fn nuvio_rows(
        &self,
        session: &NuvioSession,
        profile: &Value,
        entity: &str,
        rpc: &str,
        body: Value,
    ) -> Result<Value, String> {
        let source = account_source(profile, entity);
        let key = source
            .get("snapshotKey")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("no Nuvio snapshot for {entity}"))?;
        let state = self.storage.read_json(key)?.unwrap_or(Value::Null);
        let checked_at = state
            .get("checkedAt")
            .and_then(Value::as_i64)
            .unwrap_or_default();
        if unix_seconds() - checked_at < REMOTE_CHECK_SECONDS {
            return Ok(state["rows"].clone());
        }
        let pulled = async {
            session
                .rpc(rpc)
                .json(&body)
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|error| format!("Nuvio {rpc} failed: {error}"))?
                .json::<Value>()
                .await
                .map_err(|error| format!("Nuvio {rpc} response was invalid: {error}"))
        }
        .await;
        match pulled {
            Ok(rows) => {
                self.storage
                    .write_json(key, &json!({"checkedAt": unix_seconds(), "rows": rows}))?;
                Ok(rows)
            }
            Err(error) if state.get("rows").is_some() => {
                crate::report!("[fluxa-native] Nuvio {entity} refresh failed: {error}");
                let mut stale = state.clone();
                stale["checkedAt"] = json!(unix_seconds());
                self.storage.write_json(key, &stale)?;
                Ok(state["rows"].clone())
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn cached_collections(&self, profile: &Value) -> Option<Value> {
        let source = account_source(profile, "collections");
        let key = source.get("snapshotKey").and_then(Value::as_str)?;
        let state = self.storage.read_json(key).ok().flatten()?;
        let collections = state
            .get("rows")?
            .as_array()?
            .first()?
            .get("collections_json")?
            .as_array()?
            .clone();
        let profile_index = profile
            .get("nuvioProfileIndex")
            .and_then(Value::as_i64)
            .filter(|index| *index > 0)
            .unwrap_or(1);
        let mapped = core_value(
            "nuvioMapCollections",
            json!({"collections": collections, "profileIndex": profile_index}),
        )?;
        let checked_at = state
            .get("checkedAt")
            .and_then(Value::as_i64)
            .unwrap_or_default();
        if unix_seconds() - checked_at >= REMOTE_CHECK_SECONDS {
            let executor = self.clone();
            let profile = profile.clone();
            let task = async move {
                if executor
                    .settle_nuvio_writes(&profile, "sync_push_collections")
                    .await
                    && let Ok(Some(session)) = executor.nuvio_session(&profile).await
                {
                    let _ = executor
                        .nuvio_rows(
                            &session,
                            &profile,
                            "collections",
                            "sync_pull_collections",
                            json!({"p_profile_id": session.profile_index}),
                        )
                        .await;
                }
            };
            #[cfg(target_arch = "wasm32")]
            wasm_bindgen_futures::spawn_local(task);
            #[cfg(not(target_arch = "wasm32"))]
            super::runtime().spawn(task);
        }
        Some(mapped)
    }

    fn cached_home_catalog_items(&self, profile: &Value) -> Option<(Value, bool)> {
        HOME_CATALOG_PLATFORMS.into_iter().find_map(|platform| {
            let source = account_source(profile, &format!("home_catalogs_{platform}"));
            let key = source.get("snapshotKey").and_then(Value::as_str)?;
            let state = self.storage.read_json(key).ok().flatten()?;
            let items = state
                .get("rows")?
                .as_array()?
                .first()?
                .get("settings_json")?
                .get("items")?
                .clone();
            if !items.as_array().is_some_and(|items| !items.is_empty()) {
                return None;
            }
            let checked_at = state
                .get("checkedAt")
                .and_then(Value::as_i64)
                .unwrap_or_default();
            Some((items, unix_seconds() - checked_at < REMOTE_CHECK_SECONDS))
        })
    }

    pub(super) async fn nuvio_home_layout(&self, profile: &Value) -> Option<Value> {
        if let Some((items, fresh)) = self.cached_home_catalog_items(profile) {
            if !fresh {
                let executor = self.clone();
                let profile = profile.clone();
                let task = async move {
                    if let Ok(Some(session)) = executor.nuvio_session(&profile).await {
                        executor.nuvio_home_catalog_items(&session, &profile).await;
                    }
                };
                #[cfg(target_arch = "wasm32")]
                wasm_bindgen_futures::spawn_local(task);
                #[cfg(not(target_arch = "wasm32"))]
                super::runtime().spawn(task);
            }
            return Some(items);
        }
        let session = self.nuvio_session(profile).await.ok().flatten()?;
        self.nuvio_home_catalog_items(&session, profile).await
    }

    pub(super) async fn nuvio_home_catalog_items(
        &self,
        session: &NuvioSession,
        profile: &Value,
    ) -> Option<Value> {
        for platform in HOME_CATALOG_PLATFORMS {
            let rows = self
                .nuvio_rows(
                    session,
                    profile,
                    &format!("home_catalogs_{platform}"),
                    "sync_pull_home_catalog_settings",
                    json!({"p_profile_id": session.profile_index, "p_platform": platform}),
                )
                .await
                .inspect_err(|error| crate::log!("[fluxa-native] {error}"))
                .ok()?;
            if let Some(items) = rows
                .as_array()
                .and_then(|rows| rows.first())
                .and_then(|row| row.get("settings_json")?.get("items"))
                .filter(|items| items.as_array().is_some_and(|items| !items.is_empty()))
            {
                return Some(items.clone());
            }
        }
        None
    }

    pub(super) async fn refresh_nuvio_profiles(&self, session: &NuvioSession, profile: &Value) {
        let checked_at = self
            .storage
            .read_json("nuvio_profiles_checked_at")
            .ok()
            .flatten()
            .and_then(|value| value.as_i64())
            .unwrap_or_default();
        if unix_seconds() - checked_at < 600 {
            return;
        }
        crate::log!("[fluxa-native] Nuvio profiles pull started");
        let profiles_request = session.rpc("sync_pull_profiles").json(&json!({})).send();
        let catalog_request = session.rpc("get_avatar_catalog").json(&json!({})).send();
        let (remote, catalog) = futures::join!(profiles_request, catalog_request);
        let remote = match remote.and_then(reqwest::Response::error_for_status) {
            Ok(response) => response.json::<Value>().await.unwrap_or(Value::Null),
            Err(error) => {
                crate::report!("[fluxa-native] Nuvio profiles request failed: {error}");
                return;
            }
        };
        let catalog = match catalog {
            Ok(response) if response.status().is_success() => {
                response.json::<Value>().await.unwrap_or(Value::Null)
            }
            _ => Value::Null,
        };
        if catalog.is_array() {
            let _ = self
                .storage
                .write_json("nuvio_profiles_checked_at", &json!(unix_seconds()));
        }
        let Ok(Some(profiles)) = self.storage.read_json("profiles") else {
            crate::log!("[fluxa-native] Nuvio profiles pull found no stored profiles");
            return;
        };
        let remote_count = remote.as_array().map_or(0, Vec::len);
        match core_value(
            "nuvioApplyRemoteProfiles",
            json!({
                "sessionProfile": profile,
                "profiles": profiles,
                "nuvioProfiles": remote,
                "avatarCatalog": catalog,
            }),
        )
        .filter(Value::is_array)
        {
            Some(next) => {
                crate::log!(
                    "[fluxa-native] Nuvio profiles pull applied ({remote_count} remote, {} local before)",
                    profiles.as_array().map_or(0, Vec::len)
                );
                if let Err(error) = self.storage.write_json("profiles", &next) {
                    crate::report!("[fluxa-native] saving Nuvio profiles failed: {error}");
                }
            }
            None if !remote.is_array()
                && profile
                    .get("name")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty) =>
            {
                crate::report!(
                    "[fluxa-native] Nuvio profiles pull returned a non-list response and left the profile unnamed"
                )
            }
            None => crate::log!(
                "[fluxa-native] Nuvio profiles pull made no changes ({remote_count} remote)"
            ),
        }
    }

    pub(super) async fn nuvio_profile_scope(&self, session: &NuvioSession, entity: &str) -> i64 {
        if session.profile_index == 1 {
            return 1;
        }
        let remote_profiles = match session
            .rpc("sync_pull_profiles")
            .json(&json!({}))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
        {
            Ok(response) => response.json::<Value>().await.unwrap_or(Value::Null),
            Err(error) => {
                crate::report!("[fluxa-native] Nuvio profile scopes request failed: {error}");
                return session.profile_index;
            }
        };
        core_value(
            "nuvioEffectiveProfileScopes",
            json!({"profileIndex": session.profile_index, "profiles": remote_profiles}),
        )
        .and_then(|scopes| scopes.get(entity).and_then(Value::as_i64))
        .unwrap_or(session.profile_index)
    }
}

pub fn addon_row(addon: &Value) -> Option<(String, String, bool)> {
    let url = addon
        .get("transportUrl")
        .or_else(|| addon.pointer("/manifest/transportUrl"))
        .and_then(Value::as_str)?;
    let name = [
        addon.get("displayName"),
        addon.pointer("/manifest/name"),
        addon.get("name"),
    ]
    .into_iter()
    .filter_map(|name| name.and_then(Value::as_str))
    .find(|name| !name.is_empty())
    .unwrap_or_default();
    let enabled = addon.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    Some((url.to_owned(), name.to_owned(), enabled))
}

pub fn follows_primary(profile: &Value, flag: &str) -> bool {
    profile
        .get("nuvioAccessToken")
        .and_then(Value::as_str)
        .is_some_and(|token| !token.is_empty())
        && profile
            .get("nuvioProfileIndex")
            .and_then(Value::as_i64)
            .is_some_and(|index| index > 1)
        && profile.get(flag).and_then(Value::as_bool) == Some(true)
}

pub fn account_source(profile: &Value, entity: &str) -> Value {
    core_value(
        "accountSource",
        json!({"profile": profile, "entity": entity}),
    )
    .unwrap_or_else(|| json!({"backend": "local"}))
}

pub fn snapshot_addons(snapshot: &Value) -> Value {
    snapshot
        .get("addons")
        .filter(|addons| addons.is_array())
        .cloned()
        .unwrap_or_else(|| json!([]))
}

pub(super) fn find_profile(profiles: &Value, id: &str) -> Value {
    profiles
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find(|item| item.get("id").and_then(Value::as_str) == Some(id))
        })
        .cloned()
        .unwrap_or_else(|| json!({}))
}
