use super::*;

pub(in super::super) const STREAMKIT_SETTINGS: [SettingsRow; 14] = [
    row("Enable Streamkit", "streamkitEnabled", &[]),
    row(
        "Quick setup",
        "streamkitPreset",
        &["custom", "quality", "instant", "data"],
    ),
    row(
        "Sort order",
        "streamSortOrder",
        &[
            "addon", "quality", "size", "seeders", "language", "newest", "bitrate",
        ],
    ),
    row(
        "Minimum resolution",
        "streamMinResolution",
        &["any", "480p", "720p", "1080p", "2160p"],
    ),
    row("Hide low quality releases", "streamHideLowQuality", &[]),
    row("Remove duplicates", "streamDedupe", &[]),
    row(
        "Duplicate matching",
        "streamDedupeBy",
        &["hash", "filename", "similar", "combined"],
    ),
    row("Hide uncached sources", "streamHideUncached", &[]),
    row("Cached sources first", "streamPreferCached", &[]),
    row(
        "Source limit",
        "streamLimit",
        &["off", "5", "10", "20", "50"],
    ),
    row("Formatted source text", "streamPipelineFormat", &[]),
    row(
        "Debrid service",
        "debridProvider",
        &[
            "none",
            "torbox",
            "realdebrid",
            "premiumize",
            "alldebrid",
            "debridlink",
            "easydebrid",
            "offcloud",
            "putio",
        ],
    ),
    row("Wait for uncached torrents", "debridWaitForUncached", &[]),
    row("Precache next episode", "debridPrecacheNext", &[]),
];

pub(in super::super) const STREAMKIT_GROUPS: [(usize, &str); 4] = [
    (2, "settings.group.kit_status"),
    (8, "settings.group.source_rules"),
    (1, "settings.group.source_text"),
    (3, "settings.group.debrid_service"),
];

pub(in super::super) const METADATAKIT_SETTINGS: [SettingsRow; 18] = [
    row("Enable Metadatakit", "metadatakitEnabled", &[]),
    row(
        "Metadata language",
        "metadatakitLanguage",
        &["en-US", "tr-TR", "de-DE", "fr-FR", "es-ES", "ja-JP"],
    ),
    row(
        "Age rating limit",
        "metadatakitAgeRating",
        &["none", "G", "PG", "PG-13", "R"],
    ),
    row("Anime id mapping", "metadatakitAnimeMapping", &[]),
    row(
        "TVDB episode order",
        "metadatakitEpisodeOrder",
        &["official", "dvd", "absolute", "alternate"],
    ),
    row(
        "Season numbering",
        "metadatakitSeasonNumbering",
        &["sequential", "years"],
    ),
    row(
        "Metadata cache",
        "metadatakitCacheLength",
        &["short", "normal", "long"],
    ),
    row("Anime season numbering", "metadatakitAnimeRenumber", &[]),
    row("English artwork only", "metadatakitEnglishArt", &[]),
    row(
        "Artwork source",
        "metadatakitArtSource",
        &["fanart", "provider"],
    ),
    row(
        "Movie provider",
        "metadatakitMovieProvider",
        &["tmdb", "imdb"],
    ),
    row(
        "Series provider",
        "metadatakitSeriesProvider",
        &["tmdb", "tvdb", "tvmaze", "imdb"],
    ),
    row(
        "Anime provider",
        "metadatakitAnimeProvider",
        &["mal", "kitsu", "anilist", "anidb", "tvdb", "tmdb", "imdb"],
    ),
    row("Movie search", "metadatakitMovieSearch", &["tmdb", "tvdb"]),
    row(
        "Series search",
        "metadatakitSeriesSearch",
        &["tmdb", "tvdb"],
    ),
    row("Anime search", "metadatakitSearchAnime", &[]),
    row("AI search", "metadatakitAiSearch", &[]),
    row("People search", "metadatakitPeopleSearch", &[]),
];

pub(in super::super) const METADATAKIT_CATALOG_SETTINGS: [SettingsRow; 36] = [
    row("Trending", "catalogTrending", &[]),
    row("Popular", "catalogPopular", &[]),
    row("Top rated", "catalogTopRated", &[]),
    row("Now playing", "catalogNowPlaying", &[]),
    row("Airing today", "catalogAiringToday", &[]),
    row(
        "Streaming region",
        "metadatakitRegion",
        &[
            "US", "GB", "CA", "AU", "DE", "FR", "ES", "IT", "NL", "SE", "BR", "MX", "IN", "JP",
            "TR",
        ],
    ),
    row("Netflix", "catalogNetflix", &[]),
    row("Prime Video", "catalogPrime", &[]),
    row("Disney+", "catalogDisney", &[]),
    row("Max", "catalogMax", &[]),
    row("Apple TV+", "catalogAppleTv", &[]),
    row("Hulu", "catalogHulu", &[]),
    row("Paramount+", "catalogParamount", &[]),
    row("Anime trending", "catalogAnimeTrending", &[]),
    row("Anime popular", "catalogAnimePopular", &[]),
    row("Anime airing", "catalogAnimeAiring", &[]),
    row("Anime top rated", "catalogAnimeTop", &[]),
    row("AniList watching", "catalogAnilistWatching", &[]),
    row("AniList planned", "catalogAnilistPlanning", &[]),
    row("AniList completed", "catalogAnilistCompleted", &[]),
    row("MAL watching", "catalogMalWatching", &[]),
    row("MAL planned", "catalogMalPlanning", &[]),
    row("MAL completed", "catalogMalCompleted", &[]),
    row("MAL top anime", "catalogMalTop", &[]),
    row("MAL airing now", "catalogMalAiring", &[]),
    row("MAL upcoming", "catalogMalUpcoming", &[]),
    row("MAL most popular", "catalogMalPopular", &[]),
    row("MAL most favorited", "catalogMalFavorites", &[]),
    row("MAL top movies", "catalogMalMovies", &[]),
    row("MAL top series", "catalogMalSeries", &[]),
    row("MAL weekly schedule", "catalogMalSchedule", &[]),
    row("TVDB top rated", "catalogTvdbTop", &[]),
    row("TVDB newest", "catalogTvdbNew", &[]),
    row("Trakt trending", "catalogTraktTrending", &[]),
    row("Trakt popular", "catalogTraktPopular", &[]),
    row("Trakt anticipated", "catalogTraktAnticipated", &[]),
];

pub(in super::super) const METADATAKIT_CATALOG_GROUPS: [(usize, &str); 8] = [
    (5, "settings.group.catalogs_general"),
    (8, "settings.group.catalogs_streaming"),
    (4, "settings.group.catalogs_anime"),
    (3, "settings.group.catalogs_anilist"),
    (3, "settings.group.catalogs_mal"),
    (8, "settings.group.catalogs_mal_charts"),
    (2, "settings.group.catalogs_tvdb"),
    (3, "settings.group.catalogs_trakt"),
];

pub(in super::super) const METADATAKIT_GROUPS: [(usize, &str); 4] = [
    (1, "settings.group.kit_status"),
    (9, "settings.group.metadata_options"),
    (3, "settings.group.metadata_providers"),
    (5, "settings.group.metadata_search"),
];
