mod anime4k;
mod audio_channels;
mod audio_tracks;
mod backend_selection;
mod buffer_targets;
mod episodes;
mod health;
mod next_episode;
mod playback_close;
mod retry_and_ordering;
mod shuffle;
mod source_sidebar;
mod subtitle_style;
mod torrent_fallback;
mod video_config;

pub(crate) use anime4k::anime4k_profile_json;
pub(crate) use audio_tracks::select_audio_track_json;
pub(crate) use episodes::player_episodes_json;
pub(crate) use health::playback_health_json;
pub(crate) use playback_close::{playback_close_plan_json, playback_preferences_plan_json};
pub(crate) use shuffle::shuffle_episode_pick_json;
pub(crate) use subtitle_style::{
    subtitle_lift_plan_json, subtitle_style_controls_json, subtitle_style_plan_json,
};
pub(crate) use video_config::video_config_plan_json;

pub(crate) fn stream_subtitles_result_json(stream_json: &str) -> Option<String> {
    let stream = serde_json::from_str::<serde_json::Value>(stream_json).ok()?;
    let subtitles = stream
        .get("subtitles")
        .filter(|value| value.is_array())
        .cloned()
        .unwrap_or_else(|| serde_json::json!([]));
    Some(serde_json::json!({ "subtitles": subtitles }).to_string())
}

#[cfg(test)]
mod tests;
