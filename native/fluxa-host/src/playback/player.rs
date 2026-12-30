use std::sync::{Arc, mpsc::Receiver};
use std::time::Duration;

use fluxa_core::player::stream_policy;
use fluxa_ui::{PlayerModel, SettingsModel};
use serde_json::{Value, json};
use web_time::Instant;

use crate::{
    NativeAction, RendererState, Route, SessionHandle, core_value, host_log, profile_language,
};

mod backend;
mod browser;
mod casting;
mod external_audio;
mod filmstrip;
mod frame;
mod handoff;
mod input;
mod lifecycle;
mod logos;
mod menu;
pub(crate) use menu::{
    hold_for_picker, resume_after_picker, set_subtitle_font, show_font_problem,
    use_new_subtitle_font,
};
mod mini;
mod open;
mod options;
mod overlay;
mod pump;
mod queue;
mod recover;
mod resolve;
mod seek_previews;
mod session;
mod shuffle;
mod sources;
mod mentions;
mod speakers;
mod speed_hold;
mod stats;
mod submit;
mod subtitle_sync;
#[cfg(not(target_arch = "wasm32"))]
mod thumbnail_cache;
pub(crate) mod themes;
mod trailer;
mod trickplay;
mod upnext;
pub use backend::*;
pub(crate) use frame::*;
pub(crate) use handoff::external_finished;
pub(crate) use input::*;
pub(crate) use mentions::fetch_faces;
pub(crate) use lifecycle::*;
pub(crate) use logos::*;
pub(crate) use mini::*;
pub(crate) use open::*;
pub(crate) use options::*;
use overlay::Overlay;
pub(crate) use pump::*;
pub(crate) use queue::*;
use resolve::*;
pub(crate) use session::*;
pub(crate) use shuffle::*;
pub(crate) use sources::*;
pub(crate) use speed_hold::*;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use thumbnail_cache::follow_continue_watching;
pub use stats::PlaybackStats;
use upnext::*;

const CONTROLS_TIMEOUT: Duration = Duration::from_secs(3);
const OVERLAY_FADE: Duration = Duration::from_millis(400);
const DEFAULT_SEEK_STEP: f64 = 10.0;
/// How long the seek bar rests before the video follows: longer with pictures to look at.
const SCRUB_COMMIT: Duration = Duration::from_millis(420);
const SCRUB_COMMIT_PICTURES: Duration = Duration::from_millis(1000);
const TORRENT_UNRESPONSIVE_AFTER: Duration = Duration::from_secs(20);
const MIN_BRIGHTNESS: f32 = 0.15;
const MEDIA_DRIFT: f64 = 1.5;
const BUFFERING_SHOWN_AFTER: Duration = Duration::from_millis(1500);
const SEEK_RUN: Duration = Duration::from_millis(1400);
const TOAST_FADE: Duration = Duration::from_millis(250);
const THUMBNAIL_INTERVAL: Duration = Duration::from_millis(75);

pub(crate) fn nudge_subtitles(state: &mut RendererState, step: f64) {
    subtitle_sync::nudge(state, step);
}
