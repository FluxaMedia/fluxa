mod general;
pub(super) use general::{
    ABOUT_GROUPS, ABOUT_SETTINGS, APPEARANCE_GROUPS, APPEARANCE_SETTINGS, DOWNLOADS_GROUPS,
    DOWNLOADS_SETTINGS, GENERAL_GROUPS, GENERAL_SETTINGS, TMDB_GROUPS, TMDB_SETTINGS,
};
mod home;
pub(super) use home::{
    AMBIENT_GROUPS, AMBIENT_SETTINGS, CONTINUE_GROUPS, CONTINUE_SETTINGS, DETAILS_GROUPS,
    DETAILS_SETTINGS, HOME_GROUPS, HOME_SETTINGS,
};
mod metadata;
pub(super) use metadata::{
    METADATAKIT_CATALOG_GROUPS, METADATAKIT_CATALOG_SETTINGS, METADATAKIT_GROUPS,
    METADATAKIT_SETTINGS, STREAMKIT_GROUPS, STREAMKIT_SETTINGS,
};
mod artwork;
pub(super) use artwork::{
    BADGES_GROUPS, POSTER_BADGES_GROUPS, POSTER_BADGES_SETTINGS, POSTERS_GROUPS, POSTERS_SETTINGS,
    PREVIEWS_GROUPS, PREVIEWS_SETTINGS, STREAM_BADGES_SETTINGS,
};
mod playback;
pub(super) use playback::{
    BASICS_GROUPS, BASICS_SETTINGS, PLAYER_GROUPS, PLAYER_SETTINGS, SKIP_GROUPS, SKIP_SETTINGS,
    SOURCES_GROUPS, SOURCES_SETTINGS, SUBTITLES_GROUPS, SUBTITLES_SETTINGS, VIDEO_GROUPS,
    VIDEO_SETTINGS,
};

use super::APP_ICON_KEY;

#[derive(Clone, Debug)]
pub struct SettingsRow {
    pub label: &'static str,
    pub key: &'static str,
    pub fixed: &'static [&'static str],
}

impl SettingsRow {
    pub fn choices(&self) -> &'static [&'static str] {
        if self.key == "themeId" {
            fluxa_theme::theme::choice_keys()
        } else {
            self.fixed
        }
    }
}

const fn row(
    label: &'static str,
    key: &'static str,
    fixed: &'static [&'static str],
) -> SettingsRow {
    SettingsRow { label, key, fixed }
}

const TTL_HOURS: [f64; 53] = [
    1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0,
    18.0, 19.0, 20.0, 21.0, 22.0, 23.0, 24.0, 48.0, 72.0, 96.0, 120.0, 144.0, 168.0, 192.0, 216.0,
    240.0, 264.0, 288.0, 312.0, 336.0, 360.0, 384.0, 408.0, 432.0, 456.0, 480.0, 504.0, 528.0,
    552.0, 576.0, 600.0, 624.0, 648.0, 672.0, 696.0, 720.0,
];

#[derive(Clone, Copy, Debug)]
pub struct SettingsRange {
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub stops: &'static [f64],
    pub marks: &'static [f64],
}

impl SettingsRange {
    pub fn format(&self, value: f64) -> String {
        if self.step >= 1.0 {
            format!("{}", value.round() as i64)
        } else {
            format!("{}", (value * 100.0).round() / 100.0)
        }
    }
}

pub fn slider_range(key: &str) -> Option<SettingsRange> {
    let (min, max, step, marks): (f64, f64, f64, &'static [f64]) = match key {
        "subtitleSize" => (50.0, 200.0, 5.0, &[50.0, 100.0, 200.0]),
        "scrobbleWatchedPercent" => (50.0, 100.0, 1.0, &[50.0, 75.0, 100.0]),
        "autoPlayCountdownSecs" => (1.0, 30.0, 1.0, &[1.0, 10.0, 20.0, 30.0]),
        "reuseLastStreamTtlHours" => (1.0, 720.0, 1.0, &[1.0, 12.0, 24.0, 168.0, 720.0]),
        "autoplayTrailerDelaySecs" => (0.0, 10.0, 1.0, &[0.0, 5.0, 10.0]),
        "trickplayInterval" => (5.0, 60.0, 5.0, &[5.0, 30.0, 60.0]),
        "playerForwardBufferSeconds" => (10.0, 600.0, 10.0, &[10.0, 300.0, 600.0]),
        "playerBackBufferSeconds" => (0.0, 300.0, 5.0, &[0.0, 60.0, 300.0]),
        "subtitleTextOpacity" | "subtitleBackgroundOpacity" | "subtitleOutlineOpacity" => {
            (0.0, 1.0, 0.05, &[0.0, 0.5, 1.0])
        }
        "posterHoverPreviewDelay" => (0.0, 5.0, 0.1, &[0.0, 2.5, 5.0]),
        _ => return None,
    };
    let stops: &'static [f64] = if key == "reuseLastStreamTtlHours" {
        &TTL_HOURS
    } else {
        &[]
    };
    Some(SettingsRange {
        min,
        max,
        step,
        stops,
        marks,
    })
}

#[derive(Clone, Debug)]
pub struct SettingsSection {
    pub title: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    pub rows: &'static [SettingsRow],
    pub groups: &'static [(usize, &'static str)],
}

pub(super) const EMPTY_SETTINGS: [SettingsRow; 0] = [];
pub const SETTINGS_SECTIONS: [SettingsSection; 38] = [
    SettingsSection {
        title: "General",
        category: "General",
        description: "Language and startup",
        rows: &GENERAL_SETTINGS,
        groups: &GENERAL_GROUPS,
    },
    SettingsSection {
        title: "Account",
        category: "Account",
        description: "Profile and services",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "Services",
        category: "Account",
        description: "Tracking accounts and sync sources",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "TMDB",
        category: "Account",
        description: "API key and metadata enrichment",
        rows: &TMDB_SETTINGS,
        groups: &TMDB_GROUPS,
    },
    SettingsSection {
        title: "MDBList",
        category: "Account",
        description: "API key and library list",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "Watch Party",
        category: "Account",
        description: "Create or join a room to watch together",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "Appearance",
        category: "Appearance",
        description: "Visual preferences",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "Theme",
        category: "Appearance",
        description: "Colors, motion, navigation and app icon",
        rows: &APPEARANCE_SETTINGS,
        groups: &APPEARANCE_GROUPS,
    },
    SettingsSection {
        title: "Home",
        category: "Appearance",
        description: "Hero and rows on the home screen",
        rows: &HOME_SETTINGS,
        groups: &HOME_GROUPS,
    },
    SettingsSection {
        title: "Continue Watching",
        category: "Appearance",
        description: "Continue Watching and Upcoming rows",
        rows: &CONTINUE_SETTINGS,
        groups: &CONTINUE_GROUPS,
    },
    SettingsSection {
        title: "Ambient Mode",
        category: "Appearance",
        description: "Show artwork from your catalogs while the TV sits idle",
        rows: &AMBIENT_SETTINGS,
        groups: &AMBIENT_GROUPS,
    },
    SettingsSection {
        title: "Details",
        category: "Appearance",
        description: "Layout of the detail page",
        rows: &DETAILS_SETTINGS,
        groups: &DETAILS_GROUPS,
    },
    SettingsSection {
        title: "Posters",
        category: "Appearance",
        description: "Card shape, size and previews",
        rows: &POSTERS_SETTINGS,
        groups: &POSTERS_GROUPS,
    },
    SettingsSection {
        title: "Poster Badges",
        category: "Appearance",
        description: "Badges drawn on top of poster artwork",
        rows: &POSTER_BADGES_SETTINGS,
        groups: &POSTER_BADGES_GROUPS,
    },
    SettingsSection {
        title: "Playback",
        category: "Playback",
        description: "Defaults for watching content",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "Basics",
        category: "Playback",
        description: "Player, speed and next episode",
        rows: &BASICS_SETTINGS,
        groups: &BASICS_GROUPS,
    },
    SettingsSection {
        title: "Sources",
        category: "Playback",
        description: "How a source is picked and reused",
        rows: &SOURCES_SETTINGS,
        groups: &SOURCES_GROUPS,
    },
    SettingsSection {
        title: "Video and Audio",
        category: "Playback",
        description: "Dolby Vision, upscaling, audio and buffering",
        rows: &VIDEO_SETTINGS,
        groups: &VIDEO_GROUPS,
    },
    SettingsSection {
        title: "Subtitles",
        category: "Playback",
        description: "Audio and subtitle languages and style",
        rows: &SUBTITLES_SETTINGS,
        groups: &SUBTITLES_GROUPS,
    },
    SettingsSection {
        title: "Skip Segments",
        category: "Playback",
        description: "Skipping and segment database keys",
        rows: &SKIP_SETTINGS,
        groups: &SKIP_GROUPS,
    },
    SettingsSection {
        title: "Player",
        category: "Playback",
        description: "Overlay, controls and gestures while watching",
        rows: &PLAYER_SETTINGS,
        groups: &PLAYER_GROUPS,
    },
    SettingsSection {
        title: "Previews",
        category: "Playback",
        description: "Seek thumbnails, their source and how they are built",
        rows: &PREVIEWS_SETTINGS,
        groups: &PREVIEWS_GROUPS,
    },
    SettingsSection {
        title: "Content",
        category: "Content",
        description: "Add-ons, plugins and servers",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "Add-ons",
        category: "Content",
        description: "Installed metadata and stream add-ons",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "Plugins",
        category: "Content",
        description: "Scraper repositories and plugins",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "Servers",
        category: "Content",
        description: "Jellyfin, Emby and Plex libraries",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "Collections",
        category: "Content",
        description: "Folders of catalogs on the home screen",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "Badges",
        category: "Content",
        description: "Badges on the source list, with regex rules and packs",
        rows: &STREAM_BADGES_SETTINGS,
        groups: &BADGES_GROUPS,
    },
    SettingsSection {
        title: "Downloads",
        category: "Downloads",
        description: "Torrent and download defaults",
        rows: &DOWNLOADS_SETTINGS,
        groups: &DOWNLOADS_GROUPS,
    },
    SettingsSection {
        title: "Streamkit",
        category: "Streamkit",
        description: "Aggregate, filter, sort and format the streams of your add-ons",
        rows: &STREAMKIT_SETTINGS,
        groups: &STREAMKIT_GROUPS,
    },
    SettingsSection {
        title: "Streamkit Addons",
        category: "Streamkit",
        description: "Stream add-ons that Streamkit filters and sorts",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "Metadatakit",
        category: "Metadatakit",
        description: "Merged metadata from TMDB with anime id mapping",
        rows: &METADATAKIT_SETTINGS,
        groups: &METADATAKIT_GROUPS,
    },
    SettingsSection {
        title: "Metadatakit Catalogs",
        category: "Metadatakit",
        description: "Home catalogs served by Metadatakit",
        rows: &METADATAKIT_CATALOG_SETTINGS,
        groups: &METADATAKIT_CATALOG_GROUPS,
    },
    SettingsSection {
        title: "Shortcuts",
        category: "Shortcuts",
        description: "Keyboard and controller bindings",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "About",
        category: "About",
        description: "Version and updates",
        rows: &ABOUT_SETTINGS,
        groups: &ABOUT_GROUPS,
    },
    SettingsSection {
        title: "Summary",
        category: "About",
        description: "Details of your last playback",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "Network",
        category: "About",
        description: "Test your connection and your last source",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
    SettingsSection {
        title: "Licenses",
        category: "About",
        description: "Open source and data credits",
        rows: &EMPTY_SETTINGS,
        groups: &[],
    },
];

const _: () = {
    let mut section = 0;
    while section < SETTINGS_SECTIONS.len() {
        let groups = SETTINGS_SECTIONS[section].groups;
        let mut grouped = 0;
        let mut group = 0;
        while group < groups.len() {
            grouped += groups[group].0;
            group += 1;
        }
        assert!(grouped == SETTINGS_SECTIONS[section].rows.len());
        section += 1;
    }
};
