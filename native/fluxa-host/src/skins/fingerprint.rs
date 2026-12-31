use super::*;

pub(super) const FINGERPRINT_CARDS: usize = 60;

pub(super) fn hash_json(value: &Value, hasher: &mut impl Hasher) {
    match value {
        Value::Null => 0u8.hash(hasher),
        Value::Bool(flag) => (1u8, *flag).hash(hasher),
        Value::Number(number) => (2u8, number.as_f64().map(f64::to_bits)).hash(hasher),
        Value::String(text) => (3u8, text).hash(hasher),
        Value::Array(items) => {
            (4u8, items.len()).hash(hasher);
            for item in items {
                hash_json(item, hasher);
            }
        }
        Value::Object(map) => {
            (5u8, map.len()).hash(hasher);
            for (key, item) in map {
                key.hash(hasher);
                hash_json(item, hasher);
            }
        }
    }
}

pub(super) fn json_key(value: &Value) -> u64 {
    let mut hasher = fluxa_ui::FastHasher::default();
    hash_json(value, &mut hasher);
    hasher.finish()
}

pub(super) fn rows_key(rows: &[fluxa_ui::HomeRow]) -> u64 {
    let mut hasher = fluxa_ui::FastHasher::default();
    for row in rows {
        (&row.id, &row.title, row.cards.len()).hash(&mut hasher);
        hash_cards(row.cards.iter().take(FINGERPRINT_CARDS), &mut hasher);
    }
    hasher.finish()
}

pub(super) fn home_cards_key(home: &HomeModel) -> u64 {
    let mut hasher = fluxa_ui::FastHasher::default();
    home.rows.digest(|rows| rows_key(rows)).hash(&mut hasher);
    home.cards.len().hash(&mut hasher);
    hash_cards(home.cards.iter(), &mut hasher);
    hasher.finish()
}

fn hash_cards<'a>(
    cards: impl Iterator<Item = &'a fluxa_ui::HomeCard>,
    hasher: &mut fluxa_ui::FastHasher,
) {
    for card in cards {
        (
            &card.id,
            &card.title,
            &card.subtitle,
            &card.artwork_url,
            card.progress.to_bits(),
        )
            .hash(hasher);
    }
}

fn slides_key(slides: &[fluxa_ui::HomeHero]) -> u64 {
    let mut hasher = fluxa_ui::FastHasher::default();
    for hero in slides {
        (
            &hero.title,
            &hero.eyebrow,
            &hero.description,
            &hero.background_url,
            &hero.logo_url,
            &hero.item_id,
            &hero.item_type,
            &hero.trailers,
        )
            .hash(&mut hasher);
        hash_json(&hero.raw, &mut hasher);
    }
    hasher.finish()
}

pub(super) fn slides_digest(home: &HomeModel) -> u64 {
    home.hero_slides.digest(|slides| slides_key(slides))
}

pub(super) fn hero_key(home: &HomeModel) -> u64 {
    let mut hasher = fluxa_ui::FastHasher::default();
    (
        &home.language,
        home.playback_unavailable.is_some(),
        home.hero_slides.len(),
    )
        .hash(&mut hasher);
    slides_digest(home).hash(&mut hasher);
    for resume in fluxa_ui::hero_resumes(home)
        .into_iter()
        .take(home.hero_slides.len())
    {
        resume
            .map(|card| {
                (
                    card.progress.to_bits(),
                    fluxa_ui::resume_episode(card),
                    card.raw.get("lastEpisodeName").and_then(Value::as_str),
                )
            })
            .hash(&mut hasher);
    }
    hasher.finish()
}

pub(super) fn manager_fingerprint(hasher: &mut impl Hasher) {
    if let Ok(slot) = ACTIVE.read() {
        slot.as_ref().map(|skin| &skin.manifest.id).hash(hasher);
    }
    if let Ok(manager) = MANAGER.lock() {
        (
            &manager.installed,
            &manager.allowed,
            &manager.message,
            manager.busy,
            manager.generation,
        )
            .hash(hasher);
    }
}

pub(super) fn fingerprint(
    screen: &str,
    skin: &Skin,
    home: &HomeModel,
    settings: &SettingsModel,
    rail: bool,
    extra: &(u64, u64, u64),
    scripts: u64,
) -> u64 {
    let mut hasher = fluxa_ui::FastHasher::default();
    (screen, &skin.manifest.id, &skin.manifest.version).hash(&mut hasher);
    (
        &home.title,
        &home.eyebrow,
        &home.description,
        &home.background_url,
        &home.logo_url,
        &home.item_id,
        &home.profile_name,
        &home.profile_avatar_url,
        home.is_loading,
        home.show_hero_section,
    )
        .hash(&mut hasher);
    std::mem::discriminant(&home.form_factor).hash(&mut hasher);
    home.hero_pinned().hash(&mut hasher);
    extra.hash(&mut hasher);
    scripts.hash(&mut hasher);
    home_cards_key(home).hash(&mut hasher);
    settings.values.digest(json_key).hash(&mut hasher);
    (
        settings.active_section,
        settings.section_open,
        settings.page_open,
    )
        .hash(&mut hasher);
    rail.hash(&mut hasher);
    manager_fingerprint(&mut hasher);
    hasher.finish()
}

#[derive(Clone, Copy)]
pub(crate) enum Extra<'a> {
    None,
    Profiles(&'a fluxa_ui::ProfilesModel),
    Player(&'a fluxa_ui::PlayerModel),
    Folder(&'a fluxa_ui::FolderModel, usize),
    Guide(&'a fluxa_ui::GuideModel),
    Welcome(&'a fluxa_ui::WelcomeModel),
    Menu(&'a crate::menus::card_menu::MenuView),
    Search(&'a Value),
    Toast(&'a str),
    PlayerToast(&'a Value),
    Tip(&'a fluxa_ui::HoverTip),
    Inspector(&'a Value),
    Update(&'a str),
    WhatsNew(&'a Value),
    Window(bool),
    Trailer(&'a Value),
    Mini(&'a fluxa_ui::PlayerModel),
    Watch(&'a fluxa_ui::WatchTogetherModel),
    Modal,
    Dialog(&'a Value),
    Sources(&'a fluxa_ui::PlayerModel),
    Recommendations(&'a fluxa_ui::PlayerModel),
}

impl<'a> Extra<'a> {
    pub(crate) fn for_route(
        route: Route,
        folder: &'a fluxa_ui::FolderModel,
        tab: usize,
        guide: &'a fluxa_ui::GuideModel,
    ) -> Self {
        if route == Route::Folder {
            Self::Folder(folder, tab)
        } else if route == Route::Live {
            Self::Guide(guide)
        } else {
            Self::None
        }
    }
}
