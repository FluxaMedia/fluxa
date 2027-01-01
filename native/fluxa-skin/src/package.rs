use crate::contract::{contract, valid_id};
use crate::extension::{Extension, ExtensionKind, parse_extension};
use crate::layout::{FormFactor, Node, validate_node};
use crate::resolve::{ResolveCache, ResolveError, Resolved, resolve, warm};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

const FILE_LIMIT: u64 = 1024 * 1024;
const ASSET_LIMIT: u64 = 8 * 1024 * 1024;
const SKIN_LIMIT: usize = 32;
const ORIGINAL: &str = "original";
const GRAFT_LIMIT: usize = 4096;

fn framed(content: Node) -> Node {
    let frame = serde_json::json!({
        "type": "column",
        "class": "screen gap16-items-stretch",
        "children": [
            {"type": "spacer", "class": "spacer-h72"},
            {"type": "page", "class": "gap12"},
            {
                "type": "fixed",
                "children": [
                    {"include": "navbar", "class": "wide-only"},
                    {
                        "type": "column",
                        "class": "column-w100vw-h100vh-pad0-0-16-0-items-center-justify-end compact-only",
                        "children": [{"include": "navbar"}]
                    }
                ]
            }
        ]
    });
    let mut frame: Node = serde_json::from_value(frame).unwrap_or_default();
    if let Some(body) = frame.children.get_mut(1) {
        body.children.push(content);
    }
    frame
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Manifest {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub theme: Vec<String>,
    #[serde(default)]
    pub screens: BTreeMap<String, String>,
    #[serde(default)]
    pub layouts: BTreeMap<String, String>,
    #[serde(default)]
    pub includes: Vec<String>,
    #[serde(default)]
    pub forms: Vec<FormFactor>,
    #[serde(default)]
    pub canvas: BTreeMap<String, f32>,
    #[serde(default)]
    pub constants: Option<String>,
    #[serde(default)]
    pub languages: BTreeMap<String, String>,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub pages: BTreeMap<String, String>,
    #[serde(default)]
    pub nav: Vec<NavEntry>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NavEntry {
    pub page: String,
    pub label: String,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Script {
    pub skin: String,
    pub extension: Extension,
    pub source: String,
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(source: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Theme {
        One(String),
        Many(Vec<String>),
    }
    Ok(match Theme::deserialize(source)? {
        Theme::One(file) => vec![file],
        Theme::Many(files) => files,
    })
}

#[derive(Clone, Debug)]
pub struct Skin {
    pub manifest: Manifest,
    pub dir: PathBuf,
    theme_css: Option<String>,
    theme_starts: Vec<usize>,
    fonts: Vec<crate::assets::Font>,
    screens: BTreeMap<String, Node>,
    includes: BTreeMap<String, Node>,
    constants: BTreeMap<String, f32>,
    strings: BTreeMap<String, BTreeMap<String, String>>,
    scripts: Vec<Script>,
    elements: Vec<crate::blocks::Element>,
    pieces: BTreeMap<String, Node>,
    read_roots: ReadRoots,
}

type ReadRoots = Arc<Mutex<BTreeMap<String, BTreeMap<String, bool>>>>;

impl Skin {
    pub fn fonts(&self) -> &[crate::assets::Font] {
        &self.fonts
    }

    pub fn scripts(&self) -> &[Script] {
        &self.scripts
    }

    pub fn script_hosts(&self) -> Vec<String> {
        let mut hosts: Vec<String> = self
            .scripts
            .iter()
            .flat_map(|script| script.extension.network_hosts.iter().cloned())
            .collect();
        hosts.sort();
        hosts.dedup();
        hosts
    }

    pub fn script_permissions(&self) -> Vec<String> {
        let all: BTreeSet<&String> = self
            .scripts
            .iter()
            .flat_map(|script| &script.extension.permissions)
            .collect();
        all.into_iter().cloned().collect()
    }

    pub fn script_digest(&self) -> Option<String> {
        if self.scripts.is_empty() {
            return None;
        }
        let mut granted: Vec<Value> = vec![serde_json::json!(self.manifest.id)];
        for Script {
            extension, source, ..
        } in &self.scripts
        {
            let sorted = |list: &[String]| list.iter().cloned().collect::<BTreeSet<_>>();
            let trackers: BTreeSet<_> = extension
                .contributes
                .trackers
                .iter()
                .map(|entry| &entry.id)
                .collect();
            granted.push(serde_json::json!({
                "id": extension.id,
                "permissions": sorted(&extension.permissions),
                "hosts": sorted(&extension.network_hosts),
                "events": sorted(&extension.contributes.events),
                "trackers": trackers,
                "refresh": extension.refresh_seconds,
                "source": source,
            }));
        }
        let digest = Sha256::digest(Value::Array(granted).to_string());
        Some(digest.iter().map(|byte| format!("{byte:02x}")).collect())
    }

    pub fn strings(&self) -> &BTreeMap<String, BTreeMap<String, String>> {
        &self.strings
    }

    pub fn constants(&self) -> &BTreeMap<String, f32> {
        &self.constants
    }

    pub fn canvas(&self, form: FormFactor) -> Option<f32> {
        let name = match form {
            FormFactor::Mobile => "mobile",
            FormFactor::Desktop => "desktop",
            FormFactor::Tv => "tv",
        };
        self.manifest
            .canvas
            .get(name)
            .copied()
            .filter(|width| *width > 0.0)
    }

    pub fn supports(&self, form: FormFactor) -> bool {
        self.manifest.forms.is_empty() || self.manifest.forms.contains(&form)
    }

    pub fn theme(&self) -> Option<&str> {
        self.theme_css.as_deref()
    }

    pub fn theme_place(&self, line: usize) -> Option<(&str, usize)> {
        let at = self
            .theme_starts
            .partition_point(|start| *start < line)
            .checked_sub(1)?;
        let file = self.manifest.theme.get(at)?;
        Some((file, line - self.theme_starts[at]))
    }

    pub fn grafted(&self, base: &Skin) -> Skin {
        let mut skin = base.clone();
        skin.read_roots = ReadRoots::default();
        for (piece, node) in &self.pieces {
            skin.swap(piece, node);
        }
        let mut room = GRAFT_LIMIT;
        for element in &self.elements {
            for node in skin.screens.values_mut().chain(skin.includes.values_mut()) {
                crate::blocks::graft(node, element, &mut room);
            }
        }
        skin
    }

    pub fn inherit_includes(&mut self, base: &Skin) {
        self.read_roots = ReadRoots::default();
        for (name, node) in &base.includes {
            self.includes
                .entry(name.clone())
                .or_insert_with(|| node.clone());
        }
    }

    fn swap(&mut self, piece: &str, layout: &Node) {
        for (include, bindings) in contract().pieces.get(piece).into_iter().flatten() {
            let Some(original) = self.includes.remove(include) else {
                continue;
            };
            let kept = format!("original.{include}");
            let mut node = layout.clone();
            node.rename_include(ORIGINAL, &kept);
            self.includes.insert(kept, original);
            let shown = if bindings.is_empty() {
                node
            } else {
                let own = format!("layout.{include}");
                self.includes.insert(own.clone(), node);
                Node {
                    include: Some(own),
                    with: bindings.clone(),
                    ..Node::default()
                }
            };
            self.includes.insert(include.clone(), shown);
        }
    }

    pub fn changes_layout(&self) -> bool {
        !self.elements.is_empty() || !self.pieces.is_empty()
    }

    pub fn replaces(&self, screen: &str) -> bool {
        self.screens.contains_key(screen)
    }

    pub fn resolve(
        &self,
        screen: &str,
        data: &Value,
        cache: &mut ResolveCache,
    ) -> Option<Result<Vec<Resolved>, ResolveError>> {
        let root = self.screens.get(screen)?;
        Some(resolve(root, &self.includes, data, cache))
    }

    pub fn realize(
        &self,
        list: &crate::resolve::LazyList,
        data: &Value,
        cache: &mut ResolveCache,
        range: std::ops::Range<usize>,
    ) -> Result<Vec<Vec<Resolved>>, ResolveError> {
        list.realize(&self.includes, data, cache, range)
    }

    pub fn reads(&self, screen: &str, root: &str) -> bool {
        let Ok(mut known) = self.read_roots.lock() else {
            return self.scan(screen, root);
        };
        if let Some(&found) = known.get(screen).and_then(|roots| roots.get(root)) {
            return found;
        }
        let found = self.scan(screen, root);
        known
            .entry(screen.to_owned())
            .or_default()
            .insert(root.to_owned(), found);
        found
    }

    fn scan(&self, screen: &str, root: &str) -> bool {
        let Some(node) = self.screens.get(screen) else {
            return false;
        };
        let mut pending = vec![node];
        let mut visited = vec![node];
        let mut seen = std::collections::BTreeSet::new();
        while let Some(node) = pending.pop() {
            if let Some(name) = &node.include {
                if name.contains('{') {
                    return true;
                }
                if let Some(included) = self.includes.get(name)
                    && seen.insert(name)
                {
                    visited.push(included);
                    pending.push(included);
                }
            }
            pending.extend(node.children.iter().chain(node.template.as_deref()));
        }
        visited.iter().any(|node| names(&format!("{node:?}"), root))
    }

    pub fn warm(&self, screen: &str, data: &Value, cache: &mut ResolveCache, budget: usize) {
        if let Some(root) = self.screens.get(screen) {
            let _ = warm(root, &self.includes, data, cache, budget);
        }
    }
}

fn names(source: &str, root: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    source.match_indices(root).any(|(at, _)| {
        !source[..at].ends_with(|c| part(c) || c == '.')
            && !source[at + root.len()..].starts_with(part)
    })
}

fn safe_path(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = Path::new(relative);
    let clean = path
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    if relative.is_empty() || !clean {
        return Err(format!(
            "{relative:?} must be a relative path inside the skin"
        ));
    }
    Ok(root.join(path))
}

pub(crate) trait Files {
    fn read(&self, relative: &str) -> Result<String, String>;

    fn bytes(&self, relative: &str) -> Result<Vec<u8>, String> {
        self.read(relative).map(String::into_bytes)
    }

    fn locate(&self, relative: &str) -> Result<String, String> {
        Err(format!("{relative}: this kind of skin cannot hold images"))
    }
}

struct Folder<'a>(&'a Path);

impl Files for Folder<'_> {
    fn read(&self, relative: &str) -> Result<String, String> {
        let path = safe_path(self.0, relative)?;
        let size = std::fs::metadata(&path)
            .map_err(|error| format!("{relative}: {error}"))?
            .len();
        if size > FILE_LIMIT {
            return Err(format!("{relative}: larger than {FILE_LIMIT} bytes"));
        }
        std::fs::read_to_string(&path).map_err(|error| format!("{relative}: {error}"))
    }

    fn bytes(&self, relative: &str) -> Result<Vec<u8>, String> {
        let path = safe_path(self.0, relative)?;
        let size = std::fs::metadata(&path)
            .map_err(|error| format!("{relative}: {error}"))?
            .len();
        if size > ASSET_LIMIT {
            return Err(format!("{relative}: larger than {ASSET_LIMIT} bytes"));
        }
        std::fs::read(&path).map_err(|error| format!("{relative}: {error}"))
    }

    fn locate(&self, relative: &str) -> Result<String, String> {
        let path = safe_path(self.0, relative)?;
        let path = std::path::absolute(&path).map_err(|error| format!("{relative}: {error}"))?;
        if !path.is_file() {
            return Err(format!("{relative}: missing"));
        }
        Ok(format!("file://{}", path.display()))
    }
}

struct Zipped {
    path: PathBuf,
    prefix: String,
}

impl Zipped {
    fn open(path: &Path) -> Result<Self, String> {
        let file =
            std::fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let archive =
            zip::ZipArchive::new(file).map_err(|error| format!("{}: {error}", path.display()))?;
        let names: Vec<String> = archive
            .file_names()
            .filter_map(|name| name.ok().map(|name| name.into_owned()))
            .collect();
        let prefix = ["manifest.json", "skin.json"]
            .into_iter()
            .find_map(|manifest| {
                names.iter().find_map(|name| {
                    let head = name.strip_suffix(manifest)?;
                    (head.is_empty() || (head.ends_with('/') && head.matches('/').count() == 1))
                        .then(|| head.to_owned())
                })
            })
            .ok_or_else(|| format!("{}: no manifest.json in archive", path.display()))?;
        Ok(Self {
            path: path.to_owned(),
            prefix,
        })
    }
}

impl Zipped {
    fn entry(&self, relative: &str, limit: u64) -> Result<Vec<u8>, String> {
        use std::io::Read;
        safe_path(Path::new(""), relative)?;
        let file =
            std::fs::File::open(&self.path).map_err(|error| format!("{relative}: {error}"))?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|error| format!("{relative}: {error}"))?;
        let entry = archive
            .by_name(&format!("{}{relative}", self.prefix))
            .map_err(|error| format!("{relative}: {error}"))?;
        if entry.size() > limit {
            return Err(format!("{relative}: larger than {limit} bytes"));
        }
        let mut data = Vec::new();
        entry
            .take(limit)
            .read_to_end(&mut data)
            .map_err(|error| format!("{relative}: {error}"))?;
        Ok(data)
    }
}

impl Files for Zipped {
    fn read(&self, relative: &str) -> Result<String, String> {
        String::from_utf8(self.entry(relative, FILE_LIMIT)?)
            .map_err(|error| format!("{relative}: {error}"))
    }

    fn bytes(&self, relative: &str) -> Result<Vec<u8>, String> {
        self.entry(relative, ASSET_LIMIT)
    }

    fn locate(&self, relative: &str) -> Result<String, String> {
        let data = self.bytes(relative)?;
        let name = self.path.file_stem().unwrap_or_default();
        let cache = self.path.with_file_name(".assets").join(name);
        let path = cache.join(relative);
        std::fs::create_dir_all(path.parent().unwrap_or(&cache))
            .and_then(|()| std::fs::write(&path, data))
            .and_then(|()| std::path::absolute(&path))
            .map(|path| format!("file://{}", path.display()))
            .map_err(|error| format!("{relative}: {error}"))
    }
}

struct Embedded<'a>(&'a [(&'a str, &'a str)]);

impl Files for Embedded<'_> {
    fn read(&self, relative: &str) -> Result<String, String> {
        self.0
            .iter()
            .find(|(name, _)| *name == relative)
            .map(|(_, source)| (*source).to_owned())
            .ok_or_else(|| format!("{relative}: missing"))
    }
}

fn read_layout(files: &dyn Files, relative: &str) -> Result<Node, String> {
    if crate::markup::is_markup(relative) {
        crate::markup::parse(&files.read(relative)?).map_err(|error| format!("{relative}, {error}"))
    } else {
        read_json(files, relative)
    }
}

fn read_json<T: for<'de> Deserialize<'de>>(files: &dyn Files, relative: &str) -> Result<T, String> {
    let source = files.read(relative)?;
    serde_json::from_str(&source).map_err(|error| format!("{relative}: {error}"))
}

pub fn load_skin(dir: &Path, base: Option<&Skin>) -> Result<Skin, Vec<String>> {
    load(&Folder(dir), dir, base)
}

pub fn load_zip(path: &Path, base: Option<&Skin>) -> Result<Skin, Vec<String>> {
    let files = Zipped::open(path).map_err(|error| vec![error])?;
    load(&files, path, base)
}

pub fn load_css(path: &Path, base: Option<&Skin>) -> Result<Skin, Vec<String>> {
    let dir = Folder(path.parent().unwrap_or(Path::new("")));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let css = dir.read(&name).map_err(|error| vec![error])?;
    let (_, files) = crate::files_from_css(&css, None, &|script| dir.read(script))?;
    let files: Vec<_> = files
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    load(&Embedded(&files), path, base)
}

fn read_any(path: &Path, base: Option<&Skin>) -> Result<Skin, Vec<String>> {
    if !path.is_file() {
        load_skin(path, base)
    } else if path.extension().is_some_and(|ext| ext == "css") {
        load_css(path, base)
    } else {
        load_zip(path, base)
    }
}

pub fn install(source: &Path, skins: &Path, base: Option<&Skin>) -> Result<String, Vec<String>> {
    let id = read_any(source, base)?.manifest.id;
    let failed = |error: std::io::Error| vec![error.to_string()];
    std::fs::create_dir_all(skins).map_err(failed)?;
    let packed = source.extension().is_some_and(|ext| ext == "zip") && source.is_file();
    let staged = skins.join(format!(".{id}.new"));
    clear(&staged).map_err(failed)?;
    let target = if packed {
        std::fs::copy(source, &staged).map_err(failed)?;
        skins.join(format!("{id}.zip"))
    } else if source.is_file() {
        unpack_css(source, &staged)?;
        skins.join(&id)
    } else {
        copy_tree(source, &staged).map_err(failed)?;
        skins.join(&id)
    };
    uninstall(skins, &id).map_err(failed)?;
    clear(&target).map_err(failed)?;
    std::fs::rename(&staged, &target).map_err(failed)?;
    Ok(id)
}

pub fn uninstall(skins: &Path, id: &str) -> std::io::Result<()> {
    for path in packages(skins) {
        if installed_id(&path).as_deref() == Some(id) {
            if let Some(name) = path.file_stem() {
                clear(&path.with_file_name(".assets").join(name))?;
            }
            clear(&path)?;
        }
    }
    Ok(())
}

fn installed_id(path: &Path) -> Option<String> {
    let files: Box<dyn Files> = if path.is_file() {
        Box::new(Zipped::open(path).ok()?)
    } else {
        Box::new(Folder(path))
    };
    let manifest: Value = read_json(&*files, "manifest.json")
        .or_else(|_| read_json(&*files, "skin.json"))
        .ok()?;
    manifest["id"].as_str().map(str::to_owned)
}

fn clear(path: &Path) -> std::io::Result<()> {
    let removed = if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    removed.or_else(|error| match error.kind() {
        std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(error),
    })
}

fn unpack_css(source: &Path, target: &Path) -> Result<(), Vec<String>> {
    let dir = Folder(source.parent().unwrap_or(Path::new("")));
    let name = source.file_name().unwrap_or_default().to_string_lossy();
    let css = dir.read(&name).map_err(|error| vec![error])?;
    let (_, files) = crate::files_from_css(&css, None, &|script| dir.read(script))?;
    for (name, text) in files {
        let path = target.join(name);
        std::fs::create_dir_all(path.parent().unwrap_or(target))
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| vec![error.to_string()])?;
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if entry.file_type()?.is_file() && entry.metadata()?.len() <= FILE_LIMIT {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub fn load_embedded(files: &[(&str, &str)]) -> Result<Skin, Vec<String>> {
    load_files(files, None)
}

pub fn load_files(files: &[(&str, &str)], base: Option<&Skin>) -> Result<Skin, Vec<String>> {
    load(&Embedded(files), Path::new(""), base)
}

fn load(files: &dyn Files, dir: &Path, base: Option<&Skin>) -> Result<Skin, Vec<String>> {
    let mut manifest: Manifest = read_json(files, "manifest.json")
        .or_else(|_| read_json(files, "skin.json"))
        .map_err(|error| vec![error])?;
    let mut problems = Vec::new();
    if manifest.schema_version != 1 {
        problems.push(format!(
            "schemaVersion {} is not supported",
            manifest.schema_version
        ));
    }
    if !valid_id(&manifest.id) {
        problems.push(format!(
            "id {:?} may use letters, digits, - and _",
            manifest.id
        ));
    }

    if base.is_some_and(|base| base.manifest.id == manifest.id) {
        problems.push(format!("id {:?} belongs to the app", manifest.id));
    }

    for name in manifest.canvas.keys() {
        if !["mobile", "desktop", "tv"].contains(&name.as_str()) {
            problems.push(format!("canvas {name:?} must be mobile, desktop or tv"));
        }
    }
    let mut constants = BTreeMap::new();
    if let Some(file) = &manifest.constants {
        match read_json::<BTreeMap<String, f32>>(files, file) {
            Ok(found) => constants = found,
            Err(error) => problems.push(error),
        }
    }

    let mut strings = BTreeMap::new();
    for (code, file) in &manifest.languages {
        match read_json::<BTreeMap<String, Value>>(files, file) {
            Ok(found) => {
                let table = found
                    .into_iter()
                    .filter_map(|(key, value)| Some((key, value.as_str()?.to_owned())))
                    .collect();
                strings.insert(code.clone(), table);
            }
            Err(error) => problems.push(error),
        }
    }

    let mut scripts = Vec::new();
    for file in &manifest.extensions {
        let loaded = files.read(file).and_then(|source| {
            let extension = parse_extension(&source).map_err(|issues| issues.join("; "))?;
            if extension.kind != ExtensionKind::Script {
                return Err(format!("{file}: only script extensions load from a skin"));
            }
            let base = file.rsplit_once('/').map_or("", |(head, _)| head);
            let entry = if base.is_empty() {
                extension.entry.clone()
            } else {
                format!("{base}/{}", extension.entry)
            };
            let source = files.read(&entry)?;
            Ok(Script {
                skin: manifest.id.clone(),
                extension,
                source,
            })
        });
        match loaded {
            Ok(script) => scripts.push(script),
            Err(error) => problems.push(error),
        }
    }

    let mut includes = BTreeMap::new();
    for file in &manifest.includes {
        match read_json::<BTreeMap<String, Node>>(files, file) {
            Ok(found) => {
                for (name, node) in found {
                    if includes.insert(name.clone(), node).is_some() {
                        problems.push(format!("{file}: include {name:?} is defined twice"));
                    }
                }
            }
            Err(error) => problems.push(error),
        }
    }
    let known: BTreeSet<&str> = includes
        .keys()
        .chain(base.into_iter().flat_map(|base| base.includes.keys()))
        .map(String::as_str)
        .collect();
    for (name, node) in &includes {
        validate_node(node, &known, &format!("include {name}"), &mut problems);
    }

    for entry in &manifest.nav {
        if !manifest.pages.contains_key(&entry.page) {
            problems.push(format!("nav entry points at unknown page {:?}", entry.page));
        }
    }
    let mut screens = BTreeMap::new();
    for (name, file) in &manifest.pages {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
            || contract().screens.contains(name)
        {
            problems.push(format!("invalid page name {name:?}"));
            continue;
        }
        match read_layout(files, file) {
            Ok(node) => {
                validate_node(&node, &known, &format!("page {name}"), &mut problems);
                screens.insert(format!("page.{name}"), node);
            }
            Err(error) => problems.push(error),
        }
    }
    for (name, file) in &manifest.screens {
        if !contract().screens.contains(name) {
            problems.push(format!("unknown screen {name:?}"));
            continue;
        }
        match read_layout(files, file) {
            Ok(node) => {
                validate_node(&node, &known, &format!("screen {name}"), &mut problems);
                screens.insert(name.clone(), node);
            }
            Err(error) => problems.push(error),
        }
    }
    let mut theme_css = None;
    let mut theme_starts = Vec::new();
    let mut fonts = Vec::new();
    let sheets = crate::assets::theme_files(files, &manifest.theme, &mut problems);
    manifest.theme = sheets.iter().map(|(file, _)| file.clone()).collect();
    for (file, css) in &sheets {
        let css = crate::assets::link(files, file, css, &mut fonts, &mut problems);
        let whole = theme_css.get_or_insert_with(String::new);
        theme_starts.push(whole.matches('\n').count());
        whole.push_str(&css);
        if !css.ends_with('\n') {
            whole.push('\n');
        }
    }

    let mut layouts = Vec::new();
    for (name, file) in &manifest.layouts {
        match read_layout(files, file) {
            Ok(node) => layouts.push((name.clone(), node)),
            Err(error) => problems.push(error),
        }
    }
    let mut elements = Vec::new();
    if let Some(css) = theme_css.take() {
        match crate::blocks::extract(&css) {
            Ok(blocks) => {
                theme_css = Some(blocks.css);
                elements = blocks.elements;
                layouts.extend(blocks.layouts);
                for page in blocks.pages {
                    validate_node(
                        &page.node,
                        &known,
                        &format!("page {}", page.name),
                        &mut problems,
                    );
                    if let Some(label) = page.label {
                        manifest.nav.push(NavEntry {
                            page: page.name.clone(),
                            label,
                            icon: page.icon,
                        });
                    }
                    screens.insert(format!("page.{}", page.name), framed(page.node));
                }
                for element in &elements {
                    validate_node(&element.node, &known, "element", &mut problems);
                }
            }
            Err(errors) => problems.extend(errors),
        }
    }

    let mut pieces = BTreeMap::new();
    let mut inside = known.clone();
    inside.insert(ORIGINAL);
    for (name, node) in layouts {
        let screen = contract().screens.contains(&name);
        let place = format!("layout {name}");
        if screen {
            validate_node(&node, &known, &place, &mut problems);
        } else if contract().pieces.contains_key(&name) {
            validate_node(&node, &inside, &place, &mut problems);
        } else {
            let names: Vec<&str> = contract().pieces.keys().map(String::as_str).collect();
            problems.push(format!(
                "{place}: not a screen or a piece; the pieces are {}",
                names.join(", ")
            ));
            continue;
        }
        let into = if screen { &mut screens } else { &mut pieces };
        if into.insert(name, node).is_some() {
            problems.push(format!("{place} is defined twice"));
        }
    }

    if problems.is_empty() {
        Ok(Skin {
            elements,
            pieces,
            manifest,
            dir: dir.to_owned(),
            theme_css,
            theme_starts,
            fonts,
            screens,
            includes,
            constants,
            strings,
            scripts,
            read_roots: ReadRoots::default(),
        })
    } else {
        Err(problems)
    }
}

fn packages(directory: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path())
        .filter(|path| {
            path.join("manifest.json").is_file()
                || path.join("skin.json").is_file()
                || (path.is_file() && path.extension().is_some_and(|ext| ext == "zip"))
        })
        .collect();
    found.sort();
    found
}

pub fn load_skins(directory: &Path, base: Option<&Skin>) -> (Vec<Skin>, Vec<String>) {
    let mut skins: Vec<Skin> = Vec::new();
    let mut problems = Vec::new();
    let packages = packages(directory);
    if packages.len() > SKIN_LIMIT {
        problems.push(format!(
            "only the first {SKIN_LIMIT} of {} skins are loaded",
            packages.len()
        ));
    }
    for path in packages.into_iter().take(SKIN_LIMIT) {
        let folder = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        match read_any(&path, base) {
            Ok(skin)
                if skins
                    .iter()
                    .any(|other| other.manifest.id == skin.manifest.id) =>
            {
                problems.push(format!(
                    "{folder}: id {:?} is already used",
                    skin.manifest.id
                ));
            }
            Ok(skin) => skins.push(skin),
            Err(found) => {
                problems.extend(found.into_iter().map(|error| format!("{folder}: {error}")))
            }
        }
    }
    (skins, problems)
}

#[cfg(test)]
mod tests {
    #[test]
    fn class_names_and_i18n_keys_are_not_data_reads() {
        assert!(!super::names(
            r#""home-hero" "nav.home" "homepage""#,
            "home"
        ));
        assert!(super::names(r#""{home.title}""#, "home"));
        assert!(super::names(r#""!home""#, "home"));
    }

    use super::*;

    const MANIFEST: &str = r#"{
        "schemaVersion": 1, "id": "agenda", "name": "Agenda", "version": "1.0.0",
        "screens": { "calendar": "screens/calendar.json" },
        "extensions": ["ext/extension.json"]
    }"#;
    const EXTENSION: &str = r#"{
        "schemaVersion": 1, "id": "agenda", "name": "Agenda", "version": "1.0.0",
        "kind": "script", "entry": "script.js",
        "permissions": ["network"], "networkHosts": ["example.com"]
    }"#;
    const SCREEN: &str = r#"{
        "type": "column",
        "children": [{
            "each": "ext.agenda.cells", "as": "cell",
            "template": { "type": "text", "text": "{cell.label}" }
        }]
    }"#;

    #[test]
    fn script_extension_data_reaches_the_screen() {
        let skin = load_embedded(&[
            ("manifest.json", MANIFEST),
            ("ext/extension.json", EXTENSION),
            ("ext/script.js", "class Provider {}"),
            ("screens/calendar.json", SCREEN),
        ])
        .unwrap();
        assert_eq!(skin.scripts()[0].extension.id, "agenda");
        let data = serde_json::json!({"ext": {"agenda": {"cells": [
            {"label": "Mon"}, {"label": "Tue"}
        ]}}});
        let tree = skin
            .resolve("calendar", &data, &mut ResolveCache::new())
            .unwrap()
            .unwrap();
        let labels: Vec<_> = tree[0]
            .children
            .iter()
            .filter_map(|node| node.text.as_deref())
            .collect();
        assert_eq!(labels, ["Mon", "Tue"]);
    }

    #[test]
    fn asking_for_more_changes_the_script_digest() {
        let digest = |extension: &str| {
            load_embedded(&[
                ("manifest.json", MANIFEST),
                ("ext/extension.json", extension),
                ("ext/script.js", "class Provider {}"),
                ("screens/calendar.json", SCREEN),
            ])
            .unwrap()
            .script_digest()
        };
        let more = EXTENSION.replace(r#"["network"]"#, r#"["network", "state.settings"]"#);
        assert_ne!(digest(EXTENSION), digest(&more));
        let newer = EXTENSION.replace("1.0.0", "1.0.1");
        assert_eq!(digest(EXTENSION), digest(&newer));
    }

    #[test]
    fn missing_script_entry_is_reported() {
        let problems = load_embedded(&[
            ("manifest.json", MANIFEST),
            ("ext/extension.json", EXTENSION),
            ("screens/calendar.json", SCREEN),
        ])
        .unwrap_err();
        assert!(problems.iter().any(|problem| problem.contains("script.js")));
    }

    #[test]
    fn example_agenda_skin_loads_with_its_page_and_nav_entry() {
        let skin = load_skin(
            std::path::Path::new("../../shared/skins/examples/agenda"),
            None,
        )
        .unwrap();
        assert!(skin.replaces("page.agenda"));
        assert_eq!(skin.manifest.nav[0].page, "agenda");
        assert_eq!(skin.scripts().len(), 2);
    }

    #[test]
    fn nav_entry_without_a_page_is_reported() {
        let problems = load_embedded(&[(
            "manifest.json",
            r#"{"schemaVersion":1,"id":"x","name":"X","version":"1.0.0","nav":[{"page":"gone","label":"Gone"}]}"#,
        )])
        .unwrap_err();
        assert!(problems.iter().any(|problem| problem.contains("gone")));
    }

    #[test]
    fn css_element_is_grafted_into_the_base_skin_and_page_opens() {
        let base = load_embedded(&[
            (
                "manifest.json",
                r#"{"schemaVersion":1,"id":"base","name":"B","version":"1.0.0","screens":{"home":"screens/home.json"},"includes":["includes.json"]}"#,
            ),
            ("includes.json", r#"{"navbar":{"type":"row","class":"navbar"}}"#),
            (
                "screens/home.json",
                r#"{"type":"column","class":"shelf","children":[{"type":"text","text":"one"}]}"#,
            ),
        ])
        .unwrap();
        let skin = load_embedded(&[
            (
                "manifest.json",
                r#"{"schemaVersion":1,"id":"mine","name":"M","version":"1.0.0","theme":"style.css"}"#,
            ),
            (
                "style.css",
                r#".shelf { gap: 4px; }
                @element extra { parent: .shelf; type: text; text: "two"; }
                @page agenda { nav-label: "Agenda"; }
                @element row { parent: .page-agenda; type: text; text: "hello"; }"#,
            ),
        ])
        .unwrap();
        assert_eq!(skin.manifest.nav[0].page, "agenda");
        assert!(skin.replaces("page.agenda"));
        assert!(!skin.theme().unwrap().contains("@element"));
        let grafted = skin.grafted(&base);
        let tree = grafted
            .resolve("home", &serde_json::json!({}), &mut ResolveCache::new())
            .unwrap()
            .unwrap();
        let texts: Vec<_> = tree[0]
            .children
            .iter()
            .filter_map(|node| node.text.as_deref())
            .collect();
        assert_eq!(texts, ["one", "two"]);
        let mut inheriting = skin.clone();
        inheriting.inherit_includes(&base);
        let own = inheriting.grafted(&inheriting);
        let page = own
            .resolve(
                "page.agenda",
                &serde_json::json!({}),
                &mut ResolveCache::new(),
            )
            .unwrap()
            .unwrap();
        fn contains(nodes: &[Resolved], text: &str) -> bool {
            nodes
                .iter()
                .any(|node| node.text.as_deref() == Some(text) || contains(&node.children, text))
        }
        assert!(contains(&page, "hello"));
        assert_eq!(page[0].children.len(), 3);
    }

    #[test]
    fn a_theme_split_into_files_reports_the_file_and_its_own_line() {
        let skin = load_embedded(&[
            (
                "manifest.json",
                r#"{"schemaVersion":1,"id":"split","name":"S","version":"1.0.0","theme":["a.css","b.css"]}"#,
            ),
            ("a.css", ".card { gap: 4px; }\n.chip { gap: 4px; }\n"),
            ("b.css", ".tab { gap: 4px; }\n"),
        ])
        .expect("loads");
        assert_eq!(skin.theme_place(2), Some(("a.css", 2)));
        assert_eq!(skin.theme_place(3), Some(("b.css", 1)));
    }

    #[test]
    fn a_layout_swaps_one_piece_and_can_keep_the_original() {
        let base = load_embedded(&[
            (
                "manifest.json",
                r#"{"schemaVersion":1,"id":"base","name":"B","version":"1.0.0","screens":{"home":"home.json"},"includes":["i.json"]}"#,
            ),
            (
                "home.json",
                r#"{"type":"column","children":[{"include":"hero_slide","with":{"slide":"top"}},{"include":"card","with":{"card":"top"}}]}"#,
            ),
            (
                "i.json",
                r#"{"hero_slide":{"type":"text","text":"old hero"},"card":{"type":"text","text":"old card"}}"#,
            ),
        ])
        .expect("loads");
        let skin = |css: &str| {
            load_embedded(&[
                (
                    "manifest.json",
                    r#"{"schemaVersion":1,"id":"new","name":"N","version":"1.0.0","theme":"a.css"}"#,
                ),
                ("a.css", css),
            ])
        };
        let swapped = skin(
            "@layout hero { <text>{hero.name}</text> }\n@layout card { <row><original/><text>new</text></row> }",
        )
        .expect("loads")
        .grafted(&base);
        let tree = swapped
            .resolve(
                "home",
                &serde_json::json!({"top": {"name": "Voyage"}}),
                &mut ResolveCache::new(),
            )
            .unwrap()
            .unwrap();
        let shown = &tree[0].children;
        assert_eq!(shown[0].text.as_deref(), Some("Voyage"));
        assert_eq!(shown[1].children[0].text.as_deref(), Some("old card"));
        assert_eq!(shown[1].children[1].text.as_deref(), Some("new"));

        let error = skin("@layout crad { <text>a</text> }").unwrap_err();
        assert!(error[0].contains("not a screen or a piece"), "{error:?}");
        let error = skin(".a { gap: 1px; }\n@layout card {\n<row>\n}").unwrap_err();
        assert_eq!(error, ["@layout card, line 3: <row> is never closed"]);
    }

    #[test]
    fn imports_fonts_and_pictures_come_from_the_skin_folder() {
        let dir = std::env::temp_dir().join(format!("fluxa-skin-assets-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("css")).unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        write(
            "manifest.json",
            r#"{"schemaVersion":1,"id":"art","name":"A","version":"1.0.0","theme":"css/main.css"}"#,
        );
        write(
            "css/main.css",
            "@import \"more.css\";\n@font-face { font-family: 'Own'; src: url(../own.ttf); font-weight: bold; }\n.card { background-image: url(../back.png); }\n",
        );
        write("css/more.css", ".chip { gap: 4px; }\n");
        write("own.ttf", "font");
        write("back.png", "image");
        let skin = load_skin(&dir, None).unwrap();
        let theme = skin.theme().unwrap();
        assert!(theme.contains(".chip") && theme.contains("url(\"file://") && !theme.contains("@font-face"));
        assert_eq!((skin.fonts()[0].family.as_str(), skin.fonts()[0].weight), ("Own", Some(700.0)));
        assert_eq!(skin.theme_place(2), Some(("css/main.css", 1)));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
