use super::*;

#[cfg(target_arch = "wasm32")]
const EXTERNAL_PLAYERS: &[&str] = &["auto", "vlc", "infuse"];
#[cfg(target_os = "android")]
const EXTERNAL_PLAYERS: &[&str] = &["auto", "vlc", "mxplayer", "justplayer", "mpv"];
#[cfg(any(target_os = "ios", target_os = "tvos"))]
const EXTERNAL_PLAYERS: &[&str] = &["auto", "vlc", "infuse"];
#[cfg(target_os = "windows")]
const EXTERNAL_PLAYERS: &[&str] = &["auto", "mpv", "vlc", "potplayer", "mpc-hc"];
#[cfg(target_os = "macos")]
const EXTERNAL_PLAYERS: &[&str] = &["auto", "mpv", "iina", "vlc"];
#[cfg(not(any(
    target_arch = "wasm32",
    target_os = "android",
    target_os = "ios",
    target_os = "tvos",
    target_os = "windows",
    target_os = "macos"
)))]
const EXTERNAL_PLAYERS: &[&str] = &["auto", "mpv", "vlc"];

pub(in super::super) const BASICS_SETTINGS: [SettingsRow; 11] = [
    row(
        "Playback destination",
        "preferredPlayer",
        &["mpv", "external"],
    ),
    row("External player app", "externalPlayer", EXTERNAL_PLAYERS),
    row(
        "Playback speed",
        "playbackSpeed",
        &["0.75", "1.0", "1.25", "1.5", "2.0"],
    ),
    row("Background playback", "backgroundPlayback", &[]),
    row("Picture in picture", "pictureInPicture", &[]),
    row("Autoplay next episode", "autoPlayNextEpisode", &[]),
    row(
        "Countdown duration",
        "autoPlayCountdownSecs",
        &["5", "7", "10", "15"],
    ),
    row(
        "Mark watched at",
        "scrobbleWatchedPercent",
        &["50", "60", "70", "80", "90", "95", "100"],
    ),
    row("Seek interval", "seekSeconds", &["5", "10", "15", "30"]),
    row("Hold to speed", "holdToSpeedEnabled", &[]),
    row(
        "Hold speed",
        "holdSpeed",
        &["1.25", "1.5", "1.75", "2.0", "2.5", "3.0"],
    ),
];

pub(in super::super) const BASICS_GROUPS: [(usize, &str); 3] = [
    (5, "settings.group.playback"),
    (3, "settings.group.episodes"),
    (3, "settings.group.player_controls"),
];

pub(in super::super) const SOURCES_SETTINGS: [SettingsRow; 9] = [
    row(
        "Stream selection",
        "streamSourceSelectionMode",
        &["manual", "first", "regex"],
    ),
    row("Prefer binge group", "tryBingeGroup", &[]),
    row("Retry next source", "autoRetryNextSource", &[]),
    row("P2P playback", "p2pEnabled", &[]),
    row("Reuse last stream", "reuseLastStream", &[]),
    row(
        "Reuse last stream TTL",
        "reuseLastStreamTtlHours",
        &[
            "1", "2", "3", "4", "5", "6", "24", "48", "72", "96", "120", "144",
        ],
    ),
    row("Reuse binge group", "reuseBingeGroup", &[]),
    row(
        "Preload next episode sources",
        "preloadNextEpisodeSources",
        &[],
    ),
    row(
        "Prefetch streams on detail screen",
        "prefetchDetailStreams",
        &[],
    ),
];

pub(in super::super) const SOURCES_GROUPS: [(usize, &str); 2] = [
    (4, "settings.group.source_rules"),
    (5, "settings.group.stream_reuse"),
];

pub(in super::super) const VIDEO_SETTINGS: [SettingsRow; 36] = [
    row(
        "Dolby Vision",
        "dolbyVisionMode",
        &["auto", "native", "convert", "base_layer", "compose"],
    ),
    row(
        "Dolby Vision tone mapping",
        "dolbyVisionTonemap",
        &["auto", "no", "yes", "sdr"],
    ),
    row(
        "Display peak brightness",
        "displayPeakNits",
        &["0", "300", "400", "600", "1000", "1500", "4000"],
    ),
    row("Hi10P engine", "hi10pEngine", &["quality", "fast", "off"]),
    row("Hi10P upload", "hi10pUpload", &["copy", "buffer"]),
    row("Hi10P direct rendering", "hi10pDirect", &["off", "zerocopy", "zcheck", "on", "cached"]),
    row(
        "GPU load test",
        "gpuLoadTest",
        &["0", "1", "2", "4", "8", "16", "c1", "c2", "c4"],
    ),
    row(
        "Subtitle engine",
        "subtitleEngine",
        &["exact", "performance", "ultra"],
    ),
    row(
        "Subtitle renderer",
        "subtitleRenderer",
        &["standard", "nuvio"],
    ),
    row("Subtitle split render", "subtitleSplit", &["off", "on"]),
    row(
        "Subtitle threads",
        "subtitleThreads",
        &["auto", "1", "2", "3", "off"],
    ),
    row(
        "Late subtitle frames",
        "subtitleLateFrames",
        &["auto", "0", "0.1", "0.25", "0.5"],
    ),
    row(
        "TV subtitle lead",
        "tvSubtitleLead",
        &["auto", "off", "sync", "plane2", "-300", "-250", "-200", "-150", "-100", "-50", "0", "40", "80", "120", "160", "200"],
    ),
    row(
        "Picture timing",
        "videoPresentLead",
        &["16", "refresh", "asap", "0", "8", "24", "33"],
    ),
    row(
        "Subtitle adaptive scale",
        "subtitleAdaptiveScale",
        &["off", "on"],
    ),
    row("Hi10P decoder threads", "hi10pThreads", &["3", "2", "4", "5", "6"]),
    row("Video drawing thread", "videoDrawThread", &["on", "off"]),
    row("Hi10P frame queue", "hi10pQueue", &["1", "2", "0.5"]),
    row("Hi10P picture path", "hi10pScreen", &["app", "tv", "tvplain", "chip", "chiponce", "onepass"]),
    row("Video redraw", "videoRedraw", &["pictures", "refresh"]),
    row("Seek lead", "restartLead", &["0", "6", "12", "24"]),
    row("Hi10P CPU boost", "hi10pBoost", &["off", "weak", "medium", "strong"]),
    row("Decoder build", "decoderBuild", &["standard", "tuned"]),
    row("Hi10P textures", "hi10pTextures", &["bytes", "integer"]),
    row("Hi10P catch-up", "hi10pCatchup", &["off", "on"]),
    row("TV audio", "tvAudio", &["surround", "stereo"]),
    row("Match TV colors", "tvColors", &["off", "on"]),
    row(
        "Subtitle switch look-back",
        "subtitleSwitchLookback",
        &["10", "5", "3", "1", "0"],
    ),
    row("Anime upscaling", "animeUpscalingMode", &["off", "auto"]),
    row("Anime4K mode", "animeUpscalingModePreset", &["a", "b", "c"]),
    row(
        "Anime upscaling quality",
        "animeUpscalingQuality",
        &["anime4k_s", "anime4k_m", "anime4k_l"],
    ),
    row(
        "Frame interpolation",
        "frameInterpolationMode",
        &["off", "display_resample", "smooth"],
    ),
    row(
        "Audio processing",
        "audioProcessingMode",
        &["reference", "balanced", "night"],
    ),
    row(
        "Buffer cache",
        "playerBufferCacheMb",
        &["100", "500", "1000", "2000", "-1"],
    ),
    row(
        "Forward buffer",
        "playerForwardBufferSeconds",
        &["30", "60", "120", "300", "600"],
    ),
    row(
        "Back buffer",
        "playerBackBufferSeconds",
        &["0", "15", "30", "60", "120", "300"],
    ),
];

pub(in super::super) const VIDEO_GROUPS: [(usize, &str); 4] = [
    (3, "settings.group.dolby_vision"),
    (25, "settings.group.sources_video"),
    (4, "settings.group.upscaling_motion"),
    (4, "settings.group.player_advanced"),
];

pub(in super::super) const SKIP_SETTINGS: [SettingsRow; 5] = [
    row("Auto skip intro", "autoSkipIntro", &[]),
    row("Anime skip integration", "useAnimeSkip", &[]),
    row("Chapter skip", "useChapterSkip", &[]),
    row("Skip segments", "useSkipSegments", &[]),
    row("Compare nearby episode", "compareNearbyEpisode", &[]),
];

pub(in super::super) const SKIP_GROUPS: [(usize, &str); 1] = [(5, "settings.group.skipping")];

pub(in super::super) const LANGUAGE_OPTIONS: &[&str] = &[
    "none", "af", "am", "hy", "az", "id", "ms", "be", "bn", "bs", "bg", "my", "ca", "zh", "cy",
    "da", "de", "et", "en", "es", "eu", "tl", "fr", "ga", "gl", "ka", "el", "gu", "hi", "hr", "zu",
    "it", "ja", "kn", "kk", "km", "sw", "ko", "lo", "lv", "lt", "mk", "hu", "ml", "mt", "mr", "mn",
    "nl", "ne", "no", "uz", "pl", "pt", "pa", "ro", "ru", "sr", "sq", "si", "sk", "sl", "fi", "sv",
    "ta", "te", "th", "tr", "uk", "vi", "is", "cs", "he", "ur", "ar", "fa",
];

pub(in super::super) const AUDIO_LANGUAGE_OPTIONS: &[&str] = &[
    "default", "device", "original", "af", "am", "hy", "az", "id", "ms", "be", "bn", "bs", "bg",
    "my", "ca", "zh", "cy", "da", "de", "et", "en", "es", "eu", "tl", "fr", "ga", "gl", "ka", "el",
    "gu", "hi", "hr", "zu", "it", "ja", "kn", "kk", "km", "sw", "ko", "lo", "lv", "lt", "mk", "hu",
    "ml", "mt", "mr", "mn", "nl", "ne", "no", "uz", "pl", "pt", "pa", "ro", "ru", "sr", "sq", "si",
    "sk", "sl", "fi", "sv", "ta", "te", "th", "tr", "uk", "vi", "is", "cs", "he", "ur", "ar", "fa",
];

pub(in super::super) const SUBTITLE_LANGUAGE_OPTIONS: &[&str] = &[
    "none", "device", "forced", "af", "am", "hy", "az", "id", "ms", "be", "bn", "bs", "bg", "my",
    "ca", "zh", "cy", "da", "de", "et", "en", "es", "eu", "tl", "fr", "ga", "gl", "ka", "el", "gu",
    "hi", "hr", "zu", "it", "ja", "kn", "kk", "km", "sw", "ko", "lo", "lv", "lt", "mk", "hu", "ml",
    "mt", "mr", "mn", "nl", "ne", "no", "uz", "pl", "pt", "pa", "ro", "ru", "sr", "sq", "si", "sk",
    "sl", "fi", "sv", "ta", "te", "th", "tr", "uk", "vi", "is", "cs", "he", "ur", "ar", "fa",
];

pub(in super::super) const SUBTITLES_SETTINGS: [SettingsRow; 19] = [
    row(
        "Preferred audio",
        "preferredAudioLanguage",
        AUDIO_LANGUAGE_OPTIONS,
    ),
    row(
        "Secondary audio",
        "secondaryAudioLanguage",
        LANGUAGE_OPTIONS,
    ),
    row("Anime Japanese audio", "animePreferJapaneseAudio", &[]),
    row(
        "Preferred subtitle language",
        "preferredSubtitleLanguage",
        SUBTITLE_LANGUAGE_OPTIONS,
    ),
    row(
        "Secondary subtitle",
        "secondarySubtitleLanguage",
        LANGUAGE_OPTIONS,
    ),
    row("Auto-enable subtitles", "autoEnableSubtitles", &[]),
    row("Subtitle font", "subtitleFont", &[]),
    row(
        "Subtitle position",
        "subtitlePosition",
        &["100", "90", "80", "70"],
    ),
    row(
        "Subtitle size",
        "subtitleSize",
        &["50", "75", "100", "125", "150", "200"],
    ),
    row(
        "Subtitle text",
        "subtitleColor",
        &[
            "#FFFFFF", "#000000", "#FFE45C", "#FF5D5D", "#3F7CFF", "#54D17A", "#FF8A3D", "#C084FC",
        ],
    ),
    row(
        "Text transparency",
        "subtitleTextOpacity",
        &["1.0", "0.75", "0.5", "0.25", "0.0"],
    ),
    row(
        "Subtitle background",
        "subtitleBackgroundColor",
        &["#000000", "#FFFFFF", "#FFE45C", "#FF5D5D", "#3F7CFF"],
    ),
    row(
        "Background transparency",
        "subtitleBackgroundOpacity",
        &["1.0", "0.75", "0.5", "0.25", "0.0"],
    ),
    row(
        "Subtitle outline",
        "subtitleOutlineColor",
        &["#000000", "#FFFFFF", "#FFE45C", "#FF5D5D", "#3F7CFF"],
    ),
    row(
        "Outline transparency",
        "subtitleOutlineOpacity",
        &["1.0", "0.75", "0.5", "0.25", "0.0"],
    ),
    row(
        "Outline size",
        "subtitleOutlineSize",
        &["0", "1", "2", "3", "4", "5"],
    ),
    row("Bold subtitles", "subtitleBold", &[]),
    row("Subtitle shadow", "subtitleShadow", &[]),
    row("Force subtitle style", "subtitleForceStyle", &[]),
];

pub(in super::super) const SUBTITLES_GROUPS: [(usize, &str); 2] = [
    (6, "settings.group.audio_subtitles"),
    (13, "settings.group.subtitle_style"),
];

pub(in super::super) const PLAYER_SETTINGS: [SettingsRow; 19] = [
    row("Pause screen info", "pauseMetadataOverlayEnabled", &[]),
    row("Content warnings", "contentWarningsEnabled", &[]),
    row("Content info", "playerShowTitle", &[]),
    row("Up next card", "playerShowUpNextCard", &[]),
    row("Audio and subtitles", "playerShowAudioSubtitles", &[]),
    row("Speed", "playerShowSpeed", &[]),
    row("Episode picker", "playerShowEpisodes", &[]),
    row("Next episode button", "playerShowNextEpisode", &[]),
    row("Player settings", "playerShowSettings", &[]),
    row("Volume", "playerShowVolume", &[]),
    row("Fullscreen", "playerShowFullscreen", &[]),
    row("Cast", "playerShowCast", &[]),
    row("Mark segment", "playerShowMarkSegment", &[]),
    row("Segments on seek bar", "playerShowSegments", &[]),
    row("Chapters on seek bar", "playerShowChapters", &[]),
    row("People in the scene", "playerShowSpeakers", &[]),
    row("Brightness and volume gestures", "playerGestures", &[]),
    row("Double-tap to seek", "playerDoubleTapSeek", &[]),
    row("Controls in the middle", "playerCenterControls", &[]),
];

pub(in super::super) const PLAYER_GROUPS: [(usize, &str); 3] = [
    (4, "settings.group.player_overlay"),
    (12, "settings.group.player_controls"),
    (3, "settings.group.player_touch"),
];
