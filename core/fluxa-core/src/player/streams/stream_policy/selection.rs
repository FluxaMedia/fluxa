use super::meta::SourceSelectionMode;
use crate::catalog::identity::stream_matches_episode;
use serde_json::Value;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StreamSelectionItem {
    name: Option<String>,
    title: Option<String>,
    description: Option<String>,
    addon_name: Option<String>,
    playable_url: Option<String>,
    binge_group: Option<String>,
    filename: Option<String>,
    effective_filename: Option<String>,
    uncached: bool,
}
impl StreamSelectionItem {
    pub(crate) fn matches_episode(&self, video_id: &str) -> bool {
        stream_matches_episode(
            video_id,
            &[
                self.title.clone().unwrap_or_default(),
                self.name.clone().unwrap_or_default(),
                self.description.clone().unwrap_or_default(),
                self.filename.clone().unwrap_or_default(),
                self.effective_filename.clone().unwrap_or_default(),
            ],
        )
    }

    pub(crate) fn is_playable_for_episode(&self, video_id: &str) -> bool {
        self.playable_url
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
            && self.matches_episode(video_id)
    }

    pub(crate) fn selection_text(&self) -> String {
        [
            self.name.as_deref(),
            self.title.as_deref(),
            self.description.as_deref(),
            self.addon_name.as_deref(),
            self.playable_url.as_deref(),
            self.binge_group.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
    }
}
fn stream_selection_item_from_value(v: &Value) -> StreamSelectionItem {
    StreamSelectionItem {
        name: v.get("name").and_then(Value::as_str).map(str::to_string),
        title: v.get("title").and_then(Value::as_str).map(str::to_string),
        description: v
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string),
        addon_name: v
            .get("addonName")
            .and_then(Value::as_str)
            .map(str::to_string),
        playable_url: v
            .get("playableUrl")
            .and_then(Value::as_str)
            .map(str::to_string),
        binge_group: v
            .get("bingeGroup")
            .and_then(Value::as_str)
            .map(str::to_string),
        filename: v
            .get("filename")
            .and_then(Value::as_str)
            .map(str::to_string),
        effective_filename: v
            .get("effectiveFilename")
            .and_then(Value::as_str)
            .map(str::to_string),
        uncached: v["behaviorHints"]["cached"] == false,
    }
}
pub(crate) fn index_of_first_playable<F>(
    streams: &[StreamSelectionItem],
    video_id: &str,
    predicate: F,
) -> Option<usize>
where
    F: Fn(&StreamSelectionItem) -> bool,
{
    streams
        .iter()
        .position(|stream| stream.is_playable_for_episode(video_id) && predicate(stream))
}
#[derive(Clone, Copy, Default)]
pub(crate) struct Device {
    pub(crate) max_height: Option<u32>,
    pub(crate) max_channels: Option<u32>,
}

impl Device {
    pub(crate) fn from_value(value: &Value) -> Self {
        let number = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
        };
        Self {
            max_height: number("maxHeight"),
            max_channels: number("maxChannels"),
        }
    }
}

const QUALITY_ORDER: [&str; 9] = [
    "BluRay REMUX",
    "BluRay",
    "WEB-DL",
    "WEBRip",
    "HDRip",
    "HC HD-Rip",
    "DVD REMUX",
    "DVDRip",
    "HDTV",
];
const CAMERA_COPIES: [&str; 4] = ["CAM", "TS", "TC", "SCR"];

fn device_rank(
    stream: &StreamSelectionItem,
    device: Device,
) -> (bool, bool, bool, u32, usize, bool) {
    let parsed = fluxa_streamkit::parse::parse_file(
        stream
            .effective_filename
            .as_deref()
            .or(stream.filename.as_deref())
            .unwrap_or(&stream.selection_text()),
    );
    let label = fluxa_streamkit::parse::parse_file(&stream.selection_text());
    let height = parsed
        .resolution
        .or(label.resolution)
        .and_then(|text| text.trim_end_matches('p').parse::<u32>().ok())
        .unwrap_or(0);
    let quality = parsed.quality.or(label.quality);
    let camera = quality
        .as_deref()
        .is_some_and(|q| CAMERA_COPIES.contains(&q));
    let quality = quality
        .and_then(|q| QUALITY_ORDER.iter().position(|name| *name == q))
        .map_or(0, |at| QUALITY_ORDER.len() - at);
    let too_big = device.max_height.is_some_and(|max| height > max);
    let channels_fit = device.max_channels.is_none_or(|max| {
        max > 2
            || !parsed
                .audio_channels
                .iter()
                .any(|c| c == "7.1" || c == "5.1")
    });
    (
        !stream.uncached,
        !camera,
        !too_big,
        if too_big { u32::MAX - height } else { height },
        quality,
        channels_fit,
    )
}

fn best_index(streams: &[StreamSelectionItem], video_id: &str, device: Device) -> Option<usize> {
    let mut best: Option<(usize, _)> = None;
    for (index, stream) in streams.iter().enumerate() {
        if !stream.is_playable_for_episode(video_id) {
            continue;
        }
        let rank = device_rank(stream, device);
        if best.as_ref().is_none_or(|(_, top)| rank > *top) {
            best = Some((index, rank));
        }
    }
    best.map(|(index, _)| index)
}

pub(crate) fn best_stream_index(
    streams: &[Value],
    video_id: &str,
    device: &Value,
) -> Option<usize> {
    let items: Vec<StreamSelectionItem> = streams
        .iter()
        .map(stream_selection_item_from_value)
        .collect();
    best_index(&items, video_id, Device::from_value(device))
}

pub(crate) fn manual_stream_index(
    streams: &[StreamSelectionItem],
    video_id: &str,
    initial_stream_index: i32,
    saved_url: Option<&str>,
    saved_title: Option<&str>,
) -> i32 {
    let matched_index = saved_url
        .filter(|value| !value.is_empty())
        .and_then(|value| {
            index_of_first_playable(streams, video_id, |stream| {
                stream.playable_url.as_deref() == Some(value)
            })
        })
        .or_else(|| {
            saved_title
                .filter(|value| !value.is_empty())
                .and_then(|value| {
                    index_of_first_playable(streams, video_id, |stream| {
                        stream.title.as_deref() == Some(value)
                    })
                })
        });
    if let Some(index) = matched_index {
        return index as i32;
    }

    if initial_stream_index >= 0
        && streams
            .get(initial_stream_index as usize)
            .is_some_and(|stream| stream.matches_episode(video_id))
    {
        return initial_stream_index;
    }

    streams
        .iter()
        .position(|stream| stream.matches_episode(video_id))
        .map(|index| index as i32)
        .unwrap_or(-1)
}
#[allow(clippy::too_many_arguments)]
fn select_stream_index_inner(
    streams: &[StreamSelectionItem],
    current_video_id: &str,
    initial_stream_index: i32,
    saved_url: Option<&str>,
    saved_title: Option<&str>,
    source_selection_mode: SourceSelectionMode,
    regex_pattern: Option<&str>,
    preferred_binge_group: Option<&str>,
) -> i32 {
    if streams.is_empty() {
        return -1;
    }

    if source_selection_mode == SourceSelectionMode::Picked
        && usize::try_from(initial_stream_index).is_ok_and(|index| index < streams.len())
    {
        return initial_stream_index;
    }

    if let Some(group) = preferred_binge_group.filter(|value| !value.trim().is_empty())
        && let Some(index) = index_of_first_playable(streams, current_video_id, |stream| {
            stream.binge_group.as_deref() == Some(group)
        })
    {
        return index as i32;
    }

    match source_selection_mode {
        SourceSelectionMode::Regex => {
            let Some(pattern) = regex_pattern.filter(|value| !value.trim().is_empty()) else {
                return manual_stream_index(
                    streams,
                    current_video_id,
                    initial_stream_index,
                    saved_url,
                    saved_title,
                );
            };
            let regex = match regex::RegexBuilder::new(pattern)
                .case_insensitive(true)
                .build()
            {
                Ok(regex) => regex,
                Err(_) => {
                    return manual_stream_index(
                        streams,
                        current_video_id,
                        initial_stream_index,
                        saved_url,
                        saved_title,
                    );
                }
            };
            if let Some(index) = index_of_first_playable(streams, current_video_id, |stream| {
                regex.is_match(&stream.selection_text())
            }) {
                return index as i32;
            }
        }
        SourceSelectionMode::First => {
            if let Some(index) = index_of_first_playable(streams, current_video_id, |_| true) {
                return index as i32;
            }
        }
        SourceSelectionMode::Best => {
            if let Some(index) = best_index(streams, current_video_id, Device::default()) {
                return index as i32;
            }
        }
        SourceSelectionMode::Manual | SourceSelectionMode::Picked => {}
    }

    manual_stream_index(
        streams,
        current_video_id,
        initial_stream_index,
        saved_url,
        saved_title,
    )
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn select_stream_index_values(
    streams: &[Value],
    current_video_id: &str,
    initial_stream_index: i32,
    saved_url: Option<&str>,
    saved_title: Option<&str>,
    source_selection_mode: SourceSelectionMode,
    regex_pattern: Option<&str>,
    preferred_binge_group: Option<&str>,
) -> i32 {
    let items: Vec<StreamSelectionItem> = streams
        .iter()
        .map(stream_selection_item_from_value)
        .collect();
    select_stream_index_inner(
        &items,
        current_video_id,
        initial_stream_index,
        saved_url,
        saved_title,
        source_selection_mode,
        regex_pattern,
        preferred_binge_group,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn select(video_id: &str, mode: &str, group: Option<&str>, title: Option<&str>) -> i32 {
        let streams = [
            json!({"title": "Show S03E04 Dual Audio", "playableUrl": "https://a/1"}),
            json!({"title": "Show (Japanese)", "playableUrl": "https://a/2", "bingeGroup": "jp"}),
        ];
        select_stream_index_values(&streams, video_id, 0, None, title, mode.into(), None, group)
    }

    #[test]
    fn best_pick_stays_within_the_screen_and_skips_uncached() {
        let streams = [
            json!({"title": "Film.2001.2160p.WEB-DL", "playableUrl": "https://a/1"}),
            json!({"title": "Film.2001.1080p.BluRay", "playableUrl": "https://a/2", "behaviorHints": {"cached": false}}),
            json!({"title": "Film.2001.1080p.WEB-DL", "playableUrl": "https://a/3"}),
            json!({"title": "Film.2001.720p.BluRay", "playableUrl": "https://a/4"}),
        ];
        let pick = |device| best_stream_index(&streams, "tt0000001", &device);
        assert_eq!(pick(json!({"maxHeight": 1080})), Some(2));
        assert_eq!(pick(json!({"maxHeight": 2160})), Some(0));
        assert_eq!(pick(json!({})), Some(0));
    }

    #[test]
    fn a_pressed_source_is_never_replaced() {
        for id in ["kitsu:45951:4", "tt7263328:1:1", "tt7263328:3:4"] {
            assert_eq!(select(id, "picked", Some("jp"), Some("Show (Japanese)")), 0);
        }
    }

    #[test]
    fn an_anime_id_is_not_read_as_a_season() {
        assert_eq!(select("kitsu:45951:4", "first", None, None), 0);
        assert_eq!(select("tt7263328:1:1", "first", None, None), 1);
    }
}
