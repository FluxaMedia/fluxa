use super::*;

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
const DOWNLOAD_LIMIT: u64 = 32 * 1024 * 1024;

pub fn activate(data_dir: &Path, id: Option<&str>) -> std::io::Result<()> {
    let file = data_dir.join("active-skin");
    match id {
        Some(id) => std::fs::write(&file, id)?,
        None => {
            let _ = std::fs::remove_file(&file);
        }
    }
    load(data_dir);
    Ok(())
}

pub fn install(source: &Path, data_dir: &Path) -> Result<String, Vec<String>> {
    load_default();
    let default = DEFAULT.read().ok().and_then(|slot| slot.clone());
    fluxa_skin::install(source, &data_dir.join("skins"), default.as_deref())
}

pub(crate) fn ask_removal(id: &str) {
    if let Ok(mut manager) = MANAGER.lock() {
        manager.removing = Some(id.to_owned()).filter(|id| !id.is_empty());
    }
    refresh_manager();
}

pub(crate) fn try_skin(id: &str) {
    let Some(data_dir) = data_dir() else {
        return;
    };
    if let Ok(mut manager) = MANAGER.lock() {
        manager.before = None;
        manager.trying = Some(id.to_owned());
    }
    load(&data_dir);
}

pub(crate) fn keep_skin() {
    let trying = MANAGER
        .lock()
        .ok()
        .and_then(|mut manager| manager.trying.take());
    if let Some(id) = trying {
        use_skin(&id);
    }
}

pub(crate) fn go_back() {
    let Some(data_dir) = data_dir() else {
        return;
    };
    let before = MANAGER.lock().ok().and_then(|mut manager| {
        let tried = manager.trying.take().is_some();
        manager.before.take().filter(|_| !tried)
    });
    match before {
        Some(id) => {
            use_skin(&id);
            if let Ok(mut manager) = MANAGER.lock() {
                manager.before = None;
            }
        }
        None => load(&data_dir),
    }
}

pub(crate) fn uninstall(id: &str) {
    let Some(data_dir) = data_dir() else {
        return;
    };
    if let Ok(mut manager) = MANAGER.lock() {
        manager.removing = None;
        manager.trying.take_if(|trying| trying == id);
        manager.before.take_if(|before| before == id);
    }
    if let Err(error) = fluxa_skin::uninstall(&data_dir.join("skins"), id) {
        set_message(Some(error.to_string()), false);
        return;
    }
    store::forget_skin(id);
    consent::forget(&data_dir, id);
    let active = std::fs::read_to_string(data_dir.join("active-skin")).unwrap_or_default();
    let kept = Some(active.trim()).filter(|active| !active.is_empty() && *active != id);
    if let Err(error) = activate(&data_dir, kept) {
        set_message(Some(error.to_string()), false);
    }
}

pub(super) fn github_archive(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let Some(rest) = trimmed
        .strip_prefix("https://github.com/")
        .filter(|_| !trimmed.ends_with(".zip"))
    else {
        return trimmed.to_owned();
    };
    let mut parts = rest.split('/');
    let (Some(owner), Some(repo)) = (parts.next(), parts.next()) else {
        return trimmed.to_owned();
    };
    let branch = match (parts.next(), parts.next()) {
        (Some("tree"), Some(branch)) => branch,
        _ => "HEAD",
    };
    format!("https://github.com/{owner}/{repo}/archive/{branch}.zip")
}

pub(super) fn set_message(message: Option<String>, busy: bool) {
    if let Ok(mut manager) = MANAGER.lock() {
        manager.message = message;
        manager.busy = busy;
        manager.generation += 1;
        super::tree::bump();
    }
}

pub(crate) fn install_from(source: &str) {
    let source = source.trim().to_owned();
    let Some(data_dir) = MANAGER
        .lock()
        .ok()
        .and_then(|manager| manager.data_dir.clone())
    else {
        return;
    };
    if source.is_empty() {
        return;
    }
    if !source.starts_with("http://") && !source.starts_with("https://") {
        finish_install(&data_dir, Path::new(&source));
        return;
    }
    download_and_install(data_dir, source);
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
pub(super) fn download_and_install(data_dir: PathBuf, source: String) {
    if MANAGER.lock().is_ok_and(|manager| manager.busy) {
        return;
    }
    set_message(Some("skins.installing".to_owned()), true);
    let url = github_archive(&source);
    std::thread::spawn(move || match fetch_skin(&data_dir, &url) {
        Ok(path) => {
            finish_install(&data_dir, &path);
            let _ = std::fs::remove_dir_all(&path).or_else(|_| std::fs::remove_file(&path));
        }
        Err(error) => set_message(Some(error), false),
    });
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
fn refresh_seconds() -> u64 {
    std::env::var("FLUXA_SKIN_REFRESH_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|seconds| *seconds > 0)
        .unwrap_or(6 * 3600)
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
pub(super) fn watch_remote(data_dir: PathBuf) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(move || {
            loop {
                if refresh_remote(&data_dir) {
                    let active = std::fs::read_to_string(data_dir.join("active-skin")).ok();
                    let _ = activate(&data_dir, active.as_deref().map(str::trim));
                }
                std::thread::sleep(std::time::Duration::from_secs(refresh_seconds()));
            }
        });
    });
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
)))]
pub(super) fn watch_remote(_data_dir: PathBuf) {}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
fn refresh_remote(data_dir: &Path) -> bool {
    let mut changed = false;
    let folders = std::fs::read_dir(data_dir.join("skins"))
        .into_iter()
        .flatten()
        .flatten();
    for folder in folders {
        let url = std::fs::read_to_string(folder.path().join("remote.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| value["url"].as_str().map(str::to_owned));
        let Some(url) = url else { continue };
        let Ok(staged) = fetch_skin(data_dir, &url) else {
            continue;
        };
        let manifest = |dir: &Path| {
            std::fs::read_to_string(dir.join("manifest.json"))
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .unwrap_or_default()
        };
        if manifest(&staged)["id"] != manifest(&folder.path())["id"] {
            crate::host_log(format!(
                "skin update from {url} has a different id, skipped"
            ));
            let _ = std::fs::remove_dir_all(&staged).or_else(|_| std::fs::remove_file(&staged));
            continue;
        }
        let current = std::fs::read_to_string(folder.path().join("style.css")).ok();
        let fresh = std::fs::read_to_string(staged.join("style.css")).ok();
        let script = |dir: &Path| std::fs::read_to_string(dir.join("ext/script.js")).ok();
        if (current != fresh || script(&folder.path()) != script(&staged))
            && install(&staged, data_dir).is_ok()
        {
            changed = true;
        }
        let _ = std::fs::remove_dir_all(&staged);
    }
    changed
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
pub(super) fn trusted(url: &reqwest::Url) -> bool {
    use std::net::IpAddr;
    let host = url.host_str().unwrap_or_default();
    match url.scheme() {
        "https" => true,
        "http" => match host.trim_matches(['[', ']']).parse::<IpAddr>() {
            Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private(),
            Ok(IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unique_local(),
            Err(_) => host == "localhost",
        },
        _ => false,
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
fn get(url: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let url = reqwest::Url::parse(url).map_err(|error| error.to_string())?;
    if !trusted(&url) {
        return Err(format!("{url}: only https links can be installed"));
    }
    let follow = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() > 10 || !trusted(attempt.url()) {
            attempt.stop()
        } else {
            attempt.follow()
        }
    });
    let response = reqwest::blocking::Client::builder()
        .redirect(follow)
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .and_then(|client| client.get(url).send())
        .and_then(|response| response.error_for_status())
        .map_err(|error| error.to_string())?;
    if response.status().is_redirection() {
        return Err("the link redirects to an address that is not https".to_owned());
    }
    let mut bytes = Vec::new();
    response
        .take(DOWNLOAD_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > DOWNLOAD_LIMIT {
        return Err(format!("larger than {} MB", DOWNLOAD_LIMIT / 1024 / 1024));
    }
    Ok(bytes)
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
fn fetch_skin(data_dir: &Path, url: &str) -> Result<PathBuf, String> {
    let bytes = get(url)?;
    if bytes.starts_with(b"PK") {
        let staging = data_dir.join("skins-download.zip");
        std::fs::write(&staging, bytes).map_err(|error| error.to_string())?;
        return Ok(staging);
    }
    let css = String::from_utf8(bytes).map_err(|error| error.to_string())?;
    let base = reqwest::Url::parse(url).map_err(|error| error.to_string())?;
    let fetch = |script: &str| {
        let target = base.join(script).map_err(|error| error.to_string())?;
        String::from_utf8(get(target.as_str())?).map_err(|error| error.to_string())
    };
    let (_, files) =
        fluxa_skin::files_from_css(&css, Some(url), &fetch).map_err(|errors| errors.join("; "))?;
    let staging = data_dir.join("skin-staging");
    let _ = std::fs::remove_dir_all(&staging);
    for (name, text) in files {
        let path = staging.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, text).map_err(|error| error.to_string())?;
    }
    Ok(staging)
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
)))]
pub(super) fn download_and_install(_data_dir: PathBuf, _source: String) {}

pub(super) fn finish_install(data_dir: &Path, source: &Path) {
    match install(source, data_dir) {
        Ok(id) => {
            set_message(None, false);
            use_skin(&id);
        }
        Err(problems) => set_message(Some(problems.join("; ")), false),
    }
}

pub(crate) fn use_skin(id: &str) {
    let Some(data_dir) = data_dir() else {
        return;
    };
    let before = saved_skin(&data_dir);
    if let Ok(mut manager) = MANAGER.lock() {
        manager.trying = None;
        manager.before = Some(before).filter(|before| before != id);
    }
    let id = Some(id).filter(|id| !id.is_empty());
    if let Err(error) = activate(&data_dir, id) {
        set_message(Some(error.to_string()), false);
    }
}

fn plain_permissions(skin: &Installed, language: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for permission in &skin.permissions {
        let mut line = fluxa_ui::localized(&format!("skins.can.{permission}"), language).to_owned();
        if permission == "network" {
            line = format!("{line} {}", skin.hosts.join(", "));
        }
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines
}

pub(super) fn manager_data(language: &str, fields: &HashMap<String, String>) -> Value {
    let active = ACTIVE
        .read()
        .ok()
        .and_then(|slot| slot.as_ref().map(|skin| skin.manifest.id.clone()))
        .unwrap_or_default();
    let bundled = DEFAULT
        .read()
        .ok()
        .and_then(|slot| slot.as_ref().map(|skin| skin.manifest.id.clone()))
        .unwrap_or_default();
    let active = if active == bundled {
        String::new()
    } else {
        active
    };
    let app = ext::app();
    let manager = MANAGER.lock();
    let Ok(manager) = manager else {
        return Value::Null;
    };
    let failed = FAILED.lock().ok().and_then(|last| last.clone());
    let broken: Vec<String> = manager
        .broken
        .iter()
        .cloned()
        .chain(failed)
        .chain(super::inspect::problem_lines(false, language))
        .collect();
    let mut items = vec![json!({"id": "", "name": "Fluxa", "active": active.is_empty()})];
    items.extend(manager.installed.iter().map(|skin| {
        let id = &skin.id;
        json!({
            "id": id,
            "name": skin.name,
            "active": *id == active,
            "removing": manager.removing.as_ref() == Some(id),
            "scripted": skin.scripted,
            "can": plain_permissions(skin, language),
            "grown": manager.grown.contains(id),
            "allowed": manager.allowed.contains(id),
        })
    }));
    let named = |id: &str| {
        manager
            .installed
            .iter()
            .find(|skin| skin.id == id)
            .map_or("Fluxa", |skin| skin.name.as_str())
            .to_owned()
    };
    let trackers: Vec<Value> = app["trackers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|tracker| {
            let auth = &tracker["results"]["auth"];
            let status = if auth["ok"] == true {
                fluxa_ui::localized("skins.tracker_connected", language).to_owned()
            } else if let Some(error) = auth["error"].as_str() {
                format!(
                    "{} {error}",
                    fluxa_ui::localized("skins.tracker_failed", language)
                )
            } else {
                String::new()
            };
            json!({
                "extension": tracker["extension"],
                "title": tracker["title"],
                "status": status,
                "watched": tracker["results"]["watched"]["value"].as_array().map_or(0, Vec::len),
                "library": tracker["results"]["library"]["value"].as_array().map_or(0, Vec::len),
            })
        })
        .collect();
    let extensions: Vec<Value> = app["extensions"]
        .as_object()
        .map(|map| {
            map.iter()
                .filter(|(_, extension)| {
                    extension["settings"].as_array().is_some_and(|list| !list.is_empty())
                })
                .map(|(id, extension)| {
                    let mut settings = extension["settings"].clone();
                    for setting in settings.as_array_mut().into_iter().flatten() {
                        if setting["kind"] == "toggle" {
                            setting["choices"] = json!([
                                {"value": "true", "label": fluxa_ui::localized("skins.on", language)},
                                {"value": "false", "label": fluxa_ui::localized("skins.off", language)},
                            ]);
                        }
                    }
                    json!({"id": id, "name": extension["name"], "settings": settings})
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "extensions": extensions,
        "trackers": trackers,
        "items": items,
        "message": manager.message,
        "trying": manager.trying.as_deref().map(named),
        "before": manager.before.as_deref().filter(|_| manager.trying.is_none()).map(named),
        "paused": super::safe::paused(),
        "theme": super::editor::data(language, fields),
        "broken": broken,
        "mistakes": super::inspect::problem_lines(true, language),
        "inspecting": fluxa_ui::inspecting(),
        "busy": manager.busy,
        "placeholder": fluxa_ui::localized("skins.source_placeholder", language),
        "cssPlaceholder": fluxa_ui::localized("skins.css_placeholder", language),
    })
}

pub(crate) fn set_scripts(id: &str, allow: bool) {
    let Some(data_dir) = MANAGER
        .lock()
        .ok()
        .and_then(|manager| manager.data_dir.clone())
    else {
        return;
    };
    let default = DEFAULT.read().ok().and_then(|slot| slot.clone());
    let (mut skins, _) = fluxa_skin::load_skins(&data_dir.join("skins"), default.as_deref());
    if let Some(active) = ACTIVE.read().ok().and_then(|slot| slot.clone())
        && dev_folder().is_some()
    {
        skins.retain(|skin| skin.manifest.id != active.manifest.id);
        skins.push(active.as_ref().clone());
    }
    let Some(skin) = skins.iter().find(|skin| skin.manifest.id == id) else {
        return;
    };
    consent::record(&data_dir, skin, allow);
    if let Ok(mut manager) = MANAGER.lock() {
        manager.allowed = consent::granted(&data_dir, &skins);
        manager.generation += 1;
        super::tree::bump();
    }
    ext::stop();
}
