use std::ffi::{CStr, c_char, c_int, c_long, c_void};

use libloading::Library;
use serde_json::{Value, json};

const MIXER: c_int = 2;

pub(crate) fn output() -> Value {
    let earc = unsafe { switched_on(c"earc out enable") };
    let arc = unsafe { switched_on(c"arc out enable") };
    let route = unsafe { speaker_selection() };
    eprintln!("fluxa: audio output earc={earc:?} arc={arc:?} route={route:?}");
    if route.is_some_and(is_optical) {
        json!({"passthrough": ["eac3", "ac3"], "maxChannels": 2, "ac3Encode": true})
    } else if arc == Some(true) && earc != Some(true) {
        json!({"passthrough": ["eac3", "ac3"], "maxChannels": 2, "eac3Encode": true})
    } else {
        json!({"passthrough": ["eac3", "ac3"], "maxChannels": 8})
    }
}

/// The numbers for which the TV's own sound library (`audio_set_simultaneous_optical` in
/// libtizen-audio, Tizen 9) says "Route is optical". That cable carries two channels of
/// PCM or Dolby Digital; the TV itself turns Dolby Digital Plus into that.
fn is_optical(route: c_int) -> bool {
    matches!(route, 1 | 9 | 11)
}

/// The sound output chosen in the TV's menu. None where the TV has no such call.
unsafe fn speaker_selection() -> Option<c_int> {
    type Get = unsafe extern "C" fn(*mut c_int) -> c_int;
    unsafe {
        let sound = Library::new("libcapi-media-sound-manager-tv.so.0").ok()?;
        let get = sound.get::<Get>(b"sound_manager_get_speaker_selection\0").ok()?;
        let mut route = -1;
        let chosen = (get(&mut route) == 0 && route >= 0).then_some(route);
        // Its worker threads may outlive this call.
        std::mem::forget(sound);
        chosen
    }
}

unsafe fn switched_on(name: &CStr) -> Option<bool> {
    type Open = unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int) -> c_int;
    type Alloc = unsafe extern "C" fn(*mut *mut c_void) -> c_int;
    type SetInterface = unsafe extern "C" fn(*mut c_void, c_int);
    type SetName = unsafe extern "C" fn(*mut c_void, *const c_char);
    type SetId = unsafe extern "C" fn(*mut c_void, *const c_void);
    type Read = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
    type Get = unsafe extern "C" fn(*const c_void, u32) -> c_long;
    type Free = unsafe extern "C" fn(*mut c_void);
    type Close = unsafe extern "C" fn(*mut c_void) -> c_int;

    unsafe {
        let alsa = Library::new("libasound.so.2").ok()?;
        let open = alsa.get::<Open>(b"snd_ctl_open\0").ok()?;
        let id_new = alsa.get::<Alloc>(b"snd_ctl_elem_id_malloc\0").ok()?;
        let id_free = alsa.get::<Free>(b"snd_ctl_elem_id_free\0").ok()?;
        let interface = alsa
            .get::<SetInterface>(b"snd_ctl_elem_id_set_interface\0")
            .ok()?;
        let set_name = alsa.get::<SetName>(b"snd_ctl_elem_id_set_name\0").ok()?;
        let value_new = alsa.get::<Alloc>(b"snd_ctl_elem_value_malloc\0").ok()?;
        let value_free = alsa.get::<Free>(b"snd_ctl_elem_value_free\0").ok()?;
        let set_id = alsa.get::<SetId>(b"snd_ctl_elem_value_set_id\0").ok()?;
        let read = alsa.get::<Read>(b"snd_ctl_elem_read\0").ok()?;
        let boolean = alsa.get::<Get>(b"snd_ctl_elem_value_get_boolean\0").ok()?;
        let close = alsa.get::<Close>(b"snd_ctl_close\0").ok()?;

        let mut card = std::ptr::null_mut();
        if open(&mut card, c"hw:0".as_ptr(), 0) < 0 {
            return None;
        }
        let mut id = std::ptr::null_mut();
        let mut value = std::ptr::null_mut();
        let mut on = None;
        if id_new(&mut id) == 0 && value_new(&mut value) == 0 {
            interface(id, MIXER);
            set_name(id, name.as_ptr());
            set_id(value, id);
            if read(card, value) == 0 {
                on = Some(boolean(value, 0) != 0);
            }
        }
        if !value.is_null() {
            value_free(value);
        }
        if !id.is_null() {
            id_free(id);
        }
        close(card);
        on
    }
}
