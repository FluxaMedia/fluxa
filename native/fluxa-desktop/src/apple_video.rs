use std::ffi::c_void;

use fluxa_host::{
    Thumbnail, ThumbnailPlan, ThumbnailProgress, VideoBackend, VideoCommand, VideoStatus,
};
use objc2::encode::{Encode, Encoding};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send, msg_send_id};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::mpv_common::MpvSession;

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    origin: Point,
    size: Size,
}

unsafe impl Encode for Point {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

unsafe impl Encode for Size {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

unsafe impl Encode for Rect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
}

const WIDTH_SIZABLE: usize = 2;
const HEIGHT_SIZABLE: usize = 16;
const WINDOW_BELOW: isize = -1;

pub struct VideoLayer {
    view: Retained<AnyObject>,
    layer: Retained<AnyObject>,
}

impl VideoLayer {
    pub fn attach(window: &Window) -> Option<Self> {
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        let content = handle.ns_view.as_ptr().cast::<AnyObject>();
        unsafe {
            let ns_window: *mut AnyObject = msg_send![content, window];
            let superview: *mut AnyObject = msg_send![content, superview];
            if ns_window.is_null() || superview.is_null() {
                return None;
            }
            let clear: *mut AnyObject = msg_send![class!(NSColor), clearColor];
            let _: () = msg_send![ns_window, setOpaque: false];
            let _: () = msg_send![ns_window, setBackgroundColor: clear];

            let frame: Rect = msg_send![content, frame];
            let alloc: Allocated<AnyObject> = msg_send_id![class!(NSView), alloc];
            let view: Retained<AnyObject> = msg_send_id![alloc, initWithFrame: frame];
            let layer: Retained<AnyObject> = msg_send_id![class!(AVSampleBufferDisplayLayer), new];
            let _: () = msg_send![&*layer, setContentsScale: window.scale_factor()];
            let _: () = msg_send![&*view, setLayer: &*layer];
            let _: () = msg_send![&*view, setWantsLayer: true];
            let _: () = msg_send![&*view, setAutoresizingMask: WIDTH_SIZABLE | HEIGHT_SIZABLE];
            let _: () = msg_send![
                superview,
                addSubview: &*view,
                positioned: WINDOW_BELOW,
                relativeTo: content
            ];
            Some(Self { view, layer })
        }
    }

    pub fn pointer(&self) -> usize {
        Retained::as_ptr(&self.layer) as *const c_void as usize
    }

    pub fn view(&self) -> usize {
        Retained::as_ptr(&self.view) as usize
    }

    pub fn set_scale(&self, scale: f64) {
        unsafe {
            let _: () = msg_send![&*self.layer, setContentsScale: scale];
        }
    }
}

/// Moves the video behind `rect`, given in pixels from the top left of the page, or behind all of
/// the page.
fn place(view: usize, rect: Option<[f32; 4]>) {
    let block = block2::RcBlock::new(move || unsafe {
        let view = view as *mut AnyObject;
        let window: *mut AnyObject = msg_send![view, window];
        let superview: *mut AnyObject = msg_send![view, superview];
        if window.is_null() || superview.is_null() {
            return;
        }
        let content: *mut AnyObject = msg_send![window, contentView];
        let frame: Rect = match rect {
            Some(rect) => {
                let scale: f64 = msg_send![window, backingScaleFactor];
                let [x, y, width, height] = rect.map(|value| f64::from(value) / scale);
                let rect = Rect {
                    origin: Point { x, y },
                    size: Size { width, height },
                };
                msg_send![content, convertRect: rect, toView: superview]
            }
            None => msg_send![content, frame],
        };
        let _: () = msg_send![view, setFrame: frame];
    });
    unsafe {
        let queue: Retained<AnyObject> = msg_send![class!(NSOperationQueue), mainQueue];
        let _: () = msg_send![&*queue, addOperationWithBlock: &*block];
    }
}

pub struct AppleBackend {
    layer: usize,
    view: usize,
    player: Option<Player>,
    error: Option<String>,
    url: Option<String>,
    shaders: String,
    plan: ThumbnailPlan,
    options: Vec<(String, String)>,
}

struct Player {
    session: MpvSession,
    _render: fluxa_mpv::MpvRenderState,
}

impl AppleBackend {
    pub fn new(layer: usize, view: usize) -> Self {
        Self {
            layer,
            view,
            player: None,
            error: None,
            url: None,
            shaders: String::new(),
            plan: ThumbnailPlan::default(),
            options: Vec::new(),
        }
    }

    fn start(&mut self, url: &str, start_at: Option<u64>) {
        self.stop();
        let plan = self.plan.clone();
        let result = fluxa_mpv::MpvClientHandle::new_with_apple_layer(self.layer, &self.shaders)
            .and_then(|(client, render)| {
                client.apply_options(&self.options)?;
                let session = MpvSession::open(client, url, start_at, false, &plan)?;
                Ok(Player {
                    session,
                    _render: render,
                })
            });
        match result {
            Ok(player) => {
                self.player = Some(player);
                self.url = Some(url.to_owned());
            }
            Err(error) => {
                eprintln!("[fluxa-desktop] apple_native setup failed: {error}");
                self.error = Some(error);
            }
        }
    }

    fn reload_with_shaders(&mut self) {
        let Some(url) = self.url.clone() else {
            return;
        };
        let position = self
            .player
            .as_ref()
            .and_then(|player| player.session.client().fast_position_status().time_pos)
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0)
            .map(|value| value as u64);
        self.start(&url, position);
    }

    fn poll(&mut self) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        if let Err(error) = player.session.events() {
            self.error = Some(error);
        }
    }
}

impl VideoBackend for AppleBackend {
    fn configure(&mut self, settings: &serde_json::Value) {
        if let Some(plan) = fluxa_host::video_plan(settings, &serde_json::json!({})) {
            self.options = fluxa_host::mpv_options(&plan);
        }
    }

    fn load(&mut self, _instance: &wgpu::Instance, _device: &wgpu::Device, url: &str) {
        self.start(url, None);
    }

    fn place_preview(&mut self, rect: Option<[f32; 4]>) {
        place(self.view, rect);
    }

    fn media_session(&mut self, plan: &serde_json::Value) {
        crate::now_playing::publish(plan);
    }

    fn stop(&mut self) {
        crate::now_playing::clear();
        if let Some(mut player) = self.player.take() {
            player.session.stop();
        }
        self.error = None;
        self.url = None;
    }

    fn command(&mut self, command: VideoCommand) {
        if let VideoCommand::Shaders(shaders) = command {
            if shaders != self.shaders {
                self.shaders = shaders;
                self.reload_with_shaders();
            }
            return;
        }
        let Some(player) = self.player.as_mut() else {
            return;
        };
        let result = player.session.command(command);
        if let Err(error) = result {
            eprintln!("[fluxa-desktop] mpv command failed: {error}");
        }
    }

    fn render(&mut self, _device: &wgpu::Device) -> Option<wgpu::TextureView> {
        self.poll();
        None
    }

    fn tracks(&mut self) -> Vec<fluxa_host::VideoTrack> {
        self.player
            .as_ref()
            .map(|player| player.session.tracks())
            .unwrap_or_default()
    }

    fn track_count(&mut self) -> usize {
        self.player
            .as_ref()
            .map_or(0, |player| player.session.track_count())
    }

    fn status(&mut self) -> VideoStatus {
        self.poll();
        let Some(player) = self.player.as_mut() else {
            return VideoStatus {
                error: self.error.clone(),
                volume: 100.0,
                ..VideoStatus::default()
            };
        };
        let has_frame = player
            .session
            .client()
            .cached_static_status()
            .vo_configured
            .as_deref()
            == Some("yes");
        player.session.status(has_frame, self.error.clone())
    }

    fn stats(&mut self) -> Option<fluxa_host::PlaybackStats> {
        Some(self.player.as_ref()?.session.stats())
    }

    fn analyze_audio(
        &mut self,
        url: &str,
        start: f64,
        length: f64,
    ) -> Option<std::sync::mpsc::Receiver<Option<fluxa_host::SpeechEnergy>>> {
        Some(crate::mpv_common::analyze_audio(url, start, length))
    }

    fn analyze_voice(
        &mut self,
        url: &str,
        start: f64,
        length: f64,
    ) -> Option<std::sync::mpsc::Receiver<Option<fluxa_host::VoiceActivity>>> {
        Some(crate::mpv_common::analyze_voice(url, start, length))
    }

    fn extract_subtitle(
        &mut self,
        url: &str,
        track: &str,
        start: f64,
        length: f64,
    ) -> Option<std::sync::mpsc::Receiver<Option<String>>> {
        Some(crate::mpv_common::extract_subtitle(
            url, track, start, length,
        ))
    }

    fn thumbnails(&mut self, plan: &ThumbnailPlan) {
        self.plan = plan.clone();
        if let Some(player) = self.player.as_mut() {
            player.session.set_thumbnails(plan);
        }
    }

    fn thumbnail_progress(&mut self) -> Option<ThumbnailProgress> {
        self.player.as_ref()?.session.thumbnail_progress()
    }

    fn release_start(&mut self) {
        if let Some(player) = self.player.as_mut() {
            player.session.release_start();
        }
    }

    fn request_thumbnail(&mut self, time: f64) {
        if let Some(player) = self.player.as_mut() {
            player.session.request_thumbnail(time);
        }
    }

    fn take_thumbnail(&mut self) -> Option<Thumbnail> {
        self.player.as_mut()?.session.take_thumbnail()
    }

    fn passthrough(&self) -> bool {
        true
    }
}
