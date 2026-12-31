use super::{choice, flag};
use crate::player::streams::stream_policy::{iso_639_1_of, normalize_language_preference};
use serde_json::{Value, json};

pub const WIFI_ONLY_BLOCKED: &str = "torrent_wifi_only";

pub fn torrents_allowed_on_network(prefs: &Value, metered: bool) -> bool {
    !(metered && flag(prefs, "torrentWifiOnly", false))
}

pub fn torrent_engine_settings(prefs: &Value, android: bool) -> Value {
    let preload_mb = match choice(prefs, "torrentSpeedPreset") {
        Some("fast") => 32,
        Some("ultra_fast") => 64,
        _ => 16,
    };
    let cache_limit_mb = match choice(prefs, "torrentCachePreset") {
        Some("2gb") => 2 * 1024,
        Some("5gb") => 5 * 1024,
        Some("10gb") => 10 * 1024,
        Some("unlimited") => 0,
        _ if android => 256,
        _ => 5 * 1024,
    };
    json!({"PreloadSize": preload_mb, "CacheLimitMb": cache_limit_mb})
}

pub fn download_subtitle<'a>(
    prefs: &Value,
    subtitles: &'a [Value],
    app_language: &str,
) -> Option<&'a Value> {
    if choice(prefs, "downloadSubtitleLanguage") == Some("off") {
        return None;
    }
    let canonical =
        |language: &str| iso_639_1_of(&normalize_language_preference(language)).to_string();
    let preferred = match choice(prefs, "preferredSubtitleLanguage") {
        Some("none") => return None,
        Some("device" | "forced") | None => app_language,
        Some(language) => language,
    };
    [Some(preferred), choice(prefs, "secondarySubtitleLanguage")]
        .into_iter()
        .flatten()
        .map(canonical)
        .filter(|language| !language.is_empty() && language != "none")
        .find_map(|language| {
            subtitles.iter().find(|subtitle| {
                choice(subtitle, "url").is_some()
                    && choice(subtitle, "lang").is_some_and(|found| canonical(found) == language)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_subtitle_matches_three_letter_codes_and_falls_back_to_secondary() {
        let subtitles = [
            json!({"url": "a", "lang": "ger"}),
            json!({"url": "b", "lang": "tur"}),
        ];
        let prefs = json!({"preferredSubtitleLanguage": "fr", "secondarySubtitleLanguage": "tr"});
        assert_eq!(
            download_subtitle(&prefs, &subtitles, "en").map(|found| &found["url"]),
            Some(&json!("b"))
        );
        assert_eq!(download_subtitle(&json!({}), &subtitles, "en"), None);
        assert_eq!(
            download_subtitle(
                &json!({"downloadSubtitleLanguage": "off"}),
                &subtitles,
                "de"
            ),
            None
        );
    }

    #[test]
    fn automatic_cache_is_small_on_android() {
        assert_eq!(
            torrent_engine_settings(&json!({}), true)["CacheLimitMb"],
            256
        );
        assert_eq!(
            torrent_engine_settings(&json!({"torrentCachePreset": "unlimited"}), true)["CacheLimitMb"],
            0
        );
    }
}
