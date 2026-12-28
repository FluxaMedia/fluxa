use std::{
    ffi::{CStr, CString, c_char, c_void},
    path::PathBuf,
    ptr::NonNull,
    sync::{Arc, Mutex, OnceLock},
};

use fluxa_host::{
    BridgeVideo, FluxaHost, GamepadButton, Key, KeyInput, NativeSurface, PointerPhase, VideoBridge,
    VideoStatus,
};
use fluxa_renderer::platform::APPLE_BACKEND_ORDER;

mod emoji;

pub type FluxaRenderer = FluxaHost;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: *const c_void);
}

struct MetalLayer(NonNull<c_void>);

unsafe impl Send for MetalLayer {}
unsafe impl Sync for MetalLayer {}

impl Drop for MetalLayer {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0.as_ptr()) };
    }
}

unsafe fn text(value: *const c_char) -> Option<String> {
    (!value.is_null()).then(|| {
        unsafe { CStr::from_ptr(value) }
            .to_string_lossy()
            .into_owned()
    })
}

fn owned(value: Option<String>) -> *mut c_char {
    value
        .and_then(|value| CString::new(value).ok())
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

fn key_input(code: u32) -> Option<KeyInput> {
    let key = match code {
        1 => Key::Up,
        2 => Key::Down,
        3 => Key::Left,
        4 => Key::Right,
        5 => Key::Enter,
        6 => Key::Back,
        7 => Key::Escape,
        8 => Key::Tab,
        9 => Key::ShiftTab,
        10 => return Some(KeyInput::Backspace),
        20 => return Some(KeyInput::Gamepad(GamepadButton::South)),
        21 => return Some(KeyInput::Gamepad(GamepadButton::East)),
        22 => return Some(KeyInput::Gamepad(GamepadButton::West)),
        23 => return Some(KeyInput::Gamepad(GamepadButton::North)),
        24 => return Some(KeyInput::Gamepad(GamepadButton::DPadUp)),
        25 => return Some(KeyInput::Gamepad(GamepadButton::DPadDown)),
        26 => return Some(KeyInput::Gamepad(GamepadButton::DPadLeft)),
        27 => return Some(KeyInput::Gamepad(GamepadButton::DPadRight)),
        28 => return Some(KeyInput::Gamepad(GamepadButton::Start)),
        29 => return Some(KeyInput::Gamepad(GamepadButton::Select)),
        _ => return None,
    };
    Some(KeyInput::Key(key))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_create(
    density: f32,
    artwork_cache_dir: *const c_char,
) -> *mut FluxaRenderer {
    let cache = unsafe { text(artwork_cache_dir) }.map(PathBuf::from);
    fluxa_host::set_emoji_rasterizer(emoji::rasterize);
    let host = FluxaHost::new(density, cache);
    host.set_platform(if cfg!(target_os = "tvos") {
        "tvos"
    } else {
        "ios"
    });
    host.set_video_backend(Box::new(BridgeVideo(video_bridge().clone())));
    Box::into_raw(Box::new(host))
}

fn video_bridge() -> &'static Arc<Mutex<VideoBridge>> {
    static BRIDGE: OnceLock<Arc<Mutex<VideoBridge>>> = OnceLock::new();
    BRIDGE.get_or_init(Default::default)
}

#[unsafe(no_mangle)]
pub extern "C" fn fluxa_renderer_take_launch_sound() -> bool {
    fluxa_host::take_launch_sound()
}

#[unsafe(no_mangle)]
pub extern "C" fn fluxa_renderer_poll_video() -> *mut c_char {
    let requests = video_bridge()
        .lock()
        .map(|mut bridge| bridge.take_requests())
        .unwrap_or_default();
    owned(Some(serde_json::Value::from(requests).to_string()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_video_status(
    position: f64,
    duration: f64,
    paused: bool,
    muted: bool,
    volume: f64,
    has_frame: bool,
    buffering: f32,
    error: *const c_char,
) {
    let status = VideoStatus {
        position,
        duration,
        paused,
        muted,
        volume,
        has_frame,
        error: unsafe { text(error) },
        chapters: Vec::new(),
        buffering: (buffering >= 0.0).then_some(buffering),
        stalled: buffering >= 0.0,
        buffered: 0.0,
        ended: false,
    };
    if let Ok(mut bridge) = video_bridge().lock() {
        bridge.set_status(status);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_video_tracks(json: *const c_char) {
    if let (Some(json), Ok(mut bridge)) = (unsafe { text(json) }, video_bridge().lock()) {
        bridge.set_tracks_json(&json);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_video_thumbnail(
    time: f64,
    width: u32,
    height: u32,
    stride: u32,
    bgra: *const u8,
    length: usize,
) {
    let (width, height, stride) = (width as usize, height as usize, stride as usize);
    if bgra.is_null() || width == 0 || height == 0 || stride < width * 4 || length < stride * height
    {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(bgra, length) };
    let rgba = bytes
        .chunks_exact(stride)
        .take(height)
        .flat_map(|row| row[..width * 4].chunks_exact(4))
        .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], 255])
        .collect();
    if let Ok(mut bridge) = video_bridge().lock() {
        bridge.set_thumbnail(fluxa_host::Thumbnail {
            time,
            size: [width, height],
            rgba,
        });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn fluxa_renderer_video_thumbnail_progress(done: u32, count: u32) {
    if let Ok(mut bridge) = video_bridge().lock() {
        bridge.set_thumbnail_progress(fluxa_host::ThumbnailProgress {
            done: done as usize,
            count: count as usize,
        });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_video_dialogue(dialogue: *const c_char) {
    if let (Some(dialogue), Ok(mut bridge)) = (unsafe { text(dialogue) }, video_bridge().lock()) {
        bridge.set_dialogue(dialogue);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_push_action(
    renderer: *const FluxaRenderer,
    json: *const c_char,
) {
    if let (Some(renderer), Some(json)) = (unsafe { renderer.as_ref() }, unsafe { text(json) }) {
        let _ = renderer.push_action_json(&json);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_back(renderer: *const FluxaRenderer) -> bool {
    unsafe { renderer.as_ref() }.is_some_and(FluxaHost::back)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_pip_state(renderer: *const FluxaRenderer) -> i32 {
    unsafe { renderer.as_ref() }.map_or(0, FluxaHost::pip_state)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_start_session(
    renderer: *const FluxaRenderer,
    data_dir: *const c_char,
) -> bool {
    let (Some(renderer), Some(dir)) = (unsafe { renderer.as_ref() }, unsafe { text(data_dir) })
    else {
        return false;
    };
    renderer.start_session(PathBuf::from(dir)).is_ok()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_destroy(renderer: *mut FluxaRenderer) {
    if !renderer.is_null() {
        drop(unsafe { Box::from_raw(renderer) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_string_free(value: *mut c_char) {
    if !value.is_null() {
        drop(unsafe { CString::from_raw(value) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_surface_created(
    renderer: *const FluxaRenderer,
    metal_layer: *mut c_void,
    width: u32,
    height: u32,
) {
    let (Some(renderer), Some(layer)) = (unsafe { renderer.as_ref() }, NonNull::new(metal_layer))
    else {
        return;
    };
    let layer = MetalLayer(layer);
    let surface = unsafe {
        NativeSurface::new(&APPLE_BACKEND_ORDER, move || {
            let layer = &layer;
            Ok(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(
                layer.0.as_ptr(),
            ))
        })
    };
    renderer.surface_created(surface, width, height);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_surface_changed(
    renderer: *const FluxaRenderer,
    width: u32,
    height: u32,
) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.surface_changed(width, height);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_surface_destroyed(renderer: *const FluxaRenderer) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.surface_destroyed();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_render(renderer: *const FluxaRenderer) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.render_due();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_set_safe_bottom_inset(
    renderer: *const FluxaRenderer,
    inset: f32,
) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.set_safe_bottom_inset(inset);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_set_safe_top_inset(
    renderer: *const FluxaRenderer,
    inset: f32,
) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.set_safe_top_inset(inset);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_set_window_focused(
    renderer: *const FluxaRenderer,
    focused: bool,
) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.set_window_focused(focused);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_set_external_display(
    renderer: *const FluxaRenderer,
    active: bool,
) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.set_external_display(active);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_set_form_factor(
    renderer: *const FluxaRenderer,
    form_factor: *const c_char,
) {
    if let (Some(renderer), Some(form_factor)) =
        (unsafe { renderer.as_ref() }, unsafe { text(form_factor) })
    {
        renderer.set_form_factor(&form_factor);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_set_home_state(
    renderer: *const FluxaRenderer,
    json: *const c_char,
) {
    if let (Some(renderer), Some(json)) = (unsafe { renderer.as_ref() }, unsafe { text(json) }) {
        renderer.set_home_state_json(&json);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_set_core_snapshot(
    renderer: *const FluxaRenderer,
    json: *const c_char,
) {
    if let (Some(renderer), Some(json)) = (unsafe { renderer.as_ref() }, unsafe { text(json) }) {
        renderer.set_core_snapshot_json(&json);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_snapshot(renderer: *const FluxaRenderer) -> *mut c_char {
    owned(unsafe { renderer.as_ref() }.and_then(FluxaHost::snapshot_json))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_accessibility_tree(
    renderer: *const FluxaRenderer,
) -> *mut c_char {
    owned(unsafe { renderer.as_ref() }.and_then(FluxaHost::accessibility_json))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_poll_actions(
    renderer: *const FluxaRenderer,
) -> *mut c_char {
    owned(unsafe { renderer.as_ref() }.and_then(FluxaHost::take_actions_json))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_take_open_url(
    renderer: *const FluxaRenderer,
) -> *mut c_char {
    owned(unsafe { renderer.as_ref() }.and_then(FluxaHost::take_open_url))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_take_external_play(
    renderer: *const FluxaRenderer,
) -> *mut c_char {
    owned(unsafe { renderer.as_ref() }.and_then(FluxaHost::take_external_play))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_external_finished(
    renderer: *const FluxaRenderer,
    position: f64,
) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.external_finished(position, 0.0);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_external_failed(renderer: *const FluxaRenderer) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.external_failed();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_offer_fonts(renderer: *const FluxaRenderer) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.offer_font_requests();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_take_font_request(renderer: *const FluxaRenderer) -> bool {
    unsafe { renderer.as_ref() }.is_some_and(FluxaHost::take_font_request)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_font_picked(
    renderer: *const FluxaRenderer,
    path: *const c_char,
) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.font_picked(unsafe { text(path) }.map(PathBuf::from));
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_take_app_icon(
    renderer: *const FluxaRenderer,
) -> *mut c_char {
    owned(unsafe { renderer.as_ref() }.and_then(FluxaHost::take_app_icon))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_scroll(renderer: *const FluxaRenderer, delta_y: f32) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.scroll(delta_y);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_pointer(
    renderer: *const FluxaRenderer,
    phase: u32,
    x: f32,
    y: f32,
) {
    let phase = match phase {
        0 => PointerPhase::Move,
        1 => PointerPhase::Down,
        2 => PointerPhase::Up,
        _ => return,
    };
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.pointer(phase, x, y);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_key_down(renderer: *const FluxaRenderer, key: u32) {
    if key == 10 {
        if let Some(renderer) = unsafe { renderer.as_ref() } {
            renderer.backspace();
        }
        return;
    }
    if let (Some(renderer), Some(input)) = (unsafe { renderer.as_ref() }, key_input(key)) {
        renderer.key_down(input);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_confirm_key(renderer: *const FluxaRenderer, pressed: bool) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.confirm_key(pressed);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_cancel_confirm(renderer: *const FluxaRenderer) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.cancel_confirm();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_text_input(
    renderer: *const FluxaRenderer,
    value: *const c_char,
) {
    if let (Some(renderer), Some(value)) = (unsafe { renderer.as_ref() }, unsafe { text(value) }) {
        renderer.type_text(&value);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_focused_node(renderer: *const FluxaRenderer) -> i64 {
    unsafe { renderer.as_ref() }
        .and_then(FluxaHost::focused_node)
        .map(|node| node as i64)
        .unwrap_or(-1)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_focus_node(renderer: *const FluxaRenderer, node: u64) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.focus_node(node);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_renderer_activate_node(renderer: *const FluxaRenderer, node: u64) {
    if let Some(renderer) = unsafe { renderer.as_ref() } {
        renderer.activate_node(node);
    }
}
