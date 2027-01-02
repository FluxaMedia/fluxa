use super::*;
use crate::Snapshot;

pub(super) fn title_id(meta: &Value) -> Option<String> {
    let id = ["id", "itemId"]
        .iter()
        .find_map(|key| meta.get(*key).and_then(Value::as_str))?;
    let parts = if id.starts_with("tt") { 1 } else { 2 };
    let id = id.split(':').take(parts).collect::<Vec<_>>().join(":");
    (!id.is_empty()).then_some(id)
}

fn request_meta(player: &mut PlayerSession, session: &SessionHandle, snapshot: &Snapshot) {
    if player.meta_requested {
        return;
    }
    let Some(id) = title_id(&player.meta) else {
        return;
    };
    player.meta_requested = true;
    let content_type = player
        .meta
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("movie");
    let _ = session.dispatch(json!({
        "type": "metaDetailRequested",
        "contentType": content_type,
        "id": id,
        "language": player.language,
        "profile": snapshot.pointer("/profile/active"),
    }));
}

fn looked_up<'a>(player: &PlayerSession, snapshot: &'a Snapshot) -> Option<&'a Value> {
    let detail = snapshot.pointer("/lookup/metaDetail")?;
    let meta = detail.get("meta").unwrap_or(detail);
    (title_id(meta)? == title_id(&player.meta)?).then_some(meta)
}

pub(super) fn seek_logo(player: &mut PlayerSession, session: &SessionHandle, snapshot: &Snapshot) {
    if player.snapshot_logo.is_some() || player.model_logo_from_meta().is_some() {
        return;
    }
    player.snapshot_logo = looked_up(player, snapshot)
        .and_then(|meta| meta.get("logo")?.as_str())
        .filter(|url| !url.is_empty())
        .map(str::to_owned);
    if player.snapshot_logo.is_none() {
        request_meta(player, session, snapshot);
    }
}

fn opened<'a>(player: &PlayerSession, snapshot: &'a Snapshot) -> Option<&'a Value> {
    snapshot
        .pointer("/detail/meta")
        .filter(|meta| title_id(meta).is_some_and(|id| title_id(&player.meta) == Some(id)))
}

pub(super) fn lists_episodes(meta: &Value) -> bool {
    meta.get("videos")
        .and_then(Value::as_array)
        .is_some_and(|videos| !videos.is_empty())
}

fn adopt_episodes(player: &mut PlayerSession, snapshot: &Snapshot) -> bool {
    let videos = [opened(player, snapshot), looked_up(player, snapshot)]
        .into_iter()
        .flatten()
        .find(|meta| lists_episodes(meta))
        .map(|meta| meta["videos"].clone());
    let Some(videos) = videos else {
        return false;
    };
    player.meta["videos"] = videos;
    true
}

/// A Continue Watching card carries no episode list, and without one there is no next episode.
pub(super) fn seek_episodes(
    player: &mut PlayerSession,
    session: &SessionHandle,
    snapshot: &Snapshot,
) {
    if !expects_episodes(player) || lists_episodes(&player.meta) {
        return;
    }
    let asked = player.meta_requested;
    if adopt_episodes(player, snapshot) {
        player.episodes_failed = false;
    } else {
        player.episodes_failed = asked && answered_without_episodes(player, snapshot);
        request_meta(player, session, snapshot);
    }
}

pub(super) fn expects_episodes(player: &PlayerSession) -> bool {
    player.meta.get("type").and_then(Value::as_str) == Some("series")
        && !player.local
        && player.trailer.is_none()
}

fn answered_without_episodes(player: &PlayerSession, snapshot: &Snapshot) -> bool {
    snapshot
        .pointer("/lookup/error")
        .is_some_and(|error| !error.is_null())
        || looked_up(player, snapshot).is_some()
}

/// Opening the list asks again when the first try brought nothing.
pub(super) fn retry_episodes(
    player: &mut PlayerSession,
    session: &SessionHandle,
    snapshot: &Snapshot,
) {
    if std::mem::take(&mut player.episodes_failed) {
        player.meta_requested = false;
        request_meta(player, session, snapshot);
    }
}

pub(super) fn seek_people(
    player: &mut PlayerSession,
    session: &SessionHandle,
    snapshot: &Snapshot,
) {
    if !player.people.is_empty() || player.local {
        return;
    }
    let found = [Some(&player.meta), opened(player, snapshot), looked_up(player, snapshot)]
        .into_iter()
        .flatten()
        .map(fluxa_ui::detail_cast)
        .find(|cast| !cast.is_empty());
    match found {
        Some(cast) => player.people = cast,
        None => request_meta(player, session, snapshot),
    }
}

pub(super) fn detail_logo(snapshot: &Snapshot, meta: &Value) -> Option<String> {
    let detail = snapshot.get("detail")?;
    let played = title_id(meta)?;
    let same = title_id(detail).is_some_and(|id| id == played)
        || detail
            .get("meta")
            .and_then(title_id)
            .is_some_and(|id| id == played);
    if !same {
        return None;
    }
    detail
        .pointer("/fanartArtwork/hdLogo")
        .or_else(|| detail.pointer("/meta/logo"))
        .and_then(Value::as_str)
        .filter(|url| !url.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resumed() -> PlayerSession {
        PlayerSession::new(json!({"id": "tt1", "type": "series", "lastVideoId": "tt1:3:7"}))
    }

    fn snapshot(id: &str) -> Snapshot {
        Snapshot::from_value(json!({
            "player": {"currentVideoId": "tt1:3:7"},
            "lookup": {"metaDetail": {"id": id, "type": "series", "videos": [
                {"id": "tt1:3:7", "season": 3, "episode": 7, "released": "2002-01-01T00:00:00.000Z"},
                {"id": "tt1:3:8", "season": 3, "episode": 8, "released": "2002-01-08T00:00:00.000Z"},
            ]}},
        }))
    }

    #[test]
    fn a_resumed_show_learns_its_next_episode() {
        let mut player = resumed();
        let snapshot = snapshot("tt1");
        assert_eq!(overlay::resolve_next(&player.meta, &snapshot), None);
        assert!(adopt_episodes(&mut player, &snapshot));
        let next = overlay::resolve_next(&player.meta, &snapshot).unwrap();
        assert_eq!(next["id"], "tt1:3:8");
    }

    #[test]
    fn a_resumed_show_offers_its_episode_list() {
        let mut player = resumed();
        let note = |player: &PlayerSession| menu::model(player, menu::Menu::Episodes).message;
        assert!(menu::offers_episodes(&player));
        let loading = note(&player);
        player.episodes_failed = true;
        assert!(loading.is_some() && note(&player).is_some() && note(&player) != loading);
        assert!(adopt_episodes(&mut player, &snapshot("tt1")));
        assert_eq!(note(&player), None);
        assert_eq!(menu::model(&player, menu::Menu::Episodes).rows.len(), 2);
    }

    #[test]
    fn only_shows_offer_an_episode_list() {
        let film = PlayerSession::new(json!({"id": "tt1", "type": "movie"}));
        assert!(!menu::offers_episodes(&film));
    }

    #[test]
    fn an_answer_without_episodes_counts_as_failed() {
        let player = resumed();
        let lookup = |value: Value| Snapshot::from_value(json!({"lookup": value}));
        assert!(!answered_without_episodes(&player, &lookup(json!({"error": null}))));
        assert!(answered_without_episodes(&player, &lookup(json!({"error": {"message": "offline"}}))));
        let empty = json!({"metaDetail": {"id": "tt1", "type": "series", "videos": []}});
        assert!(answered_without_episodes(&player, &lookup(empty)));
    }

    #[test]
    fn a_restored_episode_does_not_pause_the_next_one() {
        let mut player = PlayerSession::new(json!({
            "id": "tt1", "type": "series", "lastVideoId": "tt1:3:7",
            "startPaused": true, "startMinimized": true,
        }));
        player.pick_manually(None);
        assert!(player.start_paused && player.minimized);
        let mut next = PlayerSession::new(player.meta.clone());
        next.pick_manually(None);
        assert!(!next.start_paused && !next.minimized);
    }

    #[test]
    fn episodes_of_another_show_are_ignored() {
        let mut player = resumed();
        assert!(!adopt_episodes(&mut player, &snapshot("tt2")));
        assert!(!lists_episodes(&player.meta));
    }
}
