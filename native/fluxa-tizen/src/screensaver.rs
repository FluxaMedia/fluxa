//! The TV starts its screensaver two minutes after the last key, under a playing video too.
//! It draws a full-screen layer at every refresh: a quarter of the graphics chip and half a
//! core that the video then lacks.

use fluxa_host::FluxaHost;
use std::cell::Cell;
use std::ffi::c_int;
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(20);

thread_local! {
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
    static TOLD: Cell<Option<c_int>> = const { Cell::new(None) };
    static WAS: Cell<(bool, bool)> = const { Cell::new((false, false)) };
}

/// From the main loop, which the TV's library needs.
pub fn hold_off(host: &FluxaHost) {
    let open = host.is_playing();
    let moves = host.moving_picture();
    let (was_open, moved) = WAS.replace((open, moves));
    // Already while the video loads: the TV rebuilds its picture when a screensaver goes,
    // and that held the first pictures up for a quarter of a second.
    let begins = open && !was_open || moves && !moved;
    if !begins && (!moves || LAST.get().is_some_and(|last| last.elapsed() < EVERY)) {
        return;
    }
    LAST.set(Some(Instant::now()));
    // One that runs already does not mind the other call.
    if begins {
        end();
    }
    let result = call(b"screensaver_reset_timeout\0");
    if TOLD.replace(Some(result)) != Some(result) {
        eprintln!("screensaver: held off while a picture moves -> {result}");
    }
}

pub fn end() {
    let result = call(b"deactivateScreenSaver\0");
    eprintln!("screensaver: ended if one was on -> {result}");
}

fn call(name: &[u8]) -> c_int {
    type Call = unsafe extern "C" fn() -> c_int;
    thread_local! {
        static LIBRARY: Option<libloading::Library> =
            unsafe { libloading::Library::new("libcapi-screensaver.so").ok() };
    }
    LIBRARY.with(|library| {
        library
            .as_ref()
            .and_then(|library| unsafe { library.get::<Call>(name).ok().map(|call| call()) })
            .unwrap_or(-1)
    })
}
