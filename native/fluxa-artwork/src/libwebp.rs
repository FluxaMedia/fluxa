use std::ffi::c_int;
use std::sync::OnceLock;

use image::RgbaImage;
use libloading::Library;

const ABI_VERSION: c_int = 0x0209;
const PREMULTIPLIED_RGBA: c_int = 7;

#[repr(C)]
struct Features {
    width: c_int,
    height: c_int,
    has_alpha: c_int,
    has_animation: c_int,
    format: c_int,
    pad: [u32; 5],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rgba {
    pixels: *mut u8,
    stride: c_int,
    size: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Yuva {
    planes: [*mut u8; 4],
    strides: [c_int; 4],
    sizes: [usize; 4],
}

#[repr(C)]
union Planes {
    rgba: Rgba,
    _yuva: Yuva,
}

#[repr(C)]
struct Buffer {
    colorspace: c_int,
    width: c_int,
    height: c_int,
    is_external_memory: c_int,
    planes: Planes,
    pad: [u32; 4],
    private_memory: *mut u8,
}

#[repr(C)]
struct Options {
    bypass_filtering: c_int,
    no_fancy_upsampling: c_int,
    use_cropping: c_int,
    crop: [c_int; 4],
    use_scaling: c_int,
    scaled_width: c_int,
    scaled_height: c_int,
    use_threads: c_int,
    dithering_strength: c_int,
    flip: c_int,
    alpha_dithering_strength: c_int,
    pad: [u32; 5],
}

#[repr(C)]
struct Config {
    input: Features,
    output: Buffer,
    options: Options,
}

struct WebP {
    init: unsafe extern "C" fn(*mut Config, c_int) -> c_int,
    decode: unsafe extern "C" fn(*const u8, usize, *mut Config) -> c_int,
    features: unsafe extern "C" fn(*const u8, usize, *mut Features, c_int) -> c_int,
    _library: Library,
}

fn library() -> Option<&'static WebP> {
    static LIBRARY: OnceLock<Option<WebP>> = OnceLock::new();
    LIBRARY
        .get_or_init(|| {
            let loaded = unsafe { load() };
            if let Err(error) = &loaded {
                eprintln!("[fluxa-artwork] libwebp unavailable: {error}");
            }
            loaded.ok()
        })
        .as_ref()
}

unsafe fn load() -> Result<WebP, libloading::Error> {
    unsafe {
        let library = Library::new("libwebp.so.8.0.1")
            .or_else(|_| Library::new("libwebp.so.7"))
            .or_else(|_| Library::new("libwebp.so.6"))
            .or_else(|_| Library::new("libwebp.so"))?;
        Ok(WebP {
            init: *library.get(b"WebPInitDecoderConfigInternal\0")?,
            decode: *library.get(b"WebPDecode\0")?,
            features: *library.get(b"WebPGetFeaturesInternal\0")?,
            _library: library,
        })
    }
}

pub(super) fn decode(bytes: &[u8], target: [u32; 2]) -> Option<RgbaImage> {
    if !bytes.starts_with(b"RIFF") || bytes.get(8..12) != Some(b"WEBP") {
        return None;
    }
    let webp = library()?;
    let mut config: Config = unsafe { std::mem::zeroed() };
    if unsafe { (webp.init)(&mut config, ABI_VERSION) } == 0 {
        return None;
    }
    let status =
        unsafe { (webp.features)(bytes.as_ptr(), bytes.len(), &mut config.input, ABI_VERSION) };
    let (width, height) = (config.input.width, config.input.height);
    let side = 1..=crate::MAX_DECODE_SIDE as c_int;
    if status != 0
        || config.input.has_animation != 0
        || !side.contains(&width)
        || !side.contains(&height)
    {
        return None;
    }
    let scale = (target[0] as f32 / width as f32)
        .min(target[1] as f32 / height as f32)
        .min(1.0);
    let fit_width = (width as f32 * scale).round().max(1.0) as u32;
    let fit_height = (height as f32 * scale).round().max(1.0) as u32;
    let mut pixels = vec![0; fit_width as usize * fit_height as usize * 4];
    if scale < 1.0 {
        config.options.use_scaling = 1;
        config.options.scaled_width = fit_width as c_int;
        config.options.scaled_height = fit_height as c_int;
    }
    config.output.colorspace = PREMULTIPLIED_RGBA;
    config.output.is_external_memory = 1;
    config.output.planes.rgba = Rgba {
        pixels: pixels.as_mut_ptr(),
        stride: fit_width as c_int * 4,
        size: pixels.len(),
    };
    if unsafe { (webp.decode)(bytes.as_ptr(), bytes.len(), &mut config) } != 0 {
        return None;
    }
    RgbaImage::from_raw(fit_width, fit_height, pixels)
}
