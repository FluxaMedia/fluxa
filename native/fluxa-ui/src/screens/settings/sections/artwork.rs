use super::*;

pub(in super::super) const STREAM_BADGES_SETTINGS: [SettingsRow; 9] = [
    row("Stream badges", "streamBadgesEnabled", &[]),
    row("Hero badges", "heroBadgesEnabled", &[]),
    row("Built-in badges", "streamBadgeBuiltIn", &[]),
    row("File size badge", "streamBadgeFileSize", &[]),
    row(
        "Badge theme",
        "streamBadgeTheme",
        &[
            "vivid", "classic", "soft", "neon", "gold", "sunset", "cinema",
        ],
    ),
    row(
        "Badge placement",
        "streamBadgePlacement",
        &["bottom", "top"],
    ),
    row("Show badges in player", "playerBadgesEnabled", &[]),
    row(
        "Card layout",
        "streamLayout",
        &["off", "detailed", "compact", "minimal", "custom"],
    ),
    row("Text formatter", "streamFormatterEnabled", &[]),
];

pub(in super::super) const POSTERS_SETTINGS: [SettingsRow; 10] = [
    row(
        "Card corners",
        "cardCornerPreset",
        &["sharp", "classic", "soft", "rounded", "pill"],
    ),
    row("Card layout", "cardLayout", &["vertical", "horizontal"]),
    row(
        "Poster width",
        "posterWidthPreset",
        &["xsmall", "small", "medium", "large", "xlarge"],
    ),
    row("Landscape posters", "posterLandscapeMode", &[]),
    row("Hide poster titles", "posterHideTitles", &[]),
    row("Poster preview", "posterHoverPreview", &[]),
    row(
        "Preview delay",
        "posterHoverPreviewDelay",
        &["0", "0.5", "1", "2", "3", "5"],
    ),
    row("Poster lift", "posterLift", &[]),
    row("Expanded posters", "expandedPosters", &[]),
    row(
        "Expand delay",
        "expandedPostersDelay",
        &["0", "1", "2", "3"],
    ),
];

pub(in super::super) const POSTERS_GROUPS: [(usize, &str); 2] = [
    (8, "settings.group.cards"),
    (2, "settings.group.expanded_posters"),
];

pub(in super::super) const POSTER_BADGES_SETTINGS: [SettingsRow; 41] = [
    row("Poster overlays", "posterOverlaysEnabled", &[]),
    row(
        "Overlay preset",
        "posterPreset",
        &["custom", "clean", "classic", "cinema"],
    ),
    row(
        "Badge size",
        "posterBadgeSize",
        &["default", "small", "large"],
    ),
    row("Tinted fade", "posterFadeTint", &[]),
    row(
        "Fade strength",
        "posterFadeStrength",
        &["high", "medium", "low"],
    ),
    row("Textless posters", "posterTextless", &[]),
    row(
        "Top fade",
        "posterTopGradient",
        &["off", "low", "medium", "high"],
    ),
    row("Mute unreleased art", "posterMuteUnreleased", &[]),
    row("Rating badge", "posterRatingBadge", &[]),
    row(
        "Rating source",
        "posterRatingSource",
        &["imdb", "mdblist", "weighted"],
    ),
    row(
        "Score weighting",
        "posterWeights",
        &["balanced", "critics", "audience"],
    ),
    row("Rating logos", "posterRatingBadges", &["0", "1", "2", "3"]),
    row(
        "Rating position",
        "posterRatingPosition",
        &[
            "bar",
            "band",
            "clean",
            "number",
            "minimal",
            "frosted",
            "top_left",
            "top_right",
            "bottom_left",
            "bottom_right",
        ],
    ),
    row(
        "Score order",
        "posterMetaOrder",
        &["year_genre_score", "genre_year_score"],
    ),
    row("Score scale", "posterScoreScale", &["ten", "hundred"]),
    row("Release status badge", "posterStatusBadge", &[]),
    row(
        "Status position",
        "posterStatusPosition",
        &[
            "sash",
            "banner",
            "top_left",
            "top_right",
            "bottom_left",
            "bottom_right",
        ],
    ),
    row("Watched badge", "posterWatchedBadge", &[]),
    row("Progress bar", "posterProgressBar", &[]),
    row("Library badge", "posterSavedBadge", &[]),
    row("Trending sash", "posterTrendingBadge", &[]),
    row("Band style", "posterBandStyle", &["light", "dark"]),
    row("Release date disc", "posterReleaseDisc", &[]),
    row(
        "Age rating country",
        "posterAgeCountry",
        &[
            "auto", "US", "GB", "DE", "FR", "ES", "IT", "NL", "TR", "BR", "JP", "KR", "AU", "CA",
            "IN",
        ],
    ),
    row(
        "Trending source",
        "posterTrendingSource",
        &["week", "day", "popular"],
    ),
    row("Age rating", "posterAgeRating", &[]),
    row("Quality badges", "posterQualityBadges", &[]),
    row("Award sash", "posterAwardBadge", &[]),
    row(
        "Sash style",
        "posterSashStyle",
        &["diagonal", "notch", "chip", "edge"],
    ),
    row(
        "Notch style",
        "posterNotchStyle",
        &["frosted", "black", "silver", "gold", "tinted"],
    ),
    row(
        "Sash priority",
        "posterSashPriority",
        &["status_first", "awards_first", "trending_first"],
    ),
    row("Ended and cancelled", "posterLifecycleSash", &[]),
    row("Foreign language", "posterForeignSash", &[]),
    row("Must see", "posterMustSeeSash", &[]),
    row("Top numbers", "posterTopNumbers", &[]),
    row(
        "Numbered rows",
        "posterTopNumbersRows",
        &["trending", "all"],
    ),
    row(
        "Numbered titles",
        "posterTopNumbersCount",
        &["3", "5", "10", "20"],
    ),
    row(
        "Number style",
        "posterTopNumbersStyle",
        &["outline", "solid", "ghost"],
    ),
    row(
        "Number color",
        "posterTopNumbersColor",
        &["white", "gray", "accent"],
    ),
    row(
        "Number size",
        "posterTopNumbersSize",
        &["default", "small", "large"],
    ),
    row(
        "Number position",
        "posterTopNumbersPosition",
        &["beside", "overlay"],
    ),
];

pub(in super::super) const POSTER_BADGES_GROUPS: [(usize, &str); 5] = [
    (8, "settings.group.poster_overlays"),
    (7, "settings.group.poster_rating"),
    (13, "settings.group.poster_badges"),
    (6, "settings.group.poster_sashes"),
    (7, "settings.group.poster_top_numbers"),
];

pub(in super::super) const PREVIEWS_SETTINGS: [SettingsRow; 5] = [
    row("Seek thumbnails", "seekThumbnailEnabled", &[]),
    row("Keyframes only", "trickplayKeyframesOnly", &[]),
    row(
        "Generation mode",
        "trickplayMode",
        &["async", "pregenerate"],
    ),
    row(
        "Frame interval",
        "trickplayInterval",
        &["5", "10", "20", "30", "60"],
    ),
    row("Preview sheet", "trickplaySheet", &[]),
];

pub(in super::super) const PREVIEWS_GROUPS: [(usize, &str); 1] =
    [(5, "settings.group.seek_previews")];

pub(in super::super) const BADGES_GROUPS: [(usize, &str); 1] =
    [(9, "settings.group.badges_general")];
