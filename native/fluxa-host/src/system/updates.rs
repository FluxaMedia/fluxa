use crate::*;
#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
use serde_json::json;
use fluxa_ui::{
    NODE_SETTINGS_UPDATE_ACTION, NODE_UPDATE_DOWNLOAD, NODE_UPDATE_INSTALL, NODE_UPDATE_LATER,
    NODE_UPDATE_OPEN, NODE_WHATS_NEW_CLOSE, NODE_WHATS_NEW_LOG, UpdateState,
};

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
const RECHECK: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Default)]
pub(crate) struct State {
    #[cfg(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "android"
    ))]
    updater: Option<fluxa_updater::Updater>,
    #[cfg(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "android"
    ))]
    last_check: Option<Instant>,
    #[cfg(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "android"
    ))]
    install_when_ready: bool,
    #[cfg(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "android"
    ))]
    popup: bool,
    #[cfg(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "android"
    ))]
    reported: Option<String>,
    #[cfg(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "android"
    ))]
    pub(crate) swap: Option<&'static str>,
    pub(crate) data_dir: std::path::PathBuf,
    pub(crate) exit_requested: bool,
    pub(crate) install_apk: Option<String>,
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
pub(crate) fn start(state: &mut RendererState, data_dir: &std::path::Path) {
    state.updates.data_dir = data_dir.to_owned();
    let summary = crate::render::preview::whats_new()
        .or_else(|| fluxa_updater::whats_new(data_dir));
    if let Some(summary) = summary {
        state.settings.update.whats_new = json!({
            "version": summary.version,
            "short": summary.version.strip_suffix(".0").unwrap_or(&summary.version),
            "url": summary.url,
            "sections": summary
                .sections
                .iter()
                .map(|(kind, lines)| json!({"kind": kind, "lines": lines}))
                .collect::<Vec<_>>(),
        });
    }
    if fluxa_updater::managed_by_repository() {
        state.settings.update.managed = true;
        state.settings.update.current = fluxa_updater::CURRENT_VERSION.to_owned();
        return;
    }
    state.updates.updater = Some(match state.updates.swap {
        Some(platform) => fluxa_updater::Updater::library_swap(data_dir, platform),
        None => fluxa_updater::Updater::new(data_dir),
    });
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
)))]
pub(crate) fn start(_state: &mut RendererState, _data_dir: &std::path::Path) {}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
pub(crate) fn poll(state: &mut RendererState) {
    use fluxa_updater::Status;
    state.settings.update.current = fluxa_updater::CURRENT_VERSION.to_owned();
    if let Some((preview, open)) = crate::render::preview::update() {
        static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if open && !OPENED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            state.updates.popup = true;
        }
        state.settings.update.state = preview;
        state.settings.update.popup =
            state.updates.popup && matches!(state.settings.update.state, UpdateState::Available(_));
        fluxa_ui::set_nav_update(&state.settings.update.state);
        return;
    }
    let Some(updater) = state
        .updates
        .updater
        .clone()
        .filter(|_| !cfg!(debug_assertions))
    else {
        return;
    };
    let automatic = state
        .settings
        .values
        .get("automaticUpdates")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let loaded = state.settings.values.is_object();
    let due = state
        .updates
        .last_check
        .is_none_or(|at| at.elapsed() >= RECHECK);
    if automatic && loaded && due {
        state.updates.last_check = Some(Instant::now());
        updater.check(variant(state));
    }
    updater.confirm_healthy();
    state.settings.update.supported = true;
    state.settings.update.state = match updater.status() {
        Status::Idle => UpdateState::Idle,
        Status::Checking => UpdateState::Checking,
        Status::UpToDate => UpdateState::UpToDate,
        Status::Available { version } => UpdateState::Available(version),
        Status::Downloading { percent, .. } => UpdateState::Downloading(percent),
        Status::Ready { version } => UpdateState::Ready(version),
        Status::Failed(reason) => UpdateState::Failed(reason),
    };
    match state.settings.update.state {
        UpdateState::Ready(_) if state.updates.install_when_ready => {
            state.updates.install_when_ready = false;
            install(state, &updater);
        }
        UpdateState::Available(_) if state.updates.install_when_ready => updater.download(),
        _ => {}
    }
    if let UpdateState::Failed(reason) = &state.settings.update.state {
        report_failure(state, reason.clone());
    }
    if updater.mandatory() && matches!(state.settings.update.state, UpdateState::Available(_)) {
        state.updates.popup = true;
    }
    state.settings.update.popup =
        state.updates.popup && matches!(state.settings.update.state, UpdateState::Available(_));
    fluxa_ui::set_nav_update(&state.settings.update.state);
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
fn report_failure(state: &mut RendererState, reason: String) {
    if state.updates.reported.as_ref() == Some(&reason)
        || reason == fluxa_updater::SYSTEM_WIDE_INSTALL
    {
        return;
    }
    fluxa_crash::capture(
        &format!("update failed: {reason}"),
        &[
            ("update.platform", std::env::consts::OS),
            ("update.arch", std::env::consts::ARCH),
            ("update.from", fluxa_updater::CURRENT_VERSION),
        ],
    );
    state.updates.reported = Some(reason);
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
fn install(state: &mut RendererState, updater: &fluxa_updater::Updater) {
    match updater.apply() {
        Ok(fluxa_updater::Applied::Restart) => state.updates.exit_requested = true,
        Ok(fluxa_updater::Applied::InstallApk(path)) => {
            state.updates.install_apk = Some(path.to_string_lossy().into_owned());
        }
        Err(error) => {
            host_log(format!("update could not be applied: {error}"));
            report_failure(state, error.clone());
            state.settings.update.state = UpdateState::Failed(error);
        }
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
)))]
pub(crate) fn poll(_state: &mut RendererState) {}

pub(crate) fn busy(state: &RendererState) -> bool {
    matches!(
        state.settings.update.state,
        UpdateState::Checking | UpdateState::Downloading(_)
    )
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
pub(crate) fn activate_node(state: &mut RendererState, node: u64) -> bool {
    if !matches!(
        node,
        NODE_SETTINGS_UPDATE_ACTION
            | NODE_UPDATE_INSTALL
            | NODE_UPDATE_DOWNLOAD
            | NODE_UPDATE_LATER
            | NODE_UPDATE_OPEN
            | NODE_WHATS_NEW_CLOSE
            | NODE_WHATS_NEW_LOG
    ) {
        return false;
    }
    if matches!(node, NODE_WHATS_NEW_CLOSE | NODE_WHATS_NEW_LOG) {
        if node == NODE_WHATS_NEW_LOG {
            state.open_url = state.settings.update.whats_new["url"]
                .as_str()
                .map(str::to_owned);
        }
        state.settings.update.whats_new = Value::Null;
        fluxa_updater::dismiss_whats_new(&state.updates.data_dir);
        return true;
    }
    if node == NODE_UPDATE_LATER {
        state.updates.popup = false;
        return true;
    }
    let Some(updater) = state.updates.updater.clone() else {
        return true;
    };
    match state.settings.update.state {
        UpdateState::Ready(_) => install(state, &updater),
        UpdateState::Available(_) => {
            state.updates.install_when_ready = node != NODE_UPDATE_DOWNLOAD;
            state.updates.popup = false;
            updater.download();
        }
        UpdateState::Downloading(_) => {}
        _ => {
            state.updates.install_when_ready =
                matches!(node, NODE_UPDATE_INSTALL | NODE_UPDATE_OPEN);
            state.updates.last_check = Some(Instant::now());
            updater.check(variant(state));
        }
    }
    true
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
fn variant(state: &RendererState) -> &'static str {
    if cfg!(target_os = "android") && state.home.form_factor == fluxa_ui::UiFormFactorJson::Tv {
        "tv"
    } else if cfg!(target_os = "android") {
        "mobile"
    } else {
        ""
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
)))]
pub(crate) fn activate_node(_state: &mut RendererState, node: u64) -> bool {
    matches!(
        node,
        NODE_SETTINGS_UPDATE_ACTION | NODE_UPDATE_INSTALL | NODE_UPDATE_LATER
    )
}
