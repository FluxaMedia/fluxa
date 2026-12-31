use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fluxa_effects::{SessionHandle, core_value, free_bytes};
use serde_json::{Value, json};

use crate::{RendererState, Snapshot, host_log};

fn dir(session: &SessionHandle) -> PathBuf {
    session.storage().dir().join("seek-thumbnails")
}

fn profile(snapshot: &Snapshot) -> &str {
    snapshot
        .pointer("/profile/activeProfileId")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

pub(super) fn file(
    session: &SessionHandle,
    snapshot: &Snapshot,
    meta: &Value,
    url: &str,
) -> Option<String> {
    let dir = dir(session);
    std::fs::create_dir_all(&dir).ok()?;
    let index = snapshot
        .pointer("/player/currentStreamIndex")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let video_id = snapshot
        .pointer("/player/currentVideoId")
        .and_then(Value::as_str)
        .or_else(|| meta.get("id")?.as_str());
    let name = core_value(
        "thumbnailCacheFile",
        json!({
            "profileId": profile(snapshot),
            "videoId": video_id,
            "stream": snapshot
                .pointer("/player/currentStreams")
                .and_then(|streams| streams.get(index)),
            "url": url,
            "freeBytes": free_bytes(&dir),
        }),
    )?;
    Some(dir.join(name.as_str()?).to_string_lossy().into_owned())
}

pub(crate) fn follow_continue_watching(state: &mut RendererState) {
    let (Some(session), Some(snapshot)) = (state.session.as_ref(), state.core_snapshot.as_ref())
    else {
        return;
    };
    let refreshed = snapshot
        .pointer("/home/continueRefreshed")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if refreshed == state.thumbnails_pruned || state.player.is_some() {
        return;
    }
    state.thumbnails_pruned = refreshed;
    if refreshed == 0 {
        return;
    }
    let dir = dir(session);
    let args = json!({
        "profileId": profile(snapshot),
        "form": state.home.form_factor,
        "watching": snapshot.pointer("/home/continueWatching"),
    });
    std::thread::spawn(move || prune(&dir, args));
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn prune(dir: &Path, mut args: Value) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let files: Vec<Value> = entries
        .flatten()
        .filter_map(|entry| {
            let stat = entry.metadata().ok()?;
            Some(json!({
                "name": entry.file_name().to_str()?,
                "bytes": stat.len(),
                "modified": stat.modified().map_or(0, seconds),
            }))
        })
        .collect();
    args["files"] = json!(files);
    args["now"] = json!(seconds(SystemTime::now()));
    args["freeBytes"] = json!(free_bytes(dir));
    let removed = core_value("thumbnailCachePrune", args).unwrap_or_default();
    for name in removed.as_array().into_iter().flatten() {
        let Some(name) = name.as_str() else { continue };
        if let Err(error) = std::fs::remove_file(dir.join(name)) {
            host_log(format!("seek thumbnail clean-up failed: {error}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_items_lose_their_file_on_disk() {
        let dir = std::env::temp_dir().join(format!("fluxa-thumbs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old = SystemTime::now() - std::time::Duration::from_secs(3 * 24 * 3600);
        let names = ["tt1", "tt2"].map(|video| {
            let args =
                json!({"profileId": "p", "videoId": video, "url": "https://example.com/v.mkv"});
            let name = core_value("thumbnailCacheFile", args).unwrap();
            let path = dir.join(name.as_str().unwrap());
            std::fs::write(&path, b"sheets").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(old)
                .unwrap();
            path
        });
        prune(
            &dir,
            json!({"profileId": "p", "form": "desktop", "watching": [{"id": "tt2"}]}),
        );
        let left = names.map(|path| path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(left, [false, true]);
    }
}
