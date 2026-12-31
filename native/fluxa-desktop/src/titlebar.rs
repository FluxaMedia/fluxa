use std::ffi::CStr;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use winit::event::ElementState;
use winit::window::Window;

const HEIGHT: f32 = 28.0;
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
const SLOP: f32 = 8.0;

/// The page fills the whole window, so it keeps clear of the window buttons the way it keeps clear
/// of a TV's overscan. Full screen hides them.
pub fn inset(window: &Window) -> f32 {
    if window.fullscreen().is_some() { 0.0 } else { HEIGHT }
}

/// The page also covers the title bar, so its clicks arrive here instead of moving the window.
#[derive(Default)]
pub struct Titlebar {
    pressed: bool,
    clicked: Option<(Instant, [f32; 2])>,
}

impl Titlebar {
    /// Moves the window, or runs the system's double-click action outside the player. Returns
    /// whether the click belonged to the title bar.
    pub fn click(
        &mut self,
        window: &Window,
        state: ElementState,
        at: [f32; 2],
        in_player: bool,
    ) -> bool {
        if state == ElementState::Released {
            return std::mem::take(&mut self.pressed);
        }
        self.pressed = at[1] < inset(window);
        if !self.pressed || in_player {
            self.clicked = None;
        } else if self.double_click(Instant::now(), at) {
            match DoubleClick::from_setting(double_click_setting().as_deref()) {
                DoubleClick::Zoom => window.set_maximized(!window.is_maximized()),
                DoubleClick::Minimize => window.set_minimized(true),
                DoubleClick::Nothing => {}
            }
            return true;
        }
        if self.pressed {
            let _ = window.drag_window();
        }
        self.pressed
    }

    fn double_click(&mut self, now: Instant, at: [f32; 2]) -> bool {
        let double = self.clicked.is_some_and(|(before, from)| {
            now.duration_since(before) < DOUBLE_CLICK
                && (at[0] - from[0]).hypot(at[1] - from[1]) < SLOP
        });
        self.clicked = (!double).then_some((now, at));
        double
    }
}

#[derive(Debug, PartialEq)]
enum DoubleClick {
    Zoom,
    Minimize,
    Nothing,
}

impl DoubleClick {
    fn from_setting(setting: Option<&str>) -> Self {
        match setting {
            Some("Minimize") => Self::Minimize,
            Some("None") => Self::Nothing,
            _ => Self::Zoom,
        }
    }
}

/// "Double-click a window's title bar to" in the system settings.
fn double_click_setting() -> Option<String> {
    unsafe {
        let defaults: Retained<AnyObject> = msg_send![class!(NSUserDefaults), standardUserDefaults];
        let key: Retained<AnyObject> =
            msg_send![class!(NSString), stringWithUTF8String: c"AppleActionOnDoubleClick".as_ptr()];
        let value: Option<Retained<AnyObject>> = msg_send![&*defaults, stringForKey: &*key];
        let value = value?;
        let text: *const std::ffi::c_char = msg_send![&*value, UTF8String];
        (!text.is_null()).then(|| CStr::from_ptr(text).to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_click_nearby_is_a_double_click() {
        let mut bar = Titlebar::default();
        let start = Instant::now();
        let soon = start + Duration::from_millis(200);
        assert!(!bar.double_click(start, [300.0, 10.0]));
        assert!(bar.double_click(soon, [302.0, 11.0]));
        assert!(!bar.double_click(soon, [302.0, 11.0]), "a third click starts over");
        assert!(!bar.double_click(soon, [400.0, 11.0]), "too far away");
        assert!(!bar.double_click(soon + DOUBLE_CLICK, [400.0, 11.0]), "too late");
    }

    #[test]
    fn the_system_setting_picks_the_action() {
        assert_eq!(DoubleClick::from_setting(None), DoubleClick::Zoom);
        assert_eq!(DoubleClick::from_setting(Some("Maximize")), DoubleClick::Zoom);
        assert_eq!(DoubleClick::from_setting(Some("Minimize")), DoubleClick::Minimize);
        assert_eq!(DoubleClick::from_setting(Some("None")), DoubleClick::Nothing);
    }
}
