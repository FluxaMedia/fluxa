use super::*;

pub(super) static CUSTOM_CSS: Mutex<String> = Mutex::new(String::new());

pub(super) fn custom_css_path() -> Option<PathBuf> {
    let manager = MANAGER.lock().ok()?;
    Some(manager.data_dir.as_ref()?.join("custom.css"))
}

pub(super) fn apply_custom_css(css: String) {
    if let Ok(mut slot) = CUSTOM_CSS.lock() {
        *slot = css;
    }
    let active = ACTIVE.read().ok().and_then(|slot| slot.clone());
    apply_theme(active.as_deref());
    if let Ok(mut cache) = CACHE.lock() {
        cache.clear();
    }
    touch();
}

pub(crate) fn clear_custom_css() {
    if let Some(path) = custom_css_path() {
        let _ = std::fs::remove_file(path);
    }
    apply_custom_css(String::new());
    set_field("customCss", String::new());
}

pub(crate) fn load(data_dir: &Path) {
    let custom = std::fs::read_to_string(data_dir.join("custom.css"))
        .map(|css| fluxa_ui::own_rules(&css))
        .unwrap_or_default();
    if let Ok(mut slot) = CUSTOM_CSS.lock() {
        *slot = custom.clone();
    }
    load_default();
    super::install::watch_remote(data_dir.to_owned());
    let default = DEFAULT.read().ok().and_then(|slot| slot.clone());
    let (mut skins, mut problems) =
        fluxa_skin::load_skins(&data_dir.join("skins"), default.as_deref());
    let mut wanted = std::fs::read_to_string(data_dir.join("active-skin"))
        .map(|id| id.trim().to_owned())
        .unwrap_or_default();
    if let Some(path) = dev_folder() {
        match load_dev(Path::new(&path), default.as_deref()) {
            Some(Ok(skin)) => {
                wanted.clone_from(&skin.manifest.id);
                skins.retain(|other| other.manifest.id != wanted);
                skins.push(skin);
            }
            Some(Err(found)) => {
                problems.extend(found.into_iter().map(|error| format!("{path}: {error}")));
            }
            None => wanted = path,
        }
    }
    if let Ok(mut manager) = MANAGER.lock() {
        manager.data_dir = Some(data_dir.to_owned());
        manager.installed = skins
            .iter()
            .map(|skin| Installed {
                id: skin.manifest.id.clone(),
                name: skin.manifest.name.clone(),
                hosts: skin.script_hosts(),
                permissions: skin.script_permissions(),
                scripted: !skin.scripts().is_empty(),
            })
            .collect();
        manager.allowed = consent::granted(data_dir, &skins);
        manager.generation += 1;
        super::tree::bump();
    }
    store::adopt(&skins);
    for problem in problems {
        crate::host_log(format!("skins/{problem}"));
    }
    let active = skins
        .into_iter()
        .find(|skin| skin.manifest.id == wanted)
        .map(Arc::new);
    apply_theme(active.as_deref());
    set_field("customCss", custom);
    let own = active.as_deref().map(|skin| {
        let mut merged = skin.clone();
        if let Some(default) = default.as_deref() {
            merged.inherit_includes(default);
        }
        Arc::new(merged.grafted(&merged))
    });
    let base = match (active.as_deref(), default.as_deref()) {
        (Some(skin), Some(default)) if skin.has_elements() => Some(Arc::new(skin.grafted(default))),
        _ => None,
    };
    if let Ok(mut slot) = PATCHED.write() {
        *slot = base;
    }
    if let Ok(mut slot) = ACTIVE.write() {
        *slot = own;
    }
    ext::stop();
    forget_trees();
}

fn load_dev(path: &Path, base: Option<&Skin>) -> Option<Result<Skin, Vec<String>>> {
    if !is_package(path) {
        None
    } else if path.is_file() {
        Some(fluxa_skin::load_css(path, base))
    } else {
        Some(fluxa_skin::load_skin(path, base))
    }
}

fn forget_trees() {
    if let Ok(mut cache) = CACHE.lock() {
        cache.clear();
    }
    if let Ok(mut data) = DATA.lock() {
        data.clear();
    }
    if let Ok(mut resolved) = RESOLVE.lock() {
        resolved.clear();
    }
    touch();
}

pub(super) fn apply_theme(active: Option<&Skin>) {
    fluxa_ui::set_skin_strings(
        active
            .into_iter()
            .flat_map(|skin| skin.strings().iter())
            .map(|(code, table)| {
                (
                    code.clone(),
                    table
                        .iter()
                        .map(|(key, text)| (key.clone(), text.clone()))
                        .collect(),
                )
            }),
    );
    let custom = CUSTOM_CSS.lock().map(|css| css.clone()).unwrap_or_default();
    let theme = active.and_then(Skin::theme).unwrap_or_default();
    for problem in fluxa_ui::reload_styles_with(theme, &custom) {
        crate::host_log(format!("{problem}"));
    }
}
