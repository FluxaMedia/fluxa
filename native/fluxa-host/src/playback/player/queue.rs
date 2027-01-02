use super::*;
use crate::Snapshot;
use crate::state::actions::preferences;

pub(crate) fn media_command(state: &mut RendererState, name: &str, value: f64) {
    if name == "fitStep" {
        step_fit(state, value as i32, false);
        return;
    }
    let Some(player) = state.player.as_ref() else {
        return;
    };
    let Some(plan) = core_value(
        "playerMediaCommandPlan",
        json!({
            "command": name,
            "value": value,
            "paused": player.status.paused,
            "position": player.status.position,
            "duration": player.status.duration,
            "hasNext": player.overlay.upcoming().is_some(),
        }),
    ) else {
        return;
    };
    let amount = plan["value"].as_f64().unwrap_or_default();
    match plan["action"].as_str() {
        Some("togglePause") => command(state, VideoCommand::TogglePause),
        Some("seekBy") => command(state, VideoCommand::Seek(amount)),
        Some("seekTo") => command(state, VideoCommand::SeekTo(amount)),
        Some("next") => start_next(state, true),
        Some("close") => close(state),
        _ => {}
    }
}

pub(super) fn play_next(state: &mut RendererState) {
    start_next(state, false);
}

pub(super) fn autoplay_next(state: &mut RendererState) {
    let autoplayed = state.player.as_ref().map_or(0, |player| player.autoplayed);
    play_next(state);
    if state.player.is_none() {
        state.autoplayed = autoplayed + 1;
    }
}

pub(super) fn current_binge_group(state: &RendererState) -> Option<String> {
    let snapshot = state.session.as_ref()?.snapshot();
    let index = snapshot.pointer("/player/currentStreamIndex")?.as_u64()? as usize;
    snapshot
        .pointer("/player/currentStreams")?
        .as_array()?
        .get(index)?
        .get("bingeGroup")?
        .as_str()
        .map(ToOwned::to_owned)
}

pub(super) fn start_next(state: &mut RendererState, any: bool) {
    let Some(player) = state.player.as_ref() else {
        return;
    };
    let next = if any {
        player.overlay.upcoming()
    } else {
        player.overlay.next_video()
    };
    let Some(next) = next else {
        return;
    };
    let Some(id) = next.get("id").and_then(Value::as_str) else {
        return;
    };
    let mut item = player.meta.clone();
    let group = state
        .settings
        .bool_value("reuseBingeGroup")
        .then(|| current_binge_group(state))
        .flatten();
    if let Some(fields) = item.as_object_mut() {
        fields.retain(|key, _| {
            !key.starts_with("last")
                && !matches!(
                    key.as_str(),
                    "timeOffset" | "untracked" | "preferredBingeGroup"
                )
        });
        fields.insert("lastVideoId".to_owned(), json!(id));
        if let Some(group) = group {
            fields.insert("preferredBingeGroup".to_owned(), json!(group));
        }
    }
    close(state);
    state
        .pending_native_actions
        .push(NativeAction::StartPlayback { item });
}

pub(super) fn has_next_source(snapshot: &Snapshot) -> bool {
    let streams = snapshot
        .pointer("/player/currentStreams")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    streams >= 2 && preferences(snapshot)["autoRetryNextSource"] != false
}

pub(super) fn failover_command(player: &mut PlayerSession, snapshot: &Snapshot) -> Option<Value> {
    let unopened = source_error(player, snapshot);
    let failing = match (&player.loaded_url, unopened) {
        (Some(url), _) => url.clone(),
        (None, Some(_)) => snapshot
            .pointer("/player/currentUrl")
            .and_then(Value::as_str)?
            .to_owned(),
        (None, None) => return None,
    };
    let status = &player.status;
    let broken = fluxa_effects::usenet::failure(&failing)
        .filter(|_| !status.has_frame || status.stalled || status.ended || status.error.is_some());
    let dead = std::mem::take(&mut player.recovery.dead);
    let failed = (unopened.is_some()
        || dead
        || broken.is_some()
        || (!status.has_frame && (player.error.is_some() || status.error.is_some())))
        && player.failed_url.as_deref() != Some(failing.as_str());
    let code = broken
        .or(unopened)
        .map(str::to_owned)
        .or_else(|| player.error.clone())
        .or_else(|| status.error.clone());
    if !failed || !has_next_source(snapshot) {
        return None;
    }
    if !dead && status.has_frame && status.position > 1.0 {
        player.resume_at = Some(status.position);
    }
    player.failed_url = Some(failing);
    Some(json!({
        "type": "playerPlaybackFailed",
        "errorCode": code,
        "title": player.title(),
        "failover": true,
    }))
}

pub(super) fn source_error<'a>(player: &PlayerSession, snapshot: &'a Snapshot) -> Option<&'a str> {
    snapshot
        .pointer("/player/playerError")
        .and_then(Value::as_str)
        .filter(|code| {
            player.loaded_url.is_none()
                && (code.starts_with("usenet_")
                    || *code == stream_policy::P2P_DISABLED
                    || *code == fluxa_core::preferences::transfers::WIFI_ONLY_BLOCKED)
        })
}

pub(super) fn load_resolved(
    player: &mut PlayerSession,
    video: &mut Option<Box<dyn VideoBackend>>,
    gpu: &mut Option<crate::Gpu>,
    settings: &SettingsModel,
    session: Option<&SessionHandle>,
    snapshot: &Snapshot,
    fonts: &crate::system::subtitle_fonts::State,
    sent_style: &mut SentStyle,
) {
    if player.loaded_url.is_none()
        && let Some(url) = snapshot
            .pointer("/player/resolvedUrl")
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
            .filter(|url| player.failed_url.as_deref() != Some(*url))
    {
        if let Some(device) = player.cast_target.take() {
            let resume = player.resume_at.take().unwrap_or(0.0);
            player.cast.start(device, url, &player.title(), resume);
            player.loaded_url = Some(url.to_owned());
            player.panel = Some(Panel::Cast);
            return;
        }
        if player.external.is_none()
            && player.trailer.is_none()
            && !player.local
            && (player.send_outside
                || (player.meta.get("playHere").is_none()
                    && crate::playback::external::preferred(settings)))
        {
            handoff::queue(player, snapshot, url);
            return;
        }
        match (video.as_mut(), gpu.as_mut()) {
            (Some(video), Some(gpu)) => {
                let trickplay = seek_previews::wanted(settings)
                    .then(|| trickplay::from_snapshot(snapshot))
                    .flatten();
                let previews = player.seek_previews.get_or_insert_with(|| {
                    seek_previews::SeekPreviews::begin(
                        settings,
                        snapshot,
                        &player.meta,
                        session,
                        trickplay.is_some(),
                    )
                });
                if !previews.ready_to_load() {
                    return;
                }
                host_log(format!(
                    "loading player url host={}",
                    url.split("://")
                        .nth(1)
                        .and_then(|rest| rest.split(['/', '?']).next())
                        .unwrap_or("?")
                ));
                video.configure(&settings.values);
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(session) = session {
                    crate::playback::mpv::keep_index_in(
                        session.storage().dir().join("stream-index"),
                    );
                }
                #[cfg(not(target_arch = "wasm32"))]
                previews.keep_in(session.and_then(|session| {
                    thumbnail_cache::file(session, snapshot, &player.meta, url)
                }));
                video.thumbnails(&previews.initial_plan(url));
                #[cfg(not(target_arch = "wasm32"))]
                fluxa_effects::set_stream_headers(
                    url,
                    fluxa_core::player::stream_policy::selected_stream_headers(
                        &snapshot.view(&["player"]),
                    ),
                );
                gpu.set_hdr_wanted(true);
                if let Some(at) = player.resume_at.filter(|at| *at > 0.0) {
                    video.start_at(at);
                }
                player.overlay.chosen_audio = menu::remembered_audio(&player.meta, settings);
                let mut languages: Vec<String> =
                    player.overlay.chosen_audio.clone().into_iter().collect();
                languages.extend(super::overlay::wanted_audio_languages(
                    &player.meta,
                    &preferences(snapshot),
                ));
                host_log(format!("audio languages wanted: {languages:?}"));
                video.audio_languages(languages);
                video.load(&gpu.instance, &gpu.device, url);
                video.command(VideoCommand::Shaders(shader_chain(settings)));
                video.command(VideoCommand::Motion(motion_profile(settings)));
                video.command(VideoCommand::Fit(video_fit(settings).to_owned()));
                sent_style.send_again();
                apply_subtitle_style(video.as_mut(), &settings.values, fonts, sent_style);
                player.loaded_url = Some(url.to_owned());
                player.load_started = Some(Instant::now());
                previews.loaded();
                player.trickplay = trickplay;
            }
            (None, _) => player.error = Some("No video backend on this platform".to_owned()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FluxaHost;

    fn near_the_end(autoplayed: u32) -> FluxaHost {
        let host = FluxaHost::new(1.0, None);
        host.with_state(|state| {
            let mut player = PlayerSession::new(json!({"id": "tt1", "type": "series"}));
            player.autoplayed = autoplayed;
            player.overlay.show_next(json!({"id": "tt1:1:2"}), autoplayed >= 3);
            state.player = Some(player);
        });
        host
    }

    #[test]
    fn only_episodes_that_start_by_themselves_count() {
        let host = near_the_end(1);
        host.with_state(autoplay_next);
        assert_eq!(host.with_state(|state| state.autoplayed), Some(2));
        let host = near_the_end(1);
        host.with_state(play_next);
        assert_eq!(host.with_state(|state| state.autoplayed), Some(0));
    }

    #[test]
    fn input_starts_the_count_over_until_the_question_is_up() {
        let count_after_touch = |autoplayed| {
            near_the_end(autoplayed).with_state(|state| {
                let player = state.player.as_mut().unwrap();
                player.touch();
                player.autoplayed
            })
        };
        assert_eq!(count_after_touch(2), Some(0));
        assert_eq!(count_after_touch(3), Some(3));
    }

    #[test]
    fn the_question_stays_up_for_a_minute() {
        let awaits = |autoplayed, seconds| {
            near_the_end(autoplayed).with_state(|state| {
                let overlay = &mut state.player.as_mut().unwrap().overlay;
                overlay.age_next(std::time::Duration::from_secs(seconds));
                overlay.awaits_answer()
            })
        };
        assert_eq!(awaits(3, 59), Some(true));
        assert_eq!(awaits(3, 61), Some(false));
        assert_eq!(awaits(2, 0), Some(false));
    }
}
