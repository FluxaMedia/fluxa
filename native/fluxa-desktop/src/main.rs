#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use fluxa_host::{FluxaHost, GamepadButton, Key, KeyInput, MouseButton, NativeSurface, PointerPhase, CursorIcon as HostCursor};
use fluxa_renderer::platform::GraphicsBackend;
use gilrs::{Axis, Button, EventType, Gilrs};
use winit::{
    application::ApplicationHandler,
    event::{ElementState, Ime, MouseScrollDelta, Touch, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key as WinitKey, ModifiersState, NamedKey},
    window::{CursorIcon, Fullscreen, Icon, Window, WindowId},
};
#[cfg(target_os = "macos")]
use winit::platform::macos::WindowAttributesExtMacOS;
#[cfg(target_os = "linux")]
use winit::platform::wayland::WindowAttributesExtWayland;

mod access;
#[cfg(target_os = "macos")]
mod apple_video;
mod cf_solver;
mod deeplink;
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[cfg(target_os = "linux")]
mod mpris;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod mpv;
mod notify;
#[cfg(target_os = "macos")]
mod now_playing;
#[cfg(target_os = "windows")]
mod smtc;
#[cfg(target_os = "macos")]
mod titlebar;
use fluxa_host::mpv as mpv_common;
#[cfg(target_os = "windows")]
mod mpv_d3d11;
#[cfg(target_os = "linux")]
mod urgency;
#[cfg(target_os = "linux")]
mod wayland_hdr;

#[cfg(target_os = "macos")]
const BACKENDS: &[GraphicsBackend] = &[GraphicsBackend::Vulkan, GraphicsBackend::Metal];
#[cfg(target_os = "windows")]
const BACKENDS_VULKAN_FIRST: &[GraphicsBackend] = &[
    GraphicsBackend::Vulkan,
    GraphicsBackend::Dx12,
    GraphicsBackend::Gles,
];
/// `FLUXA_GRAPHICS=dx12` runs the UI on DX12 with mpv on D3D11, which is the
/// path that keeps `hwdec=d3d11va` zero-copy. Vulkan stays the fallback.
#[cfg(target_os = "windows")]
const BACKENDS_DX12_FIRST: &[GraphicsBackend] = &[
    GraphicsBackend::Dx12,
    GraphicsBackend::Vulkan,
    GraphicsBackend::Gles,
];
#[cfg(target_os = "windows")]
fn backends() -> &'static [GraphicsBackend] {
    match std::env::var("FLUXA_GRAPHICS").as_deref() {
        Ok("dx12") => BACKENDS_DX12_FIRST,
        _ => BACKENDS_VULKAN_FIRST,
    }
}
#[cfg(not(target_os = "windows"))]
fn backends() -> &'static [GraphicsBackend] {
    #[cfg(target_os = "linux")]
    if std::env::var("FLUXA_GRAPHICS").as_deref() == Ok("gles") {
        return &[GraphicsBackend::Gles];
    }
    BACKENDS
}
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const BACKENDS: &[GraphicsBackend] = &[GraphicsBackend::Vulkan, GraphicsBackend::Gles];

#[cfg(target_os = "macos")]
struct MetalLayer(*mut std::ffi::c_void);

#[cfg(target_os = "macos")]
impl MetalLayer {
    fn get(&self) -> *mut std::ffi::c_void {
        self.0
    }
}

#[cfg(target_os = "macos")]
unsafe impl Send for MetalLayer {}
#[cfg(target_os = "macos")]
unsafe impl Sync for MetalLayer {}

#[cfg(target_os = "macos")]
fn metal_layer(window: &Window) -> Result<*mut std::ffi::c_void, String> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::AppKit(handle) = window
        .window_handle()
        .map_err(|error| error.to_string())?
        .as_raw()
    else {
        return Err("window is not an AppKit window".to_owned());
    };
    let layer = unsafe { raw_window_metal::Layer::from_ns_view(handle.ns_view) };
    Ok(layer.into_raw().as_ptr())
}

const LINE_HEIGHT: f32 = 100.0;

#[derive(Default)]
struct WheelAxis {
    from: f32,
    target: f32,
    elapsed: f32,
    duration: f32,
    shown: f32,
}

impl WheelAxis {
    fn push(&mut self, delta: f32) {
        self.from = self.shown;
        self.target += delta;
        self.elapsed = 0.0;
        let remaining = (self.target - self.from).abs();
        self.duration = (remaining.sqrt() / 40.0).clamp(0.15, 0.4);
    }

    fn step(&mut self, dt: f32) -> f32 {
        if self.target == self.shown {
            return 0.0;
        }
        self.elapsed = (self.elapsed + dt).min(self.duration);
        let t = self.elapsed / self.duration;
        let eased = 1.0 - (1.0 - t).powi(3);
        let next = if t >= 1.0 {
            self.target
        } else {
            self.from + (self.target - self.from) * eased
        };
        let delta = next - self.shown;
        self.shown = next;
        if t >= 1.0 {
            self.from = self.target;
            self.shown = self.target;
        }
        delta
    }

    fn active(&self) -> bool {
        self.target != self.shown
    }
}

#[derive(Default)]
struct WheelSmoother {
    axes: [WheelAxis; 2],
    last: Option<Instant>,
}

impl WheelSmoother {
    fn push(&mut self, x: f32, y: f32) {
        if !self.active() {
            self.last = Some(Instant::now());
        }
        self.axes[0].push(x);
        self.axes[1].push(y);
    }

    fn active(&self) -> bool {
        self.axes.iter().any(WheelAxis::active)
    }

    fn step(&mut self) -> Option<(f32, f32)> {
        if !self.active() {
            return None;
        }
        let now = Instant::now();
        let dt = self
            .last
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32())
            .min(0.05);
        self.last = Some(now);
        Some((self.axes[0].step(dt), self.axes[1].step(dt)))
    }
}
const STICK_DEADZONE: f32 = 0.2;
const STICK_SCROLL: f32 = 40.0;
const REPEAT_DELAY: Duration = Duration::from_millis(400);
const REPEAT_RATE: Duration = Duration::from_millis(100);
const ACCESS_INTERVAL: Duration = Duration::from_millis(200);
const GAMEPAD_POLL: Duration = Duration::from_millis(50);
const STARVED_FRAME_POLL: Duration = Duration::from_millis(100);
const STARVED_AFTER: Duration = Duration::from_millis(400);
const FALLBACK_REFRESH: Duration = Duration::from_nanos(16_666_667);
const FIRST_FRAME_GRACE: Duration = Duration::from_millis(1500);

enum LoopEvent {
    Access(accesskit_winit::Event),
    Presentable,
}

impl From<accesskit_winit::Event> for LoopEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::Access(event)
    }
}

struct App {
    proxy: EventLoopProxy<LoopEvent>,
    access: Option<accesskit_winit::Adapter>,
    access_tree: Option<fluxa_host::AccessTree>,
    access_at: Instant,
    host: Option<FluxaHost>,
    window: Option<Arc<Window>>,
    redraw_asked: Arc<AtomicBool>,
    redraw_pending: Option<Instant>,
    rendered_at: Option<Instant>,
    wayland: bool,
    refresh: Option<Duration>,
    redraw_held: bool,
    drawn_ahead: bool,
    awaiting_present: Arc<AtomicBool>,
    gamepad: Option<Gilrs>,
    axis_dirs: [i8; 2],
    right_stick_y: f32,
    held: Option<(GamepadButton, Instant)>,
    cursor_hidden: bool,
    ime_allowed: bool,
    clipboard: Option<arboard::Clipboard>,
    modifiers: ModifiersState,
    cursor: HostCursor,
    pointer: [f32; 2],
    finger: Option<u64>,
    wheel: WheelSmoother,
    shown: bool,
    opened_at: Instant,
    #[cfg(target_os = "macos")]
    video_layer: Option<apple_video::VideoLayer>,
    #[cfg(target_os = "macos")]
    titlebar: titlebar::Titlebar,
}

impl App {
    fn draw(&mut self) {
        let Some(host) = self.host.clone() else {
            return;
        };
        self.redraw_pending = None;
        if (cfg!(target_os = "linux") || self.refresh.is_none())
            && let Some(window) = self.window.as_ref()
        {
            self.refresh = refresh_interval(window);
        }
        if let Some((x, y)) = self.wheel.step() {
            host.wheel(x, y);
        }
        self.rendered_at = Some(Instant::now());
        host.render();
        self.show_window_once(host.gpu_ready());
        self.after_frame();
    }

    fn confirmation_late_at(&self) -> Option<Instant> {
        if !self.wayland || self.drawn_ahead {
            return None;
        }
        Some(self.rendered_at? + self.refresh?)
    }

    fn new(proxy: EventLoopProxy<LoopEvent>) -> Self {
        Self {
            proxy,
            access: None,
            access_tree: None,
            access_at: Instant::now(),
            host: None,
            window: None,
            redraw_asked: Arc::default(),
            redraw_pending: None,
            rendered_at: None,
            wayland: false,
            refresh: None,
            redraw_held: false,
            drawn_ahead: false,
            awaiting_present: Arc::default(),
            gamepad: Gilrs::new().ok(),
            axis_dirs: [0; 2],
            right_stick_y: 0.0,
            held: None,
            cursor_hidden: false,
            ime_allowed: false,
            clipboard: arboard::Clipboard::new().ok(),
            modifiers: ModifiersState::empty(),
            cursor: HostCursor::Default,
            pointer: [0.0, 0.0],
            finger: None,
            wheel: WheelSmoother::default(),
            shown: false,
            opened_at: Instant::now(),
            #[cfg(target_os = "macos")]
            video_layer: None,
            #[cfg(target_os = "macos")]
            titlebar: titlebar::Titlebar::default(),
        }
    }

    fn show_window_once(&mut self, ready: bool) {
        if self.shown || !(ready || self.opened_at.elapsed() >= FIRST_FRAME_GRACE) {
            return;
        }
        if let Some(window) = self.window.as_ref() {
            window.set_visible(true);
            self.shown = true;
        }
    }

    fn scale(&self) -> f32 {
        self.window
            .as_ref()
            .map_or(1.0, |window| window.scale_factor() as f32)
    }

    fn poll_gamepad(&mut self) {
        let (Some(gamepad), Some(host)) = (self.gamepad.as_mut(), self.host.as_ref()) else {
            return;
        };
        let now = Instant::now();
        let mut active = false;
        while let Some(event) = gamepad.next_event() {
            let pressed = match event.event {
                EventType::ButtonPressed(button, _) => gamepad_button(button),
                EventType::ButtonReleased(button, _) => {
                    if gamepad_button(button)
                        .is_some_and(|button| self.held.is_some_and(|(held, _)| held == button))
                    {
                        self.held = None;
                    }
                    None
                }
                EventType::AxisChanged(Axis::RightStickY, value, _) => {
                    self.right_stick_y = if value.abs() < STICK_DEADZONE {
                        0.0
                    } else {
                        value
                    };
                    None
                }
                EventType::AxisChanged(axis, value, _) => {
                    let slot = axis_slot(axis);
                    let pressed = axis_press(&mut self.axis_dirs, axis, value);
                    if let Some(slot) = slot
                        && self.axis_dirs[slot] == 0
                        && self.held.is_some_and(|(held, _)| axis_owns(slot, held))
                    {
                        self.held = None;
                    }
                    pressed
                }
                _ => None,
            };
            if let Some(button) = pressed {
                host.key_down(KeyInput::Gamepad(button));
                active = true;
                if is_direction(button) {
                    self.held = Some((button, now + REPEAT_DELAY));
                }
            }
        }
        if let Some((button, at)) = self.held
            && now >= at
        {
            host.key_down(KeyInput::Gamepad(button));
            self.held = Some((button, now + REPEAT_RATE));
            active = true;
        }
        if self.right_stick_y != 0.0 {
            host.gamepad_scroll(-self.right_stick_y * STICK_SCROLL);
            active = true;
        }
        if active {
            if let Some(window) = self.window.as_ref() {
                if !self.cursor_hidden {
                    window.set_cursor_visible(false);
                    self.cursor_hidden = true;
                }
                self.redraw_asked.store(true, Ordering::Relaxed);
                window.request_redraw();
            }
        }
    }

    fn edit_chord(&mut self, host: &FluxaHost, key: &WinitKey) -> bool {
        if !(self.modifiers.control_key() || self.modifiers.super_key()) {
            return false;
        }
        let WinitKey::Character(text) = key else {
            return false;
        };
        match text.to_lowercase().as_str() {
            "v" => {
                if let Some(text) = self
                    .clipboard
                    .as_mut()
                    .and_then(|clipboard| clipboard.get_text().ok())
                {
                    host.type_text(&text);
                }
            }
            "a" => {
                host.ime_edit(7, "", 0, 0);
            }
            "c" | "x" => {
                let selected = host.ime_text(2, 0);
                if !selected.is_empty()
                    && let Some(clipboard) = self.clipboard.as_mut()
                {
                    let _ = clipboard.set_text(selected);
                }
                if text.eq_ignore_ascii_case("x") {
                    host.backspace();
                }
            }
            _ => return false,
        }
        true
    }

    fn touch(&mut self, host: &FluxaHost, touch: Touch) {
        let scale = self.scale();
        let (x, y) = (touch.location.x as f32 / scale, touch.location.y as f32 / scale);
        if touch.phase == TouchPhase::Started && self.finger.is_none() {
            self.finger = Some(touch.id);
            host.mouse_left();
            host.pointer(PointerPhase::Down, x, y);
            return;
        }
        if self.finger != Some(touch.id) {
            return;
        }
        match touch.phase {
            TouchPhase::Started => {}
            TouchPhase::Moved => host.pointer(PointerPhase::Move, x, y),
            TouchPhase::Ended => {
                self.finger = None;
                host.pointer(PointerPhase::Up, x, y);
            }
            TouchPhase::Cancelled => {
                self.finger = None;
                host.pointer_cancelled(x, y);
            }
        }
    }

    fn key(&mut self, host: &FluxaHost, key: &WinitKey, text: Option<&str>, pressed: bool) {
        let input_key = input_key(key);
        let navigating = host.ui_navigates()
            && matches!(
                key,
                WinitKey::Named(
                    NamedKey::Tab
                        | NamedKey::Enter
                        | NamedKey::Space
                        | NamedKey::ArrowUp
                        | NamedKey::ArrowDown
                        | NamedKey::ArrowLeft
                        | NamedKey::ArrowRight
                )
            );
        if host.text_input_focused() && host.ime_field_json().is_some() {
            if !pressed {
                return;
            }
            if self.edit_chord(host, key) {
                return;
            }
            let held = self.modifiers.control_key() || self.modifiers.super_key();
            if let Some(input_key) = input_key
                && !held
                && host.edit_key(input_key, self.modifiers.shift_key())
            {
                return;
            }
            if let Some(text) = text.filter(|text| !text.chars().any(char::is_control))
                && !held
            {
                host.type_text(text);
                return;
            }
        }
        if navigating {
            if pressed && self.edit_chord(host, key) {
                return;
            }
            if let Some(input_key) = input_key {
                host.input_key(input_key, pressed);
            }
            if pressed
                && let Some(text) = text.filter(|text| !text.chars().any(char::is_control))
                && !self.modifiers.control_key()
                && !self.modifiers.super_key()
            {
                host.input_text(text);
            }
            return;
        }
        if !pressed {
            if let Some(input_key) = input_key {
                host.input_key(input_key, false);
            }
            return;
        }
        if let Some(input) = key_input(key, self.modifiers.shift_key()) {
            host.key_down(input);
        } else if let Some(text) = text.filter(|text| !text.chars().any(char::is_control))
            && !self.modifiers.control_key()
        {
            host.text_input(text);
        }
    }

    fn push_access(&mut self, force: bool) {
        let (Some(host), Some(window), Some(adapter)) = (
            self.host.as_ref(),
            self.window.as_ref(),
            self.access.as_mut(),
        ) else {
            return;
        };
        if !force && self.access_at.elapsed() < ACCESS_INTERVAL {
            return;
        }
        self.access_at = Instant::now();
        let scale = window.scale_factor() as f32;
        let last = &mut self.access_tree;
        let Some(tree) = host.accessibility_tree() else {
            return;
        };
        if !force && last.as_ref() == Some(&tree) {
            return;
        }
        adapter.update_if_active(|| {
            let update = access::tree_update(&tree, scale, "Fluxa");
            *last = Some(tree);
            update
        });
    }

    fn after_frame(&mut self) {
        self.push_access(false);
        let (Some(host), Some(window)) = (self.host.as_ref(), self.window.as_ref()) else {
            return;
        };
        host.set_window_fullscreen(window.fullscreen().is_some());
        if host.take_fullscreen_toggle() {
            let fullscreen = window
                .fullscreen()
                .is_none()
                .then_some(Fullscreen::Borderless(None));
            window.set_fullscreen(fullscreen);
        }
        if let Some(id) = host.take_app_icon() {
            let icon = fluxa_host::app_icon_rgba(&id, 256).and_then(|image| {
                Icon::from_rgba(image.to_vec(), image.width(), image.height()).ok()
            });
            window.set_window_icon(icon);
        }
        if let Some(text) = host.take_copied()
            && let Some(clipboard) = self.clipboard.as_mut()
        {
            let _ = clipboard.set_text(text);
        }
        let editing = host.text_input_focused() || host.wants_keyboard();
        if editing != self.ime_allowed {
            self.ime_allowed = editing;
            window.set_ime_allowed(editing);
        }
        if editing
            && let Some([x, y, width, height]) =
                host.caret_bounds().or_else(|| host.focused_bounds())
        {
            let scale = window.scale_factor();
            window.set_ime_cursor_area(
                winit::dpi::LogicalPosition::new(x as f64, y as f64).to_physical::<u32>(scale),
                winit::dpi::LogicalSize::new(width as f64, height as f64).to_physical::<u32>(scale),
            );
        }
        self.update_cursor();
    }

    fn update_cursor(&mut self) {
        let (Some(host), Some(window)) = (self.host.as_ref(), self.window.as_ref()) else {
            return;
        };
        let cursor = host.cursor();
        // The title bar moves the window, whatever the page shows below it.
        #[cfg(target_os = "macos")]
        let cursor = if cursor == HostCursor::PointingHand
            && self.pointer[1] < titlebar::inset(window)
        {
            HostCursor::Default
        } else {
            cursor
        };
        if cursor != self.cursor {
            self.cursor = cursor;
            window.set_cursor(match cursor {
                HostCursor::PointingHand => CursorIcon::Pointer,
                HostCursor::Text => CursorIcon::Text,
                _ => CursorIcon::Default,
            });
            window.set_cursor_visible(cursor != HostCursor::None && !self.cursor_hidden);
        }
    }
}

fn center_on_monitor(window: &Window) {
    let Some(monitor) = window
        .current_monitor()
        .or_else(|| window.primary_monitor())
    else {
        return;
    };
    let area = monitor.size();
    let origin = monitor.position();
    let size = window.outer_size();
    let x = origin.x + (area.width.saturating_sub(size.width) / 2) as i32;
    let y = origin.y + (area.height.saturating_sub(size.height) / 2) as i32;
    window.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
}

#[cfg(not(target_os = "macos"))]
struct SurfaceHandles {
    display: winit::raw_window_handle::RawDisplayHandle,
    window: winit::raw_window_handle::RawWindowHandle,
}

#[cfg(not(target_os = "macos"))]
unsafe impl Send for SurfaceHandles {}
#[cfg(not(target_os = "macos"))]
unsafe impl Sync for SurfaceHandles {}

impl ApplicationHandler<LoopEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let (width, height) = fluxa_host::preview_size().unwrap_or((1280.0, 800.0));
        let attributes = Window::default_attributes()
            .with_title("Fluxa")
            .with_visible(false)
            .with_transparent(cfg!(target_os = "macos"))
            .with_inner_size(winit::dpi::LogicalSize::new(width, height))
            .with_min_inner_size(winit::dpi::LogicalSize::new(
                width.min(640.0),
                height.min(480.0),
            ));
        #[cfg(target_os = "macos")]
        let attributes = attributes
            .with_titlebar_transparent(true)
            .with_title_hidden(true)
            .with_fullsize_content_view(true);
        // KDE looks up the window icon by app id, so it has to match the name of
        // the installed fluxa.desktop. X11 gets it as the window class.
        #[cfg(target_os = "linux")]
        let attributes = attributes.with_name("fluxa", "fluxa");
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("create Fluxa window"),
        );
        center_on_monitor(&window);
        self.access = Some(accesskit_winit::Adapter::with_event_loop_proxy(
            event_loop,
            &window,
            self.proxy.clone(),
        ));
        let data_dir = fluxa_effects::storage::data_dir().ok();
        if let Some(directory) = data_dir.as_ref().map(|directory| directory.join("mpv")) {
            let ready = ["scripts", "script-opts"]
                .iter()
                .all(|name| std::fs::create_dir_all(directory.join(name)).is_ok());
            if ready {
                fluxa_mpv::set_user_config_dir(directory);
            }
        }
        let host = FluxaHost::new(
            window.scale_factor() as f32,
            data_dir
                .as_ref()
                .map(|directory| directory.join("artwork-cache")),
        );
        fluxa_host::set_notifier(notify::deliver, false);
        host.set_form_factor("desktop");
        host.set_platform(std::env::consts::OS);
        #[cfg(target_os = "macos")]
        host.set_safe_top_inset(titlebar::inset(&window));
        host.set_image_picker(Box::new(pick_image));
        host.set_folder_picker(Box::new(pick_folder));
        host.set_font_picker(Arc::new(|| {
            Ok(pick_font()?.map(|path| fluxa_host::PickedFont {
                path,
                temporary: false,
            }))
        }));
        // winit does nothing here on macOS, but still waits for the main thread, which may be
        // waiting for this frame while the window is resized.
        #[cfg(not(target_os = "macos"))]
        {
            let notified = window.clone();
            host.set_pre_present(std::sync::Arc::new(move || notified.pre_present_notify()));
        }
        let proxy = self.proxy.clone();
        let awaiting = self.awaiting_present.clone();
        host.on_presentable(Arc::new(move || {
            if awaiting.swap(false, Ordering::AcqRel) {
                let _ = proxy.send_event(LoopEvent::Presentable);
            }
        }));
        #[cfg(target_os = "linux")]
        mpris::start(host.clone());
        #[cfg(target_os = "windows")]
        smtc::start(host.clone(), window.clone());
        #[cfg(target_os = "macos")]
        now_playing::start(host.clone(), window.clone());
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let window = window.clone();
            let asked = self.redraw_asked.clone();
            let wake: fluxa_host::Wake = Arc::new(move || {
                asked.store(true, Ordering::Relaxed);
                window.request_redraw();
            });
            host.set_video_backend(Box::new(fluxa_host::ThreadedVideo::new(
                mpv::MpvBackend::new(wake.clone()),
                Some(wake),
            )));
        }
        #[cfg(target_os = "macos")]
        {
            self.video_layer = apple_video::VideoLayer::attach(&window);
            match self.video_layer.as_ref() {
                Some(layer) => {
                    let stage = fluxa_host::NativeStage::default();
                    stage.attach_surface(layer.pointer(), 0, 0);
                    let view = layer.view();
                    let video = fluxa_host::NativeVideo::new(stage)
                        .with_media_listener(Box::new(|plan| match plan {
                            Some(plan) => now_playing::publish(plan),
                            None => now_playing::clear(),
                        }))
                        .with_placer(Box::new(move |rect| apple_video::place(view, rect)));
                    host.set_video_backend(Box::new(fluxa_host::ThreadedVideo::new(video, None)));
                }
                None => eprintln!("[fluxa-desktop] could not attach the video layer"),
            }
        }
        let size = window.inner_size();
        let target = window.clone();
        #[cfg(target_os = "macos")]
        let surface = {
            let layer = metal_layer(&window).map(MetalLayer);
            unsafe {
                NativeSurface::new(backends(), move || {
                    let _keep_alive = &target;
                    match &layer {
                        Ok(layer) => Ok(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(layer.get())),
                        Err(error) => Err(error.clone()),
                    }
                })
            }
        };
        #[cfg(not(target_os = "macos"))]
        let surface = {
            use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
            let handles = match (window.display_handle(), window.window_handle()) {
                (Ok(display), Ok(handle)) => Ok(SurfaceHandles {
                    display: display.as_raw(),
                    window: handle.as_raw(),
                }),
                (display, handle) => Err(format!(
                    "window handles unavailable: {:?} {:?}",
                    display.err(),
                    handle.err()
                )),
            };
            unsafe {
                NativeSurface::new(backends(), move || {
                    let _keep_alive = &target;
                    match &handles {
                        Ok(handles) => Ok(wgpu::SurfaceTargetUnsafe::RawHandle {
                            raw_display_handle: Some(handles.display),
                            raw_window_handle: handles.window,
                        }),
                        Err(error) => Err(error.clone()),
                    }
                })
            }
        };
        #[cfg(target_os = "linux")]
        {
            use winit::raw_window_handle::{
                HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
            };
            if let (Ok(display), Ok(handle)) = (window.display_handle(), window.window_handle())
                && let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(handle)) =
                    (display.as_raw(), handle.as_raw())
            {
                self.wayland = true;
                wayland_hdr::watch(display.display, handle.surface);
            }
        }
        host.surface_created(surface, size.width, size.height);
        match data_dir {
            Some(directory) => {
                if let Err(error) = host.start_session(directory) {
                    eprintln!("[fluxa-desktop] session failed to start: {error}");
                }
            }
            None => eprintln!("[fluxa-desktop] no data directory; running without a session"),
        }
        self.redraw_asked.store(true, Ordering::Relaxed);
        window.request_redraw();
        deeplink::attach(window.clone());
        self.host = Some(host);
        self.refresh = refresh_interval(&window);
        self.window = Some(window);
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: LoopEvent) {
        let Some(host) = self.host.as_ref() else {
            return;
        };
        let LoopEvent::Access(event) = event else {
            return;
        };
        match event.window_event {
            accesskit_winit::WindowEvent::InitialTreeRequested => {
                self.access_tree = None;
                self.push_access(true);
            }
            accesskit_winit::WindowEvent::ActionRequested(request) => {
                access::handle(host, request);
                if let Some(window) = self.window.as_ref() {
                    self.redraw_asked.store(true, Ordering::Relaxed);
                    window.request_redraw();
                }
            }
            accesskit_winit::WindowEvent::AccessibilityDeactivated => self.access_tree = None,
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = self.window.as_ref() {
            window.set_visible(false);
        }
        if let Some(host) = self.host.as_ref() {
            host.close_video();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.poll_gamepad();
        let (Some(host), Some(window)) = (self.host.as_ref(), self.window.as_ref()) else {
            return;
        };
        if let Some(error) = host.take_gpu_failure() {
            report_gpu_failure(&error);
            event_loop.exit();
            return;
        }
        if host.take_exit_request() {
            event_loop.exit();
            return;
        }
        for url in deeplink::take() {
            let action = serde_json::json!({"type": "openLink", "url": url});
            let _ = host.push_action_json(&action.to_string());
            window.set_minimized(false);
            window.focus_window();
        }
        if let Some(url) = host.take_open_url() {
            deeplink::open_external(&url);
        }
        if host.take_minimize_request() {
            window.set_minimized(true);
        }
        // A hidden window gets no RedrawRequested on Windows, so the first
        // frame can never open it; show it from here once the GPU is up.
        if !self.shown && (host.gpu_ready() || self.opened_at.elapsed() >= FIRST_FRAME_GRACE) {
            window.set_visible(true);
            self.shown = true;
            self.redraw_asked.store(true, Ordering::Relaxed);
            window.request_redraw();
        }
        let mut wake = if self.wheel.active() {
            Some(Instant::now())
        } else {
            host.next_redraw()
        };
        let now = Instant::now();
        if let Some(rendered) = self.rendered_at {
            let earliest = rendered + self.refresh.unwrap_or(FALLBACK_REFRESH) / 2;
            wake = wake.map(|at| at.max(earliest));
        }
        if host.waiting_to_exit() {
            let check = now + Duration::from_secs(1);
            wake = Some(wake.map_or(check, |at| at.min(check)));
        }
        if !self.shown {
            let grace = self.opened_at + FIRST_FRAME_GRACE;
            wake = Some(wake.map_or(grace, |at| at.min(grace)));
        }
        let mut confirmation_late = None;
        if wake.is_some_and(|at| at <= now) {
            self.awaiting_present.store(true, Ordering::Release);
            if host.presentable() {
                self.awaiting_present.store(false, Ordering::Release);
                self.redraw_asked.store(true, Ordering::Relaxed);
                window.request_redraw();
                if let Some(late) = self.confirmation_late_at() {
                    if self.redraw_held && late <= now {
                        self.drawn_ahead = true;
                        self.draw();
                        event_loop.set_control_flow(ControlFlow::Poll);
                        return;
                    }
                    confirmation_late = Some(late);
                }
                self.redraw_held = true;
            }
            let since = *self.redraw_pending.get_or_insert(now);
            if now.duration_since(since) >= STARVED_AFTER {
                host.pump_artwork();
                wake = Some(now + STARVED_FRAME_POLL);
            } else {
                wake = Some(since + STARVED_AFTER);
            }
            if let Some(late) = confirmation_late {
                wake = wake.map(|at| at.min(late));
            }
        }
        if self.gamepad.is_some() {
            let poll = now + GAMEPAD_POLL;
            wake = Some(wake.map_or(poll, |at| at.min(poll)));
        }
        event_loop.set_control_flow(wake.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let (Some(adapter), Some(window)) = (self.access.as_mut(), self.window.as_ref()) {
            adapter.process_event(window, &event);
        }
        let Some(host) = self.host.clone() else {
            return;
        };
        let scale = self.scale();
        if !matches!(event, WindowEvent::RedrawRequested) {
            host.invalidate();
        }
        if let WindowEvent::Moved(_) | WindowEvent::Resized(_) | WindowEvent::Focused(_) = event
            && let Some(window) = self.window.as_ref()
        {
            self.refresh = refresh_interval(window);
        }
        match event {
            WindowEvent::CloseRequested => {
                if host.request_close() {
                    host.surface_destroyed();
                    event_loop.exit();
                }
            }
            WindowEvent::Focused(focused) => {
                if focused {
                    host.window_restored();
                }
                host.set_window_focused(focused);
            }
            WindowEvent::Resized(size) => {
                #[cfg(target_os = "macos")]
                if let Some(window) = self.window.as_ref() {
                    host.set_safe_top_inset(titlebar::inset(window));
                }
                host.surface_changed(size.width, size.height);
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                host.set_density(scale_factor as f32);
                #[cfg(target_os = "macos")]
                if let Some(layer) = self.video_layer.as_ref() {
                    layer.set_scale(scale_factor);
                }
            }
            WindowEvent::RedrawRequested => {
                self.drawn_ahead = false;
                self.redraw_held = false;
                if !self.redraw_asked.swap(false, Ordering::Relaxed) {
                    host.expose();
                }
                self.draw();
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
                host.set_modifiers(fluxa_input::Modifiers {
                    alt: self.modifiers.alt_key(),
                    ctrl: self.modifiers.control_key(),
                    shift: self.modifiers.shift_key(),
                    mac_cmd: cfg!(target_os = "macos") && self.modifiers.super_key(),
                    command: if cfg!(target_os = "macos") {
                        self.modifiers.super_key()
                    } else {
                        self.modifiers.control_key()
                    },
                });
            }
            WindowEvent::Touch(touch) => self.touch(&host, touch),
            WindowEvent::CursorMoved { .. } if self.finger.is_some() => {}
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = [position.x as f32 / scale, position.y as f32 / scale];
                host.mouse_moved(self.pointer[0], self.pointer[1]);
                if self.cursor_hidden {
                    if let Some(window) = self.window.as_ref() {
                        window.set_cursor_visible(self.cursor != HostCursor::None);
                    }
                    self.cursor_hidden = false;
                }
                self.update_cursor();
            }
            WindowEvent::CursorLeft { .. } => host.mouse_left(),
            WindowEvent::MouseInput { state, button, .. } => {
                #[cfg(target_os = "macos")]
                if button == winit::event::MouseButton::Left
                    && let Some(window) = self.window.as_ref()
                    && self.titlebar.click(
                        window,
                        state,
                        self.pointer,
                        host.player_fills_window(),
                    )
                {
                    return;
                }
                let button = match button {
                    winit::event::MouseButton::Left => MouseButton::Primary,
                    winit::event::MouseButton::Right => MouseButton::Secondary,
                    winit::event::MouseButton::Middle => MouseButton::Middle,
                    winit::event::MouseButton::Back if state == ElementState::Pressed => {
                        host.key_down(KeyInput::Key(Key::Back));
                        return;
                    }
                    _ => return,
                };
                host.mouse_button(
                    button,
                    state == ElementState::Pressed,
                    self.pointer[0],
                    self.pointer[1],
                );
            }
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(x, y) => {
                    self.wheel.push(-x * LINE_HEIGHT, -y * LINE_HEIGHT);
                    if let Some(window) = self.window.as_ref() {
                        self.redraw_asked.store(true, Ordering::Relaxed);
                        window.request_redraw();
                    }
                }
                MouseScrollDelta::PixelDelta(delta) => {
                    host.wheel(-(delta.x as f32 / scale), -(delta.y as f32 / scale));
                }
            },
            WindowEvent::Ime(Ime::Preedit(text, _)) => {
                host.ime_edit(1, &text, 1, 0);
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                host.type_text(&text);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed
                    && let Some(chord) = shortcut_chord(&event.logical_key, self.modifiers)
                    && host.shortcut(&chord, event.repeat)
                {
                    if let Some(window) = self.window.as_ref() {
                        self.redraw_asked.store(true, Ordering::Relaxed);
                        window.request_redraw();
                    }
                    return;
                }
                if host.shortcut_recording() {
                    return;
                }
                if event.state == ElementState::Pressed
                    && !event.repeat
                    && let Some(command) = media_command(&event.logical_key)
                    && host.is_playing()
                {
                    host.media_command(command, 0.0);
                    return;
                }
                self.key(
                    &host,
                    &event.logical_key,
                    event.text.as_deref(),
                    event.state == ElementState::Pressed,
                );
            }
            _ => {}
        }
    }
}

fn key_input(key: &WinitKey, shift: bool) -> Option<KeyInput> {
    let WinitKey::Named(named) = key else {
        return None;
    };
    Some(KeyInput::Key(match named {
        NamedKey::ArrowUp => Key::Up,
        NamedKey::ArrowDown => Key::Down,
        NamedKey::ArrowLeft => Key::Left,
        NamedKey::ArrowRight => Key::Right,
        NamedKey::Enter => Key::Enter,
        NamedKey::Escape => Key::Escape,
        NamedKey::ContextMenu => return Some(KeyInput::Gamepad(GamepadButton::West)),
        NamedKey::BrowserBack | NamedKey::GoBack => Key::Back,
        NamedKey::Tab if shift => Key::ShiftTab,
        NamedKey::Tab => Key::Tab,
        NamedKey::Backspace => return Some(KeyInput::Backspace),
        NamedKey::Space | NamedKey::MediaPlayPause => {
            return Some(KeyInput::Gamepad(GamepadButton::Start));
        }
        _ => return None,
    }))
}

fn shortcut_chord(key: &WinitKey, modifiers: ModifiersState) -> Option<String> {
    let name = match key {
        WinitKey::Named(named) => match named {
            NamedKey::ArrowUp => "up".to_owned(),
            NamedKey::ArrowDown => "down".to_owned(),
            NamedKey::ArrowLeft => "left".to_owned(),
            NamedKey::ArrowRight => "right".to_owned(),
            NamedKey::Space => "space".to_owned(),
            NamedKey::Enter => "enter".to_owned(),
            NamedKey::Escape => "escape".to_owned(),
            NamedKey::Tab => "tab".to_owned(),
            NamedKey::Backspace => "backspace".to_owned(),
            NamedKey::Delete => "delete".to_owned(),
            NamedKey::Insert => "insert".to_owned(),
            NamedKey::Home => "home".to_owned(),
            NamedKey::End => "end".to_owned(),
            NamedKey::PageUp => "pageup".to_owned(),
            NamedKey::PageDown => "pagedown".to_owned(),
            other => {
                let name = format!("{other:?}");
                let number = name.strip_prefix('F')?;
                number.parse::<u8>().ok()?;
                name.to_lowercase()
            }
        },
        WinitKey::Character(text) => {
            let mut chars = text.chars();
            let first = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            match first {
                ',' => "comma".to_owned(),
                '+' => "plus".to_owned(),
                '-' => "minus".to_owned(),
                ' ' => "space".to_owned(),
                other => other.to_lowercase().collect(),
            }
        }
        _ => return None,
    };
    let literal =
        matches!(key, WinitKey::Character(text) if text.chars().all(|c| !c.is_alphabetic()));
    let mut parts = Vec::new();
    if modifiers.control_key() {
        parts.push("ctrl");
    }
    if modifiers.alt_key() {
        parts.push("alt");
    }
    if modifiers.shift_key() && !literal {
        parts.push("shift");
    }
    if modifiers.super_key() {
        parts.push("meta");
    }
    parts.push(&name);
    Some(parts.join("+"))
}

fn media_command(key: &WinitKey) -> Option<&'static str> {
    let WinitKey::Named(named) = key else {
        return None;
    };
    Some(match named {
        NamedKey::MediaPlayPause => "toggle",
        NamedKey::MediaPlay => "play",
        NamedKey::MediaPause => "pause",
        NamedKey::MediaStop => "stop",
        NamedKey::MediaTrackNext => "next",
        NamedKey::MediaTrackPrevious => "previous",
        NamedKey::MediaFastForward => "fastForward",
        NamedKey::MediaRewind => "rewind",
        _ => return None,
    })
}

fn input_key(key: &WinitKey) -> Option<fluxa_input::Key> {
    match key {
        WinitKey::Named(named) => match named {
            NamedKey::ArrowUp => Some(fluxa_input::Key::ArrowUp),
            NamedKey::ArrowDown => Some(fluxa_input::Key::ArrowDown),
            NamedKey::ArrowLeft => Some(fluxa_input::Key::ArrowLeft),
            NamedKey::ArrowRight => Some(fluxa_input::Key::ArrowRight),
            NamedKey::Enter => Some(fluxa_input::Key::Enter),
            NamedKey::Escape => Some(fluxa_input::Key::Escape),
            NamedKey::Tab => Some(fluxa_input::Key::Tab),
            NamedKey::Backspace => Some(fluxa_input::Key::Backspace),
            NamedKey::Delete => Some(fluxa_input::Key::Delete),
            NamedKey::Home => Some(fluxa_input::Key::Home),
            NamedKey::End => Some(fluxa_input::Key::End),
            NamedKey::Space => Some(fluxa_input::Key::Space),
            _ => None,
        },
        WinitKey::Character(text) => fluxa_input::Key::from_name(text),
        _ => None,
    }
}

fn axis_slot(axis: Axis) -> Option<usize> {
    match axis {
        Axis::DPadX | Axis::LeftStickX => Some(0),
        Axis::DPadY | Axis::LeftStickY => Some(1),
        _ => None,
    }
}

fn axis_owns(slot: usize, button: GamepadButton) -> bool {
    match slot {
        0 => matches!(button, GamepadButton::DPadLeft | GamepadButton::DPadRight),
        _ => matches!(button, GamepadButton::DPadUp | GamepadButton::DPadDown),
    }
}

fn is_direction(button: GamepadButton) -> bool {
    matches!(
        button,
        GamepadButton::DPadUp
            | GamepadButton::DPadDown
            | GamepadButton::DPadLeft
            | GamepadButton::DPadRight
    )
}

fn axis_press(dirs: &mut [i8; 2], axis: Axis, value: f32) -> Option<GamepadButton> {
    let slot = axis_slot(axis)?;
    let dir = if value > 0.6 {
        1
    } else if value < -0.6 {
        -1
    } else {
        0
    };
    if dir == dirs[slot] {
        return None;
    }
    dirs[slot] = dir;
    Some(match (slot, dir) {
        (0, 1) => GamepadButton::DPadRight,
        (0, -1) => GamepadButton::DPadLeft,
        (1, 1) => GamepadButton::DPadUp,
        (1, -1) => GamepadButton::DPadDown,
        _ => return None,
    })
}

fn gamepad_button(button: Button) -> Option<GamepadButton> {
    Some(match button {
        Button::South => GamepadButton::South,
        Button::East => GamepadButton::East,
        Button::North => GamepadButton::North,
        Button::West => GamepadButton::West,
        Button::DPadUp => GamepadButton::DPadUp,
        Button::DPadDown => GamepadButton::DPadDown,
        Button::DPadLeft => GamepadButton::DPadLeft,
        Button::DPadRight => GamepadButton::DPadRight,
        Button::Start => GamepadButton::Start,
        Button::Select => GamepadButton::Select,
        _ => return None,
    })
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn limit_malloc_arenas() {
    unsafe extern "C" {
        fn mallopt(param: i32, value: i32) -> i32;
    }
    const M_TRIM_THRESHOLD: i32 = -1;
    const M_ARENA_MAX: i32 = -8;
    unsafe {
        mallopt(M_ARENA_MAX, 2);
        mallopt(M_TRIM_THRESHOLD, 128 * 1024);
    }
}

#[cfg(feature = "alloc-stats")]
struct CountingAlloc;

#[cfg(feature = "alloc-stats")]
unsafe impl std::alloc::GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        fluxa_host::count_alloc(layout.size());
        unsafe { std::alloc::System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        unsafe { std::alloc::System.dealloc(ptr, layout) }
    }
}

#[cfg(feature = "alloc-stats")]
#[global_allocator]
static ALLOCATOR: CountingAlloc = CountingAlloc;

#[cfg(not(feature = "alloc-stats"))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> Result<(), winit::error::EventLoopError> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    limit_malloc_arenas();
    fluxa_host::prime_ui();
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some(cf_solver::ARG)
        && let Some(url) = args.next()
    {
        cf_solver::run_child(&url);
    }
    if matches!(deeplink::start(), deeplink::Role::Forwarded) {
        return Ok(());
    }
    cf_solver::start_pump();
    fluxa_host::hdr::request(std::env::var("FLUXA_HDR").as_deref() != Ok("off"));
    fluxa_host::prewarm_gpu();
    fluxa_mpv::set_error_reporter(|error| {
        if error.log_tail.contains("HTTP error ") {
            log::warn!("native mpv: source refused the stream: {}", error.message);
            return;
        }
        log::error!("native mpv: {}", error.message);
        sentry::with_scope(
            |scope| {
                scope.set_tag("mpv.error_code", error.error_code);
                if let Some(url) = &error.url {
                    scope.set_extra("mpv.url", url.clone().into());
                }
                if !error.log_tail.is_empty() {
                    scope.set_extra("mpv.log_tail", error.log_tail.clone().into());
                }
            },
            || sentry::capture_message(&error.message, sentry::Level::Error),
        );
    });
    #[cfg(target_os = "linux")]
    urgency::raise_ui_thread();
    let event_loop = EventLoop::<LoopEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    event_loop.run_app(&mut App::new(proxy))
}

fn refresh_interval(window: &Window) -> Option<Duration> {
    let refresh = match window.current_monitor() {
        Some(monitor) => monitor.refresh_rate_millihertz(),
        None => window
            .available_monitors()
            .filter_map(|monitor| monitor.refresh_rate_millihertz())
            .max(),
    }?;
    (refresh > 0).then(|| Duration::from_secs_f64(1000.0 / f64::from(refresh)))
}

fn pick_folder() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    let output = std::process::Command::new("osascript")
        .args(["-e", "POSIX path of (choose folder)"])
        .output();
    #[cfg(target_os = "windows")]
    let output = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; if ($d.ShowDialog() -eq 'OK') { $d.SelectedPath }",
        ])
        .output();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let output = std::process::Command::new("zenity")
        .args(["--file-selection", "--directory"])
        .output()
        .or_else(|_| {
            std::process::Command::new("kdialog")
                .args(["--getexistingdirectory", "."])
                .output()
        });
    let output = output.ok().filter(|output| output.status.success())?;
    let path = String::from_utf8(output.stdout).ok()?;
    let path = path.trim();
    (!path.is_empty()).then(|| path.into())
}

fn report_gpu_failure(error: &str) {
    let hint = if cfg!(target_os = "linux") {
        "Fluxa could not start the graphics stack.\n\nInstall a Vulkan driver (for example vulkan-radeon, vulkan-intel or nvidia-utils) and Mesa (mesa), then start Fluxa again."
    } else {
        "Fluxa could not start the graphics stack.\n\nUpdate your graphics drivers and start Fluxa again."
    };
    eprintln!("[fluxa-desktop] {hint}\n{error}");
    #[cfg(target_os = "linux")]
    {
        let text = format!("{hint}\n\n{error}");
        let _ = std::process::Command::new("zenity")
            .args(["--error", "--title=Fluxa", "--no-markup", "--text", &text])
            .status()
            .or_else(|_| {
                std::process::Command::new("kdialog")
                    .args(["--error", &text, "--title", "Fluxa"])
                    .status()
            });
    }
}

fn pick_image() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    let output = std::process::Command::new("osascript")
        .args([
            "-e",
            "POSIX path of (choose file of type {\"public.image\"})",
        ])
        .output();
    #[cfg(not(target_os = "macos"))]
    let output = std::process::Command::new("zenity")
        .args([
            "--file-selection",
            "--file-filter=Images | *.png *.jpg *.jpeg *.webp *.gif",
        ])
        .output()
        .or_else(|_| {
            std::process::Command::new("kdialog")
                .args(["--getopenfilename", ".", "*.png *.jpg *.jpeg *.webp *.gif"])
                .output()
        });
    let output = output.ok().filter(|output| output.status.success())?;
    let path = String::from_utf8(output.stdout).ok()?;
    let path = path.trim();
    (!path.is_empty()).then(|| path.into())
}

fn pick_font() -> Result<Option<std::path::PathBuf>, String> {
    #[cfg(target_os = "macos")]
    let output = std::process::Command::new("osascript")
        .args(["-e", "POSIX path of (choose file of type {\"public.font\"})"])
        .output();
    #[cfg(target_os = "windows")]
    let output = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("powershell")
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoProfile",
                "-STA",
                "-Command",
                "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Filter = 'TTF, OTF, TTC|*.ttf;*.otf;*.ttc'; $o = New-Object System.Windows.Forms.Form -Property @{TopMost = $true}; if ($d.ShowDialog($o) -eq 'OK') { $d.FileName }",
            ])
            .output()
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let output = std::process::Command::new("zenity")
        .args([
            "--file-selection",
            "--file-filter=TTF, OTF, TTC | *.ttf *.otf *.ttc *.TTF *.OTF *.TTC",
        ])
        .output()
        .or_else(|_| {
            std::process::Command::new("kdialog")
                .args([
                    "--getopenfilename",
                    ".",
                    "*.ttf *.otf *.ttc *.TTF *.OTF *.TTC",
                ])
                .output()
        });
    let output = output.map_err(|error| error.to_string())?;
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let cancelled = if cfg!(target_os = "macos") {
            reason.contains("-128")
        } else {
            output.status.code() == Some(1) && !reason.contains("display")
        };
        return if cancelled { Ok(None) } else { Err(reason) };
    }
    let path = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
    let path = path.trim_end_matches(['\r', '\n']);
    Ok((!path.is_empty()).then(|| path.into()))
}
