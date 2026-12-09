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

use crate::mpv_common::{Chapters, SeekPreview, enable_thumbnails};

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
    _view: Retained<AnyObject>,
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
            Some(Self { _view: view, layer })
        }
    }

    pub fn pointer(&self) -> usize {
        Retained::as_ptr(&self.layer) as *const c_void as usize
    }

    pub fn set_scale(&self, scale: f64) {
        unsafe {
            let _: () = msg_send![&*self.layer, setContentsScale: scale];
        }
    }
}

pub struct AppleBackend {
    layer: usize,
    player: Option<Player>,
    error: Option<String>,
    url: Option<String>,
    shaders: String,
    seek_preview: SeekPreview,
    plan: ThumbnailPlan,
}

struct Player {
    client: fluxa_mpv::MpvClientHandle,
    _render: fluxa_mpv::MpvRenderState,
    chapters: Chapters,
}

impl AppleBackend {
    pub fn new(layer: usize) -> Self {
        Self {
            layer,
            player: None,
            error: None,
            url: None,
            shaders: String::new(),
            seek_preview: SeekPreview::default(),
            plan: ThumbnailPlan::default(),
        }
    }

    fn start(&mut self, url: &str, start_at: Option<u64>) {
        self.stop();
        let plan = self.plan.clone();
        let result = fluxa_mpv::MpvClientHandle::new_with_apple_layer(self.layer, &self.shaders)
            .and_then(|(mut client, render)| {
                enable_thumbnails(&client, url, &plan);
                client.hold_start(plan.hold && plan.enabled);
                if plan.enabled && plan.url.as_deref().is_some_and(|source| source != url) {
                    let _ = client.reload_thumbnails();
                }
                client.load(url, start_at)?;
                Ok(Player {
                    client,
                    _render: render,
                    chapters: Chapters::default(),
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
            .and_then(|player| player.client.fast_position_status().time_pos)
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0)
            .map(|value| value as u64);
        self.start(&url, position);
    }

    fn poll(&mut self) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        for event in player.client.poll_events() {
            match event {
                fluxa_mpv::PlayerEvent::EndFile {
                    error: Some(error), ..
                } => self.error = Some(error),
                fluxa_mpv::PlayerEvent::FileLoaded => player.chapters.load(&player.client),
                _ => {}
            }
        }
    }
}

impl VideoBackend for AppleBackend {
    fn load(&mut self, _instance: &wgpu::Instance, _device: &wgpu::Device, url: &str) {
        self.start(url, None);
    }

    fn stop(&mut self) {
        if let Some(player) = self.player.take() {
            let _ = player.client.command(&["stop"]);
        }
        self.error = None;
        self.url = None;
        self.seek_preview.clear();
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
        let result = crate::mpv_common::command(&player.client, command);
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
            .map(|player| crate::mpv_common::list_tracks(&player.client))
            .unwrap_or_default()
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
            .client
            .cached_static_status()
            .vo_configured
            .as_deref()
            == Some("yes");
        crate::mpv_common::status(
            &mut player.client,
            has_frame,
            &player.chapters,
            self.error.clone(),
        )
    }

    fn thumbnails(&mut self, plan: &ThumbnailPlan) {
        if self.plan == *plan {
            return;
        }
        self.plan = plan.clone();
        let (Some(player), Some(url)) = (self.player.as_ref(), self.url.as_deref()) else {
            return;
        };
        enable_thumbnails(&player.client, url, plan);
        let _ = player.client.reload_thumbnails();
    }

    fn thumbnail_progress(&mut self) -> Option<ThumbnailProgress> {
        let (done, count) = self.player.as_ref()?.client.thumbnail_progress()?;
        Some(ThumbnailProgress { done, count })
    }

    fn release_start(&mut self) {
        if let Some(player) = self.player.as_mut() {
            player.client.release_start();
        }
    }

    fn request_thumbnail(&mut self, time: f64) {
        if let Some(player) = self.player.as_ref() {
            self.seek_preview.request(&player.client, time);
        }
    }

    fn take_thumbnail(&mut self) -> Option<Thumbnail> {
        let player = self.player.as_ref()?;
        self.seek_preview.take(&player.client)
    }

    fn passthrough(&self) -> bool {
        true
    }
}
