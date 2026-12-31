use crate::player::streams::stream_policy::{
    SubtitleKind, SubtitleSelectionTrack, find_preferred_subtitle_index_in_tracks,
    is_forced_subtitle, subtitle_kind,
    iso_639_1_of, normalize_language_preference, resolve_content_language,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AudioTrackIn {
    id: String,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    commentary: bool,
    #[serde(default)]
    is_selected: bool,
}

/// Someone talking about the film, or describing its pictures.
fn is_side_track(label: Option<&str>) -> bool {
    let label = label.unwrap_or_default().to_lowercase();
    ["commentary", "descriptive", "description", "described"]
        .iter()
        .any(|word| label.contains(word))
}

fn canonical_language(language: &str) -> String {
    let base = normalize_language_preference(language);
    iso_639_1_of(&base).to_string()
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct TrackPrefs {
    preferred_audio_language: Option<String>,
    secondary_audio_language: Option<String>,
    preferred_subtitle_language: Option<String>,
    secondary_subtitle_language: Option<String>,
    auto_enable_subtitles: Option<bool>,
    /// "auto", "always" or "off".
    signs_only_subtitles: Option<String>,
    anime_prefer_japanese_audio: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct TrackInput {
    audio_tracks: Vec<Value>,
    subtitle_tracks: Vec<SubtitleSelectionTrack>,
    prefs: TrackPrefs,
    /// The audio picked by hand for this title.
    chosen_audio_language: Option<String>,
    last_audio_language: Option<String>,
    last_subtitle_language: Option<String>,
    original_language: Option<String>,
    language: Option<String>,
    country: Option<String>,
    device_languages: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TrackPlan {
    audio_id: Option<String>,
    subtitle_id: Option<String>,
    disable_subtitles: bool,
    audio_languages: Vec<String>,
}

pub(crate) fn player_track_plan_json(input: &str) -> Option<String> {
    let input: TrackInput = serde_json::from_str(input).ok()?;
    let prefs = &input.prefs;
    let audio_id = pick_audio(&input);

    let last_subtitle = last_subtitle(&input);
    let subtitles_off = last_subtitle == Some("__off__")
        || (last_subtitle.is_none() && prefs.auto_enable_subtitles == Some(false));
    let subtitle_index =
        (!subtitles_off).then(|| pick_subtitle(&input, audio_id.as_deref())).flatten();
    let track_id = |index: usize| input.subtitle_tracks.get(index)?.id.clone();
    serde_json::to_string(&TrackPlan {
        audio_id,
        subtitle_id: subtitle_index.and_then(track_id),
        disable_subtitles: subtitle_index.is_none(),
        audio_languages: wanted_audio_languages(&input),
    })
    .ok()
}

fn device_languages(input: &TrackInput) -> Vec<String> {
    input
        .device_languages
        .iter()
        .map(|language| canonical_language(language))
        .filter(|language| !language.is_empty())
        .collect()
}

/// The subtitles that were on last. They may just have fitted the audio of that
/// time: a language set in the settings goes first.
fn last_subtitle(input: &TrackInput) -> Option<&str> {
    let unset = matches!(
        input.prefs.preferred_subtitle_language.as_deref().map(str::trim),
        None | Some("" | "none")
    );
    input.last_subtitle_language.as_deref().filter(|value| unset && !value.is_empty())
}

/// The language of the audio that will play.
fn audio_language(input: &TrackInput, picked: Option<&str>) -> String {
    let tracks: Vec<AudioTrackIn> = input
        .audio_tracks
        .iter()
        .filter_map(|value| serde_json::from_value(value.clone()).ok())
        .collect();
    tracks
        .iter()
        .find(|track| Some(track.id.as_str()) == picked)
        .or_else(|| tracks.iter().find(|track| track.is_selected))
        .or(tracks.first())
        .map(track_language)
        .unwrap_or_default()
}

/// Audio in the language of the subtitles needs only signs, songs and foreign lines,
/// or nothing. Any other audio needs the whole subtitles, never the track of signs.
fn pick_by_audio(input: &TrackInput, languages: &[String], audio: &str) -> Option<usize> {
    let tracks = &input.subtitle_tracks;
    let own_audio = languages.iter().any(|language| canonical_language(language) == audio);
    let signs_only = match input.prefs.signs_only_subtitles.as_deref() {
        Some("always") => true,
        Some("off") => false,
        _ => own_audio,
    };
    let rank = |track: &SubtitleSelectionTrack| {
        let format = track.format.as_deref().unwrap_or_default().to_lowercase();
        let styled = format.contains("ass") || format.contains("ssa");
        let picture = ["pgs", "vobsub", "dvd", "dvb"].iter().any(|name| format.contains(name));
        let format = if styled { 0 } else { 1 + u8::from(picture) };
        if track.commentary || is_side_track(Some(&track.label)) {
            return None;
        }
        match (subtitle_kind(track), signs_only) {
            (SubtitleKind::Signs, true) if styled => Some((0, format)),
            (SubtitleKind::Forced, true) => Some((1 + u8::from(!styled), format)),
            (SubtitleKind::Signs, true) => Some((3, format)),
            (SubtitleKind::Full, false) => Some((0, format)),
            (SubtitleKind::HearingImpaired, false) => Some((1, format)),
            _ => None,
        }
    };
    let mut fitting: Vec<_> =
        (0..tracks.len()).filter_map(|at| Some((rank(&tracks[at])?, at))).collect();
    fitting.sort_unstable();
    let candidates: Vec<_> = fitting.iter().map(|(_, at)| tracks[*at].clone()).collect();
    languages.iter().chain(&input.prefs.secondary_subtitle_language).find_map(|language| {
        let at =
            find_preferred_subtitle_index_in_tracks(&candidates, None, Some(language), None);
        Some(fitting.get(usize::try_from(at).ok()?)?.1)
    })
}

fn pick_subtitle(input: &TrackInput, audio_id: Option<&str>) -> Option<usize> {
    let tracks = &input.subtitle_tracks;
    let prefs = &input.prefs;
    let secondary = prefs.secondary_subtitle_language.as_deref();
    let find = |primary: Option<&str>| {
        let index = find_preferred_subtitle_index_in_tracks(tracks, None, primary, secondary);
        (index >= 0).then_some(index as usize)
    };
    let last = last_subtitle(input).filter(|value| *value != "__off__");
    if last.is_some() {
        let index = find_preferred_subtitle_index_in_tracks(
            tracks,
            last,
            prefs.preferred_subtitle_language.as_deref(),
            secondary,
        );
        return (index >= 0).then_some(index as usize);
    }
    match prefs.preferred_subtitle_language.as_deref() {
        Some("forced") => {
            let forced: Vec<usize> = (0..tracks.len())
                .filter(|index| is_forced_subtitle(&tracks[*index]))
                .collect();
            let device = device_languages(input);
            forced
                .iter()
                .copied()
                .find(|index| {
                    let language = tracks[*index]
                        .language
                        .as_deref()
                        .map(canonical_language)
                        .unwrap_or_default();
                    device.contains(&language)
                })
                .or_else(|| forced.first().copied())
                .or_else(|| find(None))
        }
        Some("device") => {
            pick_by_audio(input, &device_languages(input), &audio_language(input, audio_id))
        }
        Some(preferred) if !matches!(preferred.trim(), "" | "none") => {
            pick_by_audio(input, &[preferred.to_owned()], &audio_language(input, audio_id))
        }
        _ => find(None),
    }
}

/// The audio languages to look for, best first; known before the file is open.
fn wanted_audio_languages(input: &TrackInput) -> Vec<String> {
    let known = |value: &&str| !value.trim().is_empty();
    let chosen = input.chosen_audio_language.as_deref().filter(known);
    // What played last may just have been the file's default: a language set in the
    // settings goes first.
    let unset = matches!(
        input.prefs.preferred_audio_language.as_deref().map(str::trim),
        None | Some("" | "none" | "default")
    );
    let remembered = input.last_audio_language.as_deref().filter(known).filter(|_| unset);
    let original = resolve_content_language(
        input
            .original_language
            .as_deref()
            .or(input.language.as_deref()),
        input.country.as_deref(),
    );
    let primary = match (remembered, input.prefs.preferred_audio_language.as_deref()) {
        (Some(last), _) => vec![canonical_language(last)],
        (None, Some("default")) => Vec::new(),
        (None, Some("device")) => device_languages(input),
        (None, Some("original")) => original
            .map(|language| vec![language])
            .unwrap_or_else(|| device_languages(input)),
        (None, preferred) => {
            let japanese = input.prefs.anime_prefer_japanese_audio == Some(true)
                && original.as_deref().map(canonical_language).as_deref() == Some("ja");
            japanese
                .then(|| "ja".to_owned())
                .into_iter()
                .chain(preferred.map(canonical_language))
                .collect()
        }
    };
    let secondary = input
        .prefs
        .secondary_audio_language
        .as_deref()
        .map(canonical_language)
        .unwrap_or_default();
    chosen
        .map(canonical_language)
        .into_iter()
        .chain(primary)
        .chain([secondary])
        .filter(|language: &String| !language.is_empty() && language != "none")
        .collect()
}

fn pick_audio(input: &TrackInput) -> Option<String> {
    let tracks: Vec<AudioTrackIn> = input
        .audio_tracks
        .iter()
        .filter_map(|value| serde_json::from_value(value.clone()).ok())
        .collect();
    if tracks.is_empty() {
        return None;
    }
    let side = |track: &AudioTrackIn| {
        track.commentary || is_side_track(track.label.as_deref())
    };
    let normal: Vec<_> = tracks.iter().filter(|track| !side(track)).collect();
    // Of several tracks in the language: the one the player opened with, else the
    // file's first. A commentary is never taken, not even as the only one in it.
    wanted_audio_languages(input)
        .into_iter()
        .find_map(|language| {
            normal
                .iter()
                .filter(|track| track_language(track) == language)
                .min_by_key(|track| !track.is_selected)
        })
        .or_else(|| {
            let opened = tracks.iter().any(|track| track.is_selected && side(track));
            normal.first().filter(|_| opened)
        })
        .map(|track| track.id.clone())
}

fn track_language(track: &AudioTrackIn) -> String {
    track
        .language
        .as_deref()
        .map(canonical_language)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tracks_follow_preferred_then_secondary_languages() {
        let result: Value = serde_json::from_str(
            &player_track_plan_json(
                &json!({
                    "audioTracks": [
                        {"id": "1", "language": "eng"},
                        {"id": "2", "language": "jpn"}
                    ],
                    "subtitleTracks": [
                        {"id": "s1", "label": "English", "language": "en"},
                        {"id": "s2", "label": "Turkish", "language": "tr"}
                    ],
                    "prefs": {
                        "preferredAudioLanguage": "fr",
                        "secondaryAudioLanguage": "ja",
                        "preferredSubtitleLanguage": "tr",
                        "secondarySubtitleLanguage": "en"
                    }
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(result["audioId"], "2");
        assert_eq!(result["subtitleId"], "s2");
        assert!(result.get("secondarySubtitleId").is_none());
    }

    #[test]
    fn subtitles_stay_off_when_user_turned_them_off() {
        let result: Value = serde_json::from_str(
            &player_track_plan_json(
                &json!({
                    "subtitleTracks": [{"id": "s1", "label": "English", "language": "en"}],
                    "lastSubtitleLanguage": "__off__",
                    "prefs": {"preferredSubtitleLanguage": "none", "secondarySubtitleLanguage": "en"}
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(result["disableSubtitles"], true);
        assert!(result["subtitleId"].is_null());
    }

    fn plan(input: Value) -> Value {
        serde_json::from_str(&player_track_plan_json(&input.to_string()).unwrap()).unwrap()
    }

    #[test]
    fn original_audio_uses_content_language_then_country_then_device() {
        let tracks = json!([{"id": "1", "language": "eng"}, {"id": "2", "language": "kor"}]);
        let by_language = plan(json!({
            "audioTracks": tracks,
            "prefs": {"preferredAudioLanguage": "original"},
            "originalLanguage": "ko",
            "deviceLanguages": ["en-US"]
        }));
        assert_eq!(by_language["audioId"], "2");
        let by_country = plan(json!({
            "audioTracks": tracks,
            "prefs": {"preferredAudioLanguage": "original"},
            "country": "South Korea"
        }));
        assert_eq!(by_country["audioId"], "2");
        let unknown = plan(json!({
            "audioTracks": tracks,
            "prefs": {"preferredAudioLanguage": "original"},
            "deviceLanguages": ["en-US"]
        }));
        assert_eq!(unknown["audioId"], "1");
    }

    #[test]
    fn audio_languages_are_known_before_the_file_is_open() {
        let result = plan(json!({
            "prefs": {"preferredAudioLanguage": "eng", "secondaryAudioLanguage": "ja"}
        }));
        assert_eq!(result["audioLanguages"], json!(["en", "ja"]));
        let remembered = plan(json!({
            "lastAudioLanguage": "jpn",
            "prefs": {"preferredAudioLanguage": "default"}
        }));
        assert_eq!(remembered["audioLanguages"], json!(["ja"]));
        let file_default = plan(json!({"prefs": {"preferredAudioLanguage": "default"}}));
        assert_eq!(file_default["audioLanguages"], json!([]));
    }

    #[test]
    fn the_audio_setting_beats_what_happened_to_play_last() {
        let languages = |chosen: Value, anime: bool| {
            plan(json!({
                "chosenAudioLanguage": chosen,
                "lastAudioLanguage": "jpn",
                "originalLanguage": "ja",
                "prefs": {"preferredAudioLanguage": "en", "animePreferJapaneseAudio": anime}
            }))["audioLanguages"]
                .clone()
        };
        assert_eq!(languages(Value::Null, false), json!(["en"]));
        assert_eq!(languages(json!("jpn"), false), json!(["ja", "en"]));
        assert_eq!(languages(Value::Null, true), json!(["ja", "en"]));
    }

    #[test]
    fn a_commentary_is_not_taken_for_the_audio() {
        let picked = |selected: &str| {
            let track = |id: &str, label: &str, language: &str| {
                json!({"id": id, "label": label, "language": language, "isSelected": id == selected})
            };
            plan(json!({
                "audioTracks": [
                    track("1", "", "eng"),
                    track("2", "", "jpn"),
                    track("3", "AC-3 5.1", "eng"),
                    track("4", "Audio Commentary", "eng")
                ],
                "prefs": {"preferredAudioLanguage": "en"}
            }))["audioId"]
                .clone()
        };
        assert_eq!(picked("1"), "1");
        assert_eq!(picked("2"), "1");
        assert_eq!(picked("3"), "3");
        assert_eq!(picked("4"), "1");
        // Marked by the file, better sound, the only one in English: still not it.
        let marked = plan(json!({
            "audioTracks": [
                {"id": "7", "label": "TrueHD 7.1", "language": "eng", "commentary": true, "isSelected": true},
                {"id": "8", "label": "Stereo", "language": "jpn"}
            ],
            "prefs": {"preferredAudioLanguage": "en"}
        }));
        assert_eq!(marked["audioId"], "8");
    }

    #[test]
    fn default_audio_leaves_file_default_unless_secondary_is_set() {
        let tracks = json!([{"id": "1", "language": "eng"}, {"id": "2", "language": "jpn"}]);
        let plain = plan(json!({
            "audioTracks": tracks,
            "prefs": {"preferredAudioLanguage": "default"}
        }));
        assert!(plain["audioId"].is_null());
        let with_secondary = plan(json!({
            "audioTracks": tracks,
            "prefs": {"preferredAudioLanguage": "default", "secondaryAudioLanguage": "ja"}
        }));
        assert_eq!(with_secondary["audioId"], "2");
    }

    #[test]
    fn forced_subtitles_pick_flagged_or_labelled_track() {
        let flagged = plan(json!({
            "subtitleTracks": [
                {"id": "s1", "label": "English", "language": "en"},
                {"id": "s2", "label": "English", "language": "en", "forced": true}
            ],
            "prefs": {"preferredSubtitleLanguage": "forced"}
        }));
        assert_eq!(flagged["subtitleId"], "s2");
        let labelled = plan(json!({
            "subtitleTracks": [
                {"id": "s1", "label": "English", "language": "en"},
                {"id": "s2", "label": "Spanish [Forced]", "language": "es"}
            ],
            "prefs": {"preferredSubtitleLanguage": "forced"}
        }));
        assert_eq!(labelled["subtitleId"], "s2");
        let none_forced = plan(json!({
            "subtitleTracks": [{"id": "s1", "label": "English", "language": "en"}],
            "prefs": {"preferredSubtitleLanguage": "forced"}
        }));
        assert_eq!(none_forced["disableSubtitles"], true);
    }

    #[test]
    fn audio_in_the_own_language_gets_only_signs_and_songs() {
        let picked = |audio: &str, mode: Value, subtitles: Value| {
            plan(json!({
                "audioTracks": [{"id": "a", "language": audio, "isSelected": true}],
                "subtitleTracks": subtitles,
                "lastSubtitleLanguage": "__off__",
                "prefs": {"preferredSubtitleLanguage": "en", "signsOnlySubtitles": mode}
            }))["subtitleId"]
                .clone()
        };
        let both = json!([
            {"id": "signs", "label": "Signs / Songs", "language": "eng", "format": "ass"},
            {"id": "sdh", "label": "English SDH", "language": "eng", "format": "subrip"},
            {"id": "full", "label": "Dialogue & Signs", "language": "eng", "format": "ass"}
        ]);
        assert_eq!(picked("eng", Value::Null, both.clone()), "signs");
        assert_eq!(picked("jpn", Value::Null, both.clone()), "full");
        assert_eq!(picked("jpn", json!("always"), both.clone()), "signs");
        assert_eq!(picked("eng", json!("off"), both), "full");
        let flagged = json!([
            {"id": "full", "label": "", "language": "en", "format": "ass"},
            {"id": "forced", "label": "", "language": "en", "forced": true, "format": "ass"}
        ]);
        assert_eq!(picked("en", Value::Null, flagged.clone()), "forced");
        assert_eq!(picked("ja", Value::Null, flagged), "full");
        let full = json!([{"id": "full", "label": "Design by X", "language": "en"}]);
        assert_eq!(picked("en", Value::Null, full.clone()), Value::Null);
        assert_eq!(picked("ja", Value::Null, full), "full");
    }

    #[test]
    fn device_subtitles_follow_device_language_order() {
        let result = plan(json!({
            "subtitleTracks": [
                {"id": "s1", "label": "English", "language": "en"},
                {"id": "s2", "label": "Turkish", "language": "tr"}
            ],
            "prefs": {"preferredSubtitleLanguage": "device"},
            "deviceLanguages": ["tr-TR", "en-US"]
        }));
        assert_eq!(result["subtitleId"], "s2");
    }

    #[test]
    fn preferred_audio_wins_over_secondary_when_both_exist() {
        let result = plan(json!({
            "audioTracks": [
                {"id": "1", "language": "eng"},
                {"id": "2", "language": "jpn"}
            ],
            "prefs": {"preferredAudioLanguage": "en", "secondaryAudioLanguage": "ja"}
        }));
        assert_eq!(result["audioId"], "1");
    }

    #[test]
    fn preferred_subtitle_wins_over_secondary_when_both_exist() {
        let result = plan(json!({
            "subtitleTracks": [
                {"id": "s1", "label": "English", "language": "en"},
                {"id": "s2", "label": "Turkish", "language": "tr"}
            ],
            "prefs": {
                "preferredSubtitleLanguage": "tr",
                "secondarySubtitleLanguage": "en"
            }
        }));
        assert_eq!(result["subtitleId"], "s2");
    }

    #[test]
    fn secondary_subtitle_used_when_preferred_missing() {
        let result = plan(json!({
            "subtitleTracks": [
                {"id": "s1", "label": "English", "language": "en"},
                {"id": "s2", "label": "German", "language": "de"}
            ],
            "prefs": {
                "preferredSubtitleLanguage": "tr",
                "secondarySubtitleLanguage": "de"
            }
        }));
        assert_eq!(result["subtitleId"], "s2");
    }

    #[test]
    fn no_audio_pick_when_neither_language_exists() {
        let result = plan(json!({
            "audioTracks": [{"id": "1", "language": "eng"}],
            "prefs": {"preferredAudioLanguage": "fr", "secondaryAudioLanguage": "ja"}
        }));
        assert!(result["audioId"].is_null());
    }
}
