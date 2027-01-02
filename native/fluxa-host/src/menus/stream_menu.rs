use crate::*;
use fluxa_aggmeta::search::encode_component;
use fluxa_core::source_files::SourceFile;
use fluxa_ui::localized;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Entry {
    Files,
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
        Entry::Files => ("List", "sources.files"),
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
        Entry::Files => load_files(state, stream),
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
                player.source_list_mut().open_outside(index);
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
    tick_files(state);
}

pub(crate) fn lists_files(state: &RendererState, stream: &Value) -> bool {
    let text = |key: &str| state.settings.str_value(key).unwrap_or("").trim();
    cfg!(not(target_arch = "wasm32"))
        && text("debridProvider") == "torbox"
        && !text("debridApiKey").is_empty()
        && fluxa_core::debrid::from_streamkit(stream)
        && (fluxa_core::debrid::torrent_of(stream).is_some()
            || fluxa_core::debrid::target_of_link(stream).is_some())
}

pub(crate) type FilesPending = std::sync::mpsc::Receiver<Option<(String, Vec<SourceFile>)>>;

#[cfg(target_arch = "wasm32")]
pub(crate) fn load_files(_: &mut RendererState, _: &Value) {}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn load_files(state: &mut RendererState, stream: &Value) {
    let Some(executor) = state.session.as_ref().map(|session| session.executor()) else {
        return;
    };
    let (sender, receiver) = std::sync::mpsc::channel();
    let source = stream.clone();
    std::thread::spawn(move || {
        let _ = sender.send(executor.source_files(&source));
    });
    state.source_files = Some(receiver);
    crate::menus::card_menu::open_files(state, stream.clone());
}

fn tick_files(state: &mut RendererState) {
    let Some(receiver) = state.source_files.as_ref() else {
        return;
    };
    let answer = match receiver.try_recv() {
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
        answer => answer.ok().flatten(),
    };
    state.source_files = None;
    let count = |kind| {
        let files = answer.iter().flat_map(|(_, files)| files);
        files.filter(|file| file.kind == kind).count()
    };
    use fluxa_core::source_files::Kind;
    crate::host_log(format!(
        "files in source: {} episodes, {} specials, {} extras",
        count(Kind::Episode),
        count(Kind::Special),
        count(Kind::Extra)
    ));
    crate::menus::card_menu::fill_files(state, answer);
}
#[cfg(test)]
mod tests {
    use super::*;
    use fluxa_core::source_files::Kind;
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

    fn file(path: &str, kind: Kind, season: Option<u32>, episode: Option<u32>) -> SourceFile {
        SourceFile {
            path: path.to_owned(),
            size: 1_400_000_000,
            kind,
            season,
            episode,
        }
    }

    fn picked(kind: &str, file: &SourceFile) -> (Value, Value) {
        let stream = json!({
            "url": format!("https://a.example/play/{}/0/s1e1/x", "ab".repeat(20)),
            "behaviorHints": {"filename": "e1.mkv"},
            "fromStreamKit": true,
        });
        let mut player = crate::playback::player::PlayerSession::new(json!({
            "id": "tt1", "type": kind, "lastVideoId": "tt1:1:1", "timeOffset": 300,
            "videos": [{"id": "tt1:1:1", "season": 1, "episode": 1},
                       {"id": "tt1:2:11", "season": 2, "number": 11},
                       {"id": "tt1:0:4", "season": 0, "episode": 4, "title": "Me, Maids and a New Start"}],
        }));
        player.play_file(&stream, file);
        (player.listed_stream(0).unwrap(), player.meta)
    }

    #[test]
    fn a_picked_file_plays_as_its_own_episode() {
        let (stream, meta) = picked("series", &file("P/e.mkv", Kind::Episode, Some(2), Some(11)));
        assert_eq!(stream["infoHash"], "ab".repeat(20));
        assert_eq!(stream["behaviorHints"]["filename"], "P/e.mkv");
        assert!(stream.get("url").is_none());
        assert_eq!(meta["lastVideoId"], "tt1:2:11");
        assert!(meta.get("timeOffset").is_none() && meta.get("untracked").is_none());
    }

    #[test]
    fn progress_is_kept_only_for_what_belongs_to_the_title() {
        let same = picked("series", &file("P/a.mkv", Kind::Episode, Some(1), Some(1))).1;
        assert_eq!(same["timeOffset"], 300);
        let extra = picked("series", &file("P/NCOP.mkv", Kind::Extra, None, None)).1;
        assert_eq!(extra["untracked"], true);
        assert!(extra.get("lastVideoId").is_none() && extra["lastEpisodeName"] == "NCOP");
        let ova = |name: &str| picked("series", &file(name, Kind::Special, None, Some(1))).1;
        let named = ova("P/[KH] Baka - OVA - 01 - Me, Maids, and a New Start.mkv");
        assert_eq!(named["lastVideoId"], "tt1:0:4");
        let unknown = ova("P/[KH] Baka - OVA - 01.mkv");
        assert_eq!(unknown["lastEpisodeName"], "OVA - 01");
        assert!(unknown["untracked"] == true && unknown.get("timeOffset").is_none());
        let film = picked("movie", &file("P/film.mkv", Kind::Episode, None, None)).1;
        assert!(film.get("untracked").is_none() && film["timeOffset"] == 300);
    }
}
