use super::*;

pub(in super::super) const HOME_SETTINGS: [SettingsRow; 12] = [
    row("Show hero section", "showHeroSection", &[]),
    row("Hero follows focus", "followFocusHero", &[]),
    row("Hero background from artwork", "heroColorBackground", &[]),
    row("Hero artwork", "homeHeroArtwork", &["backdrop", "poster"]),
    row("Hero season posters", "homeSeasonPostersOnHero", &[]),
    row("Hero ratings", "homeHeroRatings", &[]),
    row("Autoplay trailers", "autoplayTrailer", &[]),
    row("Grow hero during trailer", "growHeroOnTrailer", &[]),
    row(
        "Trailer delay",
        "autoplayTrailerDelaySecs",
        &["0", "2", "4", "6", "10"],
    ),
    row(
        "Play YouTube trailers in the app",
        "youtubeTrailersInApp",
        &[],
    ),
    row("Shorten synopsis", "shortenSynopsis", &[]),
    row("Catalog type suffix", "catalogTypeSuffixEnabled", &[]),
];

pub(in super::super) const HOME_GROUPS: [(usize, &str); 1] = [(12, "settings.group.home")];

pub(in super::super) const CONTINUE_SETTINGS: [SettingsRow; 10] = [
    row("Continue Watching shelf", "continueWatchingEnabled", &[]),
    row(
        "Continue Watching layout",
        "continueWatchingLayout",
        &["vertical", "horizontal", "inherit"],
    ),
    row(
        "Continue Watching artwork",
        "continueWatchingArtwork",
        &["episode", "poster", "background"],
    ),
    row(
        "Remaining time display",
        "continueWatchingRemainingFormat",
        &["time", "percent"],
    ),
    row(
        "Progress direction",
        "continueWatchingProgressDirection",
        &["remaining", "watched"],
    ),
    row(
        "Hide Continue Watching titles",
        "continueWatchingHideTitles",
        &[],
    ),
    row(
        "Keep scheduled titles",
        "continueWatchingKeepScheduled",
        &[],
    ),
    row("Show This Week", "continueWatchingShowThisWeek", &[]),
    row(
        "Continue watching badge",
        "continueProgressLabel",
        &["remaining", "percent"],
    ),
    row("Upcoming row", "showUpcomingRow", &[]),
];

pub(in super::super) const CONTINUE_GROUPS: [(usize, &str); 1] =
    [(10, "settings.group.continue_watching")];

pub(in super::super) const AMBIENT_SETTINGS: [SettingsRow; 2] = [
    row("Enabled", "ambientModeEnabled", &[]),
    row(
        "Start After",
        "ambientModeTimeoutMinutes",
        &["1", "2", "5", "10", "15", "30"],
    ),
];

pub(in super::super) const AMBIENT_GROUPS: [(usize, &str); 1] =
    [(2, "settings.section.ambient_mode")];

pub(in super::super) const DETAILS_SETTINGS: [SettingsRow; 11] = [
    row("Detail hero collapses", "detailCollapsingHero", &[]),
    row("Prefer clear logo", "detailPreferClearlogo", &[]),
    row(
        "Detail hero season posters",
        "detailSeasonPostersOnHero",
        &[],
    ),
    row("Trailer on detail hero", "trailerOnHero", &[]),
    row("Episode titles", "detailShowEpisodeTitles", &[]),
    row("Episode descriptions", "detailShowEpisodeDescriptions", &[]),
    row("Trakt comments", "traktCommentsEnabled", &[]),
    row(
        "Season selector style",
        "detailSeasonSelectorMode",
        &["posters", "chips", "dropdown"],
    ),
    row(
        "Episode card layout",
        "episodeCardsLayout",
        &["auto", "cards", "list", "grid"],
    ),
    row("Blur unwatched episodes", "blurUnwatchedEpisodes", &[]),
    row("Hide episode info spoilers", "spoilerHideEpisodeInfo", &[]),
];

pub(in super::super) const DETAILS_GROUPS: [(usize, &str); 2] = [
    (6, "settings.group.detail_page"),
    (5, "settings.group.episodes"),
];
