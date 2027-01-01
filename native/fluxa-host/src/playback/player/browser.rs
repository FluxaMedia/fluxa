use fluxa_ui::localized;
use serde_json::Value;

use super::PlayerSession;
use super::overlay::current_stream;
use crate::{Snapshot, VideoStatus};

const NO_VIDEO: &str = "browser:video";
pub(super) const NO_AUDIO: &str = "browser:audio";
const NETWORK: &str = "browser:network";

pub(super) fn explain(
    player: &mut PlayerSession,
    status: &mut VideoStatus,
    snapshot: &Snapshot,
) -> Option<String> {
    if status.error.as_deref() == Some(NETWORK) {
        status.error = None;
        player.error = Some(localized("player.error_network", &player.language));
        return None;
    }
    let audio = match status.error.as_deref() {
        Some(NO_VIDEO) => false,
        Some(NO_AUDIO) => true,
        _ => return None,
    };
    status.error = None;
    let text = stream_text(
        current_stream(player, snapshot),
        player.loaded_url.as_deref(),
    );
    let (format, key) = if audio {
        (audio_format(&text), "player.browser_audio")
    } else {
        (video_format(&text), "player.browser_video")
    };
    let message = match format {
        Some(format) => {
            localized(&format!("{key}_format"), &player.language).replace("{format}", &format)
        }
        None => localized(key, &player.language),
    };
    if !audio {
        player.error = Some(message);
        return None;
    }
    if player.audio_warned == player.loaded_url {
        return None;
    }
    player.audio_warned.clone_from(&player.loaded_url);
    Some(message)
}

fn stream_text(stream: Option<&Value>, url: Option<&str>) -> String {
    let fields = ["/name", "/title", "/description", "/behaviorHints/filename"];
    stream
        .into_iter()
        .flat_map(|stream| {
            fields
                .iter()
                .filter_map(|field| stream.pointer(field)?.as_str())
        })
        .chain(url)
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '+')
}

fn audio_format(text: &str) -> Option<String> {
    let has = |test: fn(&str) -> bool| words(text).any(test);
    let name = if has(|word| word.starts_with("truehd")) {
        "Dolby TrueHD"
    } else if has(|word| word.starts_with("dts")) {
        "DTS"
    } else if has(|word| word.starts_with("ddp") || word.starts_with("dd+") || word == "eac3") {
        "Dolby Digital Plus (DD+)"
    } else if has(|word| word == "ac3" || word == "dd") {
        "Dolby Digital"
    } else {
        return None;
    };
    Some(name.to_owned())
}

fn video_format(text: &str) -> Option<String> {
    let codec = if words(text).any(|word| matches!(word, "hevc" | "x265" | "h265"))
        || text.contains("h.265")
    {
        Some("HEVC (H.265)")
    } else if words(text).any(|word| word == "av1") {
        Some("AV1")
    } else if words(text).any(|word| word == "vc1") || text.contains("vc-1") {
        Some("VC-1")
    } else {
        None
    };
    let container = words(text).any(|word| word == "mkv").then_some("MKV");
    let found: Vec<&str> = codec.into_iter().chain(container).collect();
    (!found.is_empty()).then(|| found.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_names_tell_which_codec_the_browser_refused() {
        let amazon = "show s01e01 1080p amzn web-dl ddp5.1 h.264.mkv";
        assert_eq!(
            audio_format(amazon).as_deref(),
            Some("Dolby Digital Plus (DD+)")
        );
        assert_eq!(video_format(amazon).as_deref(), Some("MKV"));
        assert_eq!(
            video_format("film 2160p x265").as_deref(),
            Some("HEVC (H.265)")
        );
        assert_eq!(audio_format("film aac 2.0"), None);
    }
}
