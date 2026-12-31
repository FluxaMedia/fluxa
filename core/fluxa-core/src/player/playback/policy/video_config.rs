use crate::profile::prefs::{int, safe_audio_processing_mode, safe_player_buffer_cache_mb};
use serde_json::{Map, Value, json};

const DEFAULT_FORWARD_BUFFER_SECS: i64 = 60;
const ROUTE_OWNED_OPTIONS: [&str; 3] = ["audio-spdif", "audio-channels", "af"];

fn audio_filter(mode: &str) -> &'static str {
    match mode {
        "balanced" => {
            "lavfi=[acompressor=threshold=0.78:ratio=1.5:attack=30:release=300:link=maximum,alimiter=limit=0.98]"
        }
        "night" => {
            "lavfi=[acompressor=threshold=0.55:ratio=3:attack=20:release=250:link=maximum,alimiter=limit=0.98]"
        }
        _ => "",
    }
}

const BITSTREAMS: [&str; 5] = ["truehd", "dts-hd", "eac3", "ac3", "dts"];

struct AudioOutput {
    spdif: String,
    channels: &'static str,
    filter: String,
}

fn audio_output(settings: &Value, mode: &str) -> AudioOutput {
    let device = &settings["audioOutput"];
    let accepts = |codec: &str| {
        device["passthrough"]
            .as_array()
            .is_some_and(|codecs| codecs.iter().any(|value| value == codec))
    };
    let max_channels = device["maxChannels"].as_u64().filter(|count| *count > 0);
    let stereo_pcm = max_channels.is_some_and(|count| count <= 2);
    // ARC takes E-AC3 at more than AC3's 640 kbps, S/PDIF only AC3.
    let encoder = if !stereo_pcm {
        ""
    } else if device["eac3Encode"] == true && accepts("eac3") {
        "lavcac3enc=encoder=eac3:bitrate=1024"
    } else if device["ac3Encode"] == true && accepts("ac3") {
        "lavcac3enc"
    } else {
        ""
    };
    let encode = !encoder.is_empty();
    let channels = match max_channels {
        _ if encode => "5.1,stereo",
        Some(8..) => "7.1,5.1,stereo",
        Some(6..) => "5.1,stereo",
        Some(_) => "stereo",
        None => "auto-safe",
    };
    let spdif = BITSTREAMS
        .into_iter()
        .filter(|codec| accepts(codec) && (mode == "reference" || encode && *codec == "ac3"))
        .collect::<Vec<_>>()
        .join(",");
    let filter = [audio_filter(mode), encoder]
        .into_iter()
        .filter(|filter| !filter.is_empty())
        .collect::<Vec<_>>()
        .join(",");
    AudioOutput {
        spdif,
        channels,
        filter,
    }
}

const UNKNOWN_MEMORY_LIMIT_MB: i64 = 2000;

fn buffer_options(settings: &Value) -> Map<String, Value> {
    let limit = settings["deviceMemoryMb"]
        .as_i64()
        .map_or(UNKNOWN_MEMORY_LIMIT_MB, |total| (total / 8).max(64));
    let forward = int(settings, "playerForwardBufferSeconds").map(|secs| secs.clamp(10, 600));
    let back = int(settings, "playerBackBufferSeconds").map(|secs| secs.clamp(0, 300));
    let chosen = int(settings, "playerBufferCacheMb");
    let cache = match chosen {
        Some(..0) => limit,
        chosen => i64::from(safe_player_buffer_cache_mb(chosen.map(|mb| mb as i32))).min(limit),
    };
    let mut options = Map::new();
    let mut set = |name: &str, value: String| options.insert(name.to_owned(), value.into());
    if let Some(secs) = forward {
        set("cache-secs", secs.to_string());
    }
    if chosen.is_some() {
        set("demuxer-max-bytes", format!("{cache}MiB"));
    }
    if let Some(secs) = back {
        let ahead = forward.unwrap_or(DEFAULT_FORWARD_BUFFER_SECS);
        let kept = (cache * secs / ahead).min(cache / 2);
        set("demuxer-max-back-bytes", format!("{kept}MiB"));
        set(
            "demuxer-donate-buffer",
            if secs == 0 { "no" } else { "yes" }.to_owned(),
        );
    }
    options
}

fn custom_options(text: &str) -> String {
    text.lines()
        .filter_map(|line| {
            let (key, value) = line.trim().split_once('=')?;
            let key = key.trim();
            let owned = key.starts_with('#') || ROUTE_OWNED_OPTIONS.contains(&key);
            (!key.is_empty() && !owned).then(|| format!("{key}={}", value.trim()))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn video_config_plan_json(input: &str) -> Option<String> {
    let settings: Value = serde_json::from_str(input).ok()?;
    let text = |key: &str| {
        settings
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
    };
    let or = |key: &str, fallback: &'static str| match text(key) {
        "" => fallback.to_owned(),
        value => value.to_owned(),
    };
    let language = |key: &str| match text(key) {
        "none" => "",
        value => value,
    };
    let mode = safe_audio_processing_mode(Some(text("audioProcessingMode")));
    let audio = audio_output(&settings, mode);
    let buffer = buffer_options(&settings);
    let mpv_options = buffer
        .iter()
        .filter_map(|(name, value)| Some(format!("{name}={}", value.as_str()?)))
        .chain([custom_options(text("mpvCustomOptions"))])
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    Some(
        json!({
            "mpvOptions": mpv_options,
            "bufferOptions": buffer,
            "audioFilter": audio.filter,
            "audioSpdif": audio.spdif,
            "audioChannels": audio.channels,
            "passthrough": mode == "reference",
            "dolbyVisionMode": or("dolbyVisionMode", "auto").replace('_', "-"),
            "dolbyVisionTonemap": or("dolbyVisionTonemap", "auto"),
            "displayPeakNits": or("displayPeakNits", "0"),
            "audioLanguage": language("preferredAudioLanguage"),
            "subtitleLanguage": language("preferredSubtitleLanguage"),
        })
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(settings: Value) -> Value {
        serde_json::from_str(&video_config_plan_json(&settings.to_string()).unwrap()).unwrap()
    }

    #[test]
    fn route_owned_audio_options_are_dropped() {
        let plan = plan(json!({
            "mpvCustomOptions": "# note\naudio-spdif=ac3\n af = lavfi=x \nhwdec=auto\nno-equals\n"
        }));
        assert_eq!(plan["mpvOptions"], "hwdec=auto");
    }

    #[test]
    fn processing_mode_picks_filter_and_passthrough() {
        let night = plan(json!({"audioProcessingMode": "night"}));
        assert!(
            night["audioFilter"]
                .as_str()
                .unwrap()
                .contains("threshold=0.55")
        );
        assert_eq!(night["passthrough"], false);
        let unknown = plan(json!({"audioProcessingMode": "bogus"}));
        assert_eq!(unknown["audioFilter"], "");
        assert_eq!(unknown["passthrough"], true);
    }

    #[test]
    fn surround_sink_keeps_lossless_bitstreams() {
        let plan = plan(json!({
            "audioOutput": {"passthrough": ["ac3", "truehd"], "maxChannels": 8, "ac3Encode": true}
        }));
        assert_eq!(plan["audioSpdif"], "truehd,ac3");
        assert_eq!(plan["audioChannels"], "7.1,5.1,stereo");
        assert_eq!(plan["audioFilter"], "");
    }

    #[test]
    fn stereo_only_link_encodes_surround_as_dolby_digital() {
        let plan = plan(json!({
            "audioProcessingMode": "night",
            "audioOutput": {"passthrough": ["ac3", "eac3"], "maxChannels": 2, "ac3Encode": true}
        }));
        assert_eq!(plan["audioSpdif"], "ac3");
        assert_eq!(plan["audioChannels"], "5.1,stereo");
        assert!(
            plan["audioFilter"]
                .as_str()
                .unwrap()
                .ends_with(",lavcac3enc")
        );
    }

    #[test]
    fn a_link_that_takes_eac3_gets_that_instead_of_ac3() {
        let plan = plan(json!({
            "audioOutput": {"passthrough": ["ac3", "eac3"], "maxChannels": 2, "eac3Encode": true}
        }));
        assert_eq!(plan["audioSpdif"], "eac3,ac3");
        assert_eq!(plan["audioFilter"], "lavcac3enc=encoder=eac3:bitrate=1024");
    }

    #[test]
    fn untouched_buffers_keep_each_player_default() {
        let plan = plan(json!({"deviceMemoryMb": 8000}));
        assert_eq!(plan["bufferOptions"], json!({}));
        assert_eq!(plan["mpvOptions"], "");
    }

    #[test]
    fn chosen_buffers_split_the_cache_by_seconds() {
        let plan = plan(json!({
            "playerBufferCacheMb": "500",
            "playerForwardBufferSeconds": "120",
            "playerBackBufferSeconds": "30",
            "deviceMemoryMb": 16000,
        }));
        assert_eq!(plan["bufferOptions"]["cache-secs"], "120");
        assert_eq!(plan["bufferOptions"]["demuxer-max-bytes"], "500MiB");
        assert_eq!(plan["bufferOptions"]["demuxer-max-back-bytes"], "125MiB");
        assert!(
            plan["mpvOptions"]
                .as_str()
                .unwrap()
                .contains("cache-secs=120")
        );
    }

    #[test]
    fn unlimited_cache_stays_within_a_television_memory() {
        let plan = plan(json!({"playerBufferCacheMb": "-1", "deviceMemoryMb": 1700}));
        assert_eq!(plan["bufferOptions"]["demuxer-max-bytes"], "212MiB");
    }

    #[test]
    fn unknown_output_is_left_to_the_player() {
        let plan = plan(json!({}));
        assert_eq!(plan["audioSpdif"], "");
        assert_eq!(plan["audioChannels"], "auto-safe");
    }

    #[test]
    fn blank_settings_fall_back_to_defaults() {
        let plan = plan(json!({
            "dolbyVisionMode": "profile_5",
            "preferredAudioLanguage": "none",
            "preferredSubtitleLanguage": "tr",
        }));
        assert_eq!(plan["dolbyVisionMode"], "profile-5");
        assert_eq!(plan["dolbyVisionTonemap"], "auto");
        assert_eq!(plan["displayPeakNits"], "0");
        assert_eq!(plan["audioLanguage"], "");
        assert_eq!(plan["subtitleLanguage"], "tr");
    }
}
