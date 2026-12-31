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

pub(super) fn seek_people(
    player: &mut PlayerSession,
    session: &SessionHandle,
    snapshot: &Snapshot,
) {
    if !player.people.is_empty() || player.local {
        return;
    }
    let opened = snapshot
        .pointer("/detail/meta")
        .filter(|meta| title_id(meta).is_some_and(|id| title_id(&player.meta) == Some(id)));
    let found = [Some(&player.meta), opened, looked_up(player, snapshot)]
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
