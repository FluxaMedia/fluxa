//! Zero-copy visibility probe (Tizen only, once per run): can the GPU read
//! exactly what the CPU wrote into a CPU-cached Tizen buffer (tbm), and does
//! it see later writes? Decides whether Hi10P pictures could be decoded
//! straight into buffers the GPU reads, without copying each one.
//!
//! Three checks on one 256x64 ARGB8888 surface imported as an EGLImage:
//! 1. write, unmap, then read back through the GPU;
//! 2. map again, write a new pattern, unmap, read back (same EGLImage);
//! 3. write a third pattern while still mapped, read back without unmapping.

use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};

use glow::HasContext;
use khronos_egl as egl;

static DONE: AtomicBool = AtomicBool::new(false);

const W: i32 = 256;
const H: i32 = 64;

#[repr(C)]
#[derive(Clone, Copy)]
struct Plane {
    ptr: *mut u8,
    size: u32,
    offset: u32,
    stride: u32,
    reserved: [c_int; 3],
}

#[repr(C)]
struct Info {
    width: u32,
    height: u32,
    format: u32,
    bpp: u32,
    size: u32,
    num_planes: u32,
    planes: [Plane; 4],
    // Room in case the TV's libtbm fills a bigger struct than the public header.
    spare: [u8; 1024],
}

type Init = unsafe extern "C" fn(c_int) -> *mut c_void;
type Create = unsafe extern "C" fn(c_int, c_int, u32) -> *mut c_void;
type Map = unsafe extern "C" fn(*mut c_void, c_int, *mut Info) -> c_int;
type Unmap = unsafe extern "C" fn(*mut c_void) -> c_int;
type Destroy = unsafe extern "C" fn(*mut c_void) -> c_int;
type CreateImage = unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void, *const i32) -> *mut c_void;
type DestroyImage = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
type TargetTexture = unsafe extern "C" fn(u32, *mut c_void);

const AR24: u32 = u32::from_le_bytes(*b"AR24");
const EGL_NATIVE_SURFACE_TIZEN: u32 = 0x32A1;
const EGL_IMAGE_PRESERVED_KHR: i32 = 0x30D2;

fn pattern(seed: u32, x: i32, y: i32) -> u32 {
    (seed.wrapping_mul(2_654_435_761)) ^ ((x as u32) << 8) ^ ((y as u32) << 20) ^ 0xff00_0000
}

fn write(info: &Info, seed: u32) {
    let plane = info.planes[0];
    for y in 0..H {
        let row = unsafe { plane.ptr.add(y as usize * plane.stride as usize) }.cast::<u32>();
        for x in 0..W {
            unsafe { row.add(x as usize).write_volatile(pattern(seed, x, y)) };
        }
    }
}

/// Reads the texture back through a framebuffer; returns how many pixels
/// differ from the pattern (bytes compared as the GPU returns RGBA).
fn mismatches(gl: &glow::Context, framebuffer: glow::NativeFramebuffer, seed: u32) -> usize {
    let mut pixels = vec![0u8; (W * H * 4) as usize];
    unsafe {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
        gl.read_pixels(0, 0, W, H, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut pixels)));
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
    }
    let mut bad = 0;
    for y in 0..H {
        for x in 0..W {
            // ARGB8888 in memory is B, G, R, A; GL returns R, G, B, A.
            let want = pattern(seed, x, y).to_le_bytes();
            let at = ((y * W + x) * 4) as usize;
            let got = [pixels[at + 2], pixels[at + 1], pixels[at], pixels[at + 3]];
            if got != want {
                bad += 1;
            }
        }
    }
    bad
}

pub(super) fn run(instance: &egl::DynamicInstance<egl::EGL1_4>, display: egl::Display, gl: &glow::Context) {
    if DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    let say = |text: String| eprintln!("zero-copy probe: {text}");
    let Ok(tbm) = (unsafe { libloading::Library::new("libtbm.so.1") }) else {
        say("libtbm.so.1 not loadable".into());
        return;
    };
    let functions = unsafe {
        (|| {
            Some((
                *tbm.get::<Init>(b"tbm_bufmgr_init\0").ok()?,
                *tbm.get::<Create>(b"tbm_surface_create\0").ok()?,
                *tbm.get::<Map>(b"tbm_surface_map\0").ok()?,
                *tbm.get::<Unmap>(b"tbm_surface_unmap\0").ok()?,
                *tbm.get::<Destroy>(b"tbm_surface_destroy\0").ok()?,
            ))
        })()
    };
    let Some((init, create, map, unmap, destroy)) = functions else {
        say("libtbm lacks the surface functions".into());
        return;
    };
    let proc = |name: &str| instance.get_proc_address(name).map(|f| f as *const c_void);
    let (Some(create_image), Some(destroy_image), Some(target)) =
        (proc("eglCreateImageKHR"), proc("eglDestroyImageKHR"), proc("glEGLImageTargetTexture2DOES"))
    else {
        say("EGLImage functions missing".into());
        return;
    };
    let create_image: CreateImage = unsafe { std::mem::transmute(create_image) };
    let destroy_image: DestroyImage = unsafe { std::mem::transmute(destroy_image) };
    let target: TargetTexture = unsafe { std::mem::transmute(target) };

    unsafe { init(-1) };
    let surface = unsafe { create(W, H, AR24) };
    if surface.is_null() {
        say("tbm surface not created".into());
        return;
    }
    let mut info: Info = unsafe { std::mem::zeroed() };
    if unsafe { map(surface, 3, &mut info) } != 0 || info.planes[0].ptr.is_null() {
        say("map failed".into());
        unsafe { destroy(surface) };
        return;
    }
    let first = info.planes[0].ptr;
    write(&info, 1);
    unsafe { unmap(surface) };

    let attributes = [EGL_IMAGE_PRESERVED_KHR, 1, egl::NONE];
    let image = unsafe {
        create_image(
            display.as_ptr(),
            std::ptr::null_mut(),
            EGL_NATIVE_SURFACE_TIZEN,
            surface,
            attributes.as_ptr(),
        )
    };
    if image.is_null() {
        say(format!("eglCreateImageKHR failed: {:?}", instance.get_error()));
        unsafe { destroy(surface) };
        return;
    }
    let (texture, framebuffer) = unsafe {
        let texture = gl.create_texture().ok();
        let framebuffer = gl.create_framebuffer().ok();
        (texture, framebuffer)
    };
    let (Some(texture), Some(framebuffer)) = (texture, framebuffer) else {
        say("GL objects not created".into());
        return;
    };
    unsafe {
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        target(glow::TEXTURE_2D, image);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
        gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
        let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        if status != glow::FRAMEBUFFER_COMPLETE {
            say(format!("imported texture cannot be read back (framebuffer status {status:#x})"));
        }
    }
    let bad1 = mismatches(gl, framebuffer, 1);
    say(format!("1. write + unmap: {bad1} of {} pixels differ", W * H));

    let mut again: Info = unsafe { std::mem::zeroed() };
    let rc = unsafe { map(surface, 3, &mut again) };
    say(format!(
        "map again: rc {rc}, same address: {}",
        if again.planes[0].ptr == first { "yes" } else { "no" }
    ));
    write(&again, 2);
    unsafe { unmap(surface) };
    unsafe { gl.finish() };
    let bad2 = mismatches(gl, framebuffer, 2);
    say(format!("2. rewrite + unmap, same EGLImage: {bad2} of {} pixels differ", W * H));

    let mut third: Info = unsafe { std::mem::zeroed() };
    unsafe { map(surface, 3, &mut third) };
    write(&third, 3);
    unsafe { gl.finish() };
    let bad3 = mismatches(gl, framebuffer, 3);
    unsafe { unmap(surface) };
    say(format!("3. rewrite while mapped (no unmap): {bad3} of {} pixels differ", W * H));

    unsafe {
        gl.delete_framebuffer(framebuffer);
        gl.delete_texture(texture);
        destroy_image(display.as_ptr(), image);
        destroy(surface);
    }
}
