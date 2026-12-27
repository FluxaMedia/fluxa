use crate::*;
use fluxa_ui::{
    SUBTITLE_FONT_ADD, SUBTITLE_FONT_DEFAULT, SUBTITLE_FONT_KEY, SUBTITLE_FONT_REMOVE, localized,
};
use skrifa::raw::{FileRef, FontRef, TableProvider, types::NameId};
use skrifa::{MetadataProvider, string::StringId};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

const MAX_BYTES: u64 = 100 * 1024 * 1024;
const WINDOWS_PLATFORM: u16 = 3;
const ENGLISH_US: u16 = 0x409;

pub struct PickedFont {
    pub path: PathBuf,
    pub temporary: bool,
}

pub type FontPicker = Arc<dyn Fn() -> Result<Option<PickedFont>, String> + Send + Sync>;

#[derive(Clone, Serialize, Deserialize)]
struct Font {
    name: String,
    folder: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Problem {
    Picker,
    Invalid,
    TooLarge,
    Unsaved,
}

impl Problem {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Picker => "settings.subtitle_font_no_picker",
            Self::Invalid => "settings.subtitle_font_invalid",
            Self::TooLarge => "settings.subtitle_font_too_large",
            Self::Unsaved => "settings.subtitle_font_unsaved",
        }
    }
}

#[derive(Default)]
pub(crate) struct State {
    root: Option<PathBuf>,
    fonts: Vec<Font>,
    picker: Option<FontPicker>,
    job: Option<Receiver<Result<Option<Font>, Problem>>>,
    resume: bool,
    requests: Arc<Requests>,
}

#[derive(Default)]
struct Requests {
    wanted: AtomicBool,
    reply: Mutex<Option<Sender<Result<Option<PickedFont>, String>>>>,
}

impl Requests {
    fn ask(&self) -> Result<Option<PickedFont>, String> {
        let (reply, answer) = channel();
        *self.reply.lock().map_err(|error| error.to_string())? = Some(reply);
        self.wanted.store(true, Ordering::Release);
        answer.recv().unwrap_or(Ok(None))
    }

    fn answer(&self, picked: Result<Option<PickedFont>, String>) {
        if let Some(reply) = self.reply.lock().ok().and_then(|mut reply| reply.take()) {
            let _ = reply.send(picked);
        }
    }
}

impl State {
    pub(crate) fn folder(&self, name: &str) -> Option<PathBuf> {
        let font = self.fonts.iter().find(|font| font.name == name)?;
        Some(self.root.as_ref()?.join(&font.folder))
    }

    fn index(&self) -> Option<PathBuf> {
        Some(self.root.as_ref()?.join("fonts.json"))
    }

    fn save(&self) -> Option<()> {
        let index = self.index()?;
        let draft = index.with_extension("tmp");
        std::fs::write(&draft, serde_json::to_vec(&self.fonts).ok()?).ok()?;
        std::fs::rename(draft, index).ok()
    }

    fn publish(&self) {
        fluxa_ui::set_subtitle_fonts(
            self.fonts.iter().map(|font| font.name.as_str()),
            self.picker.is_some(),
        );
    }

    fn keep(&mut self, font: Font) -> bool {
        if self.fonts.iter().any(|known| known.name == font.name) {
            return true;
        }
        let before = self.fonts.clone();
        self.fonts.push(font);
        self.fonts.sort_by_key(|font| font.name.to_lowercase());
        let saved = self.save().is_some();
        if !saved {
            self.fonts = before;
        }
        saved
    }
}

pub(crate) fn start(state: &mut RendererState, data_dir: &Path) {
    let root = data_dir.join("subtitle-fonts");
    let fonts = &mut state.subtitle_fonts;
    fonts.fonts = std::fs::read(root.join("fonts.json"))
        .ok()
        .and_then(|index| serde_json::from_slice::<Vec<Font>>(&index).ok())
        .unwrap_or_default();
    fonts.fonts.retain(|font| root.join(&font.folder).is_dir());
    fonts.root = Some(root);
    fonts.publish();
}

pub(crate) fn busy(state: &RendererState) -> bool {
    state.subtitle_fonts.job.is_some()
}

pub(crate) fn run_choices(state: &mut RendererState) {
    let actions = &mut state.pending_native_actions;
    let before = actions.len();
    actions.retain(|action| {
        !matches!(action, NativeAction::SettingsChange { key, value }
            if key == SUBTITLE_FONT_KEY && value == SUBTITLE_FONT_ADD)
    });
    if actions.len() < before {
        add(state);
    }
}

pub(crate) fn ask_which_to_remove(state: &mut RendererState, anchor: Pos2) {
    let title = localized("settings.subtitle_font_remove", state.settings.language());
    let options = state
        .subtitle_fonts
        .fonts
        .iter()
        .map(|font| (font.name.clone(), font.name.clone()))
        .collect();
    crate::menus::card_menu::open_choice(
        state,
        fluxa_ui::ChoiceRequest {
            key: SUBTITLE_FONT_REMOVE.to_owned(),
            title,
            options,
            selected: String::new(),
        },
    );
    if let Some(menu) = state.card_menu.as_mut() {
        menu.anchor = anchor;
    }
}

pub(crate) fn add(state: &mut RendererState) {
    if busy(state) {
        return;
    }
    let fonts = &mut state.subtitle_fonts;
    let (Some(picker), Some(root)) = (fonts.picker.clone(), fonts.root.clone()) else {
        return;
    };
    let (done, job) = channel();
    fonts.job = Some(job);
    std::thread::spawn(move || {
        let outcome = match picker() {
            Ok(Some(picked)) => {
                let font = import(&root, &picked.path);
                if picked.temporary {
                    let _ = std::fs::remove_file(&picked.path);
                }
                font.map(Some)
            }
            Ok(None) => Ok(None),
            Err(error) => {
                host_log(format!("font picker failed: {error}"));
                Err(Problem::Picker)
            }
        };
        let _ = done.send(outcome);
    });
    if crate::playback::player::hold_for_picker(state) {
        state.subtitle_fonts.resume = true;
    }
}

pub(crate) fn poll(state: &mut RendererState) {
    let outcome = match state.subtitle_fonts.job.as_ref().map(Receiver::try_recv) {
        None | Some(Err(TryRecvError::Empty)) => return,
        Some(Ok(outcome)) => outcome,
        Some(Err(TryRecvError::Disconnected)) => Err(Problem::Unsaved),
    };
    state.subtitle_fonts.job = None;
    let problem = match outcome {
        Ok(None) => None,
        Ok(Some(font)) => {
            let name = font.name.clone();
            if state.subtitle_fonts.keep(font) {
                state.subtitle_fonts.publish();
                crate::playback::player::use_new_subtitle_font(state, &name);
                None
            } else {
                Some(Problem::Unsaved)
            }
        }
        Err(problem) => Some(problem),
    };
    if let Some(problem) = problem
        && !crate::playback::player::show_font_problem(state, problem.key())
    {
        crate::state::sync::show_notice(state, problem.key());
    }
    if std::mem::take(&mut state.subtitle_fonts.resume) {
        crate::playback::player::resume_after_picker(state);
    }
}

pub(crate) fn remove(state: &mut RendererState, name: &str) {
    let folder = state.subtitle_fonts.folder(name);
    if state.settings.str_value(SUBTITLE_FONT_KEY) == Some(name) {
        crate::playback::player::set_subtitle_font(state, SUBTITLE_FONT_DEFAULT);
    }
    state.subtitle_fonts.fonts.retain(|font| font.name != name);
    if state.subtitle_fonts.save().is_none() {
        host_log("could not save the subtitle font list");
    }
    state.subtitle_fonts.publish();
    if let Some(folder) = folder
        && let Err(error) = std::fs::remove_dir_all(folder)
    {
        host_log(format!("could not delete a subtitle font: {error}"));
    }
}

fn hashed(value: impl Hash) -> String {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn import(root: &Path, source: &Path) -> Result<Font, Problem> {
    let size = std::fs::metadata(source)
        .map_err(|_| Problem::Invalid)?
        .len();
    if size > MAX_BYTES {
        return Err(Problem::TooLarge);
    }
    let data = std::fs::read(source).map_err(|_| Problem::Invalid)?;
    let name = family(&data).ok_or(Problem::Invalid)?;
    let folder = hashed(&name);
    let extension = match data.get(..4) {
        Some(b"ttcf") => "ttc",
        Some(b"OTTO") => "otf",
        _ => "ttf",
    };
    let directory = root.join(&folder);
    let target = directory.join(format!("{}.{extension}", hashed(&data)));
    let draft = root.join("incoming.tmp");
    let stored = std::fs::create_dir_all(&directory)
        .and_then(|()| std::fs::write(&draft, &data))
        .and_then(|()| std::fs::rename(&draft, target));
    if stored.is_err() {
        let _ = std::fs::remove_file(draft);
        let _ = std::fs::remove_dir(directory);
        return Err(Problem::Unsaved);
    }
    Ok(Font { name, folder })
}

fn family(data: &[u8]) -> Option<String> {
    let faces = match FileRef::new(data).ok()? {
        FileRef::Font(face) => vec![face],
        FileRef::Collection(faces) => faces.iter().collect::<Result<_, _>>().ok()?,
    };
    if !faces.iter().all(|face| is_whole(face, data.len())) {
        return None;
    }
    family_name(faces.first()?)
}

fn is_whole(face: &FontRef, size: usize) -> bool {
    let complete = face
        .table_directory()
        .table_records()
        .iter()
        .all(|table| table.offset() as usize + table.length() as usize <= size);
    let outlines = face.outline_glyphs();
    complete
        && face
            .charmap()
            .mappings()
            .any(|(_, glyph)| outlines.get(glyph).is_some())
}

fn family_name(face: &FontRef) -> Option<String> {
    let names = face.name().ok()?;
    let windows: Vec<_> = names
        .name_record()
        .iter()
        .filter(|record| {
            record.platform_id() == WINDOWS_PLATFORM && record.name_id() == NameId::FAMILY_NAME
        })
        .collect();
    windows
        .iter()
        .find(|record| record.language_id() == ENGLISH_US)
        .or(windows.first())
        .and_then(|record| Some(record.string(names.string_data()).ok()?.to_string()))
        .or_else(|| {
            Some(
                face.localized_strings(StringId::FAMILY_NAME)
                    .english_or_first()?
                    .to_string(),
            )
        })
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

impl FluxaHost {
    pub fn set_font_picker(&self, picker: FontPicker) {
        self.peek(|state| {
            state.subtitle_fonts.picker = Some(picker);
            state.subtitle_fonts.publish();
        });
    }

    pub fn offer_font_requests(&self) {
        let Some(requests) = self.peek(|state| state.subtitle_fonts.requests.clone()) else {
            return;
        };
        self.set_font_picker(Arc::new(move || requests.ask()));
    }

    pub fn take_font_request(&self) -> bool {
        self.peek(|state| {
            state
                .subtitle_fonts
                .requests
                .wanted
                .swap(false, Ordering::AcqRel)
        })
        .unwrap_or(false)
    }

    pub fn font_picked(&self, path: Option<PathBuf>) {
        self.answer_font_request(Ok(path.map(|path| PickedFont {
            path,
            temporary: true,
        })));
    }

    pub fn font_pick_failed(&self, error: String) {
        self.answer_font_request(Err(error));
    }

    fn answer_font_request(&self, picked: Result<Option<PickedFont>, String>) {
        if let Some(requests) = self.with_state(|state| state.subtitle_fonts.requests.clone()) {
            requests.answer(picked);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &[u8] = include_bytes!("../../../fluxa-ui/fonts/manrope_regular.ttf");

    fn root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("fluxa-fonts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn import_bytes(root: &Path, data: &[u8]) -> Result<Font, Problem> {
        let source = root.join("source");
        std::fs::write(&source, data).unwrap();
        import(root, &source)
    }

    #[test]
    fn broken_files_are_refused_without_leaving_anything_behind() {
        let root = root("broken");
        for data in [&b"hello"[..], &[], &REAL[..REAL.len() / 2]] {
            assert_eq!(import_bytes(&root, data).err(), Some(Problem::Invalid));
        }
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_same_file_added_twice_is_kept_once() {
        let root = root("twice");
        let first = import_bytes(&root, REAL).unwrap();
        let second = import_bytes(&root, REAL).unwrap();
        assert_eq!(first.folder, second.folder);
        assert_eq!(
            std::fs::read_dir(root.join(first.folder)).unwrap().count(),
            1
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
