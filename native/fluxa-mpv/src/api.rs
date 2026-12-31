use super::*;

pub(super) struct MpvApi {
    pub(super) mpv_create: MpvCreate,
    pub(super) mpv_initialize: MpvInitialize,
    pub(super) mpv_terminate_destroy: MpvTerminateDestroy,
    pub(super) mpv_set_option_string: MpvSetOptionString,
    pub(super) mpv_command: MpvCommand,
    pub(super) mpv_command_string: MpvCommandString,
    pub(super) mpv_command_async: MpvCommandAsync,
    pub(super) mpv_get_property: MpvGetProperty,
    pub(super) mpv_free: MpvFree,
    pub(super) mpv_free_node_contents: MpvFreeNodeContents,
    pub(super) mpv_error_string: MpvErrorString,
    pub(super) mpv_render_context_create: MpvRenderContextCreate,
    pub(super) mpv_render_context_render: MpvRenderContextRender,
    pub(super) mpv_render_context_update: MpvRenderContextUpdate,
    pub(super) mpv_render_context_set_update_callback: Option<MpvRenderContextSetUpdateCallback>,
    pub(super) mpv_render_context_report_swap: MpvRenderContextReportSwap,
    pub(super) mpv_get_time_ns: MpvGetTimeUs,
    pub(super) mpv_get_property_async: MpvGetPropertyAsync,
    pub(super) mpv_render_context_set_parameter: MpvRenderContextSetParameter,
    pub(super) mpv_render_context_get_info: MpvRenderContextGetInfo,
    pub(super) mpv_render_context_free: MpvRenderContextFree,
    pub(super) mpv_wait_event: MpvWaitEvent,
    pub(super) mpv_request_log_messages: MpvRequestLogMessages,
    pub(super) mpv_observe_property: MpvObserveProperty,
}

unsafe impl Send for MpvApi {}
unsafe impl Sync for MpvApi {}

macro_rules! bind {
    ($($name:ident: $kind:ty,)*) => {
        impl MpvApi {
            #[cfg(not(all(target_vendor = "apple", not(target_os = "macos"))))]
            pub(super) fn load() -> Result<Self, String> {
                let library = library()?;
                let refresh = unsafe {
                    library.get::<MpvRenderContextSetUpdateCallback>(
                        b"mpv_render_context_set_update_callback\0",
                    )
                };
                Ok(Self {
                    $($name: unsafe {
                        *library
                            .get::<$kind>(concat!(stringify!($name), "\0").as_bytes())
                            .map_err(load_error)?
                    },)*
                    mpv_render_context_set_update_callback: refresh.ok().map(|symbol| *symbol),
                })
            }

            #[cfg(all(target_vendor = "apple", not(target_os = "macos")))]
            pub(super) fn load() -> Result<Self, String> {
                unsafe extern "C" {
                    $(fn $name();)*
                    fn mpv_render_context_set_update_callback();
                }
                Ok(Self {
                    $($name: unsafe { std::mem::transmute::<*const (), $kind>($name as *const ()) },)*
                    mpv_render_context_set_update_callback: Some(unsafe {
                        std::mem::transmute::<*const (), MpvRenderContextSetUpdateCallback>(
                            mpv_render_context_set_update_callback as *const (),
                        )
                    }),
                })
            }
        }
    };
}

bind! {
    mpv_create: MpvCreate,
    mpv_initialize: MpvInitialize,
    mpv_terminate_destroy: MpvTerminateDestroy,
    mpv_set_option_string: MpvSetOptionString,
    mpv_command: MpvCommand,
    mpv_command_string: MpvCommandString,
    mpv_command_async: MpvCommandAsync,
    mpv_get_time_ns: MpvGetTimeUs,
    mpv_get_property_async: MpvGetPropertyAsync,
    mpv_get_property: MpvGetProperty,
    mpv_free: MpvFree,
    mpv_free_node_contents: MpvFreeNodeContents,
    mpv_error_string: MpvErrorString,
    mpv_render_context_create: MpvRenderContextCreate,
    mpv_render_context_render: MpvRenderContextRender,
    mpv_render_context_update: MpvRenderContextUpdate,
    mpv_render_context_report_swap: MpvRenderContextReportSwap,
    mpv_render_context_set_parameter: MpvRenderContextSetParameter,
    mpv_render_context_get_info: MpvRenderContextGetInfo,
    mpv_render_context_free: MpvRenderContextFree,
    mpv_wait_event: MpvWaitEvent,
    mpv_request_log_messages: MpvRequestLogMessages,
    mpv_observe_property: MpvObserveProperty,
}

#[cfg(not(all(target_vendor = "apple", not(target_os = "macos"))))]
fn library() -> Result<&'static Library, String> {
    static LIBRARY: std::sync::OnceLock<Library> = std::sync::OnceLock::new();
    if let Some(library) = LIBRARY.get() {
        return Ok(library);
    }
    let path = find_libmpv_path();
    eprintln!("[fluxa-native] player: loading libmpv from {path}");
    let loaded = load_library(&path)
        .map_err(|error| format!("failed to load libmpv from '{path}': {error}"))?;
    Ok(LIBRARY.get_or_init(|| loaded))
}

impl MpvApi {
    pub(super) fn error_string(&self, code: c_int) -> String {
        let ptr = unsafe { (self.mpv_error_string)(code) };
        if ptr.is_null() {
            return format!("mpv error {code}");
        }
        unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() }
    }
}

#[cfg(target_os = "android")]
pub fn set_java_vm(vm: *mut c_void) -> Result<(), String> {
    type SetJavaVm = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
    let symbol = unsafe { library()?.get::<SetJavaVm>(b"av_jni_set_java_vm\0") }.map_err(load_error)?;
    unsafe { symbol(vm, ptr::null_mut()) };
    Ok(())
}
