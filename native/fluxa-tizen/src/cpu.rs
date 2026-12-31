use std::ffi::c_int;
use std::time::Duration;

pub fn start() {
    let _ = std::thread::Builder::new()
        .name("fluxa-cpu".into())
        .spawn(watch);
}

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn fluxa_calm_the_rest() -> c_int;
}

fn watch() {
    loop {
        std::thread::sleep(Duration::from_secs(2));
        unsafe { fluxa_calm_the_rest() };
    }
}
