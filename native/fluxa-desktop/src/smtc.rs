use std::sync::{Arc, OnceLock};

use fluxa_host::FluxaHost;
use serde_json::Value;
use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
    SystemMediaTransportControls, SystemMediaTransportControlsButton as Button,
    SystemMediaTransportControlsButtonPressedEventArgs,
    SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::core::{HSTRING, Result, factory};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

const TICKS_PER_MS: i64 = 10_000;
const TICKS_PER_SECOND: f64 = 1e7;

static CONTROLS: OnceLock<SystemMediaTransportControls> = OnceLock::new();

pub fn start(host: FluxaHost, window: Arc<Window>) {
    match connect(host, window) {
        Ok(Some(controls)) => {
            let _ = CONTROLS.set(controls);
        }
        Ok(None) => {}
        Err(error) => eprintln!("[fluxa-desktop] media controls unavailable: {error}"),
    }
}

fn connect(host: FluxaHost, window: Arc<Window>) -> Result<Option<SystemMediaTransportControls>> {
    let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|handle| handle.as_raw())
    else {
        return Ok(None);
    };
    let interop = factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
    let controls: SystemMediaTransportControls =
        unsafe { interop.GetForWindow(HWND(handle.hwnd.get() as *mut _))? };
    controls.SetIsPlayEnabled(true)?;
    controls.SetIsPauseEnabled(true)?;
    controls.SetIsStopEnabled(true)?;
    controls.SetIsPreviousEnabled(true)?;
    controls.SetIsFastForwardEnabled(true)?;
    controls.SetIsRewindEnabled(true)?;
    controls.SetIsEnabled(false)?;

    let send = Arc::new(move |command: &str, value: f64| {
        host.media_command(command, value);
        window.request_redraw();
    });
    let pressed = send.clone();
    controls.ButtonPressed(&TypedEventHandler::<
        SystemMediaTransportControls,
        SystemMediaTransportControlsButtonPressedEventArgs,
    >::new(move |_, event| {
        let command = match event.ok()?.Button()? {
            Button::Play => "play",
            Button::Pause => "pause",
            Button::Stop => "stop",
            Button::Next => "next",
            Button::Previous => "previous",
            Button::FastForward => "fastForward",
            Button::Rewind => "rewind",
            _ => return Ok(()),
        };
        pressed(command, 0.0);
        Ok(())
    }))?;
    controls.PlaybackPositionChangeRequested(&TypedEventHandler::<
        SystemMediaTransportControls,
        PlaybackPositionChangeRequestedEventArgs,
    >::new(move |_, event| {
        let wanted = event.ok()?.RequestedPlaybackPosition()?;
        send("seekTo", wanted.Duration as f64 / TICKS_PER_SECOND);
        Ok(())
    }))?;
    Ok(Some(controls))
}

pub fn publish(plan: &Value) {
    if let Some(controls) = CONTROLS.get()
        && let Err(error) = show(controls, plan)
    {
        eprintln!("[fluxa-desktop] media controls not updated: {error}");
    }
}

fn show(controls: &SystemMediaTransportControls, plan: &Value) -> Result<()> {
    let text = |key: &str| HSTRING::from(plan[key].as_str().unwrap_or_default());
    let can = |name: &str| {
        plan["actions"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|action| action == name))
    };
    controls.SetIsEnabled(true)?;
    controls.SetIsNextEnabled(can("next"))?;
    controls.SetPlaybackStatus(if plan["state"] == "playing" {
        MediaPlaybackStatus::Playing
    } else {
        MediaPlaybackStatus::Paused
    })?;
    controls.SetPlaybackRate(plan["speed"].as_f64().unwrap_or(1.0))?;

    let display = controls.DisplayUpdater()?;
    display.SetType(MediaPlaybackType::Video)?;
    let video = display.VideoProperties()?;
    video.SetTitle(&text("title"))?;
    video.SetSubtitle(&text("subtitle"))?;
    let poster = plan["poster"]
        .as_str()
        .and_then(|url| Uri::CreateUri(&HSTRING::from(url)).ok())
        .and_then(|uri| RandomAccessStreamReference::CreateFromUri(&uri).ok());
    display.SetThumbnail(poster.as_ref())?;
    display.Update()?;

    let span = |key: &str| TimeSpan {
        Duration: plan[key].as_i64().unwrap_or(0) * TICKS_PER_MS,
    };
    let timeline = SystemMediaTransportControlsTimelineProperties::new()?;
    timeline.SetEndTime(span("durationMs"))?;
    if can("seekTo") {
        timeline.SetMaxSeekTime(span("durationMs"))?;
    }
    timeline.SetPosition(span("positionMs"))?;
    controls.UpdateTimelineProperties(&timeline)
}

pub fn clear() {
    if let Some(controls) = CONTROLS.get() {
        let _ = controls
            .DisplayUpdater()
            .and_then(|display| display.ClearAll());
        let _ = controls.SetPlaybackStatus(MediaPlaybackStatus::Closed);
        let _ = controls.SetIsEnabled(false);
    }
}
