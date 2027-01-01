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
    restyle();
}

pub(super) fn restyle() {
    let active = ACTIVE.read().ok().and_then(|slot| slot.clone());
    apply_theme(active.as_deref());
    if let Ok(mut cache) = CACHE.lock() {
        cache.clear();
    }
    refresh_manager();
}

pub(super) fn refresh_manager() {
    if let Ok(mut manager) = MANAGER.lock() {
        manager.generation += 1;
    }
    super::tree::bump();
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
    super::safe::starting(data_dir);
    let custom = std::fs::read_to_string(data_dir.join("custom.css"))
        .map(|css| fluxa_ui::own_rules(&css))
        .unwrap_or_default();
    if let Ok(mut slot) = CUSTOM_CSS.lock() {
        *slot = custom.clone();
    }
    super::editor::open(data_dir);
    load_default();
    super::install::watch_remote(data_dir.to_owned());
    let default = DEFAULT.read().ok().and_then(|slot| slot.clone());
    let (mut skins, mut problems) =
        fluxa_skin::load_skins(&data_dir.join("skins"), default.as_deref());
    let trying = MANAGER
        .lock()
        .ok()
        .and_then(|manager| manager.trying.clone());
    let mut wanted = trying.unwrap_or_else(|| saved_skin(data_dir));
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
        manager.broken = problems.clone();
        manager.grown = consent::outgrown(data_dir, &skins);
        manager.generation += 1;
        super::tree::bump();
    }
    store::adopt(&skins);
    for problem in problems {
        crate::host_log(format!("skins/{problem}"));
    }
    let active = skins
        .into_iter()
        .find(|skin| skin.manifest.id == wanted && !super::safe::paused())
        .map(Arc::new);
    set_field("customCss", custom);
    put_on(active, default.as_deref());
}

pub(super) fn put_on(active: Option<Arc<Skin>>, default: Option<&Skin>) {
    apply_theme(active.as_deref());
    super::editor::show_fields(None);
    let own = active.as_deref().map(|skin| {
        let mut merged = skin.clone();
        if let Some(default) = default {
            merged.inherit_includes(default);
        }
        Arc::new(merged.grafted(&merged))
    });
    let base = match (active.as_deref(), default) {
        (Some(skin), Some(default)) if skin.changes_layout() => {
            Some(Arc::new(skin.grafted(default)))
        }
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

pub(super) fn saved_skin(data_dir: &Path) -> String {
    std::fs::read_to_string(data_dir.join("active-skin"))
        .map(|id| id.trim().to_owned())
        .unwrap_or_default()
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

pub(super) fn forget_trees() {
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
    crate::render::gpu::skin_fonts(active.map(Skin::fonts).unwrap_or_default());
    let theme = active.and_then(Skin::theme).unwrap_or_default();
    let own = if super::safe::paused() {
        String::new()
    } else {
        super::editor::sheet() + &custom
    };
    let problems = fluxa_ui::reload_styles_with(theme, &own);
    for problem in &problems {
        crate::host_log(format!("{problem}"));
    }
    super::inspect::keep_problems(problems);
}
