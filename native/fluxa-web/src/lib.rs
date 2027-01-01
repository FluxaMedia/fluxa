#![cfg(target_arch = "wasm32")]

mod glide;

use glide::Glide;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::c_void,
    path::PathBuf,
    ptr::NonNull,
    rc::Rc,
    sync::{Arc, Mutex, OnceLock},
};

use fluxa_host::{
    BridgeVideo, CursorIcon, FluxaHost, GamepadButton, Key, KeyInput, MouseButton, NativeSurface,
    PointerPhase, VideoBridge, VideoStatus, skins,
};
use fluxa_renderer::platform::GraphicsBackend;
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WebCanvasWindowHandle, WebDisplayHandle,
};
use wasm_bindgen::{JsCast, JsValue, prelude::*};
use web_sys::{HtmlCanvasElement, HtmlInputElement, KeyboardEvent, PointerEvent, WheelEvent};

struct CanvasHandle(NonNull<c_void>);

unsafe impl Send for CanvasHandle {}
unsafe impl Sync for CanvasHandle {}

fn video_bridge() -> &'static Arc<Mutex<VideoBridge>> {
    static BRIDGE: OnceLock<Arc<Mutex<VideoBridge>>> = OnceLock::new();
    BRIDGE.get_or_init(Default::default)
}

fn log(message: &str) {
    web_sys::console::log_1(&JsValue::from_str(message));
}

fn modifiers(event: &WheelEvent) -> fluxa_input::Modifiers {
    fluxa_input::Modifiers {
        alt: event.alt_key(),
        ctrl: event.ctrl_key(),
        shift: event.shift_key(),
        mac_cmd: event.meta_key(),
        command: event.ctrl_key() || event.meta_key(),
    }
}

fn key_input(event: &KeyboardEvent) -> Option<KeyInput> {
    let key = match event.key_code() {
        38 => Key::Up,
        40 => Key::Down,
        37 => Key::Left,
        39 => Key::Right,
        13 => Key::Enter,
        27 => Key::Escape,
        461 | 10009 => Key::Back,
        9 if event.shift_key() => Key::ShiftTab,
        9 => Key::Tab,
        8 => return Some(KeyInput::Backspace),
        415 | 19 => return Some(KeyInput::Gamepad(GamepadButton::Start)),
        _ => return None,
    };
    Some(KeyInput::Key(key))
}

fn shortcut_chord(event: &KeyboardEvent) -> Option<String> {
    let key = event.key();
    let mut chars = key.chars();
    let first = chars.next()?;
    let character = chars.next().is_none();
    let name = if character {
        match first {
            ',' => "comma".to_owned(),
            '+' => "plus".to_owned(),
            '-' => "minus".to_owned(),
            ' ' => "space".to_owned(),
            other => other.to_lowercase().collect(),
        }
    } else {
        match key.as_str() {
            "ArrowUp" => "up",
            "ArrowDown" => "down",
            "ArrowLeft" => "left",
            "ArrowRight" => "right",
            "Enter" => "enter",
            "Escape" => "escape",
            "Tab" => "tab",
            "Backspace" => "backspace",
            "Delete" => "delete",
            "Insert" => "insert",
            "Home" => "home",
            "End" => "end",
            "PageUp" => "pageup",
            "PageDown" => "pagedown",
            "F11" | "F12" => return None,
            other => {
                other.strip_prefix('F')?.parse::<u8>().ok()?;
                return Some(other.to_lowercase());
            }
        }
        .to_owned()
    };
    let literal = character && !first.is_alphabetic() && first != ' ';
    let mut parts = Vec::new();
    if event.ctrl_key() {
        parts.push("ctrl");
    }
    if event.alt_key() {
        parts.push("alt");
    }
    if event.shift_key() && !literal {
        parts.push("shift");
    }
    if event.meta_key() {
        parts.push("meta");
    }
    parts.push(&name);
    Some(parts.join("+"))
}

#[wasm_bindgen]
pub struct FluxaWeb {
    host: FluxaHost,
    canvas: HtmlCanvasElement,
    glide: Rc<RefCell<Glide>>,
    _listeners: Vec<Closure<dyn FnMut(JsValue)>>,
}

fn browser_host(form_factor: &str, platform: &str) -> FluxaHost {
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&JsValue::from_str(&info.to_string()));
    }));
    fluxa_host::set_logger(log);
    fluxa_host::dom_images::set_enabled(true);
    let ratio = web_sys::window().map_or(1.0, |window| window.device_pixel_ratio());
    let host = FluxaHost::new(ratio as f32, None);
    host.set_form_factor(form_factor);
    host.set_platform(platform);
    host
}

impl FluxaWeb {
    fn attach(host: FluxaHost, canvas_id: &str, webgpu: bool) -> Result<FluxaWeb, JsValue> {
        let canvas: HtmlCanvasElement = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.get_element_by_id(canvas_id))
            .ok_or("canvas not found")?
            .dyn_into()?;
        let mut web = FluxaWeb {
            host,
            canvas,
            glide: Rc::default(),
            _listeners: Vec::new(),
        };
        let [width, height] = web.physical_size();
        let pointer = Box::leak(Box::new(JsValue::from(web.canvas.clone())));
        let handle = CanvasHandle(NonNull::from(pointer).cast());
        let surface = unsafe {
            NativeSurface::new(
                if webgpu {
                    &[GraphicsBackend::WebGpu]
                } else {
                    &[GraphicsBackend::Gles]
                },
                move || {
                    let handle = &handle;
                    Ok(wgpu::SurfaceTargetUnsafe::RawHandle {
                        raw_display_handle: Some(RawDisplayHandle::Web(WebDisplayHandle::new())),
                        raw_window_handle: RawWindowHandle::WebCanvas(WebCanvasWindowHandle::new(
                            handle.0,
                        )),
                    })
                },
            )
        };
        web.host.surface_created(surface, width, height);
        web.install_listeners()?;
        Ok(web)
    }
}

#[wasm_bindgen]
impl FluxaWeb {
    #[wasm_bindgen(constructor)]
    pub fn new(
        canvas_id: &str,
        form_factor: &str,
        platform: &str,
        webgpu: bool,
        image_proxy: Option<String>,
    ) -> Result<FluxaWeb, JsValue> {
        if let Some(proxy) = image_proxy.filter(|proxy| !proxy.is_empty()) {
            fluxa_artwork::set_fetch_proxy(&proxy);
            fluxa_host::set_youtube_proxy(&proxy);
        }
        let host = browser_host(form_factor, platform);
        host.set_video_backend(Box::new(BridgeVideo(video_bridge().clone())));
        host.start_session(PathBuf::from("fluxa"))
            .map_err(|error| JsValue::from_str(&error))?;
        Self::attach(host, canvas_id, webgpu)
    }

    pub fn studio(canvas_id: &str, form_factor: &str, webgpu: bool) -> Result<FluxaWeb, JsValue> {
        let host = browser_host(form_factor, "web");
        skins::studio::wear(&BTreeMap::new());
        host.skip_launch();
        Self::attach(host, canvas_id, webgpu)
    }

    pub fn show_snapshot(&self, json: &str) {
        self.host.set_core_snapshot_json(json);
    }

    pub fn wear_skin(&self, files: &str) -> Result<String, JsValue> {
        let files =
            serde_json::from_str(files).map_err(|error| JsValue::from_str(&error.to_string()))?;
        let problems = skins::studio::wear(&files);
        self.host.restyled();
        Ok(serde_json::json!(problems).to_string())
    }

    pub fn default_skin() -> String {
        serde_json::json!(skins::studio::default_files()).to_string()
    }

    pub fn theme_tokens() -> String {
        skins::studio::tokens().to_string()
    }

    pub fn read_theme(code: &str) -> String {
        serde_json::json!(skins::studio::read_theme(code)).to_string()
    }

    pub fn unpack_skin(css: &str, beside: &str) -> String {
        let beside = serde_json::from_str(beside).unwrap_or_default();
        match skins::studio::unpack(css, &beside) {
            Ok(files) => serde_json::json!({"files": files}),
            Err(problems) => serde_json::json!({"problems": problems}),
        }
        .to_string()
    }

    pub fn resize(&self) {
        let [width, height] = self.physical_size();
        self.host.surface_changed(width, height);
    }

    pub fn frame(&self) -> Option<String> {
        self.glide.borrow_mut().step(&self.host);
        self.host.render_due();
        self.host
            .take_actions_json()
            .filter(|actions| actions != "[]")
    }

    pub fn set_safe_insets(&self, top: f32, bottom: f32) {
        self.host.set_safe_top_inset(top);
        self.host.set_safe_bottom_inset(bottom);
    }

    pub fn player_open(&self) -> bool {
        self.host.player_open()
    }

    pub fn set_fullscreen_available(&self, on: bool) {
        self.host.set_fullscreen_available(on);
    }

    pub fn set_window_fullscreen(&self, on: bool) {
        self.host.set_window_fullscreen(on);
    }

    pub fn take_fullscreen_toggle(&self) -> bool {
        self.host.take_fullscreen_toggle()
    }

    pub fn take_external_play(&self) -> Option<String> {
        self.host.take_external_play()
    }

    pub fn add_font(&self, data: Vec<u8>) {
        self.host.add_font(data);
    }

    pub fn cursor(&self) -> String {
        match self.host.cursor() {
            CursorIcon::PointingHand => "pointer",
            CursorIcon::Text => "text",
            CursorIcon::None => "none",
            _ => "default",
        }
        .to_owned()
    }

    pub fn take_launch_sound(&self) -> Option<Vec<u8>> {
        fluxa_host::take_launch_sound().then(|| fluxa_host::LAUNCH_SOUND.to_vec())
    }

    pub fn take_dom_images(&self) -> Option<String> {
        self.host.take_dom_images_json()
    }

    pub fn crash_reports_enabled(&self) -> bool {
        self.host.crash_reports_enabled()
    }

    pub fn accessibility_json(&self) -> Option<String> {
        self.host.accessibility_json()
    }

    pub fn focus_node(&self, node: f64) {
        self.host.focus_node(node as u64);
    }

    pub fn activate_node(&self, node: f64) {
        self.host.activate_node(node as u64);
    }

    pub fn text_input_focused(&self) -> bool {
        self.host.text_input_focused()
    }

    pub fn focused_text(&self) -> Option<String> {
        self.host.focused_text()
    }

    pub fn set_focused_text(&self, text: &str) {
        self.host.set_focused_text(text);
    }

    pub fn back(&self) -> bool {
        self.host.back()
    }

    pub fn poll_video(&self) -> String {
        let requests = video_bridge()
            .lock()
            .map(|mut bridge| bridge.take_requests())
            .unwrap_or_default();
        serde_json::Value::from(requests).to_string()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn video_status(
        &self,
        position: f64,
        duration: f64,
        paused: bool,
        volume: f64,
        has_frame: bool,
        buffering: f32,
        buffered: f64,
        error: Option<String>,
    ) {
        let status = VideoStatus {
            position,
            duration,
            paused,
            muted: volume <= 0.0,
            volume,
            has_frame,
            error: error.filter(|error| !error.is_empty()),
            chapters: Vec::new(),
            buffering: (buffering >= 0.0).then_some(buffering),
            buffered,
            stalled: buffering >= 0.0,
            seeking: false,
            ended: false,
        };
        if let Ok(mut bridge) = video_bridge().lock() {
            bridge.set_status(status);
        }
    }

    pub fn video_tracks(&self, json: &str) {
        if let Ok(mut bridge) = video_bridge().lock() {
            bridge.set_tracks_json(json);
        }
    }

    pub fn video_heard(&self, id: u32, start: f64, speed: f64, samples: &[i16]) {
        if let Ok(mut bridge) = video_bridge().lock() {
            bridge.heard(id, start, speed, samples);
        }
    }

    pub fn video_captions(&self, id: u32, json: &str) {
        if let Ok(mut bridge) = video_bridge().lock() {
            bridge.set_captions_json(id, json);
        }
    }

    pub fn video_chapters(&self, json: &str) {
        if let Ok(mut bridge) = video_bridge().lock() {
            bridge.set_chapters_json(json);
        }
    }

    pub fn media_command(&self, command: &str, value: f64) {
        self.host.media_command(command, value);
    }

    pub fn take_app_icon_svg(&self) -> Option<String> {
        self.host
            .take_app_icon()
            .map(|id| fluxa_host::app_icon_svg(&id))
    }

    fn physical_size(&self) -> [u32; 2] {
        let window = web_sys::window();
        let ratio = window
            .as_ref()
            .map_or(1.0, |window| window.device_pixel_ratio());
        let css_size = |client: i32, fallback: Option<f64>| {
            if client > 0 {
                f64::from(client)
            } else {
                fallback.unwrap_or(1.0)
            }
        };
        let inner = |value: Result<JsValue, JsValue>| value.ok().and_then(|value| value.as_f64());
        let width = css_size(
            self.canvas.client_width(),
            window
                .as_ref()
                .and_then(|window| inner(window.inner_width())),
        );
        let height = css_size(
            self.canvas.client_height(),
            window
                .as_ref()
                .and_then(|window| inner(window.inner_height())),
        );
        let width = (width * ratio).round().max(1.0) as u32;
        let height = (height * ratio).round().max(1.0) as u32;
        self.canvas.set_width(width);
        self.canvas.set_height(height);
        [width, height]
    }

    fn listen(
        &mut self,
        target: &web_sys::EventTarget,
        event: &str,
        handler: impl FnMut(JsValue) + 'static,
    ) -> Result<(), JsValue> {
        let closure = Closure::<dyn FnMut(JsValue)>::new(handler);
        target.add_event_listener_with_callback(event, closure.as_ref().unchecked_ref())?;
        self._listeners.push(closure);
        Ok(())
    }

    fn install_listeners(&mut self) -> Result<(), JsValue> {
        let canvas: web_sys::EventTarget = self.canvas.clone().into();
        let window: web_sys::EventTarget =
            web_sys::window().ok_or("window is not available")?.into();
        let pressed = Rc::new(RefCell::new(false));
        for (name, phase) in [
            ("pointerdown", PointerPhase::Down),
            ("pointermove", PointerPhase::Move),
            ("pointerup", PointerPhase::Up),
            ("pointercancel", PointerPhase::Up),
        ] {
            let host = self.host.clone();
            let pressed = pressed.clone();
            let canvas_element = self.canvas.clone();
            self.listen(&canvas, name, move |event| {
                let Ok(event) = event.dyn_into::<PointerEvent>() else {
                    return;
                };
                event.prevent_default();
                let (x, y) = (event.offset_x() as f32, event.offset_y() as f32);
                if event.pointer_type() == "mouse" {
                    let button = match event.button() {
                        1 => MouseButton::Middle,
                        2 => MouseButton::Secondary,
                        _ => MouseButton::Primary,
                    };
                    match phase {
                        PointerPhase::Down => {
                            let _ = canvas_element.set_pointer_capture(event.pointer_id());
                            host.mouse_button(button, true, x, y);
                        }
                        PointerPhase::Up => host.mouse_button(button, false, x, y),
                        PointerPhase::Move => host.mouse_moved(x, y),
                    }
                    return;
                }
                match phase {
                    PointerPhase::Down => {
                        *pressed.borrow_mut() = true;
                        let _ = canvas_element.set_pointer_capture(event.pointer_id());
                    }
                    PointerPhase::Up => *pressed.borrow_mut() = false,
                    PointerPhase::Move => {}
                }
                host.pointer(phase, x, y);
            })?;
        }
        let host = self.host.clone();
        self.listen(&canvas, "pointerleave", move |_| host.mouse_left())?;
        let host = self.host.clone();
        let glide = self.glide.clone();
        self.listen(&canvas, "wheel", move |event| {
            let Ok(event) = event.dyn_into::<WheelEvent>() else {
                return;
            };
            event.prevent_default();
            let scale = match event.delta_mode() {
                1 => 40.0,
                2 => 800.0,
                _ => 1.0,
            };
            host.set_modifiers(modifiers(&event));
            let delta = (
                (event.delta_x() * scale) as f32,
                (event.delta_y() * scale) as f32,
            );
            glide
                .borrow_mut()
                .push(&host, delta, event.delta_mode() != 0);
        })?;
        let host = self.host.clone();
        self.listen(&window, "keydown", move |event| {
            let Ok(event) = event.dyn_into::<KeyboardEvent>() else {
                return;
            };
            let in_field = event
                .target()
                .is_some_and(|target| target.dyn_ref::<HtmlInputElement>().is_some());
            if in_field {
                if matches!(event.key().as_str(), "Enter" | "Escape")
                    && let Some(input) = key_input(&event)
                {
                    host.key_down(input);
                }
                return;
            }
            host.set_modifiers(fluxa_input::Modifiers {
                alt: event.alt_key(),
                ctrl: event.ctrl_key(),
                shift: event.shift_key(),
                mac_cmd: event.meta_key(),
                command: event.ctrl_key() || event.meta_key(),
            });
            if let Some(chord) = shortcut_chord(&event)
                && host.shortcut(&chord, event.repeat())
            {
                event.prevent_default();
                return;
            }
            if host.shortcut_recording() {
                return;
            }
            if host.wants_keyboard() {
                if let Some(key) = fluxa_input::Key::from_name(&event.key()) {
                    event.prevent_default();
                    host.input_key(key, true);
                }
                if event.key().chars().count() == 1 && !event.ctrl_key() && !event.meta_key() {
                    event.prevent_default();
                    host.input_text(&event.key());
                }
                return;
            }
            if let Some(input) = key_input(&event) {
                event.prevent_default();
                host.key_down(input);
            } else if event.key().chars().count() == 1 && !event.ctrl_key() && !event.meta_key() {
                host.text_input(&event.key());
            }
        })?;
        let host = self.host.clone();
        self.listen(&window, "keyup", move |event| {
            let Ok(event) = event.dyn_into::<KeyboardEvent>() else {
                return;
            };
            if let Some(key) = fluxa_input::Key::from_name(&event.key()) {
                host.input_key(key, false);
            }
        })?;
        Ok(())
    }
}
