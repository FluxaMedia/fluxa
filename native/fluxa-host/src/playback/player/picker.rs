use super::*;
use crate::{NativeAction, Snapshot};

/// What `pickSource` holds once the viewer chose from a list that is already loaded.
const LISTED: &str = "listed";

/// Shows the sources over the running video, which plays on until another one is chosen.
pub(super) fn open(state: &mut RendererState) {
    let playing = state
        .player
        .as_ref()
        .is_some_and(|player| player.status.has_frame && !player.failed());
    let Some(session) = state.session.as_ref().filter(|_| playing) else {
        pump::pick_another_source(state);
        return;
    };
    let Some(player) = state.player.as_mut() else {
        return;
    };
    let mut list = PlayerSession::new(source_item(&player.meta));
    list.pick_manually(None);
    session.list_sources(list.meta.clone());
    follow(&mut list, player);
    player.panel = Some(Panel::Sources(Box::new(list)));
    state.scroll_reset(crate::ScrollKey::Screen(Route::Player));
    state.scroll_reset(crate::ScrollKey::Chips);
}

/// The item without the source it was played from, so that one is picked by hand.
pub(super) fn source_item(meta: &Value) -> Value {
    let mut item = meta.clone();
    if let Some(fields) = item.as_object_mut() {
        for key in [
            "lastStream",
            "lastStreamUrl",
            "lastStreamTitle",
            "lastStreamIndex",
            "startPaused",
            "startMinimized",
        ] {
            fields.remove(key);
        }
        fields.insert("pickSource".to_owned(), true.into());
    }
    item
}

fn follow(list: &mut PlayerSession, player: &PlayerSession) {
    list.language.clone_from(&player.language);
    list.snapshot_logo.clone_from(&player.snapshot_logo);
    list.episode_title.clone_from(&player.episode_title);
    list.episode_image.clone_from(&player.episode_image);
    list.season_episode = player.season_episode;
    list.synopsis.clone_from(&player.synopsis);
    list.stream_addons.clone_from(&player.stream_addons);
}

pub(super) fn poll(player: &mut PlayerSession, session: &SessionHandle) {
    let Some(Panel::Sources(mut list)) = player
        .panel
        .take_if(|panel| matches!(panel, Panel::Sources(_)))
    else {
        return;
    };
    follow(&mut list, player);
    if list.feed_version == 0 {
        list.pending_addons.clone_from(&list.stream_addons);
    }
    list.poll_streams(session);
    player.panel = Some(Panel::Sources(list));
}

/// Ends the running video once another source is chosen and goes on from the same place.
pub(super) fn switch(state: &mut RendererState, snapshot: Option<&Snapshot>) {
    let Some(player) = state.player.as_mut() else {
        return;
    };
    let chosen = player
        .panel
        .take_if(|panel| matches!(panel, Panel::Sources(list) if list.chosen.is_some()));
    let Some(Panel::Sources(mut list)) = chosen else {
        return;
    };
    let position = player.status.position;
    let current = snapshot
        .and_then(|snapshot| snapshot.pointer("/player/currentVideoId"))
        .filter(|id| id.is_string());
    if let Some(fields) = list.meta.as_object_mut() {
        fields.insert("pickSource".to_owned(), LISTED.into());
        fields.insert("timeOffset".to_owned(), json!(position as i64));
        if let Some(id) = current
            && !fields.get("lastVideoId").is_some_and(Value::is_string)
        {
            fields.insert("lastVideoId".to_owned(), id.clone());
        }
    }
    let item = list.meta.clone();
    close(state);
    state.picked_source = Some(list);
    state
        .pending_native_actions
        .push(NativeAction::StartPlayback { item });
}

impl PlayerSession {
    /// The session whose sources are on screen.
    pub(crate) fn source_list(&self) -> &Self {
        match &self.panel {
            Some(Panel::Sources(list)) => list,
            _ => self,
        }
    }

    pub(crate) fn source_list_mut(&mut self) -> &mut Self {
        if matches!(self.panel, Some(Panel::Sources(_))) {
            let Some(Panel::Sources(list)) = self.panel.as_mut() else {
                unreachable!()
            };
            return list;
        }
        self
    }

    pub(crate) fn picking(&self) -> Option<&Self> {
        match &self.panel {
            Some(Panel::Sources(list)) => Some(list),
            _ => None,
        }
    }

    pub(crate) fn take_pick(&mut self, list: Self) {
        self.stream_parts = list.stream_parts;
        self.hidden = list.hidden;
        self.show_hidden = list.show_hidden;
        self.chosen = list.chosen;
        self.send_outside = list.send_outside;
        self.season_episode = list.season_episode;
        self.streams_requested = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FluxaHost, KeyInput};
    use fluxa_renderer::ui::Key;

    fn listing() -> PlayerSession {
        let mut player = PlayerSession::new(json!({
            "id": "tt1", "type": "movie", "lastStreamUrl": "http://old", "timeOffset": 5,
        }));
        player.status.has_frame = true;
        player.status.position = 90.0;
        let mut list = PlayerSession::new(source_item(&player.meta));
        list.pick_manually(None);
        list.stream_parts = [(0, vec![json!({"url": "http://a"}), json!({"url": "http://b"})])].into();
        list.sources = Some(list.listed_streams());
        player.panel = Some(Panel::Sources(Box::new(list)));
        player
    }

    #[test]
    fn closing_the_list_leaves_the_video_running() {
        for close in [true, false] {
            let host = FluxaHost::new(1.0, None);
            host.with_state(|state| state.player = Some(listing()));
            host.with_state(|state| {
                if close {
                    activate(state, fluxa_ui::NODE_PLAYER_CLOSE);
                } else {
                    key(state, KeyInput::Key(Key::Escape));
                }
                let player = state.player.as_ref().expect("still playing");
                assert!(player.picking().is_none());
                assert!(state.pending_native_actions.is_empty());
            });
        }
    }

    #[test]
    fn the_video_ends_only_when_another_source_is_chosen() {
        let host = FluxaHost::new(1.0, None);
        host.with_state(|state| {
            state.player = Some(listing());
            switch(state, None);
            assert!(state.player.is_some());
            activate(state, fluxa_ui::NODE_PLAYER_SOURCE_BASE + 1);
            switch(state, None);
            assert!(state.player.is_none());
            let Some(NativeAction::StartPlayback { item }) = state.pending_native_actions.last()
            else {
                panic!("playback should start again")
            };
            assert_eq!(item["timeOffset"], 90);
            assert!(item.get("lastStreamUrl").is_none());
            let mut next = PlayerSession::new(item.clone());
            next.take_pick(*state.picked_source.take().expect("the pick"));
            let stream = next.chosen.and_then(|index| next.listed_stream(index));
            assert_eq!(stream.expect("a stream")["url"], "http://b");
        });
    }
}
