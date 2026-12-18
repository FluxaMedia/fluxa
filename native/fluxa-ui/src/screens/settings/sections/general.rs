use super::*;

pub(in super::super) const ACCOUNT_SETTINGS: [SettingsRow; 5] = [
    row("Language", "language", &["en", "tr", "ar", "he"]),
    row("Notifications", "notificationsEnabled", &[]),
    row("Discord Rich Presence", "discordRichPresenceEnabled", &[]),
    row("Save recent searches", "saveRecentSearches", &[]),
    row("Remember last profile", "rememberLastProfile", &[]),
];

pub(in super::super) const ACCOUNT_GROUPS: [(usize, &str); 1] = [(5, "settings.group.preferences")];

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

pub(in super::super) const TMDB_SETTINGS: [SettingsRow; 16] = [
    row("TMDB artwork enrichment", "tmdbEnrichArtworkEnabled", &[]),
    row("TMDB logos and backdrops", "tmdbLogosBackdropsEnabled", &[]),
    row("TMDB cast images", "tmdbCastImagesEnabled", &[]),
    row("TMDB episode stills", "tmdbEpisodeImagesEnabled", &[]),
    row("TMDB descriptions", "tmdbEnrichDescriptionEnabled", &[]),
    row(
        "TMDB genres and keywords",
        "tmdbEnrichGenresKeywordsEnabled",
        &[],
    ),
    row("TMDB cast and crew", "tmdbEnrichCastCrewEnabled", &[]),
    row("TMDB collections", "tmdbCollectionInfoEnabled", &[]),
    row("TMDB networks", "tmdbEnrichNetworkEnabled", &[]),
    row(
        "TMDB status and schedule",
        "tmdbEnrichStatusScheduleEnabled",
        &[],
    ),
    row("TMDB original titles", "tmdbEnrichOriginTitlesEnabled", &[]),
    row(
        "TMDB watch providers",
        "tmdbEnrichWatchProvidersEnabled",
        &[],
    ),
    row("Show TMDB ratings", "tmdbRatingsEnabled", &[]),
    row("TMDB trailers", "tmdbTrailersEnabled", &[]),
    row("TMDB recommendations", "tmdbRecommendationsEnabled", &[]),
    row("TMDB similar titles", "tmdbSimilarResultsEnabled", &[]),
];

pub(in super::super) const TMDB_GROUPS: [(usize, &str); 3] = [
    (4, "settings.tmdb_group_images"),
    (9, "settings.tmdb_group_media_info"),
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
