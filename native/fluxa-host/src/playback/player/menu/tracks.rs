use super::*;

pub(in super::super) fn language_key(code: &str) -> Option<&'static str> {
    let key = match code.to_ascii_lowercase().get(..2)? {
        "tr" | "tu" => "language.turkish",
        "en" => "language.english",
        "ar" => "language.arabic",
        "zh" | "ch" => "language.chinese",
        "fr" => "language.french",
        "de" | "ge" => "language.german",
        "hi" => "language.hindi",
        "it" => "language.italian",
        "ja" | "jp" => "language.japanese",
        "ko" | "kr" => "language.korean",
        "pt" | "po" => "language.portuguese",
        "ru" => "language.russian",
        "es" | "sp" => "language.spanish",
        "id" | "in" => "language.indonesian",
        "fa" | "pe" => "language.persian",
        "vi" => "language.vietnamese",
        "hu" => "language.hungarian",
        _ => return None,
    };
    Some(key)
}

pub(super) fn group_label(track: &VideoTrack, language: &str) -> String {
    let code = track.language.as_deref().filter(|code| !code.is_empty());
    match code {
        Some(code) => match language_key(code) {
            Some(key) => localized(key, language),
            None => code.to_uppercase(),
        },
        None => localized("player.language_unknown", language),
    }
}

pub(super) fn track_row(
    track: &VideoTrack,
    index: usize,
    language: &str,
    subtitles: bool,
) -> (PanelRow, Item) {
    let code = track.language.as_deref().filter(|code| !code.is_empty());
    let title = track
        .title
        .as_deref()
        .filter(|title| !title.is_empty())
        .filter(|title| code.is_none_or(|code| !title.eq_ignore_ascii_case(code)));
    let named = subtitles && track.external && code.is_some();
    let label = match (title, code) {
        (Some(_), Some(_)) if named => group_label(track, language),
        (Some(title), _) => title.to_owned(),
        (None, Some(_)) => group_label(track, language),
        (None, None) => format!(
            "{} {}",
            localized("player.audio_track", language),
            index + 1
        ),
    };
    let item = if subtitles {
        Item::Subtitle(Some(track.id.clone()))
    } else {
        Item::Audio(track.id.clone())
    };
    let mut entry = row(
        label,
        track
            .external
            .then(|| localized("player.external", language)),
        track.selected,
        item,
    );
    if !subtitles {
        entry.0.subline = track.format.clone();
    } else if named {
        entry.0.subline = title.map(str::to_owned);
    }
    entry
}

pub(super) fn language_badge(code: Option<&str>) -> Option<String> {
    let code = code?.to_ascii_lowercase();
    let short = match code.as_str() {
        "tur" => "tr",
        "eng" => "en",
        "jpn" => "ja",
        "fre" | "fra" => "fr",
        "ger" | "deu" => "de",
        "spa" => "es",
        "ita" => "it",
        "por" => "pt",
        "rus" => "ru",
        "kor" => "ko",
        "chi" | "zho" => "zh",
        "ara" => "ar",
        "heb" => "he",
        other if other.len() == 2 => other,
        other => other.get(..2)?,
    };
    Some(short.to_ascii_uppercase())
}

pub(super) fn flat_tracks(
    rows: &mut Vec<(PanelRow, Item)>,
    tracks: Vec<&VideoTrack>,
    language: &str,
    subtitles: bool,
) {
    for (index, track) in tracks.into_iter().enumerate() {
        let (mut panel, item) = track_row(track, index, language, subtitles);
        panel.badge = language_badge(track.language.as_deref());
        rows.push((panel, item));
    }
}

pub(super) fn external_audio_row(
    player: &PlayerSession,
    language: &str,
) -> Option<(PanelRow, Item)> {
    let label = player.external_audio.label.clone()?;
    let value = match player.external_audio.message.as_ref() {
        Some((key, Some(arg))) => localized(key, language).replace("%s", arg),
        Some((key, None)) => localized(key, language),
        None => label,
    };
    Some(row(
        localized("player.external_audio", language),
        Some(value),
        player.external_audio.active,
        Item::ExternalAudio,
    ))
}

pub(super) fn language_groups<'a>(
    tracks: Vec<&'a VideoTrack>,
    language: &str,
) -> Vec<(String, Vec<&'a VideoTrack>)> {
    let mut groups: Vec<(String, Vec<&VideoTrack>)> = Vec::new();
    for track in tracks {
        let label = group_label(track, language);
        match groups.iter_mut().find(|(name, _)| *name == label) {
            Some((_, members)) => members.push(track),
            None => groups.push((label, vec![track])),
        }
    }
    groups.sort_by_key(|(_, members)| !members.iter().any(|track| track.selected));
    groups
}

pub(super) fn grouped(
    rows: &mut Vec<(PanelRow, Item)>,
    tracks: Vec<&VideoTrack>,
    language: &str,
    subtitles: bool,
) {
    let groups = language_groups(tracks, language);
    if groups.len() <= 1 {
        for (index, track) in groups.iter().flat_map(|(_, members)| members).enumerate() {
            rows.push(track_row(track, index, language, subtitles));
        }
        return;
    }
    for (name, members) in groups {
        let selected = members.iter().any(|track| track.selected);
        rows.push(row(
            name.clone(),
            Some(members.len().to_string()),
            selected,
            Item::Language(subtitles, name),
        ));
    }
}

pub(super) fn menu_tracks(player: &PlayerSession) -> Vec<VideoTrack> {
    let listed = player
        .overlay
        .addon_subtitles
        .iter()
        .enumerate()
        .filter(|(index, _)| !player.overlay.addon_loaded.contains(index))
        .map(|(index, entry)| VideoTrack {
            id: format!("{ADDON_PREFIX}{index}"),
            subtitle: true,
            language: entry["lang"].as_str().map(str::to_owned),
            title: entry["label"].as_str().map(str::to_owned),
            external: true,
            ..Default::default()
        });
    player.tracks.iter().cloned().chain(listed).collect()
}

pub(super) fn subtitle_chips(player: &PlayerSession, rows: &mut [(PanelRow, Item)]) {
    let language = player.language.as_str();
    let tracks = menu_tracks(player);
    for (entry, item) in rows.iter_mut() {
        let Item::Subtitle(Some(id)) = item else {
            continue;
        };
        let Some(track) = tracks.iter().find(|track| &track.id == id) else {
            continue;
        };
        let source = if track.external {
            player
                .overlay
                .addon_subtitles
                .iter()
                .find(|listed| listed["label"].as_str() == track.title.as_deref())
                .and_then(|listed| listed["addonName"].as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| localized("player.external", language))
        } else {
            localized("player.embedded", language)
        };
        entry.value = None;
        entry.chips.push(source);
        if player.sync.auto.contains(id) {
            entry.chips.push(localized("player.auto_synced", language));
        }
    }
}

pub(super) const MEMORY_KEY: &str = "playerTrackMemory";

pub(super) const MEMORY_LIMIT: usize = 200;

pub(super) fn language_of(track: &VideoTrack) -> Option<String> {
    track
        .language
        .as_deref()
        .filter(|code| !code.is_empty())
        .map(str::to_lowercase)
}

/// Keeps what was picked by hand: the audio track, or else the subtitles.
pub(super) fn remember_tracks(state: &mut RendererState, audio: bool) {
    let Some(player) = state.player.as_ref() else {
        return;
    };
    let Some(id) = player.meta.get("id").and_then(Value::as_str) else {
        return;
    };
    let selected = |subtitle: bool| {
        player
            .tracks
            .iter()
            .find(|track| track.subtitle == subtitle && track.selected)
            .and_then(language_of)
    };
    // One language can have the whole subtitles and a track of signs.
    let (title, forced) = player
        .tracks
        .iter()
        .find(|track| track.subtitle && track.selected)
        .map(|track| (track.title.clone().unwrap_or_default(), track.forced))
        .unwrap_or_default();
    let picked = if audio {
        json!(selected(false))
    } else {
        json!(selected(true).unwrap_or_else(|| "off".to_owned()))
    };
    let mut memory = state
        .settings
        .values
        .get(MEMORY_KEY)
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    if let Some(map) = memory.as_object_mut() {
        if map.len() >= MEMORY_LIMIT && !map.contains_key(id) {
            if let Some(oldest) = map.keys().next().cloned() {
                map.remove(&oldest);
            }
        }
        let entry = map.entry(id.to_owned()).or_insert_with(|| json!({}));
        if !entry.is_object() {
            *entry = json!({});
        }
        entry[if audio { "audio" } else { "subtitle" }] = picked;
        if !audio {
            entry["subtitleTitle"] = json!(title);
            entry["subtitleForced"] = json!(forced);
        }
    }
    if let Some(values) = state.settings.values.as_object_mut() {
        values.insert(MEMORY_KEY.to_owned(), memory.clone());
    }
    state
        .pending_native_actions
        .push(NativeAction::SettingsChange {
            key: MEMORY_KEY.to_owned(),
            value: memory,
        });
}

/// The audio language chosen for this title before. The player opens with it: switching
/// after the first picture starts the TV's player over, a second of standing picture.
pub(in super::super) fn remembered_audio(
    meta: &Value,
    settings: &fluxa_ui::SettingsModel,
) -> Option<String> {
    let id = meta.get("id").and_then(Value::as_str)?;
    settings.values.get(MEMORY_KEY)?.get(id)?["audio"]
        .as_str()
        .filter(|language| !language.is_empty())
        .map(ToOwned::to_owned)
}

pub(in super::super) fn restore_tracks(
    player: &mut PlayerSession,
    video: &mut dyn VideoBackend,
    settings: &fluxa_ui::SettingsModel,
) {
    let Some(entry) = player
        .meta
        .get("id")
        .and_then(Value::as_str)
        .and_then(|id| settings.values.get(MEMORY_KEY)?.get(id))
    else {
        return;
    };
    let tracks = video.tracks();
    let pick = |subtitle: bool, language: &str| {
        tracks
            .iter()
            .filter(|track| {
                track.subtitle == subtitle
                    && !track.commentary
                    && language_of(track).as_deref() == Some(language)
            })
            // The track that is on already, before another in its language.
            .min_by_key(|track| !track.selected)
            .map(|track| track.id.clone())
    };
    let mut selection = TrackSelection::default();
    if let Some(language) = entry["audio"].as_str() {
        selection.audio = pick(false, language);
    }
    // Entries without a title also kept the subtitles when only the audio was picked.
    if let Some(title) = entry["subtitleTitle"].as_str() {
        match entry["subtitle"].as_str() {
            Some("off") => selection.subtitles_off = true,
            Some(language) => {
                let forced = entry["subtitleForced"] == true;
                let like = |track: &&VideoTrack| {
                    track.subtitle
                        && track.forced == forced
                        && language_of(track).as_deref() == Some(language)
                };
                selection.subtitle = tracks
                    .iter()
                    .filter(like)
                    .find(|track| track.title.as_deref().unwrap_or_default() == title)
                    .or_else(|| tracks.iter().find(like))
                    .map(|track| track.id.clone())
                    .or_else(|| pick(true, language));
            }
            None => {}
        }
    }
    if selection.audio.is_some() || selection.subtitle.is_some() || selection.subtitles_off {
        video.command(VideoCommand::SelectTracks(selection));
        player.tracks = video.tracks();
    }
}
