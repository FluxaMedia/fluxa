use super::*;
use fluxa_skin::Script;
use serde_json::Map;

pub(super) const LIMIT: usize = 64 * 1024;

type Stores = HashMap<String, Map<String, Value>>;

static CACHE: LazyLock<Mutex<Stores>> = LazyLock::new(Default::default);

fn root() -> Option<PathBuf> {
    Some(MANAGER.lock().ok()?.data_dir.clone()?.join("skin-data"))
}

fn stores() -> std::sync::MutexGuard<'static, Stores> {
    CACHE.lock().unwrap_or_else(|held| held.into_inner())
}

fn key(kind: &str, script: &Script) -> String {
    format!("{kind}/{}/{}", script.skin, script.extension.id)
}

fn load<'a>(stores: &'a mut Stores, key: &str) -> &'a mut Map<String, Value> {
    stores.entry(key.to_owned()).or_insert_with(|| {
        root()
            .and_then(|root| std::fs::read_to_string(root.join(format!("{key}.json"))).ok())
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    })
}

fn save(key: &str, map: &Map<String, Value>) {
    let Some(file) = root().map(|root| root.join(format!("{key}.json"))) else {
        return;
    };
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(file, Value::Object(map.clone()).to_string());
}

pub(super) fn storage(script: &Script) -> Map<String, Value> {
    load(&mut stores(), &key("storage", script)).clone()
}

pub(super) fn apply(script: &Script, stored: Map<String, Value>, removed: &[String]) -> bool {
    if stored.is_empty() && removed.is_empty() {
        return true;
    }
    let key = key("storage", script);
    let mut stores = stores();
    let map = load(&mut stores, &key);
    let mut next = map.clone();
    next.retain(|name, _| !removed.contains(name));
    next.extend(stored);
    if Value::Object(next.clone()).to_string().len() > LIMIT {
        return false;
    }
    *map = next;
    save(&key, map);
    true
}

pub(super) fn forget_skin(id: &str) {
    if let Some(root) = root() {
        for kind in ["storage", "settings"] {
            let _ = std::fs::remove_dir_all(root.join(kind).join(id));
        }
    }
    stores().retain(|key, _| key.split('/').nth(1) != Some(id));
}

pub(super) fn adopt(skins: &[Skin]) {
    let Some(root) = root() else {
        return;
    };
    let scripts: Vec<&Script> = skins.iter().flat_map(|skin| skin.scripts()).collect();
    for script in &scripts {
        let id = &script.extension.id;
        if scripts
            .iter()
            .filter(|other| other.extension.id == *id)
            .count()
            != 1
        {
            continue;
        }
        for kind in ["storage", "settings"] {
            let old = root.join(kind).join(format!("{id}.json"));
            let new = root.join(format!("{}.json", key(kind, script)));
            if !old.is_file() || new.exists() {
                continue;
            }
            if let Some(parent) = new.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::rename(old, new);
        }
    }
}

pub(super) fn settings(script: &Script) -> Value {
    let extension = &script.extension;
    let saved = load(&mut stores(), &key("settings", script)).clone();
    let mut values = Map::new();
    for setting in &extension.settings {
        let value = saved
            .get(&setting.key)
            .filter(|value| setting.accepts(value))
            .cloned()
            .unwrap_or_else(|| setting.fallback());
        values.insert(setting.key.clone(), value);
    }
    Value::Object(values)
}

pub(super) fn set_setting(script: &Script, name: &str, value: Value) -> bool {
    let Some(setting) = script
        .extension
        .settings
        .iter()
        .find(|setting| setting.key == name)
    else {
        return false;
    };
    if !setting.accepts(&value) {
        return false;
    }
    let key = key("settings", script);
    let mut stores = stores();
    let saved = load(&mut stores, &key);
    saved.insert(name.to_owned(), value);
    save(&key, saved);
    true
}
