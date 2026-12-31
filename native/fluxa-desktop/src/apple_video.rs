use std::ffi::c_void;

use objc2::encode::{Encode, Encoding};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send, msg_send_id};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    origin: Point,
    size: Size,
}

unsafe impl Encode for Point {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

unsafe impl Encode for Size {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

unsafe impl Encode for Rect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
}

const WIDTH_SIZABLE: usize = 2;
const HEIGHT_SIZABLE: usize = 16;
const WINDOW_BELOW: isize = -1;

pub struct VideoLayer {
    view: Retained<AnyObject>,
    layer: Retained<AnyObject>,
}

impl VideoLayer {
    pub fn attach(window: &Window) -> Option<Self> {
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        let content = handle.ns_view.as_ptr().cast::<AnyObject>();
        unsafe {
            let ns_window: *mut AnyObject = msg_send![content, window];
            let superview: *mut AnyObject = msg_send![content, superview];
            if ns_window.is_null() || superview.is_null() {
                return None;
            }
            // Shows wherever neither the page nor the video paints, such as beside a wide video.
            let black: *mut AnyObject = msg_send![class!(NSColor), blackColor];
            let _: () = msg_send![ns_window, setOpaque: false];
            let _: () = msg_send![ns_window, setBackgroundColor: black];

            let frame: Rect = msg_send![content, frame];
            let alloc: Allocated<AnyObject> = msg_send_id![class!(NSView), alloc];
            let view: Retained<AnyObject> = msg_send_id![alloc, initWithFrame: frame];
            let layer: Retained<AnyObject> = msg_send_id![class!(AVSampleBufferDisplayLayer), new];
            let _: () = msg_send![&*layer, setContentsScale: window.scale_factor()];
            let _: () = msg_send![&*view, setLayer: &*layer];
            let _: () = msg_send![&*view, setWantsLayer: true];
            let _: () = msg_send![&*view, setAutoresizingMask: WIDTH_SIZABLE | HEIGHT_SIZABLE];
            let _: () = msg_send![
                superview,
                addSubview: &*view,
                positioned: WINDOW_BELOW,
                relativeTo: content
            ];
            Some(Self { view, layer })
        }
    }

    pub fn pointer(&self) -> usize {
        Retained::as_ptr(&self.layer) as *const c_void as usize
    }

    pub fn view(&self) -> usize {
        Retained::as_ptr(&self.view) as usize
    }

    pub fn set_scale(&self, scale: f64) {
        unsafe {
            let _: () = msg_send![&*self.layer, setContentsScale: scale];
        }
    }
}

/// Moves the video behind `rect`, given in pixels from the top left of the page, or behind all of
/// the page.
pub fn place(view: usize, rect: Option<[f32; 4]>) {
    let block = block2::RcBlock::new(move || unsafe {
        let view = view as *mut AnyObject;
        let window: *mut AnyObject = msg_send![view, window];
        let superview: *mut AnyObject = msg_send![view, superview];
        if window.is_null() || superview.is_null() {
            return;
        }
        let content: *mut AnyObject = msg_send![window, contentView];
        let frame: Rect = match rect {
            Some(rect) => {
                let scale: f64 = msg_send![window, backingScaleFactor];
                let [x, y, width, height] = rect.map(|value| f64::from(value) / scale);
                let rect = Rect {
                    origin: Point { x, y },
                    size: Size { width, height },
                };
                msg_send![content, convertRect: rect, toView: superview]
            }
            None => msg_send![content, frame],
        };
        let _: () = msg_send![view, setFrame: frame];
    });
    unsafe {
        let queue: Retained<AnyObject> = msg_send![class!(NSOperationQueue), mainQueue];
        let _: () = msg_send![&*queue, addOperationWithBlock: &*block];
    }
}
