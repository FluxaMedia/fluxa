use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_int, c_void};
use std::ptr::{null, null_mut};
use std::sync::mpsc::TryRecvError;

use fluxa_host::{FluxaHost, Key, KeyInput};

use crate::ffi::{self, Imf};
use crate::phone::Page;

const KEY_DOWN: c_int = 6;
const KEY_UP: c_int = 7;
const PREEDIT_CHANGED: c_int = 2;
const COMMIT: c_int = 3;
const DELETE_SURROUNDING: c_int = 4;
const PANEL_STATE: c_int = 0;
const PANEL_HIDDEN: c_int = 1;

#[derive(Clone, Copy)]
struct Context {
    imf: Imf,
    handle: *mut c_void,
}

thread_local! {
    static CONTEXT: Cell<Option<Context>> = const { Cell::new(None) };
    static SHOWN: Cell<bool> = const { Cell::new(false) };
    static PHONE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

#[repr(C)]
struct DeleteSurrounding {
    ctx: *mut c_void,
    offset: c_int,
    count: c_int,
}

pub fn init(window: c_int) {
    let Ok(imf) = Imf::load() else {
        eprintln!("fluxa: no input method library");
        return;
    };
    unsafe {
        (imf.ecore_imf_init)();
        let handle = (imf.ecore_imf_context_add)((imf.ecore_imf_context_default_id_get)());
        if handle.is_null() {
            eprintln!("fluxa: no input method context");
            return;
        }
        (imf.ecore_imf_context_client_window_set)(handle, window as usize as *mut c_void);
        (imf.ecore_imf_context_event_callback_add)(handle, PREEDIT_CHANGED, on_preedit, null());
        (imf.ecore_imf_context_event_callback_add)(handle, COMMIT, on_commit, null());
        (imf.ecore_imf_context_event_callback_add)(handle, DELETE_SURROUNDING, on_delete, null());
        (imf.ecore_imf_context_input_panel_event_callback_add)(
            handle,
            PANEL_STATE,
            on_panel,
            null(),
        );
        CONTEXT.set(Some(Context { imf, handle }));
    }
}

pub fn active() -> bool {
    SHOWN.get()
}

fn layout(field: &str) -> c_int {
    let kind = field
        .split_once("\"kind\":\"")
        .and_then(|(_, rest)| rest.split('"').next())
        .unwrap_or("text");
    match kind {
        "password" => 11,
        "pin" | "number" => 7,
        "url" => 3,
        _ => 0,
    }
}

pub fn sync(host: &FluxaHost) {
    let Some(Context { imf, handle }) = CONTEXT.get() else {
        return;
    };
    let field = host.ime_field_json();
    match (field, SHOWN.get()) {
        (Some(field), false) => unsafe {
            (imf.ecore_imf_context_input_panel_layout_set)(handle, layout(&field));
            (imf.ecore_imf_context_focus_in)(handle);
            (imf.ecore_imf_context_input_panel_show)(handle);
            SHOWN.set(true);
            by_phone(host, true);
        },
        (None, true) => unsafe {
            SHOWN.set(false);
            (imf.ecore_imf_context_input_panel_hide)(handle);
            (imf.ecore_imf_context_focus_out)(handle);
        },
        _ => {}
    }
    if !SHOWN.get() {
        by_phone(host, false);
        return;
    }
    // Looked at on every tick, which comes at least every IDLE_TICK.
    match PHONE.with_borrow(|page| page.as_ref().map(Page::text)) {
        Some(Ok(text)) => {
            host.replace_field_text(&text);
            by_phone(host, false);
        }
        Some(Err(TryRecvError::Disconnected)) => by_phone(host, false),
        _ => {}
    }
}

fn by_phone(host: &FluxaHost, open: bool) {
    if open == PHONE.with_borrow(Option::is_some) {
        return;
    }
    let page = open.then(Page::open).flatten();
    host.show_phone_entry(page.as_ref().map(|page| page.url.as_str()));
    PHONE.set(page);
}

pub unsafe fn filter(event: *const c_void, down: bool) -> bool {
    let Some(Context { imf, handle }) = CONTEXT.get() else {
        return false;
    };
    let read = |offset: usize| unsafe { event.byte_add(offset).cast::<u32>().read_unaligned() };
    let mut key = [0u32; 16];
    key[0] = read(0x00);
    key[3] = read(0x04);
    key[4] = read(0x08);
    key[5] = read(0x0c);
    key[6] = read(0x1c);
    key[10] = read(0x28);
    let kind = if down { KEY_DOWN } else { KEY_UP };
    unsafe { (imf.ecore_imf_context_filter_event)(handle, kind, key.as_mut_ptr().cast()) != 0 }
}

pub unsafe fn typed(event: *const c_void) -> Option<String> {
    let string = unsafe {
        event
            .byte_add(0x08)
            .cast::<*const std::ffi::c_char>()
            .read_unaligned()
    };
    if string.is_null() {
        return None;
    }
    let text = unsafe { CStr::from_ptr(string) }.to_str().ok()?;
    (!text.is_empty() && text.chars().all(|c| !c.is_control())).then(|| text.to_owned())
}

fn edit(code: u8, text: &str, a: i32, b: i32) {
    crate::app::with(|tv| {
        tv.host.ime_edit(code, text, a, b);
        crate::app::wake(tv);
    });
}

unsafe extern "C" fn on_preedit(_: *mut c_void, _: *mut c_void, _: *mut c_void) {
    let Some(Context { imf, handle }) = CONTEXT.get() else {
        return;
    };
    let mut text = null_mut();
    let mut cursor = 0;
    unsafe { (imf.ecore_imf_context_preedit_string_get)(handle, &mut text, &mut cursor) };
    let text = unsafe { ffi::owned(text) }.unwrap_or_default();
    edit(1, &text, 1, 0);
}

unsafe extern "C" fn on_commit(_: *mut c_void, _: *mut c_void, info: *mut c_void) {
    if info.is_null() {
        return;
    }
    let text = unsafe { CStr::from_ptr(info.cast()) }.to_string_lossy();
    edit(0, &text, 1, 0);
}

unsafe extern "C" fn on_delete(_: *mut c_void, _: *mut c_void, info: *mut c_void) {
    if info.is_null() {
        return;
    }
    let range = unsafe { &*info.cast::<DeleteSurrounding>() };
    let before = (-range.offset).max(0);
    let after = (range.offset + range.count).max(0);
    edit(5, "", before, after);
}

unsafe extern "C" fn on_panel(_: *mut c_void, _: *mut c_void, state: c_int) {
    if state != PANEL_HIDDEN || !SHOWN.replace(false) {
        return;
    }
    crate::app::with(|tv| {
        tv.host.key_down(KeyInput::Key(Key::Back));
        crate::app::wake(tv);
    });
}
