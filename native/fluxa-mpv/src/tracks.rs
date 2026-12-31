use super::*;
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Track {
    id: Option<i64>,
    pub(super) kind: String,
    title: Option<String>,
    lang: Option<String>,
    codec: Option<String>,
    channels: Option<u32>,
    external_filename: Option<String>,
    external: bool,
    forced: bool,
    commentary: bool,
    selected: bool,
    place: Option<i64>,
}

pub(super) unsafe fn read_property(property: &MpvEventProperty) -> Value {
    if property.format != MPV_FORMAT_NODE || property.data.is_null() {
        return Value::Null;
    }
    unsafe { read_node(&*(property.data as *const MpvNode)) }
}

unsafe fn read_node(node: &MpvNode) -> Value {
    let list = || unsafe {
        let list = node.data.list.as_ref();
        list.map(|list| (list, list.count.max(0) as usize))
    };
    match node.format {
        MPV_FORMAT_STRING => unsafe { node.data.string.as_ref() }.map_or(Value::Null, |text| {
            unsafe { CStr::from_ptr(text) }.to_string_lossy().into()
        }),
        MPV_FORMAT_FLAG => (unsafe { node.data.flag } != 0).into(),
        MPV_FORMAT_INT64 => unsafe { node.data.int64 }.into(),
        MPV_FORMAT_DOUBLE => unsafe { node.data.double }.into(),
        MPV_FORMAT_NODE_ARRAY => list().map_or(Value::Null, |(list, count)| {
            (0..count)
                .map(|index| unsafe { read_node(&*list.values.add(index)) })
                .collect()
        }),
        MPV_FORMAT_NODE_MAP => list().map_or(Value::Null, |(list, count)| {
            (0..count)
                .map(|index| unsafe {
                    let key = CStr::from_ptr(*list.keys.add(index)).to_string_lossy();
                    (key.into_owned(), read_node(&*list.values.add(index)))
                })
                .collect::<serde_json::Map<_, _>>()
                .into()
        }),
        _ => Value::Null,
    }
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
}

pub(super) fn parse(list: &Value) -> Vec<Track> {
    let flag = |value: &Value| value.as_bool().unwrap_or(false);
    list.as_array()
        .into_iter()
        .flatten()
        .map(|track| Track {
            id: track["id"].as_i64(),
            kind: text(&track["type"]).unwrap_or_default(),
            title: text(&track["title"]),
            lang: text(&track["lang"]),
            codec: text(&track["codec"]),
            channels: track["demux-channel-count"]
                .as_u64()
                .and_then(|count| count.try_into().ok()),
            external_filename: text(&track["external-filename"]),
            external: flag(&track["external"]),
            forced: flag(&track["forced"]),
            commentary: flag(&track["commentary"]) || flag(&track["visual-impaired"]),
            selected: flag(&track["selected"]),
            place: track["main-selection"].as_i64(),
        })
        .collect()
}

pub(super) fn parse_chapters(list: &Value) -> Vec<(f64, Option<String>)> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|chapter| {
            let start = chapter["time"].as_f64()?;
            (start.is_finite() && start >= 0.0).then(|| (start, text(&chapter["title"])))
        })
        .collect()
}

pub(super) fn choose(tracks: &mut [Track], property: &str, id: &str) {
    let (kind, place) = match property {
        "aid" => ("audio", 0),
        "sid" => ("sub", 0),
        "secondary-sid" => ("sub", 1),
        _ => return,
    };
    let id = id
        .parse::<i64>()
        .ok()
        .or_else(|| (id != "no").then_some(-1));
    let known = |id| {
        tracks
            .iter()
            .any(|track| track.kind == kind && track.id == Some(id))
    };
    if id.is_some_and(|id| !known(id)) {
        return;
    }
    for track in tracks.iter_mut().filter(|track| track.kind == kind) {
        if id.is_some() && track.id == id {
            track.selected = true;
            track.place = Some(place);
        } else if track.selected && track.place.unwrap_or(0) == place {
            track.selected = false;
            track.place = None;
        }
    }
}

pub(super) fn options(all: &[Track], track_type: &str) -> Vec<PlayerTrackOption> {
    let mut tracks: Vec<PlayerTrackOption> = Vec::new();
    for (index, track) in all.iter().enumerate() {
        if track.kind != track_type {
            continue;
        }
        let audio = track_type == "audio";
        let title = track
            .title
            .clone()
            .filter(|value| !audio || !is_encoder_tag(value));
        let external_filename = track
            .external_filename
            .as_deref()
            .and_then(|value| std::path::Path::new(value).file_name()?.to_str())
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned);
        let nth = tracks.len() + 1;
        let fallback = if audio {
            format!("Audio {nth}")
        } else {
            format!("Subtitle {nth}")
        };
        let source = if track.external {
            title.clone().or_else(|| external_filename.clone())
        } else {
            title.clone()
        };
        let format = if audio {
            match (audio_channel_label(track.channels), track.codec.as_deref()) {
                (Some(ch), Some(c)) => Some(format!("{ch} · {}", c.to_uppercase())),
                (Some(ch), None) => Some(ch),
                (None, Some(c)) => Some(c.to_uppercase()),
                (None, None) => None,
            }
        } else {
            track.codec.as_deref().map(subtitle_format_label)
        };
        tracks.push(PlayerTrackOption {
            id: track
                .id
                .map_or_else(|| (index + 1).to_string(), |id| id.to_string()),
            label: title
                .or(external_filename)
                .or(track.lang.clone())
                .unwrap_or(fallback),
            selected: track.selected && track.place != Some(1),
            lang: track.lang.clone(),
            source,
            external: track.external,
            forced: track.forced,
            commentary: track.commentary,
            format,
        });
    }
    tracks
}

fn is_encoder_tag(title: &str) -> bool {
    let title = title.trim();
    !title.contains(' ')
        && title.contains('_')
        && title
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn listed() -> Vec<Track> {
        parse(&json!([
            {"id": 1, "type": "video", "codec": "hevc", "selected": true, "main-selection": 0},
            {"id": 1, "type": "audio", "lang": "jpn", "codec": "flac", "demux-channel-count": 2,
             "selected": true, "main-selection": 0},
            {"id": 2, "type": "audio", "title": "WEB_DL", "codec": "eac3", "demux-channel-count": 6},
            {"id": 1, "type": "sub", "title": "Signs", "codec": "ass", "selected": true,
             "main-selection": 0, "forced": true},
            {"id": 2, "type": "sub", "title": " ", "codec": "subrip", "selected": true,
             "main-selection": 1},
            {"id": 3, "type": "sub", "external": true, "external-filename": "/a/b.srt"},
        ]))
    }

    fn selected(tracks: &[Track], kind: &str) -> Vec<String> {
        options(tracks, kind)
            .into_iter()
            .filter(|track| track.selected)
            .map(|track| track.id)
            .collect()
    }

    #[test]
    fn tracks_read_as_before() {
        let audio = options(&listed(), "audio");
        assert_eq!(audio[0].label, "jpn");
        assert_eq!(audio[0].format.as_deref(), Some("Stereo · FLAC"));
        assert_eq!(audio[1].label, "Audio 2");
        assert_eq!(audio[1].format.as_deref(), Some("5.1 · EAC3"));
        let subs = options(&listed(), "sub");
        assert!(subs[0].forced && subs[0].selected);
        assert_eq!(subs[1].label, "Subtitle 2");
        assert_eq!(subs[2].source.as_deref(), Some("b.srt"));
    }

    fn secondary(tracks: &[Track], id: i64) -> bool {
        tracks.iter().any(|track| {
            track.kind == "sub" && track.id == Some(id) && track.selected && track.place == Some(1)
        })
    }

    #[test]
    fn a_choice_shows_at_once() {
        let mut tracks = listed();
        choose(&mut tracks, "aid", "2");
        assert_eq!(selected(&tracks, "audio"), ["2"]);
        choose(&mut tracks, "sid", "3");
        assert_eq!(selected(&tracks, "sub"), ["3"]);
        assert!(secondary(&tracks, 2));
        choose(&mut tracks, "secondary-sid", "no");
        assert!(!secondary(&tracks, 2));
        assert_eq!(selected(&tracks, "sub"), ["3"]);
        choose(&mut tracks, "sid", "no");
        assert!(selected(&tracks, "sub").is_empty());
        choose(&mut tracks, "aid", "9");
        choose(&mut tracks, "aid", "auto");
        assert_eq!(selected(&tracks, "audio"), ["2"]);
    }
}
