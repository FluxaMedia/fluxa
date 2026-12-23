use super::*;

type Identity = [usize; 6];

type Known = Mutex<Vec<(Identity, u64)>>;

static DETAIL: Known = Mutex::new(Vec::new());
static CALENDAR: Known = Mutex::new(Vec::new());
static FOLDER: Known = Mutex::new(Vec::new());

const KEPT: usize = 4;

fn remember(known: &Known, identity: Identity, content: u64) {
    if let Ok(mut known) = known.lock() {
        known.retain(|(other, _)| *other != identity);
        known.push((identity, content));
        if known.len() > KEPT {
            known.remove(0);
        }
    }
}

fn content(known: &Known, identity: Identity, hash: impl FnOnce() -> u64) -> u64 {
    let found = known.lock().ok().and_then(|known| {
        known
            .iter()
            .find(|(other, _)| *other == identity)
            .map(|(_, content)| *content)
    });
    found.unwrap_or_else(|| {
        let content = hash();
        remember(known, identity, content);
        content
    })
}

fn detail_identity(detail: &fluxa_ui::DetailModel) -> Identity {
    [
        detail.id.as_ptr() as usize,
        detail.title.as_ptr() as usize,
        detail.episodes.as_ptr() as usize,
        detail.episodes.len(),
        detail.similar.as_ptr() as usize,
        detail.cast.as_ptr() as usize,
    ]
}

fn calendar_identity(calendar: &fluxa_ui::CalendarModel) -> Identity {
    [
        calendar.entries.as_ptr() as usize,
        calendar.entries.len(),
        calendar.language.as_ptr() as usize,
        calendar.year as usize,
        calendar.month as usize,
        usize::from(calendar.is_loading),
    ]
}

fn folder_identity(folder: &fluxa_ui::FolderModel) -> Identity {
    [
        folder.id.as_ptr() as usize,
        folder.title.as_ptr() as usize,
        folder.tabs.as_ptr() as usize,
        folder.tabs.len(),
        folder.language.as_ptr() as usize,
        0,
    ]
}

fn detail_content(detail: &fluxa_ui::DetailModel) -> u64 {
    json_key(&fluxa_ui::detail_data(detail))
}

fn calendar_content(calendar: &fluxa_ui::CalendarModel) -> u64 {
    json_key(&fluxa_ui::calendar_data(calendar))
}

fn folder_content(folder: &fluxa_ui::FolderModel) -> u64 {
    let mut hasher = fluxa_ui::FastHasher::default();
    json_key(&fluxa_ui::folder_data(folder, 0)).hash(&mut hasher);
    for tab in &folder.tabs {
        (&tab.label, &tab.type_label, tab.loading, &tab.error).hash(&mut hasher);
        hash_json(
            &serde_json::to_value(&tab.cards).unwrap_or_default(),
            &mut hasher,
        );
    }
    hasher.finish()
}

pub(crate) fn prepare_light(
    detail: &fluxa_ui::DetailModel,
    calendar: &fluxa_ui::CalendarModel,
    folder: &fluxa_ui::FolderModel,
    settings: &SettingsModel,
) {
    settings.values.digest(json_key);
    if !detail.id.is_empty() {
        remember(&DETAIL, detail_identity(detail), detail_content(detail));
    }
    remember(
        &CALENDAR,
        calendar_identity(calendar),
        calendar_content(calendar),
    );
    if !folder.id.is_empty() {
        remember(&FOLDER, folder_identity(folder), folder_content(folder));
    }
}

pub(super) fn detail_key(detail: &fluxa_ui::DetailModel) -> u64 {
    let mut hasher = fluxa_ui::FastHasher::default();
    content(&DETAIL, detail_identity(detail), || detail_content(detail)).hash(&mut hasher);
    (
        &detail.id,
        detail.selected_season,
        &detail.selected_trailer_kind,
        detail.trailer.is_some(),
        detail.watched,
    )
        .hash(&mut hasher);
    detail
        .resume
        .as_ref()
        .map(|card| {
            (
                fluxa_ui::resume_episode(card),
                card.raw.get("lastEpisodeName").and_then(Value::as_str),
                card.raw.get("timeOffset").and_then(Value::as_f64).map(f64::to_bits),
            )
        })
        .hash(&mut hasher);
    hasher.finish()
}

pub(super) fn calendar_key(calendar: &fluxa_ui::CalendarModel) -> u64 {
    let mut hasher = fluxa_ui::FastHasher::default();
    content(&CALENDAR, calendar_identity(calendar), || {
        calendar_content(calendar)
    })
    .hash(&mut hasher);
    calendar.selected_day.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn folder_key(folder: &fluxa_ui::FolderModel, tab: usize) -> u64 {
    let mut hasher = fluxa_ui::FastHasher::default();
    content(&FOLDER, folder_identity(folder), || folder_content(folder)).hash(&mut hasher);
    tab.hash(&mut hasher);
    hasher.finish()
}
