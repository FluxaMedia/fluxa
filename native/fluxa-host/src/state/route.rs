use crate::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Route {
    #[default]
    Home,
    Library,
    Discover,
    Calendar,
    Live,
    Detail,
    Folder,
    Settings,
    Profiles,
    Player,
}

impl Route {
    pub(crate) fn parse(route: &str) -> Self {
        match route {
            "library" => Self::Library,
            "discover" => Self::Discover,
            "calendar" => Self::Calendar,
            "live" => Self::Live,
            "detail" => Self::Detail,
            "folder" => Self::Folder,
            "settings" => Self::Settings,
            "profiles" => Self::Profiles,
            "player" => Self::Player,
            _ => Self::Home,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Library => "library",
            Self::Discover => "discover",
            Self::Calendar => "calendar",
            Self::Live => "live",
            Self::Detail => "detail",
            Self::Folder => "folder",
            Self::Settings => "settings",
            Self::Profiles => "profiles",
            Self::Player => "player",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum NativeAction {
    CoreCommand {
        command: Value,
    },
    Navigate {
        destination: Route,
    },
    Detail {
        id: String,
        item_type: String,
        #[serde(default)]
        preview: Value,
    },
    DetailModal {
        id: String,
        item_type: String,
        #[serde(default)]
        preview: Value,
    },
    OpenDetailPage,
    Play {
        id: String,
        item_type: String,
    },
    PlayTrailer {
        item: Value,
        urls: Vec<String>,
    },
    StartPlayback {
        item: Value,
    },
    ToggleWatchlist {
        item: Value,
    },
    ToggleFavorite {
        item: Value,
    },
    ToggleStatus {
        list: String,
        item: Value,
    },
    SettingsChange {
        key: String,
        value: Value,
    },
    SettingsSection {
        index: usize,
    },
    AccountToggle {
        provider: String,
    },
    LogOut,
    MediaServer {
        node: u64,
    },
    Usenet {
        node: u64,
    },
    MediaCommand {
        command: String,
        #[serde(default)]
        value: f64,
    },
    OauthCallback {
        url: String,
    },
    OpenLink {
        url: String,
    },
    Search {
        query: String,
    },
    OpenFile {
        uri: String,
        title: String,
    },
    Browse {
        content_type: String,
    },
    DiscoverType {
        content_type: String,
    },
    DiscoverCatalog {
        content_type: String,
        catalog_key: String,
        extra_name: String,
        extra_value: String,
        query: String,
    },
    DiscoverFilters {
        content_type: String,
        catalog_key: String,
        extra_name: String,
        extra_value: String,
        query: String,
    },
    CalendarMonth {
        year: i32,
        month: i32,
    },
    Folder {
        id: String,
    },
    Back,
    LoadMore {
        row_id: String,
    },
}

pub(crate) const NODE_HOME: u64 = 10;
pub(crate) const NODE_LIBRARY: u64 = 11;
pub(crate) const NODE_DISCOVER: u64 = 12;
pub(crate) const NODE_CALENDAR: u64 = 13;
pub(crate) const NODE_PROFILE: u64 = 14;
pub(crate) const NODE_PLAY: u64 = 20;
pub(crate) const NODE_MORE_INFO: u64 = 21;
pub(crate) const NODE_CARD_BASE: u64 = 100;
