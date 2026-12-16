use std::ffi::{c_int, c_uchar, c_ulong, c_void};
use std::sync::OnceLock;

use image::RgbaImage;
use libloading::Library;

const PIXEL_RGBA: c_int = 7;

type Handle = *mut c_void;

struct TurboJpeg {
    init: unsafe extern "C" fn() -> Handle,
    header: unsafe extern "C" fn(
        Handle,
        *const c_uchar,
        c_ulong,
        *mut c_int,
        *mut c_int,
        *mut c_int,
        *mut c_int,
    ) -> c_int,
    decompress: unsafe extern "C" fn(
        Handle,
        *const c_uchar,
        c_ulong,
        *mut c_uchar,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
    ) -> c_int,
    destroy: unsafe extern "C" fn(Handle) -> c_int,
    _library: Library,
}

fn library() -> Option<&'static TurboJpeg> {
    static LIBRARY: OnceLock<Option<TurboJpeg>> = OnceLock::new();
    LIBRARY
        .get_or_init(|| {
            let loaded = unsafe { load() };
            if let Err(error) = &loaded {
                eprintln!("[fluxa-artwork] libturbojpeg unavailable: {error}");
            }
            loaded.ok()
        })
        .as_ref()
}

unsafe fn load() -> Result<TurboJpeg, libloading::Error> {
    unsafe {
        let library =
            Library::new("libturbojpeg.so.0").or_else(|_| Library::new("libturbojpeg.so"))?;
        Ok(TurboJpeg {
            init: *library.get(b"tjInitDecompress\0")?,
            header: *library.get(b"tjDecompressHeader3\0")?,
            decompress: *library.get(b"tjDecompress2\0")?,
            destroy: *library.get(b"tjDestroy\0")?,
            _library: library,
        })
    }
}

fn scaled(side: u32, eighths: u32) -> u32 {
    (side * eighths).div_ceil(8)
}

pub(super) fn decode(bytes: &[u8], target: Option<[u32; 2]>) -> Option<RgbaImage> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let jpeg = library()?;
    let handle = unsafe { (jpeg.init)() };
    if handle.is_null() {
        return None;
    }
    let image = decode_with(jpeg, handle, bytes, target);
    unsafe { (jpeg.destroy)(handle) };
    image
}

fn decode_with(
    jpeg: &TurboJpeg,
    handle: Handle,
    bytes: &[u8],
    target: Option<[u32; 2]>,
) -> Option<RgbaImage> {
    let length = c_ulong::try_from(bytes.len()).ok()?;
    let (mut width, mut height, mut subsampling, mut colorspace) = (0, 0, 0, 0);
    let status = unsafe {
        (jpeg.header)(
            handle,
            bytes.as_ptr(),
            length,
            &mut width,
            &mut height,
            &mut subsampling,
            &mut colorspace,
        )
    };
    let side = 1..=crate::MAX_DECODE_SIDE as c_int;
    if status != 0 || !side.contains(&width) || !side.contains(&height) {
        return None;
    }
    let (width, height) = (width as u32, height as u32);
    let eighths = target.map_or(8, |[target_width, target_height]| {
        let scale = (target_width as f32 / width as f32)
            .min(target_height as f32 / height as f32)
            .min(1.0);
        let fit_width = (width as f32 * scale).round() as u32;
        let fit_height = (height as f32 * scale).round() as u32;
        (1..8)
            .find(|&e| scaled(width, e) >= fit_width && scaled(height, e) >= fit_height)
            .unwrap_or(8)
    });
    let (width, height) = (scaled(width, eighths), scaled(height, eighths));
    let mut pixels = vec![0; width as usize * height as usize * 4];
    let status = unsafe {
        (jpeg.decompress)(
            handle,
            bytes.as_ptr(),
            length,
            pixels.as_mut_ptr(),
            width as c_int,
            0,
            height as c_int,
            PIXEL_RGBA,
            0,
        )
    };
    (status == 0)
        .then(|| RgbaImage::from_raw(width, height, pixels))
        .flatten()
}
