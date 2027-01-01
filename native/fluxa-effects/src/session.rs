use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
    mpsc::{self, Receiver, Sender},
};

use fluxa_app::{FluxaRuntime, SliceGenerations, Snapshot};
use serde_json::{Value, json};

use crate::{EffectCompletion, EffectExecutor, Storage, executor::core_value};

struct AppSession {
    runtime: FluxaRuntime,
    storage: Storage,
    persisted_addons: Value,
    persisted_plugins: Value,
    persisted_downloads: Vec<(String, String)>,
    executor: EffectExecutor,
    sender: Sender<EffectCompletion>,
    outstanding: usize,
    plugin_queue: Vec<String>,
    plugin_synced: Option<Vec<String>>,
    plugin_push_due: bool,
    addon_baseline: Vec<(String, String, bool)>,
    addon_push_due: bool,
    commands: Option<Sender<Command>>,
    settings_synced: bool,
    settings_push_scheduled: bool,
    settings_blob: Value,
    credential_rows: Vec<Value>,
}

impl AppSession {
    fn open(storage: Storage, sender: Sender<EffectCompletion>) -> Result<Self, String> {
        let state = persisted_runtime_state(&storage, json!({}));
        let persisted_addons = state["addons"]["installed"].clone();
        let persisted_plugins = state["plugins"].clone();
        let active_id = state["profile"]["activeProfileId"]
            .as_str()
            .unwrap_or("guest")
            .to_owned();
        let mut runtime = FluxaRuntime::new(state)?;
        let stored_downloads = storage
            .read_json(&Storage::downloads_key(&active_id))
            .ok()
            .flatten()
            .filter(Value::is_array);
        if let Some(items) = stored_downloads {
            let _ = runtime.dispatch(json!({"type": "offlineDownloadsRestored", "items": items}));
        }
        let executor = EffectExecutor::bound_to(storage.clone(), &active_id);
        executor.warm_torrent_engine();
        Ok(Self {
            runtime,
            storage,
            persisted_addons,
            persisted_plugins,
            persisted_downloads: Vec::new(),
            executor,
            sender,
            outstanding: 0,
            plugin_queue: Vec::new(),
            plugin_synced: None,
            plugin_push_due: false,
            addon_baseline: Vec::new(),
            addon_push_due: false,
            commands: None,
            settings_synced: false,
            settings_push_scheduled: false,
            settings_blob: Value::Null,
            credential_rows: Vec::new(),
        })
    }

    fn dispatch(&mut self, action: Value) -> Result<(), String> {
        let update = self.runtime.dispatch(action)?;
        self.persist_addons();
        self.persist_plugins();
        self.persist_downloads();
        self.schedule(update.effects);
        Ok(())
    }

    fn complete(&mut self, completion: EffectCompletion) {
        self.outstanding = self.outstanding.saturating_sub(1);
        if completion.status != "ok" {
            crate::log!(
                "[fluxa-session] effect {} failed: {}",
                completion.effect_type,
                completion.error
            );
        }
        let result = if completion.effect_type == "fetchDiscoverPage" {
            self.runtime.complete_discover_page_result(
                &completion.effect_id,
                completion.status,
                completion.value,
                completion.error,
            )
        } else {
            self.runtime.complete_effect_result(
                &completion.effect_id,
                completion.status,
                completion.value,
                completion.error,
            )
        };
        match result {
            Ok(update) => {
                self.persist_addons();
                self.persist_plugins();
                self.persist_downloads();
                self.schedule(update.effects);
            }
            Err(error) => crate::log!(
                "[fluxa-session] effect {} completion rejected: {error}",
                completion.effect_id
            ),
        }
    }

    fn local_plugin_repositories(&self) -> Vec<(String, String)> {
        self.runtime
            .snapshot()
            .pointer("/plugins/repositories")
            .and_then(Value::as_array)
            .map(|repos| {
                repos
                    .iter()
                    .filter_map(|repo| {
                        let url = repo.get("manifestUrl").and_then(Value::as_str)?;
                        let name = repo.get("name").and_then(Value::as_str).unwrap_or_default();
                        Some((url.to_owned(), name.to_owned()))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn reconcile_plugin_repositories(&mut self, urls: Vec<String>) {
        let wanted = urls
            .iter()
            .map(|url| plugin_url_key(url))
            .collect::<Vec<_>>();
        let local = self.local_plugin_repositories();
        for (url, _) in &local {
            if !wanted.contains(&plugin_url_key(url)) {
                let removal = json!({
                    "type": "pluginRepositoryRemoveRequested",
                    "manifestUrl": url,
                });
                if let Err(error) = self.dispatch(removal) {
                    crate::log!("[fluxa-session] plugin removal failed: {error}");
                }
            }
        }
        let known = local
            .iter()
            .map(|(url, _)| plugin_url_key(url))
            .collect::<Vec<_>>();
        self.plugin_queue = urls
            .into_iter()
            .filter(|url| !known.contains(&plugin_url_key(url)))
            .collect();
        self.plugin_synced = Some(wanted);
        self.add_next_plugin_repository();
    }

    fn push_plugins_if_due(&mut self) {
        if !self.plugin_push_due || !self.plugin_queue.is_empty() {
            return;
        }
        let adding = self
            .runtime
            .snapshot()
            .pointer("/plugins/addingRepositoryUrl")
            .is_some_and(|value| !value.is_null());
        if adding {
            return;
        }
        self.plugin_push_due = false;
        let local = self.local_plugin_repositories();
        let mut current = local
            .iter()
            .map(|(url, _)| plugin_url_key(url))
            .collect::<Vec<_>>();
        let Some(synced) = self.plugin_synced.as_ref() else {
            return;
        };
        let mut previous = synced.clone();
        current.sort();
        previous.sort();
        if current == previous {
            return;
        }
        self.plugin_synced = Some(local.iter().map(|(url, _)| plugin_url_key(url)).collect());
        let executor = self.executor.clone();
        crate::executor::spawn(async move {
            if let Err(error) = executor.push_nuvio_plugins(local).await {
                crate::log!("[fluxa-session] Nuvio plugin push failed: {error}");
            }
        });
    }

    fn settings_values(&self) -> Value {
        self.runtime
            .snapshot()
            .pointer("/settings/values")
            .filter(|values| values.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}))
    }

    fn dispatch_setting_changes(&mut self, changes: &Value) {
        for change in changes.as_array().into_iter().flatten() {
            let action = json!({
                "type": "settingsChanged",
                "key": change.get("key"),
                "value": change.get("value"),
            });
            if let Err(error) = self.dispatch(action) {
                crate::log!("[fluxa-session] applying a synced setting failed: {error}");
            }
        }
    }

    fn apply_nuvio_settings(&mut self, pull: crate::executor::NuvioSettingsPull) {
        let values = self.settings_values();
        if let Some(prefs) = &pull.prefs
            && let Some(changes) = core_value(
                "nuvioSettingsChanges",
                json!({"prefs": prefs, "values": values}),
            )
        {
            self.dispatch_setting_changes(&changes);
        }
        let values = self.settings_values();
        if let Some(plan) = core_value(
            "nuvioCredentialPlan",
            json!({"values": values, "remote": pull.credentials}),
        ) {
            self.dispatch_setting_changes(&plan["changes"]);
            self.credential_rows = plan["rows"].as_array().cloned().unwrap_or_default();
            if plan["push"].as_bool() == Some(true) {
                self.spawn_credential_push(self.credential_rows.clone());
            }
        }
        let values = self.settings_values();
        let blob = core_value("nuvioSettingsBlob", json!({"values": values}));
        if let Some(blob) = blob {
            if pull.prefs.is_none() {
                self.spawn_settings_push(blob.clone());
            }
            self.settings_blob = blob;
        }
        self.settings_synced = true;
    }

    fn spawn_settings_push(&self, blob: Value) {
        let executor = self.executor.clone();
        crate::executor::spawn(async move {
            if let Err(error) = executor.push_nuvio_settings(blob).await {
                crate::log!("[fluxa-session] Nuvio settings push failed: {error}");
            }
        });
    }

    fn spawn_credential_push(&self, rows: Vec<Value>) {
        let executor = self.executor.clone();
        crate::executor::spawn(async move {
            if let Err(error) = executor.push_nuvio_credentials(rows).await {
                crate::log!("[fluxa-session] Nuvio credential push failed: {error}");
            }
        });
    }

    fn schedule_settings_push(&mut self) {
        if !self.settings_synced || self.settings_push_scheduled {
            return;
        }
        let Some(commands) = self.commands.clone() else {
            return;
        };
        self.settings_push_scheduled = true;
        crate::executor::spawn(async move {
            crate::executor::sleep(std::time::Duration::from_millis(800)).await;
            let _ = commands.send(Command::PushSettings);
        });
    }

    fn push_settings_now(&mut self) {
        self.settings_push_scheduled = false;
        let values = self.settings_values();
        if let Some(blob) = core_value("nuvioSettingsBlob", json!({"values": values}))
            && blob != self.settings_blob
        {
            self.settings_blob = blob.clone();
            self.spawn_settings_push(blob);
        }
        if let Some(plan) = core_value(
            "nuvioCredentialPlan",
            json!({"values": values, "remote": self.credential_rows, "localWins": true}),
        ) && plan["push"].as_bool() == Some(true)
        {
            self.credential_rows = plan["rows"].as_array().cloned().unwrap_or_default();
            self.spawn_credential_push(self.credential_rows.clone());
        }
    }

    fn local_addons(&self) -> Vec<Value> {
        self.runtime
            .snapshot()
            .pointer("/addons/installed")
            .and_then(Value::as_array)
            .map(|addons| {
                addons
                    .iter()
                    .filter(|addon| !fluxa_core::kits::is_virtual(addon))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn push_addons_if_due(&mut self) {
        if !self.addon_push_due {
            return;
        }
        let installing = self
            .runtime
            .snapshot()
            .pointer("/addons/installing")
            .is_some_and(|value| !value.is_null());
        if installing {
            return;
        }
        self.addon_push_due = false;
        let installed = self.local_addons();
        let current = addon_rows(&installed);
        if current == self.addon_baseline {
            return;
        }
        self.addon_baseline = current;
        let executor = self.executor.clone();
        crate::executor::spawn(async move {
            if let Err(error) = executor.push_nuvio_addons(installed).await {
                crate::log!("[fluxa-session] Nuvio add-on push failed: {error}");
            }
        });
    }

    fn add_next_plugin_repository(&mut self) {
        if self.plugin_queue.is_empty() {
            return;
        }
        let adding = self
            .runtime
            .snapshot()
            .pointer("/plugins/addingRepositoryUrl")
            .is_some_and(|value| !value.is_null());
        if adding {
            return;
        }
        let url = self.plugin_queue.remove(0);
        if let Err(error) = self.dispatch(json!({
            "type": "pluginRepositoryAddRequested",
            "manifestUrl": url,
        })) {
            crate::log!("[fluxa-session] plugin sync failed: {error}");
        }
    }

    fn persist_addons(&mut self) {
        let snapshot = self.runtime.snapshot();
        let Some(installed) = snapshot
            .pointer("/addons/installed")
            .filter(|value| value.is_array())
        else {
            return;
        };
        if *installed == self.persisted_addons {
            return;
        }
        let active_id = snapshot
            .pointer("/profile/activeProfileId")
            .and_then(Value::as_str)
            .unwrap_or("guest")
            .to_owned();
        let profiles = self
            .storage
            .read_json("profiles")
            .ok()
            .flatten()
            .unwrap_or_else(|| json!([]));
        let owner = core_value(
            "effectiveAddonsOwnerId",
            json!({"profiles": profiles, "activeProfileId": active_id}),
        )
        .and_then(|value| value.as_str().map(ToOwned::to_owned))
        .unwrap_or(active_id);
        let mut installed = installed.clone();
        if let Some(list) = installed.as_array_mut() {
            list.retain(|addon| !fluxa_core::kits::is_virtual(addon));
        }
        if self.addon_push_due
            && let Some(list) = installed.as_array()
            && let Err(error) = self.executor.cache_nuvio_addons(list)
        {
            crate::log!("[fluxa-session] caching account add-ons failed: {error}");
        }
        match self
            .storage
            .write_json(&Storage::addons_key(&owner), &installed)
        {
            Ok(()) => self.persisted_addons = snapshot["addons"]["installed"].clone(),
            Err(error) => crate::log!("[fluxa-session] saving add-ons failed: {error}"),
        }
    }

    fn persist_plugins(&mut self) {
        let snapshot = self.runtime.snapshot();
        let Some(plugins) = snapshot.get("plugins").filter(|value| value.is_object()) else {
            return;
        };
        if *plugins == self.persisted_plugins {
            return;
        }
        let active_id = snapshot
            .pointer("/profile/activeProfileId")
            .and_then(Value::as_str)
            .unwrap_or("guest");
        let stored = json!({
            "repositories": plugins.get("repositories"),
            "scrapers": plugins.get("scrapers"),
        });
        match self
            .storage
            .write_json(&Storage::plugins_key(active_id), &stored)
        {
            Ok(()) => self.persisted_plugins = plugins.clone(),
            Err(error) => crate::log!("[fluxa-session] saving plugins failed: {error}"),
        }
    }

    fn persist_downloads(&mut self) {
        let snapshot = self.runtime.snapshot();
        let Some(items) = snapshot.pointer("/offline/items").and_then(Value::as_array) else {
            return;
        };
        let signature = items
            .iter()
            .map(|item| {
                (
                    item["id"].as_str().unwrap_or_default().to_owned(),
                    item["status"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect::<Vec<_>>();
        if signature == self.persisted_downloads {
            return;
        }
        let active_id = snapshot
            .pointer("/profile/activeProfileId")
            .and_then(Value::as_str)
            .unwrap_or("guest");
        match self.storage.write_json(
            &Storage::downloads_key(active_id),
            &Value::Array(items.clone()),
        ) {
            Ok(()) => self.persisted_downloads = signature,
            Err(error) => crate::log!("[fluxa-session] saving downloads failed: {error}"),
        }
    }

    fn snapshot(&self) -> Snapshot {
        self.runtime.snapshot_shared()
    }

    fn revision(&self) -> u64 {
        self.runtime.revision()
    }

    fn generations(&self) -> Arc<SliceGenerations> {
        self.runtime.generations()
    }

    fn has_outstanding_effects(&self) -> bool {
        self.outstanding > 0
    }

    fn schedule(&mut self, effects: Vec<Value>) {
        for effect in effects {
            self.outstanding += 1;
            self.executor.spawn(effect, self.sender.clone());
        }
    }
}

const NUVIO_PULL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15 * 60);

fn spawn_nuvio_pull(executor: crate::executor::EffectExecutor, sync: Sender<Command>) {
    let plugins = sync.clone();
    let nuvio = executor.clone();
    crate::executor::spawn(async move {
        match nuvio.nuvio_plugin_urls().await {
            Ok(Some(urls)) => {
                let _ = plugins.send(Command::NuvioPlugins(urls));
            }
            Ok(None) => {}
            Err(error) => crate::log!("[fluxa-session] Nuvio plugin sync failed: {error}"),
        }
    });
    crate::executor::spawn(async move {
        match executor.pull_nuvio_settings().await {
            Ok(Some(pull)) => {
                let _ = sync.send(Command::NuvioSettings(pull));
            }
            Ok(None) => {}
            Err(error) => crate::log!("[fluxa-session] Nuvio settings sync failed: {error}"),
        }
    });
}

enum Command {
    Dispatch(Value),
    Completed(EffectCompletion),
    NuvioPlugins(Vec<String>),
    NuvioSettings(crate::executor::NuvioSettingsPull),
    PushSettings,
    PullNuvio,
    Stop,
}

struct Published {
    revision: u64,
    snapshot: Snapshot,
    generations: Arc<SliceGenerations>,
    outstanding: bool,
}

#[cfg(target_arch = "wasm32")]
struct Local {
    session: Mutex<AppSession>,
    inbox: Mutex<Receiver<Command>>,
    completions: Mutex<Receiver<EffectCompletion>>,
}

#[derive(Default)]
pub struct SnapshotView {
    pub revision: u64,
    pub snapshot: Snapshot,
    pub generations: Arc<SliceGenerations>,
}

pub struct SessionHandle {
    commands: Sender<Command>,
    #[cfg(target_arch = "wasm32")]
    local: Local,
    published: Arc<Mutex<Published>>,
    queued: Arc<AtomicUsize>,
    storage: Storage,
    executor: EffectExecutor,
}

impl SessionHandle {
    pub fn open(storage: Storage) -> Result<Self, String> {
        let (completions_tx, completions) = mpsc::channel();
        let mut session = AppSession::open(storage.clone(), completions_tx)?;
        let executor = session.executor.clone();
        let published = Arc::new(Mutex::new(Published {
            revision: session.revision(),
            snapshot: session.snapshot(),
            generations: session.generations(),
            outstanding: false,
        }));
        let queued = Arc::new(AtomicUsize::new(0));
        let (commands, inbox) = mpsc::channel();
        session.commands = Some(commands.clone());
        #[cfg(target_arch = "wasm32")]
        let local = Local {
            session: Mutex::new(session),
            inbox: Mutex::new(inbox),
            completions: Mutex::new(completions),
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let forward = commands.clone();
            std::thread::Builder::new()
                .name("fluxa-session-effects".to_owned())
                .spawn(move || {
                    for completion in completions {
                        if forward.send(Command::Completed(completion)).is_err() {
                            break;
                        }
                    }
                })
                .map_err(|error| error.to_string())?;
            let shared = published.clone();
            let pending = queued.clone();
            std::thread::Builder::new()
                .name("fluxa-session".to_owned())
                .spawn(move || run(session, inbox, shared, pending))
                .map_err(|error| error.to_string())?;
        }
        {
            let sink = commands.clone();
            let pending = queued.clone();
            let forward: crate::ActionSink = Arc::new(move |action| {
                pending.fetch_add(1, Ordering::AcqRel);
                if sink.send(Command::Dispatch(action)).is_err() {
                    pending.fetch_sub(1, Ordering::AcqRel);
                }
            });
            executor.set_watch_sink(forward.clone());
            #[cfg(not(target_arch = "wasm32"))]
            executor.set_download_sink(forward);
        }
        spawn_nuvio_pull(executor.clone(), commands.clone());
        executor.watch_release_notices();
        let timer = commands.clone();
        crate::executor::spawn(async move {
            loop {
                crate::executor::sleep(NUVIO_PULL_INTERVAL).await;
                if timer.send(Command::PullNuvio).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            commands,
            #[cfg(target_arch = "wasm32")]
            local,
            published,
            queued,
            storage,
            executor,
        })
    }

    pub fn dispatch(&self, action: Value) -> Result<(), String> {
        self.queued.fetch_add(1, Ordering::AcqRel);
        self.commands.send(Command::Dispatch(action)).map_err(|_| {
            self.queued.fetch_sub(1, Ordering::AcqRel);
            "session stopped".to_owned()
        })
    }

    #[cfg(target_arch = "wasm32")]
    fn pump(&self) {
        let (Ok(mut session), Ok(inbox), Ok(completions)) = (
            self.local.session.lock(),
            self.local.inbox.lock(),
            self.local.completions.lock(),
        ) else {
            return;
        };
        let mut dispatched = 0;
        loop {
            let command = match completions.try_recv() {
                Ok(completion) => Command::Completed(completion),
                Err(_) => match inbox.try_recv() {
                    Ok(command) => command,
                    Err(_) => break,
                },
            };
            if !step(&mut session, command, &mut dispatched) {
                break;
            }
        }
        publish(&session, &self.published);
        self.queued.fetch_sub(dispatched, Ordering::AcqRel);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn pump(&self) {}

    pub fn snapshot(&self) -> Snapshot {
        self.pump();
        self.published
            .lock()
            .map(|published| published.snapshot.clone())
            .unwrap_or_default()
    }

    pub fn snapshot_view(&self) -> SnapshotView {
        self.pump();
        self.published
            .lock()
            .map(|published| SnapshotView {
                revision: published.revision,
                snapshot: published.snapshot.clone(),
                generations: published.generations.clone(),
            })
            .unwrap_or_default()
    }

    pub fn revision(&self) -> u64 {
        self.pump();
        self.published
            .lock()
            .map_or(0, |published| published.revision)
    }

    pub fn active_profile(&self) -> Value {
        self.snapshot()
            .pointer("/profile/active")
            .cloned()
            .unwrap_or(Value::Null)
    }

    pub fn has_queued_dispatches(&self) -> bool {
        self.pump();
        self.queued.load(Ordering::Acquire) > 0
    }

    pub fn has_outstanding_effects(&self) -> bool {
        self.pump();
        self.published
            .lock()
            .is_ok_and(|published| published.outstanding)
    }

    pub fn poll_torrent_status(&self, link: String, file_id: Option<usize>) -> Receiver<Value> {
        self.executor.poll_torrent_status(link, file_id)
    }

    pub fn deactivate_torrent(&self, link: String) {
        self.executor.deactivate_torrent(link);
    }

    pub fn fetch_json(&self, url: String) -> Receiver<Option<Value>> {
        self.executor.fetch_json(url)
    }

    pub fn fetch_bytes(&self, url: String) -> Receiver<Option<Vec<u8>>> {
        self.executor.fetch_bytes(url)
    }

    pub fn resolve_trickplay_source(&self, payload: Value) -> Receiver<Option<Value>> {
        self.executor.resolve_trickplay_source(payload)
    }

    pub fn request_json(&self, plan: Value) -> Receiver<Option<Value>> {
        self.executor.request_json(plan)
    }

    pub fn fetch_addon_subtitles(
        &self,
        content_type: String,
        id: String,
        extra: String,
        listed: Vec<Value>,
    ) -> Receiver<Option<Value>> {
        self.executor
            .fetch_addon_subtitles(content_type, id, extra, listed)
    }

    pub fn fetch_epg_guide(
        &self,
        from_ms: i64,
        to_ms: i64,
        now_ms: i64,
    ) -> Receiver<Option<Value>> {
        self.executor.fetch_epg_guide(from_ms, to_ms, now_ms)
    }

    pub fn list_sources(&self, meta: Value) {
        self.executor.list_sources(meta);
    }

    pub fn stream_feed_since(
        &self,
        opened_ms: u128,
        version: u64,
    ) -> Option<crate::executor::FeedSnapshot> {
        self.executor.stream_feed_since(opened_ms, version)
    }

    pub fn request_ok(&self, plan: Value) -> Receiver<bool> {
        self.executor.request_ok(plan)
    }

    pub fn take_watch_commands(&self) -> Vec<Value> {
        self.executor.take_watch_commands()
    }

    pub fn executor(&self) -> EffectExecutor {
        self.executor.clone()
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        self.executor.cancel();
        let _ = self.executor.stop_torrent();
        let _ = self.commands.send(Command::Stop);
    }
}

fn step(session: &mut AppSession, command: Command, dispatched: &mut usize) -> bool {
    match command {
        Command::Dispatch(action) => {
            *dispatched += 1;
            let action_is_setting =
                action.get("type").and_then(Value::as_str) == Some("settingsChanged");
            if matches!(
                action.get("type").and_then(Value::as_str),
                Some("pluginRepositoryAddRequested" | "pluginRepositoryRemoveRequested")
            ) {
                session.plugin_push_due = true;
            }
            if matches!(
                action.get("type").and_then(Value::as_str),
                Some(
                    "addonInstallRequested"
                        | "addonRemoveRequested"
                        | "addonMoveRequested"
                        | "addonToggleRequested"
                        | "addonRenameRequested"
                        | "addonTrackingConsentRequested"
                )
            ) {
                session.addon_baseline = addon_rows(&session.local_addons());
                session.addon_push_due = true;
            }
            if let Err(error) = session.dispatch(action) {
                crate::log!("[fluxa-session] dispatch failed: {error}");
            }
            session.push_plugins_if_due();
            session.push_addons_if_due();
            if action_is_setting {
                session.schedule_settings_push();
            }
        }
        Command::Completed(completion) => {
            let started = web_time::Instant::now();
            let kind = completion.effect_type.clone();
            session.complete(completion);
            crate::flow(|| {
                format!(
                    "core completed {kind} in {}ms",
                    started.elapsed().as_millis()
                )
            });
            session.add_next_plugin_repository();
            session.push_plugins_if_due();
            session.push_addons_if_due();
        }
        Command::NuvioPlugins(urls) if !session.plugin_push_due => {
            session.reconcile_plugin_repositories(urls)
        }
        Command::NuvioSettings(pull) if !session.settings_push_scheduled => {
            session.apply_nuvio_settings(pull)
        }
        Command::NuvioPlugins(_) | Command::NuvioSettings(_) => {}
        Command::PullNuvio => {
            if let Some(commands) = session.commands.clone() {
                spawn_nuvio_pull(session.executor.clone(), commands);
            }
        }
        Command::PushSettings => session.push_settings_now(),
        Command::Stop => return false,
    }
    true
}

fn publish(session: &AppSession, published: &Mutex<Published>) {
    if let Ok(mut published) = published.lock() {
        let revision = session.revision();
        if revision != published.revision {
            crate::flow(|| format!("published revision {revision}"));
            published.revision = revision;
            published.snapshot = session.snapshot();
            published.generations = session.generations();
        }
        published.outstanding = session.has_outstanding_effects();
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run(
    mut session: AppSession,
    inbox: Receiver<Command>,
    published: Arc<Mutex<Published>>,
    queued: Arc<AtomicUsize>,
) {
    let mut backlog = std::collections::VecDeque::new();
    let mut last_publish = web_time::Instant::now();
    loop {
        if backlog.is_empty() {
            match inbox.recv() {
                Ok(command) => backlog.push_back(command),
                Err(_) => return,
            }
        }
        backlog.extend(inbox.try_iter());
        let Some(command) = backlog.remove(next_command(&backlog)) else {
            continue;
        };
        let user_action = is_urgent(&command);
        let mut dispatched = 0;
        if !step(&mut session, command, &mut dispatched) {
            return;
        }
        if user_action || backlog.is_empty() || last_publish.elapsed() >= PUBLISH_INTERVAL {
            publish(&session, &published);
            last_publish = web_time::Instant::now();
        }
        queued.fetch_sub(dispatched, Ordering::AcqRel);
    }
}

#[cfg(not(target_arch = "wasm32"))]
const PUBLISH_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

#[cfg(not(target_arch = "wasm32"))]
fn next_command(backlog: &std::collections::VecDeque<Command>) -> usize {
    backlog.iter().position(is_urgent).unwrap_or(0)
}

#[cfg(not(target_arch = "wasm32"))]
const URGENT_EFFECTS: [&str; 6] = [
    "fetchMetaDetail",
    "fetchDetailRatings",
    "fetchDetailSecondary",
    "readPlaybackProgress",
    "readDetailLocalState",
    "fetchDetailStreams",
];

#[cfg(not(target_arch = "wasm32"))]
fn is_urgent(command: &Command) -> bool {
    match command {
        Command::Dispatch(_) => true,
        Command::Completed(completion) => URGENT_EFFECTS.contains(&completion.effect_type.as_str()),
        _ => false,
    }
}

fn plugin_url_key(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    match trimmed.get(..7) {
        Some(prefix) if prefix.eq_ignore_ascii_case("http://") => {
            format!("https://{}", &trimmed[7..])
        }
        _ => trimmed.to_owned(),
    }
}

fn adopt_legacy_documents(storage: &Storage, active_id: &str) {
    for (legacy, target) in [
        ("library", Storage::library_key(active_id)),
        ("addons", Storage::addons_key(active_id)),
    ] {
        let Some(document) = storage
            .read_json(legacy)
            .ok()
            .flatten()
            .filter(|value| !value.is_null())
        else {
            continue;
        };
        if storage.read_json(&target).ok().flatten().is_none() {
            let _ = storage.write_json(&target, &document);
        }
        let _ = storage.write_json(legacy, &Value::Null);
    }
}

fn addon_rows(installed: &[Value]) -> Vec<(String, String, bool)> {
    installed
        .iter()
        .filter_map(crate::executor::account::addon_row)
        .collect()
}

pub fn persisted_runtime_state(storage: &Storage, default_prefs: Value) -> Value {
    let profiles = storage
        .read_json("profiles")
        .ok()
        .flatten()
        .unwrap_or_else(|| json!([]));
    let stored_active_id = storage
        .read_json("active_profile_id")
        .ok()
        .flatten()
        .and_then(|value| value.as_str().map(ToOwned::to_owned));
    let plan = core_value(
        "activeProfilePlan",
        json!({"profiles": profiles, "storedActiveId": stored_active_id}),
    )
    .unwrap_or(Value::Null);
    let active_id = plan
        .get("activeId")
        .and_then(Value::as_str)
        .unwrap_or("guest")
        .to_owned();
    adopt_legacy_documents(storage, &active_id);
    let active_profile = plan.get("activeProfile").cloned().unwrap_or(Value::Null);
    let stored = storage
        .read_json(&Storage::prefs_key(&active_id))
        .ok()
        .flatten();
    let mut prefs = stored.clone().unwrap_or(default_prefs);
    if let Some(connected) = core_value(
        "connectedSourcePrefs",
        json!({"prefs": prefs, "profile": active_profile}),
    ) {
        prefs = connected;
    }
    if stored.is_some_and(|stored| stored != prefs)
        && let Err(error) = storage.write_json(&Storage::prefs_key(&active_id), &prefs)
    {
        crate::log!("[fluxa-session] saving the connected sources failed: {error}");
    }
    let owner = core_value(
        "effectiveAddonsOwnerId",
        json!({"profiles": profiles, "activeProfileId": active_id}),
    )
    .and_then(|value| value.as_str().map(ToOwned::to_owned))
    .unwrap_or_else(|| active_id.clone());
    let addons = match crate::executor::account::account_source(&active_profile, "addons")
        .get("snapshotKey")
        .and_then(Value::as_str)
    {
        Some(key) => crate::executor::account::snapshot_addons(
            &storage.read_json(key).ok().flatten().unwrap_or(Value::Null),
        ),
        None => storage
            .read_json(&Storage::addons_key(&owner))
            .ok()
            .flatten()
            .or_else(|| {
                storage
                    .read_json(&Storage::addons_key(&active_id))
                    .ok()
                    .flatten()
            })
            .filter(Value::is_array)
            .unwrap_or_else(|| json!([])),
    };
    json!({
        "settings": {"values": prefs},
        "profile": {"active": active_profile, "activeProfileId": active_id},
        "addons": {"installed": addons},
        "plugins": storage
            .read_json(&Storage::plugins_key(&active_id))
            .ok()
            .flatten()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({"repositories": [], "scrapers": []})),
    })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod queue_tests {
    use super::*;

    fn completion(kind: &str) -> Command {
        Command::Completed(EffectCompletion {
            effect_id: kind.to_owned(),
            effect_type: kind.to_owned(),
            status: "ok",
            value: Value::Null,
            error: Value::Null,
        })
    }

    #[test]
    fn a_tap_jumps_ahead_of_queued_catalog_results() {
        let backlog = std::collections::VecDeque::from([
            completion("fetchCatalogPage"),
            completion("fetchCatalogPage"),
            Command::Dispatch(json!({"type": "detailLoadRequested"})),
            completion("fetchHomeFeed"),
        ]);
        assert_eq!(next_command(&backlog), 2);
    }

    #[test]
    fn detail_results_jump_ahead_of_catalog_results() {
        let backlog = std::collections::VecDeque::from([
            completion("fetchCatalogPage"),
            completion("fetchMetaDetail"),
            completion("fetchCatalogPage"),
        ]);
        assert_eq!(next_command(&backlog), 1);
    }

    #[test]
    fn results_keep_their_order_when_no_tap_is_waiting() {
        let backlog = std::collections::VecDeque::from([
            completion("fetchCatalogPage"),
            completion("fetchHomeFeed"),
        ]);
        assert_eq!(next_command(&backlog), 0);
    }

    #[test]
    fn taps_keep_their_order() {
        let backlog = std::collections::VecDeque::from([
            completion("fetchCatalogPage"),
            Command::Dispatch(json!({"type": "navigationRequested"})),
            Command::Dispatch(json!({"type": "detailLoadRequested"})),
        ]);
        assert_eq!(next_command(&backlog), 1);
    }
}
