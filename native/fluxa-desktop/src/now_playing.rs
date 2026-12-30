use std::ffi::CString;
use std::ptr::NonNull;
use std::sync::Arc;

use block2::RcBlock;
use fluxa_host::FluxaHost;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use serde_json::Value;
use winit::window::Window;

const PLAYING: usize = 1;
const PAUSED: usize = 2;
const STOPPED: usize = 3;
const SKIP_SECONDS: f64 = 10.0;

#[link(name = "MediaPlayer", kind = "framework")]
unsafe extern "C" {
    static MPMediaItemPropertyTitle: &'static AnyObject;
    static MPMediaItemPropertyArtist: &'static AnyObject;
    static MPMediaItemPropertyPlaybackDuration: &'static AnyObject;
    static MPNowPlayingInfoPropertyElapsedPlaybackTime: &'static AnyObject;
    static MPNowPlayingInfoPropertyPlaybackRate: &'static AnyObject;
}

fn center() -> Retained<AnyObject> {
    unsafe { msg_send![class!(MPNowPlayingInfoCenter), defaultCenter] }
}

fn commands() -> Retained<AnyObject> {
    unsafe { msg_send![class!(MPRemoteCommandCenter), sharedCommandCenter] }
}

fn number(value: f64) -> Retained<AnyObject> {
    unsafe { msg_send![class!(NSNumber), numberWithDouble: value] }
}

fn string(text: &str) -> Option<Retained<AnyObject>> {
    let text = CString::new(text).ok()?;
    unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
}

type Send = Arc<dyn Fn(&str, f64)>;

fn bind(
    command: &AnyObject,
    name: &'static str,
    send: &Send,
    value: fn(NonNull<AnyObject>) -> f64,
) {
    let send = send.clone();
    let pressed = RcBlock::new(move |event: NonNull<AnyObject>| -> isize {
        send(name, value(event));
        0
    });
    let _: Retained<AnyObject> = unsafe { msg_send![command, addTargetWithHandler: &*pressed] };
}

pub fn start(host: FluxaHost, window: Arc<Window>) {
    let send: Send = Arc::new(move |command, value| {
        host.media_command(command, value);
        window.request_redraw();
    });
    let center = commands();
    let nothing = |_: NonNull<AnyObject>| 0.0;
    let interval = |event: NonNull<AnyObject>| unsafe { msg_send![event.as_ref(), interval] };
    let position = |event: NonNull<AnyObject>| unsafe { msg_send![event.as_ref(), positionTime] };
    unsafe {
        let play: Retained<AnyObject> = msg_send![&*center, playCommand];
        let pause: Retained<AnyObject> = msg_send![&*center, pauseCommand];
        let toggle: Retained<AnyObject> = msg_send![&*center, togglePlayPauseCommand];
        let stop: Retained<AnyObject> = msg_send![&*center, stopCommand];
        let next: Retained<AnyObject> = msg_send![&*center, nextTrackCommand];
        let previous: Retained<AnyObject> = msg_send![&*center, previousTrackCommand];
        let forward: Retained<AnyObject> = msg_send![&*center, skipForwardCommand];
        let backward: Retained<AnyObject> = msg_send![&*center, skipBackwardCommand];
        let seek: Retained<AnyObject> = msg_send![&*center, changePlaybackPositionCommand];
        let step = number(SKIP_SECONDS);
        let steps: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*step];
        let _: () = msg_send![&*forward, setPreferredIntervals: &*steps];
        let _: () = msg_send![&*backward, setPreferredIntervals: &*steps];
        bind(&play, "play", &send, nothing);
        bind(&pause, "pause", &send, nothing);
        bind(&toggle, "toggle", &send, nothing);
        bind(&stop, "stop", &send, nothing);
        bind(&next, "next", &send, nothing);
        bind(&previous, "previous", &send, nothing);
        bind(&forward, "seekForward", &send, interval);
        bind(&backward, "seekBackward", &send, interval);
        bind(&seek, "seekTo", &send, position);
    }
}

pub fn publish(plan: &Value) {
    let playing = plan["state"] == "playing";
    let seconds = |key: &str| plan[key].as_f64().unwrap_or(0.0) / 1000.0;
    let rate = if playing {
        plan["speed"].as_f64().unwrap_or(1.0)
    } else {
        0.0
    };
    let can = |name: &str| {
        plan["actions"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|action| action == name))
    };
    unsafe {
        let info: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), new];
        let put = |key: &AnyObject, value: &AnyObject| {
            let _: () = msg_send![&*info, setObject: value, forKey: key];
        };
        if let Some(title) = string(plan["title"].as_str().unwrap_or_default()) {
            put(MPMediaItemPropertyTitle, &title);
        }
        if let Some(subtitle) = plan["subtitle"].as_str().and_then(string) {
            put(MPMediaItemPropertyArtist, &subtitle);
        }
        put(
            MPMediaItemPropertyPlaybackDuration,
            &number(seconds("durationMs")),
        );
        put(
            MPNowPlayingInfoPropertyElapsedPlaybackTime,
            &number(seconds("positionMs")),
        );
        put(MPNowPlayingInfoPropertyPlaybackRate, &number(rate));
        let center = center();
        let _: () = msg_send![&*center, setNowPlayingInfo: &*info];
        let _: () = msg_send![&*center, setPlaybackState: if playing { PLAYING } else { PAUSED }];
        let commands = commands();
        let next: Retained<AnyObject> = msg_send![&*commands, nextTrackCommand];
        let _: () = msg_send![&*next, setEnabled: can("next")];
        let seek: Retained<AnyObject> = msg_send![&*commands, changePlaybackPositionCommand];
        let _: () = msg_send![&*seek, setEnabled: can("seekTo")];
    }
}

pub fn clear() {
    let nothing: Option<&AnyObject> = None;
    let center = center();
    unsafe {
        let _: () = msg_send![&*center, setNowPlayingInfo: nothing];
        let _: () = msg_send![&*center, setPlaybackState: STOPPED];
    }
}
