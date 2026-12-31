use std::ffi::{CStr, c_char, c_int, c_uint, c_void};

use libloading::Library;

pub type Task = unsafe extern "C" fn(*mut c_void) -> u8;
pub type Handler = unsafe extern "C" fn(*mut c_void, c_int, *mut c_void) -> u8;
pub type MainCall = unsafe extern "C" fn(*mut c_void);

#[repr(C)]
pub struct KeyEvent {
    pub keyname: *const c_char,
}

#[repr(C)]
pub struct Lifecycle {
    pub create: unsafe extern "C" fn(*mut c_void) -> bool,
    pub terminate: unsafe extern "C" fn(*mut c_void),
    pub pause: unsafe extern "C" fn(*mut c_void),
    pub resume: unsafe extern "C" fn(*mut c_void),
    pub control: unsafe extern "C" fn(*mut c_void, *mut c_void),
}

macro_rules! library {
    ($name:ident, $file:literal, { $($symbol:ident: $ty:ty),+ $(,)? }) => {
        #[derive(Clone, Copy)]
        pub struct $name {
            $(pub $symbol: $ty,)+
        }

        impl $name {
            pub fn load() -> Result<Self, String> {
                let library = unsafe { Library::new($file) }.map_err(|e| e.to_string())?;
                let loaded = Self {
                    $($symbol: unsafe {
                        *library
                            .get::<$ty>(stringify!($symbol).as_bytes())
                            .map_err(|e| e.to_string())?
                    },)+
                };
                std::mem::forget(library);
                Ok(loaded)
            }
        }
    };
}

library!(App, "libcapi-appfw-application.so.0", {
    ui_app_main: unsafe extern "C" fn(c_int, *mut *mut c_char, *const Lifecycle, *mut c_void) -> c_int,
    ui_app_exit: unsafe extern "C" fn(),
    app_get_data_path: unsafe extern "C" fn() -> *mut c_char,
});

library!(SystemInfo, "libcapi-system-info.so.0", {
    system_info_get_platform_string: unsafe extern "C" fn(*const c_char, *mut *mut c_char) -> c_int,
});

library!(Wl2, "libecore_wl2.so.1", {
    ecore_wl2_init: unsafe extern "C" fn() -> c_int,
    ecore_wl2_display_connect: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    ecore_wl2_display_get: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    ecore_wl2_sync: unsafe extern "C" fn(),
    ecore_wl2_display_screen_size_get: unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int),
    ecore_wl2_window_new: unsafe extern "C" fn(*mut c_void, *mut c_void, c_int, c_int, c_int, c_int) -> *mut c_void,
    ecore_wl2_window_show: unsafe extern "C" fn(*mut c_void),
    ecore_wl2_window_alpha_set: unsafe extern "C" fn(*mut c_void, u8),
    ecore_wl2_window_surface_get: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    ecore_wl2_window_id_get: unsafe extern "C" fn(*mut c_void) -> c_int,
});

pub type ImfCallback = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
pub type PanelCallback = unsafe extern "C" fn(*mut c_void, *mut c_void, c_int);

library!(Imf, "libecore_imf.so.1", {
    ecore_imf_init: unsafe extern "C" fn() -> c_int,
    ecore_imf_context_default_id_get: unsafe extern "C" fn() -> *const c_char,
    ecore_imf_context_add: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    ecore_imf_context_client_window_set: unsafe extern "C" fn(*mut c_void, *mut c_void),
    ecore_imf_context_event_callback_add: unsafe extern "C" fn(*mut c_void, c_int, ImfCallback, *const c_void),
    ecore_imf_context_input_panel_event_callback_add: unsafe extern "C" fn(*mut c_void, c_int, PanelCallback, *const c_void),
    ecore_imf_context_input_panel_layout_set: unsafe extern "C" fn(*mut c_void, c_int),
    ecore_imf_context_focus_in: unsafe extern "C" fn(*mut c_void),
    ecore_imf_context_focus_out: unsafe extern "C" fn(*mut c_void),
    ecore_imf_context_input_panel_show: unsafe extern "C" fn(*mut c_void),
    ecore_imf_context_input_panel_hide: unsafe extern "C" fn(*mut c_void),
    ecore_imf_context_filter_event: unsafe extern "C" fn(*mut c_void, c_int, *mut c_void) -> u8,
    ecore_imf_context_preedit_string_get: unsafe extern "C" fn(*mut c_void, *mut *mut c_char, *mut c_int),
});

library!(Ecore, "libecore.so.1", {
    ecore_timer_add: unsafe extern "C" fn(f64, Task, *const c_void) -> *mut c_void,
    ecore_timer_del: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    ecore_main_loop_thread_safe_call_async: unsafe extern "C" fn(MainCall, *const c_void),
    ecore_event_handler_add: unsafe extern "C" fn(c_int, Handler, *const c_void) -> *mut c_void,
    ecore_main_loop_thread_safe_call_wait: unsafe extern "C" fn(f64),
});

pub type VideoHas = unsafe extern "C" fn(*mut c_void, u8);

/// `ecore_wl2_window_video_has` (Tizen-only, public since 6.0); None when the
/// library does not have it.
pub fn window_video_has() -> Option<VideoHas> {
    let library = unsafe { Library::new("libecore_wl2.so.1") }.ok()?;
    let symbol = unsafe {
        *library
            .get::<VideoHas>(b"ecore_wl2_window_video_has")
            .ok()?
    };
    std::mem::forget(library);
    Some(symbol)
}

pub fn key_event(name: &[u8]) -> Result<c_int, String> {
    let library = unsafe { Library::new("libecore_input.so.1") }.map_err(|e| e.to_string())?;
    let kind = unsafe {
        **library
            .get::<*const c_uint>(name)
            .map_err(|e| e.to_string())?
    };
    std::mem::forget(library);
    Ok(kind as c_int)
}

pub unsafe fn owned(text: *mut c_char) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let value = unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned();
    unsafe { libc::free(text.cast()) };
    Some(value)
}

/// The app's Wayland window, set once at start.
pub static WINDOW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(feature = "tv-tests")]
/// Test command: the window's video sub-surface, which the TV's player puts
/// on the app's window for videos it decodes. "get" reports it; "destroy"
/// removes it (only while no video plays).
pub fn video_surface(op: &str) -> String {
    let window = WINDOW.load(std::sync::atomic::Ordering::Relaxed) as *mut c_void;
    if window.is_null() {
        return "no window".into();
    }
    let Ok(library) = (unsafe { Library::new("libecore_wl2.so.1") }) else {
        return "no libecore_wl2".into();
    };
    type Get = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type Destroy = unsafe extern "C" fn(*mut c_void);
    let get = unsafe { library.get::<Get>(b"ecore_wl2_window_video_surface_get") }.ok();
    let destroy = unsafe { library.get::<Destroy>(b"ecore_wl2_window_video_surface_destroy") }.ok();
    let before = get.as_ref().map(|get| unsafe { get(window) });
    if op == "destroy"
        && let Some(destroy) = destroy.as_ref()
    {
        unsafe { destroy(window) };
    }
    let after = get.as_ref().map(|get| unsafe { get(window) });
    let result = format!("video surface {op}: before {before:?}, after {after:?}");
    std::mem::forget(library);
    result
}
