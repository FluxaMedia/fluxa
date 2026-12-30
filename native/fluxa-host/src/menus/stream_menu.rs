use crate::*;
use fluxa_aggmeta::search::encode_component;
use fluxa_ui::localized;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Entry {
    PlayOnTv,
    Download,
    CopyUrl,
    CopyMagnet,
    External,
}

fn http_url(stream: &Value) -> Option<&str> {
    stream
        .get("url")
        .and_then(Value::as_str)
        .filter(|url| url.starts_with("http"))
}

fn magnet(stream: &Value) -> Option<String> {
    let hash = stream
        .get("infoHash")
        .and_then(Value::as_str)
        .filter(|hash| !hash.is_empty())?;
    let mut link = format!("magnet:?xt=urn:btih:{hash}");
    let name = stream
        .pointer("/behaviorHints/filename")
        .and_then(Value::as_str)
        .or_else(|| stream.get("title").and_then(Value::as_str))
        .and_then(|name| name.lines().next());
    if let Some(name) = name {
        link.push_str(&format!("&dn={}", encode_component(name)));
    }
    for source in stream
        .get("sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if let Some(tracker) = source.strip_prefix("tracker:") {
            link.push_str(&format!("&tr={}", encode_component(tracker)));
        }
    }
    Some(link)
}

pub(crate) fn entries(stream: &Value, p2p: bool) -> Vec<Entry> {
    let mut entries = Vec::new();
    if http_url(stream).is_some() {
        entries.push(Entry::PlayOnTv);
        entries.push(Entry::Download);
        entries.push(Entry::CopyUrl);
        entries.push(Entry::External);
    } else if magnet(stream).is_some() {
        if p2p {
            entries.push(Entry::PlayOnTv);
            entries.push(Entry::Download);
        }
        entries.push(Entry::CopyMagnet);
        entries.push(Entry::External);
    }
    entries
}

pub(crate) fn item(entry: Entry, language: &str) -> (&'static str, String) {
    let (icon, key) = match entry {
        Entry::PlayOnTv => ("Cast", "sources.play_on_tv"),
        Entry::Download => ("Downloads", "sources.download_stream"),
        Entry::CopyUrl => ("Copy", "sources.copy_stream_url"),
        Entry::CopyMagnet => ("Copy", "sources.copy_magnet_link"),
        Entry::External => ("PlayFilled", "common.external_player"),
    };
    (icon, localized(key, language))
}

pub(crate) fn title(stream: &Value) -> String {
    ["name", "title"]
        .into_iter()
        .filter_map(|key| stream.get(key).and_then(Value::as_str))
        .flat_map(str::lines)
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Stream")
        .to_owned()
}

pub(crate) fn run(state: &mut RendererState, stream: &Value, index: usize, entry: Entry) {
    match entry {
        Entry::PlayOnTv => {}
        Entry::Download => crate::playback::player::download_stream(state, index),
        Entry::CopyUrl => {
            state.copied = http_url(stream).map(ToOwned::to_owned);
            crate::state::sync::show_notice(state, "sources.copied");
        }
        Entry::CopyMagnet => {
            state.copied = magnet(stream);
            crate::state::sync::show_notice(state, "sources.copied");
        }
        Entry::External => {
            if let Some(player) = state.player.as_mut() {
                player.open_outside(index);
            }
        }
    }
}

pub(crate) fn cast_to(
    state: &mut RendererState,
    stream: &Value,
    device: crate::playback::cast::Device,
) {
    let title = title(stream);
    if let Some(url) = http_url(stream) {
        crate::playback::player::cast_to(state, device, url, &title);
        return;
    }
    resolve_for_cast(state, stream, device, title);
}

#[cfg(target_arch = "wasm32")]
fn resolve_for_cast(
    state: &mut RendererState,
    _: &Value,
    _: crate::playback::cast::Device,
    _: String,
) {
    crate::state::sync::show_notice(state, "sources.play_on_tv_failed");
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_for_cast(
    state: &mut RendererState,
    stream: &Value,
    device: crate::playback::cast::Device,
    title: String,
) {
    let Some(executor) = state.session.as_ref().map(|session| session.executor()) else {
        return;
    };
    let (sender, receiver) = std::sync::mpsc::channel();
    let stream = stream.clone();
    let name = title.clone();
    std::thread::spawn(move || {
        let _ = sender.send(executor.torrent_http_url(&stream, &name));
    });
    state.cast_pending = Some((receiver, device, title));
    crate::state::sync::show_notice(state, "sources.play_on_tv_preparing");
}

fn tick_cast(state: &mut RendererState) {
    let Some((receiver, ..)) = state.cast_pending.as_ref() else {
        return;
    };
    match receiver.try_recv() {
        Ok(result) => {
            let Some((_, device, title)) = state.cast_pending.take() else {
                return;
            };
            match result {
                Ok(url) => crate::playback::player::cast_to(state, device, &url, &title),
                Err(error) => {
                    host_log(format!("torrent cast failed: {error}"));
                    crate::state::sync::show_notice(state, "sources.play_on_tv_failed");
                }
            }
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => {}
        Err(std::sync::mpsc::TryRecvError::Disconnected) => state.cast_pending = None,
    }
}

pub(crate) fn tick(state: &mut RendererState) {
    tick_cast(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn torrent_streams_offer_tv_download_magnet_and_external_player() {
        let stream = json!({"infoHash": "abc123", "title": "Show S01E01\nextra", "sources": ["tracker:udp://t.example:80", "dht:abc"]});
        assert_eq!(
            entries(&stream, true),
            vec![
                Entry::PlayOnTv,
                Entry::Download,
                Entry::CopyMagnet,
                Entry::External
            ]
        );
        assert_eq!(
            magnet(&stream).unwrap(),
            "magnet:?xt=urn:btih:abc123&dn=Show%20S01E01&tr=udp%3A%2F%2Ft.example%3A80"
        );
        assert_eq!(
            entries(&stream, false),
            vec![Entry::CopyMagnet, Entry::External]
        );
    }

    #[test]
    fn http_streams_offer_tv_download_copy_and_external_player() {
        let stream = json!({"url": "https://cdn.test/a.mkv"});
        assert_eq!(
            entries(&stream, true),
            vec![
                Entry::PlayOnTv,
                Entry::Download,
                Entry::CopyUrl,
                Entry::External
            ]
        );
        assert!(entries(&json!({"externalUrl": "x"}), true).is_empty());
    }
}
