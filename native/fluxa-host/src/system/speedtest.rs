use crate::*;
use fluxa_ui::{NODE_SETTINGS_SPEED_INTERNET, NODE_SETTINGS_SPEED_SOURCE, SpeedState};

#[cfg(not(target_arch = "wasm32"))]
use fluxa_effects::speedtest::{self, SpeedUpdate};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::{Receiver, TryRecvError};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

#[derive(Default)]
pub(crate) struct State {
    #[cfg(not(target_arch = "wasm32"))]
    internet: Option<Receiver<SpeedUpdate>>,
    #[cfg(not(target_arch = "wasm32"))]
    source: Option<Receiver<SpeedUpdate>>,
    #[cfg(not(target_arch = "wasm32"))]
    last: Option<(String, Vec<(String, String)>)>,
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn busy(state: &RendererState) -> bool {
    state.speedtest.internet.is_some() || state.speedtest.source.is_some()
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn busy(_state: &RendererState) -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn remember(
    state: &mut RendererState,
    title: String,
    stream: &Value,
    bits_per_second: f64,
) {
    let url = stream
        .get("playableUrl")
        .or_else(|| stream.get("url"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let headers = stream
        .pointer("/behaviorHints/proxyHeaders/request")
        .and_then(Value::as_object)
        .map(|headers| {
            headers
                .iter()
                .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    let direct = is_direct(&url);
    let speed = &mut state.settings.speed;
    speed.source_title = Some(title);
    speed.source_direct = direct;
    speed.need_mbps = (bits_per_second > 0.0).then(|| bits_per_second / 1_000_000.0);
    speed.source = SpeedState::Idle;
    state.speedtest.last = direct.then_some((url, headers));
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn remember(_state: &mut RendererState, _title: String, _stream: &Value, _bits: f64) {}

#[cfg(not(target_arch = "wasm32"))]
fn is_direct(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !matches!(scheme, "http" | "https") {
        return false;
    }
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    !(authority.starts_with("127.") || authority.starts_with("localhost"))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn activate_node(state: &mut RendererState, node: u64) -> bool {
    match node {
        NODE_SETTINGS_SPEED_INTERNET => {
            if state.speedtest.internet.is_none() {
                state.settings.speed.internet = SpeedState::Running(0.0);
                state.speedtest.internet = Some(speedtest::measure(
                    speedtest::INTERNET_URL,
                    Vec::new(),
                    Duration::from_secs(8),
                ));
            }
            true
        }
        NODE_SETTINGS_SPEED_SOURCE => {
            if state.speedtest.source.is_none()
                && let Some((url, headers)) = state.speedtest.last.clone()
            {
                state.settings.speed.source = SpeedState::Running(0.0);
                state.speedtest.source = Some(speedtest::measure(
                    &url,
                    headers,
                    Duration::from_secs(8),
                ));
            }
            true
        }
        _ => false,
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn activate_node(_state: &mut RendererState, _node: u64) -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
fn drain(receiver: &mut Option<Receiver<SpeedUpdate>>, view: &mut SpeedState) {
    let Some(rx) = receiver.as_ref() else {
        return;
    };
    loop {
        match rx.try_recv() {
            Ok(SpeedUpdate::Progress(mbps)) => *view = SpeedState::Running(mbps),
            Ok(SpeedUpdate::Done(speed)) => {
                *view = SpeedState::Done {
                    mbps: speed.mbps,
                    first_byte_ms: speed.first_byte_ms,
                };
                *receiver = None;
                return;
            }
            Ok(SpeedUpdate::Failed(error)) => {
                *view = SpeedState::Failed(error);
                *receiver = None;
                return;
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                *view = SpeedState::Failed(String::new());
                *receiver = None;
                return;
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn poll(state: &mut RendererState) {
    drain(&mut state.speedtest.internet, &mut state.settings.speed.internet);
    drain(&mut state.speedtest.source, &mut state.settings.speed.source);
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn poll(_state: &mut RendererState) {}
