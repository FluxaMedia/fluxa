use super::*;

mod calendar;
mod cards;
mod detail;
mod discover;
mod downloads;
mod folder;
mod home_snapshot;
mod library;
#[derive(Clone, Debug, PartialEq)]
pub struct HoverTip {
    pub rect: Rect,
    pub text: String,
}

pub use calendar::*;
pub(crate) use cards::*;
pub use detail::*;
pub use discover::*;
pub use downloads::*;
pub use folder::*;
pub use home_snapshot::*;
pub use library::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiFormFactor {
    Mobile,
    #[default]
    Desktop,
    Tv,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiPlatform {
    Android,
    Ios,
    Tvos,
    Windows,
    Macos,
    #[default]
    Linux,
    Web,
    Webos,
}

impl UiPlatform {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "android" => Self::Android,
            "ios" => Self::Ios,
            "tvos" => Self::Tvos,
            "windows" => Self::Windows,
            "macos" => Self::Macos,
            "linux" => Self::Linux,
            "web" => Self::Web,
            "webos" => Self::Webos,
            _ => return None,
        })
    }

    pub fn is_apple(self) -> bool {
        matches!(self, Self::Ios | Self::Tvos | Self::Macos)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeClass {
    Compact,
    Medium,
    Expanded,
}

#[derive(Clone, Copy, Debug)]
pub struct AnimatedTexture {
    pub texture: TextureId,
    /// Normalized atlas coordinates for the currently displayed frame.
    pub uv: Rect,
    pub image_size: [u32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub form_factor: UiFormFactor,
    pub platform: UiPlatform,
    /// Bottom safe-drawing inset reported by the platform host, in logical dp.
    pub safe_bottom: f32,
    pub safe_top: f32,
    pub safe_left: f32,
    pub safe_right: f32,
    /// Vertical content offset supplied by the platform input adapter.
    /// Headers and navigation remain fixed while the screen body scrolls.
    pub scroll_y: f32,
    pub keyboard: f32,
    pub nav_lead: f32,
    pub side_inset: f32,
}

impl Viewport {
    pub fn new(width: u32, height: u32, form_factor: UiFormFactor) -> Self {
        let inset = crate::widgets::sidebar::side_inset(width as f32, form_factor);
        Self {
            width: width as f32 - inset,
            side_inset: inset,
            height: height as f32,
            form_factor,
            platform: UiPlatform::default(),
            safe_bottom: Self::min_safe(form_factor).bottom,
            safe_top: Self::min_safe(form_factor).top,
            safe_left: Self::min_safe(form_factor).left,
            safe_right: Self::min_safe(form_factor).right,
            scroll_y: 0.0,
            keyboard: 0.0,
            nav_lead: 0.0,
        }
    }

    pub fn with_nav_lead(mut self, lead: f32) -> Self {
        self.nav_lead = lead.max(0.0);
        self
    }

    fn min_safe(form_factor: UiFormFactor) -> crate::geometry::flex::Insets {
        if form_factor == UiFormFactor::Tv {
            crate::geometry::flex::Insets::xy(48.0, 27.0)
        } else {
            crate::geometry::flex::Insets::default()
        }
    }

    pub fn with_safe_area(mut self, top: f32, left: f32, right: f32) -> Self {
        let floor = Self::min_safe(self.form_factor);
        let clean = |value: f32, floor: f32| {
            if value.is_finite() {
                value.max(floor)
            } else {
                floor
            }
        };
        self.safe_top = clean(top, floor.top);
        self.safe_left = clean(left, floor.left);
        self.safe_right = clean(right, floor.right);
        self
    }

    pub(crate) fn safe_area(&self) -> crate::geometry::flex::Insets {
        crate::geometry::flex::Insets {
            left: if self.side_inset > 0.0 {
                self.safe_left
                    .min(crate::vars::px("navigation-rail-content-gap"))
            } else {
                self.safe_left
            },
            top: self.safe_top,
            right: self.safe_right,
            bottom: self.safe_bottom,
        }
    }

    pub fn with_safe_bottom(mut self, inset: f32) -> Self {
        let floor = Self::min_safe(self.form_factor).bottom;
        self.safe_bottom = if inset.is_finite() {
            inset.max(floor)
        } else {
            floor
        };
        self
    }

    pub fn with_keyboard(mut self, inset: f32) -> Self {
        self.keyboard = inset.clamp(0.0, self.height);
        self.height -= self.keyboard;
        self
    }

    pub fn with_platform(mut self, platform: UiPlatform) -> Self {
        self.platform = platform;
        self
    }

    pub fn with_scroll_y(mut self, offset: f32) -> Self {
        self.scroll_y = if offset.is_finite() {
            offset.max(0.0)
        } else {
            0.0
        };
        self
    }

    pub fn size_class(self) -> SizeClass {
        if self.is_tv() {
            SizeClass::Expanded
        } else if self.width < 600.0 {
            SizeClass::Compact
        } else if self.width < 840.0 {
            SizeClass::Medium
        } else {
            SizeClass::Expanded
        }
    }

    pub fn is_compact(self) -> bool {
        self.size_class() == SizeClass::Compact
    }

    pub fn is_phone(self) -> bool {
        self.form_factor == UiFormFactor::Mobile && self.is_compact()
    }

    pub fn is_tablet(self) -> bool {
        self.form_factor == UiFormFactor::Mobile && !self.is_compact()
    }

    pub fn is_tv(self) -> bool {
        self.form_factor == UiFormFactor::Tv
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct HomeModel {
    #[serde(rename = "isLoading")]
    pub is_loading: bool,
    #[serde(skip)]
    pub arrived: bool,
    #[serde(rename = "pendingFeeds")]
    pub pending_feeds: u32,
    #[serde(rename = "continuePending")]
    pub continue_pending: bool,
    pub title: String,
    pub eyebrow: String,
    pub description: String,
    #[serde(rename = "backgroundUrl")]
    pub background_url: Option<String>,
    #[serde(rename = "logoUrl")]
    pub logo_url: Option<String>,
    #[serde(rename = "profileAvatarUrl")]
    pub profile_avatar_url: Option<String>,
    #[serde(rename = "profileName")]
    pub profile_name: Option<String>,
    #[serde(skip)]
    pub playback_unavailable: Option<String>,
    #[serde(skip)]
    pub notice: Option<(String, f32)>,
    #[serde(skip)]
    pub hover_tip: Option<HoverTip>,
    #[serde(rename = "itemId")]
    pub item_id: Option<String>,
    #[serde(rename = "itemType")]
    pub item_type: Option<String>,
    #[serde(rename = "heroSlides")]
    pub hero_slides: crate::Memo<Vec<HomeHero>>,
    #[serde(rename = "showHeroSection")]
    pub show_hero_section: bool,
    #[serde(rename = "gifAutoplayEnabled")]
    pub gif_autoplay_enabled: bool,
    pub cards: std::sync::Arc<[HomeCard]>,
    #[serde(skip)]
    pub resume_ids: std::sync::Arc<std::collections::HashMap<String, usize>>,
    #[serde(skip_serializing)]
    pub rows: crate::Memo<Vec<HomeRow>>,
    #[serde(rename = "formFactor")]
    pub form_factor: UiFormFactorJson,
    #[serde(skip)]
    pub platform: UiPlatform,
    #[serde(skip)]
    pub scroll_offset: f32,
    #[serde(skip)]
    pub top_inset: f32,
    #[serde(skip)]
    pub hero_poster: bool,
    #[serde(skip)]
    pub category_bar: bool,
    #[serde(skip)]
    pub categories: Vec<crate::HomeCategory>,
    #[serde(skip)]
    pub active_category: crate::HomeCategory,
    #[serde(skip)]
    pub row_scroll_offsets: Vec<f32>,
    pub pane_scroll_offsets: Vec<f32>,
    #[serde(skip)]
    pub trailer: Option<HeroTrailer>,
    #[serde(skip)]
    pub poster_trailer: Option<HeroTrailer>,
    pub trailer_sound: bool,
    #[serde(skip)]
    pub follow_focus_hero: bool,
    pub hero_color_background: bool,
    #[serde(skip)]
    pub hero_open: bool,
    #[serde(skip)]
    pub focus_driven: bool,
    #[serde(skip)]
    pub glide_scroll: bool,
    #[serde(skip)]
    pub focus_card: Option<String>,
    pub hero_card: Option<String>,
    #[serde(skip)]
    pub expanded_posters: bool,
    #[serde(skip)]
    pub expanded_posters_delay: f64,
    #[serde(skip)]
    pub poster_hover_preview: bool,
    #[serde(skip)]
    pub hover_preview_delay: f64,
    #[serde(skip)]
    pub poster_lift: bool,
    #[serde(skip)]
    pub expanded_node: Option<u64>,
    #[serde(skip)]
    pub language: String,
    #[serde(skip)]
    pub(crate) artwork_signature: OnceLock<u64>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct HomeHero {
    pub title: String,
    pub eyebrow: String,
    pub description: String,
    #[serde(rename = "backgroundUrl")]
    pub background_url: Option<String>,
    #[serde(rename = "logoUrl")]
    pub logo_url: Option<String>,
    #[serde(rename = "itemId")]
    pub item_id: Option<String>,
    #[serde(rename = "itemType")]
    pub item_type: Option<String>,
    pub trailers: Vec<String>,
    #[serde(skip)]
    pub raw: serde_json::Value,
    #[serde(skip)]
    pub badges: Vec<crate::SourceBadge>,
}

#[derive(Clone, Debug)]
pub struct HeroTrailer {
    pub item_id: String,
    pub texture: Option<crate::gfx::TextureId>,
    pub finished: bool,
    pub subtitle: Option<String>,
}

impl Default for HomeModel {
    fn default() -> Self {
        Self {
            is_loading: false,
            arrived: false,
            pending_feeds: 0,
            continue_pending: false,
            title: "Recommended".to_owned(),
            eyebrow: "Featured title".to_owned(),
            description: "Your connected catalogs will appear here.".to_owned(),
            resume_ids: Default::default(),
            cards: vec![
                HomeCard {
                    title: "Bleach".to_owned(),
                    subtitle: "S1:E1".to_owned(),
                    progress: 0.34,
                    ..Default::default()
                },
                HomeCard {
                    title: "Deadpool".to_owned(),
                    subtitle: "22 min left".to_owned(),
                    progress: 0.43,
                    ..Default::default()
                },
            ]
            .into(),
            ..Self::default_empty()
        }
    }
}

impl HomeModel {
    pub fn index_resumes(&mut self) {
        let mut ids = std::collections::HashMap::new();
        for (index, card) in self.cards.iter().enumerate() {
            if card.row_kind != HomeRowKind::Continue {
                continue;
            }
            if let Some(id) = card.id.as_deref() {
                ids.entry(id.to_owned()).or_insert(index);
            }
        }
        self.resume_ids = std::sync::Arc::new(ids);
    }

    pub(crate) fn default_empty() -> Self {
        Self {
            is_loading: false,
            arrived: false,
            pending_feeds: 0,
            continue_pending: false,
            title: String::new(),
            eyebrow: String::new(),
            description: String::new(),
            background_url: None,
            logo_url: None,
            profile_avatar_url: None,
            profile_name: None,
            playback_unavailable: None,
            notice: None,
            hover_tip: None,
            item_id: None,
            item_type: None,
            hero_slides: Vec::new().into(),
            show_hero_section: true,
            gif_autoplay_enabled: true,
            resume_ids: Default::default(),
            cards: Default::default(),
            rows: Vec::new().into(),
            form_factor: UiFormFactorJson::Desktop,
            platform: UiPlatform::default(),
            scroll_offset: 0.0,
            top_inset: 0.0,
            hero_poster: false,
            category_bar: false,
            categories: Vec::new(),
            active_category: crate::HomeCategory::Home,
            row_scroll_offsets: Vec::new(),
            pane_scroll_offsets: Vec::new(),
            trailer: None,
            poster_trailer: None,
            trailer_sound: false,
            follow_focus_hero: false,
            hero_color_background: false,
            hero_open: false,
            focus_driven: false,
            glide_scroll: false,
            focus_card: None,
            hero_card: None,
            expanded_posters: false,
            expanded_posters_delay: 1.0,
            poster_hover_preview: true,
            hover_preview_delay: 0.5,
            poster_lift: false,
            expanded_node: None,
            language: "en".to_owned(),
            artwork_signature: OnceLock::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UiFormFactorJson {
    Mobile,
    #[default]
    Desktop,
    Tv,
}

impl From<UiFormFactorJson> for UiFormFactor {
    fn from(value: UiFormFactorJson) -> Self {
        match value {
            UiFormFactorJson::Mobile => Self::Mobile,
            UiFormFactorJson::Desktop => Self::Desktop,
            UiFormFactorJson::Tv => Self::Tv,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct HomeRow {
    pub id: Option<String>,
    pub title: String,
    #[serde(rename = "typeLabel")]
    pub type_label: Option<String>,
    pub cards: std::sync::Arc<[HomeCard]>,
    pub kind: HomeRowKind,
    pub pending: bool,
    #[serde(rename = "canLoadMore")]
    pub can_load_more: bool,
    /// Source catalog metadata needed to request the next page without
    /// depending on a platform-specific Home implementation.
    #[serde(skip)]
    pub catalog_page: Option<std::sync::Arc<serde_json::Value>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HomeRowKind {
    Continue,
    #[default]
    Poster,
    Collection,
}

#[derive(Clone, Debug, Default)]
pub enum CardRaw {
    #[default]
    Empty,
    Owned(std::sync::Arc<serde_json::Value>),
    Item {
        row: std::sync::Arc<serde_json::Value>,
        key: &'static str,
        index: usize,
    },
}

impl CardRaw {
    pub fn item(row: &std::sync::Arc<serde_json::Value>, index: usize) -> Self {
        Self::at(row, "items", index)
    }

    pub fn at(holder: &std::sync::Arc<serde_json::Value>, key: &'static str, index: usize) -> Self {
        Self::Item {
            row: std::sync::Arc::clone(holder),
            key,
            index,
        }
    }

    pub fn cloned(&self) -> serde_json::Value {
        (**self).clone()
    }

    pub fn to_mut(&mut self) -> &mut serde_json::Value {
        if !matches!(self, Self::Owned(_)) {
            *self = Self::Owned(std::sync::Arc::new((**self).clone()));
        }
        match self {
            Self::Owned(value) => std::sync::Arc::make_mut(value),
            _ => unreachable!(),
        }
    }
}

impl Serialize for CardRaw {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (**self).serialize(serializer)
    }
}

impl From<serde_json::Value> for CardRaw {
    fn from(value: serde_json::Value) -> Self {
        Self::Owned(std::sync::Arc::new(value))
    }
}

impl std::ops::Deref for CardRaw {
    type Target = serde_json::Value;

    fn deref(&self) -> &serde_json::Value {
        static NULL: serde_json::Value = serde_json::Value::Null;
        match self {
            Self::Empty => &NULL,
            Self::Owned(value) => value,
            Self::Item { row, key, index } => row
                .get(*key)
                .and_then(|items| items.get(*index))
                .unwrap_or(&NULL),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct HomeCard {
    pub id: Option<String>,
    #[serde(rename = "itemType")]
    pub item_type: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub progress: f32,
    #[serde(rename = "artworkUrl")]
    pub artwork_url: Option<String>,
    /// Collection-folder presentation metadata from Core. Web renders these
    /// shelves with mixed tile sizes rather than forcing every tile into a
    /// poster slot.
    #[serde(skip_deserializing, rename = "collectionShape")]
    pub collection_shape: Option<String>,
    #[serde(skip_deserializing, rename = "hideTitle")]
    pub hide_title: bool,
    #[serde(skip_deserializing, rename = "motionUrl")]
    pub motion_url: Option<String>,
    #[serde(skip_deserializing, rename = "motionEnabled")]
    pub motion_enabled: bool,
    /// Original Core item. Continue Watching cards need the resume fields
    /// (`lastVideoId`, episode numbers, offsets, etc.) when they are
    /// activated; reducing them to display-only fields loses the playback
    /// identity and incorrectly sends the user to an empty detail screen.
    #[serde(skip)]
    pub raw: CardRaw,
    #[serde(skip)]
    pub row_kind: HomeRowKind,
    #[serde(skip)]
    pub overlay: crate::widgets::poster_overlay::PosterFacts,
    #[serde(skip)]
    pub logo_url: Option<String>,
    #[serde(skip_deserializing, rename = "backdropUrl")]
    pub backdrop_url: Option<String>,
    #[serde(skip_deserializing)]
    pub meta: String,
    #[serde(skip_deserializing)]
    pub synopsis: String,
    #[serde(skip_deserializing)]
    pub trailers: Vec<String>,
    #[serde(skip)]
    pub poster_shape: Option<String>,
    #[serde(skip_deserializing)]
    pub detail: String,
    #[serde(skip_deserializing)]
    pub episodes: String,
    #[serde(skip)]
    pub upcoming: bool,
}

impl HomeCard {

}

impl HomeCard {
    pub(crate) fn is_landscape(&self) -> bool {
        crate::widgets::poster_overlay::landscape() && self.row_kind != HomeRowKind::Collection
    }

    pub(crate) fn poster_art(&self) -> Option<&str> {
        match self.is_landscape() {
            true => self.backdrop_url.as_deref().or(self.artwork_url.as_deref()),
            false => self.artwork_url.as_deref(),
        }
    }
}

impl HomeModel {
    pub fn resume_for(&self, id: &str) -> Option<&HomeCard> {
        self.cards
            .iter()
            .find(|card| card.row_kind == HomeRowKind::Continue && card.id.as_deref() == Some(id))
    }
}

pub fn resume_episode(card: &HomeCard) -> Option<(i64, i64)> {
    let number = |keys: &[&str]| keys.iter().find_map(|key| card.raw.get(*key)?.as_i64());
    Some((
        number(&["lastEpisodeSeason", "season"])?,
        number(&["lastEpisodeNumber", "episode"])?,
    ))
}

pub(crate) fn first_episode(meta: &serde_json::Value) -> Option<(i64, i64, String)> {
    let episodes = detail::detail_episodes(meta, &serde_json::Value::Null);
    let first = episodes
        .iter()
        .find(|episode| episode.season > 0)
        .or(episodes.first())?;
    Some((first.season, first.number, first.title.clone()))
}

pub fn episode_code(season: i64, number: i64, between: &str) -> String {
    match season {
        0 => format!("E{number}"),
        _ => format!("S{season}{between}E{number}"),
    }
}

pub fn numbered_episode(language: &str, season: i64, number: i64) -> String {
    if season == 0 {
        return format!("{}{number}", localized("format.episode_abbrev", language));
    }
    localized("player.next_episode_number_format", language)
        .replacen("%s", &season.to_string(), 1)
        .replacen("%s", &number.to_string(), 1)
}

pub fn play_label(
    language: &str,
    resume: Option<&HomeCard>,
    episode: Option<(i64, i64, Option<&str>)>,
) -> String {
    let action = localized(
        if resume.is_some() {
            "common.continue"
        } else {
            "common.play"
        },
        language,
    );
    let resumed = resume.and_then(|card| {
        let (season, number) = resume_episode(card)?;
        Some((
            season,
            number,
            card.raw.get("lastEpisodeName").and_then(|v| v.as_str()),
        ))
    });
    let Some((season, number, name)) = resumed.or(episode) else {
        return action;
    };
    let label = if season == 0 {
        format!("{action}: {}", numbered_episode(language, season, number))
    } else {
        localized("format.play_episode", language)
            .replacen("%s", &action, 1)
            .replacen("%s", &season.to_string(), 1)
            .replacen("%s", &number.to_string(), 1)
    };
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("{label}: {name}"),
        None => label,
    }
}

pub fn library_data(library: &LibraryModel, tab: LibraryTab) -> serde_json::Value {
    let tabs: Vec<_> = LibraryTab::ALL
        .into_iter()
        .map(|candidate| {
            serde_json::json!({
                "id": candidate.core_tab_key(),
                "key": "libraryStatus",
                "label": localized(candidate.translation_key(), &library.language),
                "selected": candidate == tab,
            })
        })
        .collect();
    let language = library.language.as_str();
    let statuses: Vec<_> = LibraryTab::ALL
        .into_iter()
        .filter(|candidate| {
            library
                .statuses
                .iter()
                .any(|status| status == candidate.core_tab_key())
        })
        .map(|candidate| {
            serde_json::json!({
                "value": candidate.core_tab_key(),
                "label": localized(candidate.translation_key(), language),
            })
        })
        .collect();
    let mut types =
        vec![serde_json::json!({"value": "all", "label": localized("auto.all", language)})];
    for (key, label) in [
        ("movie", "auto.movies"),
        ("series", "auto.series"),
        ("anime", "auto.anime"),
    ] {
        if library.types.iter().any(|kind| kind == key) {
            types.push(serde_json::json!({"value": key, "label": localized(label, language)}));
        }
    }
    let sorts: Vec<_> = [
        "tracker",
        "recent",
        "oldest",
        "title",
        "title_desc",
        "rating",
    ]
    .into_iter()
    .filter(|sort| library.sorts.is_empty() || library.sorts.iter().any(|item| item == sort))
    .map(|sort| {
        serde_json::json!({
            "value": sort,
            "label": localized(&format!("library.sort_{sort}"), language),
        })
    })
    .collect();
    let sort = if sorts
        .iter()
        .any(|item| item["value"] == library.sort_by.as_str())
    {
        library.sort_by.clone()
    } else {
        sorts
            .first()
            .and_then(|item| item["value"].as_str())
            .unwrap_or_default()
            .to_owned()
    };
    let kind = if library.content_type.is_empty() {
        "all".to_owned()
    } else {
        library.content_type.clone()
    };
    serde_json::json!({
        "downloadsOpen": library.downloads_open,
        "isEmpty": !library.downloads_open && !library.is_loading && library.cards(tab).is_empty(),
        "downloads": downloads_data(library),
        "count": library.cards(tab).len(),
        "statusOptions": statuses,
        "typeOptions": types,
        "sortOptions": sorts,
        "type": kind,
        "sort": sort,
        "query": library.query,
        "loading": library.is_loading,
        "error": library.error,
        "listView": library.list_view,
        "tab": tab.core_tab_key(),
        "tabs": tabs,
        "cards": library.cards(tab),
    })
}

pub fn downloads_data(library: &LibraryModel) -> serde_json::Value {
    let language = library.language.as_str();
    let row_json = |row: &DownloadRow| {
        let icon = match row.status {
            DownloadStatus::Downloading | DownloadStatus::Queued => "PauseFilled",
            DownloadStatus::Paused => "PlayFilled",
            _ => "Refresh",
        };
        serde_json::json!({
            "id": row.id,
            "title": row.title,
            "status": crate::widgets::components::status_label(row, language),
            "bytes": crate::widgets::components::bytes_label(row, language),
            "timing": crate::widgets::components::timing_label(row, language),
            "percent": row.percent / 100.0,
            "icon": icon,
            "thumbnail": row.thumbnail,
            "season": row.season,
            "episode": row.episode,
        })
    };
    let groups: Vec<_> = library
        .downloads
        .iter()
        .map(|group| {
            let line = localized("downloads.storage_summary", language)
                .replacen("%s", &group.rows.len().to_string(), 1)
                .replacen("%s", &format_bytes(group.bytes_done()), 1);
            serde_json::json!({
                "id": group.id,
                "title": group.title,
                "poster": group.poster,
                "line": line,
                "progress": group.active_fraction().unwrap_or(0.0),
                "active": group.active() > 0,
            })
        })
        .collect();
    let open = library.open_download_group();
    let summary = &library.downloads_summary;
    serde_json::json!({
        "groups": groups,
        "open": open.is_some(),
        "listing": library.downloads_open && open.is_none(),
        "none": library.downloads_open && library.downloads.is_empty(),
        "openTitle": open.map(|(_, group)| group.title.clone()),
        "rows": open
            .map(|(_, group)| group.rows.iter().map(row_json).collect::<Vec<_>>())
            .unwrap_or_default(),
        "speed": format!("{}/s", format_bytes(summary.speed_bps as u64)),
        "used": summary.location.as_ref().map(|info| {
            1.0 - info.free_bytes as f64 / info.total_bytes.max(1) as f64
        }),
        "location": summary.location.as_ref().map(|info| {
            localized("downloads.free_of", language)
                .replacen("%s", &format_bytes(info.free_bytes), 1)
                .replacen("%s", &format_bytes(info.total_bytes), 1)
        }),
    })
}

pub fn discover_data(discover: &DiscoverModel) -> serde_json::Value {
    let filters = crate::screens::discover::filter_options(discover);
    let options = |pairs: &[(String, String)]| {
        pairs
            .iter()
            .map(|(value, label)| serde_json::json!({"value": value, "label": label}))
            .collect::<Vec<_>>()
    };
    let types: Vec<_> = discover
        .content_types
        .iter()
        .map(|kind| {
            let mut label = kind.clone();
            if let Some(first) = label.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            serde_json::json!({
                "id": kind,
                "key": "discover:contentType",
                "label": label,
                "selected": *kind == discover.content_type,
            })
        })
        .collect();
    serde_json::json!({
        "query": discover.query,
        "loading": discover.is_loading || discover.catalogs_loading,
        "error": discover.error,
        "contentType": discover.content_type,
        "contentTypes": discover.content_types,
        "types": types,
        "results": discover.results,
        "searching": discover.searching,
        "sections": discover
            .sections
            .iter()
            .map(|section| {
                serde_json::json!({
                    "title": section.title,
                    "cards": discover.results[section.start..section.start + section.len],
                })
            })
            .collect::<Vec<_>>(),
        "nextPage": discover.next_page,
        "typeOptions": options(&filters.types),
        "catalogOptions": options(&filters.catalogs),
        "extraOptions": options(&filters.extras),
        "catalog": filters.catalog_key,
        "extra": discover.selected_extra_value,
        "hasExtra": filters.has_extra && !filters.extras.is_empty(),
    })
}

pub fn hero_resumes(home: &HomeModel) -> Vec<Option<&HomeCard>> {
    home.hero_slides
        .iter()
        .map(|hero| {
            let id = hero.item_id.as_deref()?;
            let card = home.cards.get(*home.resume_ids.get(id)?)?;
            (card.row_kind == HomeRowKind::Continue && card.id.as_deref() == Some(id))
                .then_some(card)
        })
        .collect()
}

pub fn hero_slides_data(home: &HomeModel) -> serde_json::Value {
    let resumes = hero_resumes(home);
    let count = home.hero_slides.len();
    let slides = home.hero_slides.iter().zip(resumes).enumerate().map(|(index, (hero, resume))| {
        let mut slide = slide_data(home, hero, resume);
        let dots: Vec<_> = (0..count)
            .map(|dot| serde_json::json!({ "active": dot == index }))
            .collect();
        slide["dots"] = dots.into();
        slide
    });
    serde_json::Value::Array(slides.collect())
}

pub(crate) const NO_ARTWORK: &str = "none";

pub fn focus_hero_data(home: &HomeModel) -> Option<serde_json::Value> {
    let hero = home.focus_hero()?;
    let resume = hero.item_id.as_deref().and_then(|id| home.resume_for(id));
    let mut slide = slide_data(home, &hero, resume);
    slide["wash"] = if home.hero_washed() {
        hero.background_url.as_deref().unwrap_or(NO_ARTWORK).into()
    } else {
        "".into()
    };
    slide["washed"] = if home.hero_washed() { "washed" } else { "" }.into();
    Some(slide)
}

fn slide_data(home: &HomeModel, hero: &HomeHero, resume: Option<&HomeCard>) -> serde_json::Value {
    let mut slide = serde_json::to_value(hero).unwrap_or_default();
    let series = matches!(hero.item_type.as_deref(), Some("series" | "tv" | "show"));
    let label = {
        let first = series
            .then(|| first_episode(&hero.raw))
            .flatten()
            .unwrap_or((1, 1, String::new()));
        play_label(
            &home.language,
            resume,
            series.then_some((first.0, first.1, Some(first.2.as_str()))),
        )
    };
    let ratings: Vec<_> = mdblist_ratings(&hero.raw)
            .into_iter()
            .map(|(label, value)| {
                serde_json::json!({"label": label, "value": value, "logo": crate::rating_logo(&label, &value).unwrap_or("")})
            })
            .collect();
    if let Some(fields) = slide.as_object_mut() {
        fields.insert("playLabel".into(), label.into());
        let poster = crate::model::cards::first_value_string(&hero.raw, &["poster", "posterUrl"]);
        fields.insert("posterUrl".into(), poster.unwrap_or_default().into());
        fields.insert("blocked".into(), home.playback_unavailable.is_some().into());
        fields.insert(
            "progress".into(),
            resume.map_or(0.0, |card| card.progress).into(),
        );
        let star = ratings
            .first()
            .and_then(|rating| rating["value"].as_str())
            .map(|value| format!("★ {value}"));
        fields.insert("star".into(), star.unwrap_or_default().into());
        fields.insert("ratings".into(), ratings.into());
        fields.insert(
            "resumeLine".into(),
            resume.map(resume_line).unwrap_or_default().into(),
        );
        let trailing = home.trailing(hero.item_id.as_deref());
        fields.insert("trailing".into(), if trailing { "trailing" } else { "" }.into());
    }
    slide
}

fn resume_line(card: &HomeCard) -> String {
    let episode = resume_episode(card).map(|(season, number)| episode_code(season, number, " "));
    let name = card.raw.get("lastEpisodeName").and_then(|name| name.as_str());
    episode
        .as_deref()
        .into_iter()
        .chain(name)
        .chain(Some(card.detail.as_str()))
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

impl HomeModel {
    pub fn hero_pinned(&self) -> bool {
        self.follow_focus_hero
            && self.focus_driven
            && self.show_hero_section
            && self.form_factor != UiFormFactorJson::Mobile
            && (!self.cards.is_empty() || !self.rows.is_empty())
    }

    pub fn hero_washed(&self) -> bool {
        self.hero_color_background && self.form_factor == UiFormFactorJson::Tv && self.hero_pinned()
    }

    pub fn hero_source(&self) -> Option<&String> {
        self.hero_card.as_ref().or(self.focus_card.as_ref())
    }

    pub fn trailing(&self, item: Option<&str>) -> bool {
        self.trailer.as_ref().is_some_and(|trailer| {
            !trailer.finished && trailer.texture.is_some() && item == Some(trailer.item_id.as_str())
        })
    }

    pub fn backdrops_around_focus(&self, reach: usize) -> Vec<String> {
        let Some(focus) = self.hero_source() else {
            return Vec::new();
        };
        let lines: Vec<&[HomeCard]> = std::iter::once(&*self.cards)
            .chain(self.rows.iter().map(|row| &row.cards[..]))
            .filter(|cards| !cards.is_empty())
            .collect();
        let Some((line, column)) = lines.iter().enumerate().find_map(|(line, cards)| {
            let column = cards.iter().position(|card| card.id.as_ref() == Some(focus))?;
            Some((line, column))
        }) else {
            return Vec::new();
        };
        let across = (1..=reach)
            .flat_map(|step| [column.checked_add(step), column.checked_sub(step)])
            .flatten()
            .filter_map(|column| lines[line].get(column));
        let down = [line.checked_add(1), line.checked_sub(1)]
            .into_iter()
            .flatten()
            .filter_map(|line| lines.get(line))
            .flat_map(|cards| cards.iter().take(reach));
        across
            .chain(down)
            .filter_map(|card| card.backdrop_url.clone().or_else(|| card.artwork_url.clone()))
            .collect()
    }

    pub fn focus_hero(&self) -> Option<HomeHero> {
        let mut cards = self
            .cards
            .iter()
            .chain(self.rows.iter().flat_map(|row| row.cards.iter()));
        let card = self
            .hero_source()
            .and_then(|id| cards.find(|card| card.id.as_ref() == Some(id)))
            .or_else(|| self.card_at(0))
            .filter(|card| card.id.is_some())?;
        let raw = card.preview();
        let mut hero = home_snapshot::core_home_hero(&raw, &self.language);
        hero.title.clone_from(&card.title);
        if !card.synopsis.is_empty() {
            hero.description.clone_from(&card.synopsis);
        }
        if hero.eyebrow.is_empty() {
            hero.eyebrow.clone_from(&card.subtitle);
        }
        hero.background_url = card
            .backdrop_url
            .clone()
            .or_else(|| card.artwork_url.clone());
        crate::widgets::card_logos::want(card);
        hero.logo_url = crate::widgets::card_logos::logo_of(card);
        hero.item_id.clone_from(&card.id);
        hero.item_type.clone_from(&card.item_type);
        Some(hero)
    }
}

impl HomeHero {
    pub fn preview(&self) -> serde_json::Value {
        let mut preview = self.raw.clone();
        if let Some(fields) = preview.as_object_mut() {
            for (key, shown) in [("background", &self.background_url), ("logo", &self.logo_url)] {
                if let Some(url) = shown {
                    fields.insert(key.to_owned(), url.as_str().into());
                }
            }
        }
        preview
    }
}

pub fn hero_from_meta(item: &serde_json::Value, language: &str) -> HomeHero {
    core_home_hero(item, language)
}
