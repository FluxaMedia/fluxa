use super::*;
use fluxa_core::player::stream_policy::track_language;

pub(in super::super) fn language_key(code: &str) -> Option<String> {
    track_language(code).map(|(_, name)| format!("language.{name}"))
}

pub(super) fn group_label(track: &VideoTrack, language: &str) -> String {
    let code = track.language.as_deref().filter(|code| !code.is_empty());
    match code {
        Some(code) => match language_key(code) {
            Some(key) => localized(&key, language),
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
    let short = match track_language(&code) {
        Some((short, _)) => short,
        None => code.get(..2)?,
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

pub(super) fn split_notes(player: &PlayerSession, rows: &mut [(PanelRow, Item)]) {
    let language = player.language.as_str();
    let tracks = menu_tracks(player);
    let found = |item: &Item| {
        let (id, subtitles) = match item {
            Item::Audio(id) => (id, false),
            Item::Subtitle(Some(id)) => (id, true),
            _ => return None,
        };
        tracks
            .iter()
            .find(|track| track.subtitle == subtitles && &track.id == id)
    };
    for (entry, item) in rows.iter_mut() {
        let Some(track) = found(item) else {
            continue;
        };
        let label = group_label(track, language);
        let title = track.title.as_deref().filter(|title| {
            !title.is_empty()
                && !title.eq_ignore_ascii_case(&label)
                && track
                    .language
                    .as_deref()
                    .is_none_or(|code| !title.eq_ignore_ascii_case(code))
        });
        let mut notes: Vec<String> = Vec::new();
        if track.external {
            let addon = player
                .overlay
                .addon_subtitles
                .iter()
                .find(|listed| listed["label"].as_str() == track.title.as_deref())
                .and_then(|listed| listed["addonName"].as_str());
            notes.push(addon.map_or_else(|| localized("player.external", language), str::to_owned));
        } else if let Some(title) = title {
            notes.push(title.to_owned());
        } else if !track.subtitle {
            notes.extend(track.format.clone());
        }
        if player.sync.auto.contains(&track.id) {
            notes.push(localized("player.auto_synced", language));
        }
        entry.label = label;
        entry.value = (!notes.is_empty()).then(|| notes.join(", "));
        entry.subline = None;
        entry.badge = None;
    }
    let keys: Vec<_> = rows
        .iter()
        .map(|(entry, item)| {
            found(item).map(|track| (track.subtitle, entry.label.clone(), entry.value.clone()))
        })
        .collect();
    for (index, (entry, item)) in rows.iter_mut().enumerate() {
        let twin =
            keys[index].is_some() && keys.iter().filter(|key| **key == keys[index]).count() > 1;
        if let Some(format) = found(item).filter(|_| twin).and_then(|t| t.format.clone()) {
            entry.value = Some(match entry.value.take() {
                Some(value) => format!("{value}, {format}"),
                None => format,
            });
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

/// Releases tag the same language as `de`, `ger` or `deu`.
pub(in super::super) fn same_language(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
        || track_language(a)
            .zip(track_language(b))
            .is_some_and(|(a, b)| a == b)
}

pub(in super::super) fn names_forced(title: Option<&str>) -> bool {
    title.is_some_and(|title| title.to_lowercase().contains("forced"))
}

fn is_forced(track: &VideoTrack) -> bool {
    track.forced || names_forced(track.title.as_deref())
}

pub(super) fn remember_tracks(state: &mut RendererState, audio: bool) {
    let Some(player) = state.player.as_ref() else {
        return;
    };
    let selected = player
        .tracks
        .iter()
        .find(|track| track.subtitle != audio && track.selected);
    if audio {
        let language = json!(selected.and_then(language_of));
        remember(state, |entry| entry["audio"] = language);
        return;
    }
    let choice = match selected {
        // Nothing to find it by in the next episode.
        Some(track) if language_of(track).is_none() => return,
        Some(track) => SubtitleChoice {
            language: language_of(track),
            title: track.title.clone().unwrap_or_default(),
            forced: is_forced(track),
        },
        None => SubtitleChoice {
            language: None,
            title: String::new(),
            forced: false,
        },
    };
    remember_subtitle(state, choice);
}

pub(super) fn remember_subtitle(state: &mut RendererState, choice: SubtitleChoice) {
    remember(state, |entry| {
        entry["subtitle"] = json!(choice.language.as_deref().unwrap_or("off"));
        entry["subtitleTitle"] = json!(choice.title);
        entry["subtitleForced"] = json!(choice.forced);
    });
    if let Some(player) = state.player.as_mut() {
        player.overlay.chosen_subtitle = Some(choice);
    }
}

fn remember(state: &mut RendererState, write: impl FnOnce(&mut Value)) {
    let Some(id) = state
        .player
        .as_ref()
        .and_then(|player| player.meta.get("id")?.as_str())
    else {
        return;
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
        write(entry);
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

pub(in super::super) fn remembered_subtitle(
    meta: &Value,
    settings: &fluxa_ui::SettingsModel,
) -> Option<SubtitleChoice> {
    let id = meta.get("id").and_then(Value::as_str)?;
    let entry = settings.values.get(MEMORY_KEY)?.get(id)?;
    let language = entry["subtitle"].as_str().filter(|code| !code.is_empty())?;
    let title = entry["subtitleTitle"].as_str()?;
    Some(SubtitleChoice {
        language: (language != "off").then(|| language.to_owned()),
        title: title.to_owned(),
        forced: entry["subtitleForced"] == true,
    })
}

/// A track of the other kind is no stand-in: whoever picked forced subtitles does not want
/// full ones when an episode has none.
fn subtitle_like(tracks: &[VideoTrack], choice: &SubtitleChoice) -> Option<String> {
    let language = choice.language.as_deref()?;
    let like = |track: &&VideoTrack| {
        track.subtitle
            && !track.commentary
            && is_forced(track) == choice.forced
            && language_of(track).is_some_and(|code| same_language(&code, language))
    };
    tracks
        .iter()
        .filter(like)
        .find(|track| track.title.as_deref().unwrap_or_default() == choice.title)
        .or_else(|| tracks.iter().find(like))
        .map(|track| track.id.clone())
}

pub(in super::super) fn restore_tracks(
    player: &mut PlayerSession,
    video: &mut dyn VideoBackend,
    settings: &fluxa_ui::SettingsModel,
) {
    let tracks = video.tracks();
    let mut selection = TrackSelection::default();
    if let Some(language) = remembered_audio(&player.meta, settings) {
        selection.audio = tracks
            .iter()
            .filter(|track| {
                !track.subtitle
                    && !track.commentary
                    && language_of(track).is_some_and(|code| same_language(&code, &language))
            })
            .min_by_key(|track| !track.selected)
            .map(|track| track.id.clone());
    }
    if let Some(choice) = remembered_subtitle(&player.meta, settings) {
        selection.subtitles_off = choice.language.is_none();
        selection.subtitle = subtitle_like(&tracks, &choice);
    }
    if selection.audio.is_some() || selection.subtitle.is_some() || selection.subtitles_off {
        video.command(VideoCommand::SelectTracks(selection));
        player.tracks = video.tracks();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, language: &str, title: &str, forced: bool) -> VideoTrack {
        VideoTrack {
            id: id.to_owned(),
            subtitle: true,
            language: Some(language.to_owned()),
            title: Some(title.to_owned()),
            forced,
            ..Default::default()
        }
    }

    fn choice(language: Option<&str>, forced: bool) -> SubtitleChoice {
        SubtitleChoice {
            language: language.map(str::to_owned),
            title: String::new(),
            forced,
        }
    }

    #[test]
    fn a_remembered_subtitle_finds_its_kind_in_the_next_episode() {
        let tracks = [
            track("1", "ger", "Full", false),
            track("2", "deu", "Forced", false),
            track("3", "eng", "", true),
        ];
        let like = |choice| subtitle_like(&tracks, &choice);
        assert_eq!(like(choice(Some("de"), false)).as_deref(), Some("1"));
        assert_eq!(like(choice(Some("de"), true)).as_deref(), Some("2"));
        assert_eq!(like(choice(Some("en"), false)), None);
        assert_eq!(like(choice(None, false)), None);
    }

    #[test]
    fn a_pick_is_remembered_for_the_show() {
        let host = crate::FluxaHost::new(1.0, None);
        let remembered = |picked: SubtitleChoice| {
            host.with_state(|state| {
                let meta = json!({"id": "tt1", "type": "series"});
                state.settings.values = json!({}).into();
                state.player = Some(PlayerSession::new(meta.clone()));
                remember_subtitle(state, picked);
                remembered_subtitle(&meta, &state.settings)
            })
            .flatten()
        };
        for picked in [choice(None, false), choice(Some("ger"), true)] {
            assert_eq!(remembered(picked.clone()), Some(picked));
        }
    }
}
