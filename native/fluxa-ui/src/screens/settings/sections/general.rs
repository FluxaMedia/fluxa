use super::*;

pub(in super::super) const GENERAL_SETTINGS: [SettingsRow; 5] = [
    row("Language", "language", &["en", "tr", "ar", "he"]),
    row("Notifications", "notificationsEnabled", &[]),
    row("Discord Rich Presence", "discordRichPresenceEnabled", &[]),
    row("Save recent searches", "saveRecentSearches", &[]),
    row("Remember last profile", "rememberLastProfile", &[]),
];

pub(in super::super) const GENERAL_GROUPS: [(usize, &str); 1] = [(5, "settings.group.preferences")];

pub(in super::super) const ABOUT_SETTINGS: [SettingsRow; 2] = [
    row("Update checks", "automaticUpdates", &[]),
    row("Crash reports", "crashReports", &[]),
];

pub(in super::super) const ABOUT_GROUPS: [(usize, &str); 1] =
    [(2, "settings.group.updates_privacy")];

pub(in super::super) const APPEARANCE_SETTINGS: [SettingsRow; 13] = [
    row(
        "Theme",
        "themeId",
        &["fluxa-dark", "amoled", "midnight-blue"],
    ),
    row("AMOLED black", "amoledMode", &[]),
    row("GIF autoplay", "gifAutoplayEnabled", &[]),
    row("Show catalog type", "showCatalogType", &[]),
    row(
        "App icon",
        APP_ICON_KEY,
        &[
            "classic", "ember", "sunset", "ocean", "dusk", "lagoon", "ruby", "citrus", "peach",
            "lime", "aurora", "neon", "flare", "ice", "rose", "silver", "gold", "jade", "blaze",
            "orange",
        ],
    ),
    row("Navigation layout", "navLayout", &["sidebar", "topbar"]),
    row(
        "Navigation mode",
        "navMode",
        &["compact", "classic", "adaptive"],
    ),
    row(
        "Navigation labels",
        "navSidebarMode",
        &["hover", "expanded", "collapsed"],
    ),
    row("Transparent sidebar", "transparentSidebar", &[]),
    row("Home categories", "homeCategoryBar", &[]),
    row(
        "Interface density",
        "interfaceDensity",
        &["small", "medium", "large"],
    ),
    row("Navigation labels", "navLabels", &[]),
    row("Liquid glass", "liquidGlass", &[]),
];

pub(in super::super) const APPEARANCE_GROUPS: [(usize, &str); 2] = [
    (4, "settings.group.color_and_motion"),
    (9, "settings.group.navigation"),
];

pub(in super::super) const TMDB_SETTINGS: [SettingsRow; 13] = [
    row("Enrich with TMDB", "tmdbEnrichmentEnabled", &[]),
    row(
        "TMDB language",
        "tmdbLanguage",
        &[
            "auto", "en-US", "tr-TR", "ar-SA", "he-IL", "de-DE", "fr-FR", "es-ES", "it-IT",
            "pt-BR", "ru-RU", "ja-JP", "ko-KR",
        ],
    ),
    row("Artwork", "tmdbEnrichArtworkEnabled", &[]),
    row("Season posters", "tmdbSeasonPostersEnabled", &[]),
    row("Basic info", "tmdbBasicInfoEnabled", &[]),
    row("Details", "tmdbDetailsEnabled", &[]),
    row("Cast and crew", "tmdbEnrichCastCrewEnabled", &[]),
    row("Productions", "tmdbProductionsEnabled", &[]),
    row("Networks", "tmdbEnrichNetworkEnabled", &[]),
    row("Episodes", "tmdbEpisodesEnabled", &[]),
    row("Trailers", "tmdbTrailersEnabled", &[]),
    row("More like this", "tmdbRecommendationsEnabled", &[]),
    row("Collections", "tmdbCollectionInfoEnabled", &[]),
];

pub(in super::super) const TMDB_GROUPS: [(usize, &str); 4] = [
    (2, "settings.section.tmdb"),
    (2, "settings.tmdb_group_images"),
    (6, "settings.tmdb_group_media_info"),
    (3, "settings.tmdb_group_discovery"),
];

pub(in super::super) const DOWNLOADS_SETTINGS: [SettingsRow; 5] = [
    row(
        "Torrent speed",
        "torrentSpeedPreset",
        &["default", "fast", "ultra_fast"],
    ),
    row(
        "Torrent cache",
        "torrentCachePreset",
        &["auto", "2gb", "5gb", "10gb", "unlimited"],
    ),
    row(
        "Download source",
        "downloadSourceSelectionMode",
        &["manual", "first", "regex"],
    ),
    row(
        "Download subtitle",
        "downloadSubtitleLanguage",
        &["off", "preferred"],
    ),
    row("Torrent on Wi-Fi only", "torrentWifiOnly", &[]),
];

pub(in super::super) const DOWNLOADS_GROUPS: [(usize, &str); 1] = [(5, "settings.group.downloads")];
