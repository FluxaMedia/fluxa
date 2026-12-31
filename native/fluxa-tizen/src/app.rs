use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::ptr::{NonNull, null, null_mut};
use std::sync::Arc;
use std::time::Instant;

use fluxa_host::gl_video::{self, GlVideo};
use fluxa_host::{FluxaHost, Key, KeyInput, NativeSurface};
use fluxa_renderer::platform::GraphicsBackend;
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};

use crate::ffi::{self, App, Ecore, KeyEvent, Lifecycle, Wl2};

const BACKENDS: &[GraphicsBackend] = &[GraphicsBackend::Gles];

pub(crate) struct Tv {
    app: App,
    pub(crate) host: FluxaHost,
    ecore: Ecore,
}

const SOONEST_TICK: f64 = 0.004;
static SERVE_CALLS: std::sync::OnceLock<unsafe extern "C" fn(f64)> = std::sync::OnceLock::new();
const IDLE_TICK: f64 = 0.1;
/// Log lines kept while the storage stands still.
const LOG_WAITING: usize = 4096;
/// The last line, whose writing `on_terminate` waits for, at most this long.
const LAST_LINE: &str = "fluxa: closed";
const LAST_LINES: std::time::Duration = std::time::Duration::from_millis(150);
static LAST_LINE_WRITTEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    static TICK: Cell<*mut c_void> = const { Cell::new(null_mut()) };
    static TV: RefCell<Option<Tv>> = const { RefCell::new(None) };
}

pub(crate) fn with<R>(f: impl FnOnce(&Tv) -> R) -> Option<R> {
    TV.with(|tv| tv.borrow().as_ref().map(f))
}

fn target(display: usize, surface: usize) -> Result<wgpu::SurfaceTargetUnsafe, String> {
    let display = NonNull::new(display as *mut c_void).ok_or("no wl_display")?;
    let surface = NonNull::new(surface as *mut c_void).ok_or("no wl_surface")?;
    Ok(wgpu::SurfaceTargetUnsafe::RawHandle {
        raw_display_handle: Some(RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
            display,
        ))),
        raw_window_handle: RawWindowHandle::Wayland(WaylandWindowHandle::new(surface)),
    })
}

fn start(app: App) -> Result<Tv, String> {
    let wl = Wl2::load()?;
    let ecore = Ecore::load()?;
    // mpv may be opening or closing the TV's player, which needs this loop.
    let _ = SERVE_CALLS.set(ecore.ecore_main_loop_thread_safe_call_wait);
    fluxa_mpv::serve_main_loop_while_waiting(|wait| {
        if let Some(serve) = SERVE_CALLS.get() {
            unsafe { serve(wait.as_secs_f64()) };
        }
    });
    unsafe { std::env::set_var("WGPU_GL_DIRECT_PRESENT", "1") };
    if option_env!("FLUXA_FRAME_STATS").is_some() {
        unsafe { std::env::set_var("FLUXA_FRAME_STATS", "1") };
    }
    if option_env!("FLUXA_FRAME_TRACE").is_some() {
        unsafe { std::env::set_var("FLUXA_FRAME_TRACE", "1") };
    }
    if option_env!("FLUXA_PROFILE").is_some() {
        crate::prof::start();
    }
    unsafe { std::env::set_var("FLUXA_FRAME_SKIP", "1") };
    let (mut width, mut height) = (0, 0);
    let (window, display, surface) = unsafe {
        (wl.ecore_wl2_init)();
        let connection = (wl.ecore_wl2_display_connect)(null());
        if connection.is_null() {
            return Err("no Wayland display".into());
        }
        (wl.ecore_wl2_sync)();
        (wl.ecore_wl2_display_screen_size_get)(connection, &mut width, &mut height);
        let window = (wl.ecore_wl2_window_new)(connection, null_mut(), 0, 0, width, height);
        if window.is_null() {
            return Err("no window".into());
        }
        ffi::WINDOW.store(window as usize, std::sync::atomic::Ordering::Relaxed);
        // Retail Tizen 9 shows the TV's home screen through a translucent
        // window. Opaque + video_has: alpha-0 pixels still show the video plane.
        let video_has = ffi::window_video_has();
        (wl.ecore_wl2_window_alpha_set)(window, u8::from(video_has.is_none()));
        (wl.ecore_wl2_window_show)(window);
        let surface = (wl.ecore_wl2_window_surface_get)(window);
        if let Some(video_has) = video_has {
            video_has(window, 1);
        }
        (
            window as usize,
            (wl.ecore_wl2_display_get)(connection) as usize,
            surface as usize,
        )
    };

    let data = unsafe { ffi::owned((app.app_get_data_path)()) }
        .map(PathBuf::from)
        .ok_or("no data directory")?;
    redirect_stderr(&data.join("fluxa.log"));
    crate::vblank::start();
    crate::video_path::register();
    crate::gpu::start();
    crate::cpu::start();
    crate::stall::start();
    fluxa_host::set_thread_clock(crate::stall::thread_cpu);
    unsafe { std::env::set_var("FLUXA_DATA_DIR", &data) };
    crate::gpu::write_load_shaders(&data);
    fluxa_host::set_logger(|message| eprintln!("{message}"));
    unsafe { libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr()) };
    gl_video::prepare_config(
        &data.join("mpv"),
        &["/usr/share/fonts/SamsungOneUI-400.ttf"],
    );
    let cache = data.join("artwork-cache");
    fluxa_artwork::limit_disk_cache(&cache, 256 << 20, 128 << 20);
    let host = FluxaHost::new(1.0, Some(cache));
    host.set_form_factor("tv");
    host.set_platform("tizen");
    host.update_libraries_as("tizen-armv7");
    fluxa_host::dom_images::set_plane(true);
    let video = GlVideo::new(
        [width as u32, height as u32],
        vec![
            ("wid", window.to_string()),
            ("ao", "esplus".into()),
            ("tls-ca-file", "/etc/ssl/ca-bundle.pem".into()),
            // Hi10P, decoded and drawn by mpv: three decoder threads, which leaves a
            // core for drawing and the GPU's driver (four: 15 uneven pictures in 72 s
            // of the heaviest opening, three: 6), no
            // direct rendering (it hung on the first picture), late pictures
            // dropped in the decoder, the cheapest drawing. Nothing here
            // touches a video the TV decodes.
            ("vd-lavc-threads", "3".into()),
            ("vd-lavc-dr", "no".into()),
            ("framedrop", "decoder+vo".into()),
            // Picture times come from how much sound the TV has left, and that
            // reading jumps by 35 ms about every other second with FLAC (Hi10P):
            // the picture went out that much too soon, a hitch in camera pans.
            // Average it. In a 36 s pan: 34 mistimed pictures without, 0 with.
            ("autosync", "30".into()),
            ("scale", "bilinear".into()),
            ("dscale", "bilinear".into()),
            ("cscale", "bilinear".into()),
            ("dither-depth", "no".into()),
            ("fbo-format", "rgba8".into()),
            ("correct-downscaling", "no".into()),
            ("linear-downscaling", "no".into()),
            ("sigmoid-upscaling", "no".into()),
            ("hdr-compute-peak", "no".into()),
            // mpv's picture lies over the TV's video plane: an opaque
            // background hides the video and darkens the subtitles' edges.
            ("background-color", "#00000000".into()),
            ("demuxer-hold-subs", "yes".into()),
            ("deband", "no".into()),
        ],
    );
    crate::avoc::start(video.playing());
    let video = video.audio_output(crate::audio::output).on_plane();
    // Not ThreadedVideo: this video has a drawing thread of its own.
    host.set_video_backend(Box::new(video));
    let call = ecore.ecore_main_loop_thread_safe_call_async;
    host.on_presentable(Arc::new(move || unsafe { call(on_presentable, null()) }));
    host.start_session(data)?;
    let native = unsafe { NativeSurface::new(BACKENDS, move || target(display, surface)) };
    host.surface_created(native, width as u32, height as u32);

    let key_down = ffi::key_event(b"ECORE_EVENT_KEY_DOWN")?;
    let key_up = ffi::key_event(b"ECORE_EVENT_KEY_UP")?;
    unsafe {
        (ecore.ecore_event_handler_add)(key_down, on_key, null());
        (ecore.ecore_event_handler_add)(key_up, on_key_up, null());
        crate::ime::init((wl.ecore_wl2_window_id_get)(window as *mut c_void));
    }
    schedule(&ecore, SOONEST_TICK);
    Ok(Tv { app, host, ecore })
}

fn redirect_stderr(path: &Path) {
    use std::io::{BufRead, BufReader, Write};
    use std::os::fd::FromRawFd;

    let _ = std::fs::rename(path, path.with_extension("previous.log"));
    let Ok(mut file) = std::fs::File::create(path) else {
        return;
    };
    let mut ends = [0; 2];
    if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
        unsafe { libc::dup2(file.as_raw_fd(), 2) };
        return;
    }
    unsafe {
        libc::dup2(ends[1], 2);
        libc::close(ends[1]);
    }
    let reader = unsafe { std::fs::File::from_raw_fd(ends[0]) };
    // Reading and writing are apart: while the storage stands still, a full pipe
    // would hold every thread that logs, and the times would be wrong.
    let start = Instant::now();
    let (lines, waiting) = std::sync::mpsc::sync_channel::<Vec<u8>>(LOG_WAITING);
    std::thread::spawn(move || {
        let mut reader = BufReader::new(reader);
        let mut missed = 0;
        loop {
            let mut line = format!("[{:9.3}] ", 0.0).into_bytes();
            let head = line.len();
            if !reader
                .read_until(b'\n', &mut line)
                .is_ok_and(|read| read > 0)
            {
                break;
            }
            let stamp = format!("[{:9.3}] ", start.elapsed().as_secs_f64());
            line.splice(..head, stamp.bytes());
            if missed > 0
                && lines
                    .try_send(format!("{stamp}log: {missed} lines not written\n").into_bytes())
                    .is_ok()
            {
                missed = 0;
            }
            if lines.try_send(line).is_err() {
                missed += 1;
            }
        }
    });
    std::thread::spawn(move || {
        for line in waiting {
            let began = Instant::now();
            let _ = file.write_all(&line);
            if line.trim_ascii_end().ends_with(LAST_LINE.as_bytes()) {
                LAST_LINE_WRITTEN.store(true, std::sync::atomic::Ordering::Release);
            }
            let took = began.elapsed().as_millis();
            if took >= 30 {
                let at = start.elapsed().as_secs_f64();
                let _ = writeln!(file, "[{at:9.3}] storage: a line of the log waited {took} ms");
            }
        }
    });
}

unsafe extern "C" fn on_key_up(_: *mut c_void, _: c_int, event: *mut c_void) -> u8 {
    if crate::ime::active() && unsafe { crate::ime::filter(event, false) } {
        return 0;
    }
    let name = unsafe { CStr::from_ptr((*event.cast::<KeyEvent>()).keyname) };
    if name.to_bytes() == b"Return" {
        with(|tv| {
            tv.host.confirm_key(false);
            wake(tv);
        });
    }
    1
}

unsafe extern "C" fn on_key(_: *mut c_void, _: c_int, event: *mut c_void) -> u8 {
    crate::memory::on_key();
    let name = unsafe { CStr::from_ptr((*event.cast::<KeyEvent>()).keyname) };
    if crate::ime::active() {
        if unsafe { crate::ime::filter(event, true) } {
            with(wake);
            return 0;
        }
        if name.to_bytes() == b"BackSpace" {
            with(|tv| {
                tv.host.backspace();
                wake(tv);
            });
            return 0;
        }
        if let Some(text) = unsafe { crate::ime::typed(event) } {
            with(|tv| {
                tv.host.type_text(&text);
                wake(tv);
            });
            return 0;
        }
    }
    let key = match name.to_bytes() {
        b"Up" => Key::Up,
        b"Down" => Key::Down,
        b"Left" => Key::Left,
        b"Right" => Key::Right,
        b"Return" => {
            with(|tv| {
                tv.host.confirm_key(true);
                wake(tv);
            });
            return 1;
        }
        b"XF86Back" => Key::Back,
        _ => return 1,
    };
    with(|tv| {
        tv.host.key_down(KeyInput::Key(key));
        wake(tv);
    });
    1
}

unsafe extern "C" fn on_presentable(_: *mut c_void) {
    with(wake);
}

pub(crate) fn wake(tv: &Tv) {
    schedule(&tv.ecore, 0.0);
}

/// There is one timer only. A wake that came while the loop was in `on_tick` has made one
/// already: left alone, both would go on for good, and every video added another.
fn schedule(ecore: &Ecore, delay: f64) {
    let pending = TICK.replace(null_mut());
    let delay = if pending.is_null() { delay } else { delay.min(SOONEST_TICK) };
    if !pending.is_null() {
        unsafe { (ecore.ecore_timer_del)(pending) };
    }
    TICK.set(unsafe { (ecore.ecore_timer_add)(delay, on_tick, null()) });
}

unsafe extern "C" fn on_tick(_: *mut c_void) -> u8 {
    TICK.set(null_mut());
    let _busy = crate::remote::Busy::new();
    with(|tv| {
        crate::screensaver::hold_off(&tv.host);
        crate::remote::run(tv, || unsafe { (tv.app.ui_app_exit)() });
        let due = |at: Instant| at <= Instant::now();
        if tv.host.presentable() && tv.host.next_redraw().is_some_and(due) {
            crate::prof::frame(true);
            crate::stall::frame();
            tv.host.render();
            crate::stall::frame();
            crate::prof::frame(false);
        }
        crate::ime::sync(&tv.host);
        if tv.host.take_exit_request() {
            unsafe { (tv.app.ui_app_exit)() };
        }
        let next = tv
            .host
            .presentable()
            .then(|| tv.host.next_redraw())
            .flatten();
        let delay = next.map_or(IDLE_TICK, |at| {
            at.saturating_duration_since(Instant::now())
                .as_secs_f64()
                .clamp(SOONEST_TICK, IDLE_TICK)
        });
        schedule(&tv.ecore, delay);
    });
    0
}

unsafe extern "C" fn on_create(data: *mut c_void) -> bool {
    let app = unsafe { *data.cast::<App>() };
    match start(app) {
        Ok(tv) => {
            TV.with(|slot| *slot.borrow_mut() = Some(tv));
            true
        }
        Err(error) => {
            eprintln!("fluxa: {error}");
            false
        }
    }
}

unsafe extern "C" fn on_pause(_: *mut c_void) {
    with(|tv| tv.host.media_command("pause", 0.0));
}

unsafe extern "C" fn on_resume(_: *mut c_void) {
    crate::memory::bring_back(false);
}

unsafe extern "C" fn on_terminate(_: *mut c_void) {
    if let Some(tv) = TV.with(|slot| slot.borrow_mut().take()) {
        tv.host.surface_destroyed();
    }
    // The threads that write the logs end with the process.
    let began = Instant::now();
    eprintln!("{LAST_LINE}");
    fluxa_host::flush_log(LAST_LINES);
    while !LAST_LINE_WRITTEN.load(std::sync::atomic::Ordering::Acquire) && began.elapsed() < LAST_LINES {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

unsafe extern "C" fn on_control(_: *mut c_void, _: *mut c_void) {}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fluxa_run(count: c_int, args: *mut *mut c_char) -> c_int {
    let mut app = match App::load() {
        Ok(app) => app,
        Err(error) => {
            eprintln!("fluxa: {error}");
            return 1;
        }
    };
    if let Some(directory) = library_directory() {
        fluxa_mpv::set_library_dir(directory);
    }
    let lifecycle = Lifecycle {
        create: on_create,
        pause: on_pause,
        resume: on_resume,
        terminate: on_terminate,
        control: on_control,
    };
    let main = app.ui_app_main;
    unsafe { main(count, args, &lifecycle, std::ptr::from_mut(&mut app).cast()) }
}

fn library_directory() -> Option<PathBuf> {
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    let symbol = fluxa_run as *const c_void;
    if unsafe { libc::dladdr(symbol, &mut info) } == 0 || info.dli_fname.is_null() {
        return None;
    }
    let path = unsafe { CStr::from_ptr(info.dli_fname) };
    Path::new(path.to_str().ok()?)
        .parent()
        .map(Path::to_path_buf)
}
