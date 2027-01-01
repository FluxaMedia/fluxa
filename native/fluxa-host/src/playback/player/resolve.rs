use super::*;
use crate::Snapshot;

pub(super) fn command_starts_playback(snapshot: &Snapshot) -> bool {
    snapshot
        .pointer("/player/currentStreams")
        .and_then(Value::as_array)
        .is_some_and(|streams| !streams.is_empty())
}

pub(super) fn resolution_command(snapshot: &Snapshot, player: &mut PlayerSession) -> Option<Value> {
    let meta = &player.meta;
    if let Some(streams) = snapshot
        .pointer("/player/currentStreams")
        .and_then(Value::as_array)
        .filter(|streams| !streams.is_empty())
    {
        let index = snapshot
            .pointer("/player/currentStreamIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0) as usize;
        let stream = streams.get(index).cloned().unwrap_or(Value::Null);
        let url = snapshot
            .pointer("/player/currentUrl")
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| playback_url(&stream, meta))?;
        return Some(json!({
            "type": "playerResolvePlaybackRequested",
            "url": url,
            "stream": stream,
            "currentVideoId": snapshot.pointer("/player/currentVideoId").cloned().unwrap_or(Value::Null),
            "title": player.title(),
        }));
    }
    if snapshot
        .pointer("/player/pendingStreamLoad")
        .is_some_and(Value::is_object)
    {
        return None;
    }
    let listed = player
        .chosen
        .map(|_| player.listed_streams())
        .filter(|streams| !streams.is_empty());
    let streams = match listed {
        Some(streams) => streams,
        None => {
            let streams = snapshot
                .pointer("/player/directPlaybackTarget/streams")
                .and_then(Value::as_array)?;
            if streams.is_empty() {
                player.error = Some("No streams were found for this title".to_owned());
                return None;
            }
            streams.clone()
        }
    };
    let streams = &streams;
    let Some(content_id) = meta.get("id").and_then(Value::as_str) else {
        player.error = Some("This title has no content id".to_owned());
        return None;
    };
    let video_id = meta
        .get("lastVideoId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .unwrap_or(content_id);
    let profile = snapshot
        .pointer("/profile/active")
        .cloned()
        .unwrap_or(Value::Null);
    let saved = crate::state::actions::preferences(snapshot);
    let mode = if player.manual {
        "manual"
    } else {
        saved
            .get("streamSourceSelectionMode")
            .and_then(Value::as_str)
            .unwrap_or("manual")
    };
    let preferred_group = meta
        .get("preferredBingeGroup")
        .and_then(Value::as_str)
        .filter(|group| !group.is_empty());
    let group_match = saved
        .get("tryBingeGroup")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && preferred_group.is_some_and(|group| {
            streams
                .iter()
                .any(|stream| stream.get("bingeGroup").and_then(Value::as_str) == Some(group))
        });
    if mode == "manual" && player.chosen.is_none() && !group_match {
        if player.sources.is_none() && !player.streams_requested {
            player.sources = Some(streams.clone());
        }
        return None;
    }
    let (initial_index, saved_url) = match player.chosen {
        Some(index) => {
            let text = |key: &str| {
                streams
                    .get(index)
                    .and_then(|stream| stream.get(key))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .replace('\n', " ")
            };
            crate::host_log(format!(
                "source pressed: {} of {}: {} | {} | {}",
                index + 1,
                streams.len(),
                text("addonName"),
                text("name"),
                text("title")
            ));
            let service = saved.get("debridProvider").and_then(Value::as_str);
            let direct = streams
                .get(index)
                .is_some_and(|stream| fluxa_core::debrid::resolves_link(&saved, stream));
            crate::host_log(format!(
                "source link: debrid service {}, asked for the file itself: {direct}",
                service.unwrap_or("none")
            ));
            (json!(index), Value::Null)
        }
        None => (
            meta.get("lastStreamIndex").cloned().unwrap_or(json!(0)),
            meta.get("lastStreamUrl").cloned().unwrap_or(Value::Null),
        ),
    };
    let (initial_index, mode) = match (mode, player.chosen) {
        (_, Some(_)) => (initial_index, "picked"),
        ("best", None) if !group_match && saved_url.is_null() => {
            let stereo = saved.get("tvAudio").and_then(Value::as_str) == Some("stereo");
            let best = core_value(
                "bestStreamIndex",
                json!({
                    "streams": streams,
                    "videoId": video_id,
                    "device": {
                        "maxHeight": player.screen_height,
                        "maxChannels": stereo.then_some(2),
                    },
                }),
            )
            .filter(Value::is_u64);
            match best {
                Some(index) => (index, "picked"),
                None => (initial_index, mode),
            }
        }
        _ => (initial_index, mode),
    };
    Some(json!({
        "type": "playerLoadStreamsRequested",
        "contentType": meta.get("type").and_then(Value::as_str).unwrap_or("movie"),
        "id": video_id,
        "currentVideoId": video_id,
        "initialVideoId": video_id,
        "initialStreams": streams,
        "initialStreamIndex": initial_index,
        "savedUrl": saved_url,
        "savedTitle": meta.get("lastStreamTitle").cloned().unwrap_or(Value::Null),
        "sourceSelectionMode": mode,
        "regexPattern": saved.get("streamSourceRegexPattern"),
        "preferredBingeGroup": preferred_group,
        "title": meta.get("name").or_else(|| meta.get("title")),
        "originalName": meta.get("originalName"),
        "year": meta_year(meta),
        "language": profile_language(&saved),
        "profile": profile,
    }))
}

pub(super) fn playback_url(stream: &Value, meta: &Value) -> Option<String> {
    let plan = core_value(
        "playbackPreparePlan",
        json!({"stream": stream, "meta": meta}),
    )?;
    let mode = plan.get("mode").and_then(Value::as_str)?;
    matches!(mode, "direct" | "torrent" | "external")
        .then(|| plan.get("url").and_then(Value::as_str))
        .flatten()
        .filter(|url| !url.is_empty())
        .map(ToOwned::to_owned)
}

pub(super) fn poll_torrent(
    player: &mut PlayerSession,
    session: &fluxa_effects::SessionHandle,
    snapshot: &Snapshot,
) {
    while let Some(status) = player.torrent_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
        player.torrent_status = Some(status);
    }
    let stream = snapshot
        .pointer("/player/currentStreamIndex")
        .and_then(Value::as_u64)
        .and_then(|index| {
            snapshot
                .pointer("/player/currentStreams")?
                .as_array()?
                .get(index as usize)
        });
    let from_url = || {
        let url = snapshot.pointer("/player/resolvedUrl")?.as_str()?;
        link_from_stream_url(url)
    };
    let Some(link) = stream
        .and_then(|stream| stream_policy::stream_magnet_link_json(&stream.to_string()))
        .or_else(from_url)
    else {
        return;
    };
    if player.torrent_link.as_deref() == Some(link.as_str()) {
        return;
    }
    let file_id = stream
        .and_then(|stream| stream.get("fileIdx").or_else(|| stream.get("fileIndex")))
        .and_then(Value::as_u64)
        .map(|index| index as usize);
    player.torrent_link = Some(link.clone());
    player.torrent_since = Some(Instant::now());
    player.torrent_status = None;
    player.torrent_rx = Some(session.poll_torrent_status(link, file_id));
}

fn link_from_stream_url(url: &str) -> Option<String> {
    let (_, query) = url.split_once('?')?;
    let raw = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("link="))?;
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if bytes.get(index + 2).is_some() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok()?;
                decoded.push(u8::from_str_radix(hex, 16).ok()?);
                index += 3;
            }
            b'+' => {
                decoded.push(b' ');
                index += 1;
            }
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(decoded)
        .ok()
        .filter(|link| link.starts_with("magnet:"))
}

fn meta_year(meta: &Value) -> Value {
    let year = meta.get("year");
    let parsed = year
        .and_then(Value::as_i64)
        .or_else(|| year.and_then(Value::as_str)?.get(..4)?.parse().ok());
    parsed.map_or(Value::Null, |year| json!(year))
}

#[cfg(test)]
mod tests {
    use super::link_from_stream_url;

    #[test]
    fn magnet_is_decoded_from_the_stream_url() {
        let url = "http://127.0.0.1:1/stream/fname?link=magnet%3A%3Fxt%3Durn%3Abtih%3Aabc%26tr%3Dudp%253A%252F%252Fexample.com&index=5&play";
        assert_eq!(
            link_from_stream_url(url).as_deref(),
            Some("magnet:?xt=urn:btih:abc&tr=udp%3A%2F%2Fexample.com")
        );
    }

    #[test]
    fn plain_urls_have_no_link() {
        assert_eq!(link_from_stream_url("https://example.com/a.mkv?x=1"), None);
    }
}
