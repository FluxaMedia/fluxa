mod import;
pub use import::import_legacy;
use import::*;
mod packs;
pub(crate) use packs::poll_catalog;
use packs::*;
mod pin;
pub(crate) use pin::poll_pin;
use pin::*;
mod fields;
pub(crate) use fields::{skin_op, sync_skin_fields};

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use fluxa_effects::{EffectExecutor, SessionHandle, Storage};
use fluxa_ui::{
    PinFailure, PinPrompt, PinPurpose, ProfileAvatarPack, ProfileEntry, ProfilePickerSettings,
    ProfilesMode, ProfilesModel, ProfilesRequest, localized,
};
use serde_json::{Value, json};

use crate::{RendererState, core_value, discover_command, host_log, profile_language};

pub type ImagePicker = Box<dyn Fn() -> Option<PathBuf> + Send>;

pub(crate) struct PinJob {
    prompt: PinPrompt,
    receiver: Receiver<Result<Value, String>>,
}

pub(crate) struct PinChangeJob {
    receiver: Receiver<Result<Value, String>>,
}

pub(crate) struct PackJob {
    adding: bool,
    receiver: Receiver<Vec<(String, Result<Vec<ProfileAvatarPack>, String>)>>,
}

pub(crate) fn read(storage: &Storage, key: &str) -> Option<Value> {
    storage.read_json(key).ok().flatten()
}

pub(crate) fn write(storage: &Storage, key: &str, value: &Value) {
    if let Err(error) = storage.write_json(key, value) {
        host_log(format!("Storage write {key} failed: {error}"));
    }
}

pub(crate) fn stored_profiles(storage: &Storage) -> Vec<Value> {
    read(storage, "profiles")
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
}

pub(crate) fn picker_settings(storage: &Storage) -> ProfilePickerSettings {
    read(storage, "profile_picker_settings")
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn entry(profile: &Value) -> ProfileEntry {
    let text = |key: &str| {
        profile
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
    };
    let flag = |key: &str| profile.get(key).and_then(Value::as_bool).unwrap_or(false);
    ProfileEntry {
        id: text("id").unwrap_or_default(),
        name: text("name").unwrap_or_default(),
        avatar_url: text("avatarUrl").filter(|url| !url.starts_with("data:")),
        locked: is_locked(profile),
        uses_primary_addons: flag("usesPrimaryAddons"),
        uses_primary_plugins: flag("usesPrimaryPlugins"),
    }
}

pub(crate) fn entries(storage: &Storage) -> Vec<ProfileEntry> {
    visible_profiles(storage).iter().map(entry).collect()
}

const HIDDEN_FLAG: &str = "hiddenByAccount";

pub(crate) fn is_locked(profile: &Value) -> bool {
    let pin_hash = profile
        .get("pinHash")
        .and_then(Value::as_str)
        .is_some_and(|hash| !hash.is_empty());
    pin_hash || flag(profile, "nuvioPinEnabled")
}

fn is_unnamed_session(profile: &Value) -> bool {
    let text = |key: &str| {
        profile
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty())
    };
    text("nuvioAccessToken") && !text("name")
}

pub(crate) fn visible_profiles(storage: &Storage) -> Vec<Value> {
    stored_profiles(storage)
        .into_iter()
        .filter(|profile| !flag(profile, HIDDEN_FLAG) && !is_unnamed_session(profile))
        .collect()
}

pub(crate) fn hide_local_profiles(storage: &Storage, hidden: bool) {
    let mut profiles = stored_profiles(storage);
    for profile in &mut profiles {
        let signed = profile
            .get("nuvioAccessToken")
            .and_then(Value::as_str)
            .is_some_and(|token| !token.is_empty());
        let Some(fields) = profile.as_object_mut() else {
            continue;
        };
        if hidden && !signed {
            fields.insert(HIDDEN_FLAG.to_owned(), json!(true));
        } else if !hidden {
            fields.remove(HIDDEN_FLAG);
        }
    }
    write(storage, "profiles", &Value::Array(profiles));
}

fn load_model(storage: &Storage, language: String) -> ProfilesModel {
    let profiles = visible_profiles(storage);
    let primary_id = core_value("primaryProfileId", Value::Array(profiles.clone()))
        .and_then(|value| value.as_str().map(ToOwned::to_owned));
    let picker = picker_settings(storage);
    let catalog = read(storage, "nuvio_avatar_packs")
        .map(catalog_packs)
        .unwrap_or_default();
    ProfilesModel {
        can_sign_in: !stored_profiles(storage)
            .iter()
            .any(crate::screens::welcome::signed_in),
        catalog,
        profiles: profiles.iter().map(entry).collect(),
        primary_id,
        background_input: picker.background_url.clone().unwrap_or_default(),
        picker,
        language,
        ..ProfilesModel::default()
    }
}

pub(crate) fn should_pick_on_start(storage: &Storage) -> bool {
    let active = read(storage, "active_profile_id")
        .and_then(|value| value.as_str().map(ToOwned::to_owned))
        .unwrap_or_default();
    let Some(profile) = visible_profiles(storage)
        .into_iter()
        .find(|profile| profile.get("id").and_then(Value::as_str) == Some(active.as_str()))
    else {
        return true;
    };
    let remembers = read(storage, &Storage::prefs_key(&active))
        .and_then(|prefs| prefs.get("rememberLastProfile").and_then(Value::as_bool))
        .unwrap_or(false);
    !remembers || is_locked(&profile)
}

pub(crate) fn open(state: &mut RendererState) {
    let Some(session) = state.session.as_ref() else {
        return;
    };
    let language = profile_language(&session.active_profile());
    let mut model = load_model(session.storage(), language);
    if let [only] = model.profiles.as_slice()
        && only.name.is_empty()
    {
        let unnamed = only.clone();
        model.open_form(Some(&unnamed));
        model.fill_default_avatar();
    }
    state.picker_background = model.picker.background_url.clone();
    state.profiles = Some(model);
    if state.catalog_job.is_none() {
        state.catalog_job = Some(session.executor().nuvio_avatar_catalog());
    }
}

pub(crate) fn activate_node(state: &mut RendererState, node: u64) -> bool {
    let Some(model) = state
        .profiles
        .as_mut()
        .filter(|_| node < fluxa_ui::NODE_SKIN_BASE)
    else {
        return false;
    };
    if let Some(request) = model.activate(node) {
        handle(state, request);
    }
    true
}

fn leave_for_welcome(state: &mut RendererState) {
    state.profiles = None;
    crate::screens::welcome::open(state);
}

fn at_first_run(model: &ProfilesModel) -> bool {
    model.can_sign_in
        && model.pin_prompt.is_none()
        && matches!(model.mode, ProfilesMode::Select | ProfilesMode::Form)
        && model.profiles.iter().all(|profile| profile.name.is_empty())
}

pub(crate) fn back(state: &mut RendererState) -> bool {
    if state.profiles.as_ref().is_some_and(at_first_run) {
        leave_for_welcome(state);
        return true;
    }
    let Some(model) = state.profiles.as_mut() else {
        return false;
    };
    let leaving_settings = model.mode == ProfilesMode::Settings;
    let went_back = model.back();
    if !went_back && model.mode == ProfilesMode::Select && model.dismissable {
        state.profiles = None;
        crate::reset_ui(state);
        return true;
    }
    if went_back && leaving_settings {
        handle(state, ProfilesRequest::SaveBackground);
    }
    went_back
}

pub(crate) fn handle(state: &mut RendererState, request: ProfilesRequest) {
    let Some(session) = state.session.as_ref() else {
        return;
    };
    let storage = session.storage().clone();
    let executor = session.executor();
    let Some(model) = state.profiles.as_mut() else {
        return;
    };
    match request {
        ProfilesRequest::Select(id) => {
            if model.profile(&id).is_some_and(|profile| profile.locked) {
                model.pin_prompt = Some(PinPrompt {
                    profile_id: id,
                    purpose: PinPurpose::Enter,
                    pin: String::new(),
                    error: None,
                });
            } else {
                activate(state, &storage, &id);
            }
        }
        ProfilesRequest::SubmitPin => {
            let Some(prompt) = model.pin_prompt.take() else {
                return;
            };
            let profile = stored_profiles(&storage).into_iter().find(|profile| {
                profile.get("id").and_then(Value::as_str) == Some(&prompt.profile_id)
            });
            if let Some(remote) = profile
                .as_ref()
                .filter(|profile| flag(profile, "nuvioPinEnabled"))
                .cloned()
            {
                let locked_until = remote
                    .get("nuvioPinLockedUntil")
                    .and_then(Value::as_i64)
                    .unwrap_or_default();
                let now = jiff::Timestamp::now().as_second();
                if locked_until > now {
                    model.pin_prompt = Some(PinPrompt {
                        pin: String::new(),
                        error: Some(PinFailure::Locked((locked_until - now) as u64)),
                        ..prompt
                    });
                    return;
                }
                model.busy = true;
                let receiver = executor.nuvio_verify_pin(remote, prompt.pin.clone());
                state.pin_job = Some(PinJob { prompt, receiver });
                return;
            }
            let matches = profile.is_some_and(|profile| {
                core_value(
                    "profilePinMatches",
                    json!({"profileJson": profile.to_string(), "pin": prompt.pin}),
                )
                .and_then(|value| value.as_bool())
                .unwrap_or(false)
            });
            if !matches {
                model.pin_prompt = Some(PinPrompt {
                    pin: String::new(),
                    error: Some(PinFailure::Incorrect),
                    ..prompt
                });
                return;
            }
            unlock(state, &storage, prompt);
        }
        ProfilesRequest::Save => {
            let change = save(model, &storage);
            if let Some(change) = change {
                let current = state
                    .edit_pin
                    .take()
                    .filter(|(id, _)| *id == change.profile_id)
                    .map(|(_, pin)| pin);
                let receiver = match change.pin {
                    pin if change.create => executor.nuvio_create_profile(change.profile, pin),
                    _ if !change.wants_pin => executor.nuvio_push_profile(change.profile),
                    Some(pin) => executor.nuvio_set_pin(change.profile, pin, current),
                    None => executor.nuvio_clear_pin(change.profile, current),
                };
                state.pin_change_job = Some(PinChangeJob { receiver });
            }
        }
        ProfilesRequest::Delete(id) => {
            let profiles = stored_profiles(&storage);
            let remote = profiles
                .iter()
                .find(|profile| profile.get("id").and_then(Value::as_str) == Some(id.as_str()))
                .filter(|profile| profile.get("nuvioAccessToken").is_some())
                .cloned();
            if let Some(next) = core_value(
                "profileMutationPlan",
                json!({"operation": "delete", "profiles": profiles, "id": id}),
            ) {
                write(&storage, "profiles", &next);
            }
            if let Some(profile) = remote {
                state.pin_change_job = Some(PinChangeJob {
                    receiver: executor.nuvio_delete_profile(profile),
                });
            }
            model.confirm_delete = None;
            reload(model, &storage);
        }
        ProfilesRequest::AddRepository => {
            let repository = model.repository_input.trim().to_owned();
            if repository.is_empty() {
                return;
            }
            model.busy = true;
            state.pack_job = Some(spawn_discovery(executor, vec![repository], true));
        }
        ProfilesRequest::RefreshRepository(repository) => {
            model.busy = true;
            state.pack_job = Some(spawn_discovery(executor, vec![repository], false));
        }
        ProfilesRequest::RefreshAllPacks => {
            let mut repositories = Vec::<String>::new();
            for pack in &model.picker.avatar_packs {
                if !repositories.contains(&pack.repository_url) {
                    repositories.push(pack.repository_url.clone());
                }
            }
            if repositories.is_empty() {
                return;
            }
            model.busy = true;
            state.pack_job = Some(spawn_discovery(executor, repositories, false));
        }
        ProfilesRequest::RemovePack(id) => {
            model.picker.avatar_packs.retain(|pack| pack.id != id);
            save_picker(model, &storage);
        }
        ProfilesRequest::SaveBackground => {
            let url = model.background_input.trim();
            model.picker.background_url = (!url.is_empty()).then(|| url.to_owned());
            save_picker(model, &storage);
            state.picker_background = model.picker.background_url.clone();
        }
        ProfilesRequest::PickAvatarImage => {
            if let Some(url) = pick_image(state, &storage) {
                if let Some(model) = state.profiles.as_mut() {
                    model.draft.avatar_url = Some(url);
                }
            }
        }
        ProfilesRequest::PickBackgroundImage => {
            if let Some(url) = pick_image(state, &storage) {
                if let Some(model) = state.profiles.as_mut() {
                    model.background_input = url.clone();
                    model.picker.background_url = Some(url);
                    save_picker(model, &storage);
                    state.picker_background = model.picker.background_url.clone();
                }
            }
        }
    }
}

fn reload(model: &mut ProfilesModel, storage: &Storage) {
    let fresh = load_model(storage, model.language.clone());
    model.profiles = fresh.profiles;
    model.primary_id = fresh.primary_id;
}

fn save_picker(model: &ProfilesModel, storage: &Storage) {
    if let Ok(value) = serde_json::to_value(&model.picker) {
        write(storage, "profile_picker_settings", &value);
    }
}

struct PinChange {
    profile_id: String,
    profile: Value,
    pin: Option<String>,
    wants_pin: bool,
    create: bool,
}

fn account_session(profiles: &[Value], active_id: Option<&str>) -> Option<Value> {
    let signed_in = |profile: &&Value| {
        profile
            .get("nuvioAccessToken")
            .and_then(Value::as_str)
            .is_some_and(|token| !token.is_empty())
    };
    profiles
        .iter()
        .filter(signed_in)
        .find(|profile| profile.get("id").and_then(Value::as_str) == active_id)
        .or_else(|| profiles.iter().find(signed_in))
        .cloned()
}

fn save(model: &mut ProfilesModel, storage: &Storage) -> Option<PinChange> {
    if !model.can_save() {
        return None;
    }
    let profiles = stored_profiles(storage);
    let draft = model.draft.clone();
    let account = account_session(
        &profiles,
        read(storage, "active_profile_id")
            .as_ref()
            .and_then(Value::as_str),
    );
    if draft.editing.is_none()
        && let Some(mut session) = account.clone()
        && session
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
        && let Some(fields) = session.as_object_mut()
    {
        fields.insert("name".into(), json!(draft.name.trim()));
        match &draft.avatar_url {
            Some(url) => fields.insert("avatarUrl".into(), json!(url)),
            None => fields.remove("avatarUrl"),
        };
        fields.insert("usesPrimaryAddons".into(), json!(draft.uses_primary_addons));
        fields.insert(
            "usesPrimaryPlugins".into(),
            json!(draft.uses_primary_plugins),
        );
        model.mode = ProfilesMode::Select;
        return Some(PinChange {
            profile_id: String::new(),
            profile: session,
            pin: Some(draft.pin).filter(|pin| !pin.is_empty()),
            wants_pin: false,
            create: true,
        });
    }
    let existing = draft.editing.as_ref().and_then(|id| {
        profiles
            .iter()
            .find(|profile| profile.get("id").and_then(Value::as_str) == Some(id))
            .cloned()
    });
    let mut profile = match existing {
        Some(profile) => profile,
        None => {
            let id = new_profile_id();
            core_value(
                "createProfilePlan",
                json!({"id": id, "name": draft.name, "color": "#3F7CFF"}),
            )
            .unwrap_or_else(|| json!({"id": id, "name": draft.name.trim()}))
        }
    };
    let Some(fields) = profile.as_object_mut() else {
        return None;
    };
    fields.insert("name".into(), json!(draft.name.trim()));
    match &draft.avatar_url {
        Some(url) => fields.insert("avatarUrl".into(), json!(url)),
        None => fields.remove("avatarUrl"),
    };
    if draft.editing.is_none()
        && let Some(session) = account.as_ref()
    {
        for key in [
            "nuvioAccessToken",
            "nuvioRefreshToken",
            "nuvioTokenExpiresAt",
            "nuvioUserId",
            "nuvioEmail",
            "email",
        ] {
            if let Some(value) = session.get(key) {
                fields.insert(key.into(), value.clone());
            }
        }
    }
    let remote = fields.contains_key("nuvioAccessToken");
    let wants_change = !draft.pin.is_empty() || draft.remove_pin;
    if remote {
        fields.remove("pinHash");
    } else if !draft.pin.is_empty() {
        if let Some(hash) = core_value("profilePinHash", json!({"pin": draft.pin})) {
            fields.insert("pinHash".into(), hash);
        }
    } else if draft.remove_pin {
        fields.remove("pinHash");
    }
    fields.insert("usesPrimaryAddons".into(), json!(draft.uses_primary_addons));
    fields.insert(
        "usesPrimaryPlugins".into(),
        json!(draft.uses_primary_plugins),
    );
    if let Some(next) = core_value(
        "profileMutationPlan",
        json!({"operation": "save", "profiles": profiles, "profile": profile}),
    ) {
        write(storage, "profiles", &next);
    }
    reload(model, storage);
    model.mode = ProfilesMode::Select;
    remote.then(|| PinChange {
        profile_id: profile["id"].as_str().unwrap_or_default().to_owned(),
        profile,
        pin: Some(draft.pin).filter(|pin| !pin.is_empty()),
        wants_pin: wants_change,
        create: false,
    })
}

pub(crate) fn new_profile_id() -> String {
    let nanos = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    format!("{nanos:x}")
}

pub(crate) fn clear_typed_settings(state: &mut RendererState) {
    let settings = &mut state.settings;
    settings.poster_fields = Default::default();
    settings.server_fields = Default::default();
    settings.usenet = Default::default();
    settings.badge_fields = Default::default();
    settings.collection_fields = Default::default();
    settings.addon_url.clear();
    settings.plugin_url.clear();
    settings.streamkit_addon_url.clear();
    settings.plugin_config = None;
    settings.plugin_config_fields = Default::default();
}

pub(crate) fn activate(state: &mut RendererState, storage: &Storage, id: &str) {
    storage.write_json_later("active_profile_id", json!(id));
    if stored_profiles(storage)
        .iter()
        .find(|profile| profile.get("id").and_then(Value::as_str) == Some(id))
        .is_some_and(|profile| !crate::screens::welcome::signed_in(profile))
    {
        crate::screens::welcome::choose_offline(storage);
    }
    clear_typed_settings(state);
    match SessionHandle::open(storage.clone()) {
        Ok(session) => {
            if let Err(error) = load_profile(&session, true) {
                host_log(format!("Profile load failed: {error}"));
            }
            state.session = Some(session);
            state.session_revision = None;
            state.last_snapshot_revision = None;
            state.core_snapshot = None;
            state.route = crate::Route::Home;
            state.profiles = None;
            state.pack_job = None;
            state.card_menu = None;
            state.account_auth = None;
            state.scroll_reset_screens();
            state.library_tab = fluxa_ui::LibraryTab::Watchlist;
            state.library_query.clear();
            state.library_sort = "recent".to_owned();
            state.library_type = "all".to_owned();
            state.library_list = false;
            state.library_downloads = false;
            state.library_download_group = None;
            state.folder = Default::default();
            state.folder_tab = 0;
            state.calendar = Default::default();
            state.detail = Default::default();
        }
        Err(error) => host_log(format!("Profile switch failed: {error}")),
    }
}

pub(crate) fn save_profile(storage: &Storage, profile: &Value) {
    let profiles = stored_profiles(storage);
    if let Some(next) = core_value(
        "profileMutationPlan",
        json!({"operation": "save", "profiles": profiles, "profile": profile}),
    ) {
        write(storage, "profiles", &next);
    }
}

pub(crate) fn load_profile(session: &SessionHandle, force: bool) -> Result<(), String> {
    load_profile_with(session, session.active_profile(), force)
}

pub(crate) fn load_profile_with(
    session: &SessionHandle,
    profile: Value,
    force: bool,
) -> Result<(), String> {
    session.dispatch(
        json!({"type": "addonsRefreshRequested", "profile": profile, "forceRefresh": true}),
    )?;
    session.dispatch(json!({
        "type": "homeLoadRequested",
        "profile": profile,
        "language": profile_language(&profile),
        "force": force,
    }))?;
    session.dispatch(discover_command(&profile, "movie", "", "", "", true))?;
    session.dispatch(json!({"type": "libraryHydrateRequested", "profileId": profile.get("id")}))?;
    let Some(id) = profile.get("id").and_then(Value::as_str) else {
        return Ok(());
    };
    let key = legacy_addons_key(id);
    let storage = session.storage();
    let urls = read(storage, &key)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    if urls.is_empty() {
        return Ok(());
    }
    for url in urls.iter().filter_map(Value::as_str) {
        session.dispatch(
            json!({"type": "addonInstallRequested", "transportUrl": url, "forceRefresh": true}),
        )?;
    }
    write(storage, &key, &json!([]));
    Ok(())
}

pub(crate) fn poll(state: &mut RendererState) {
    poll_catalog(state);
    poll_pin(state);
    let Some(job) = state.pack_job.as_ref() else {
        return;
    };
    let Ok(results) = job.receiver.try_recv() else {
        return;
    };
    let adding = job.adding;
    state.pack_job = None;
    let Some(storage) = state
        .session
        .as_ref()
        .map(|session| session.storage().clone())
    else {
        return;
    };
    let Some(model) = state.profiles.as_mut() else {
        return;
    };
    model.busy = false;
    let language = model.language.clone();
    let t = |key: &str| localized(key, &language);
    let mut added = 0;
    let mut duplicate = false;
    let mut failure = None;
    for (repository, result) in results {
        match result {
            Ok(packs) => {
                if adding {
                    let fresh = packs
                        .into_iter()
                        .filter(|pack| {
                            !model
                                .picker
                                .avatar_packs
                                .iter()
                                .any(|known| known.id == pack.id)
                        })
                        .collect::<Vec<_>>();
                    duplicate = fresh.is_empty();
                    added += fresh.len();
                    model.picker.avatar_packs.extend(fresh);
                } else {
                    model
                        .picker
                        .avatar_packs
                        .retain(|pack| pack.repository_url != repository);
                    model.picker.avatar_packs.extend(packs);
                }
            }
            Err(reason) => failure = Some(reason),
        }
    }
    save_picker(model, &storage);
    model.notice = if let Some(reason) = failure.filter(|_| adding) {
        let key = format!("profiles.avatar_pack_error_{reason}");
        let message = t(&key);
        Some(if message == key {
            t("profiles.avatar_pack_error_generic")
        } else {
            message
        })
    } else if adding && duplicate {
        Some(t("profiles.avatar_pack_already_added_message"))
    } else if adding {
        model.repository_input.clear();
        Some(t("profiles.avatar_pack_added_message").replacen("%s", &added.to_string(), 1))
    } else {
        None
    };
}
