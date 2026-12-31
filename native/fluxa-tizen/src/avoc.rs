//! The TV's picture settings, read from its AV output service (avocd)
//! so video drawn by the app can get the look the TV gives its own video
//! plane. Only Get methods are called.
//!
//! The service is asked over D-Bus directly instead of through libavoc.so:
//! libavoc waits up to 25 s for an answer, and trying its functions in a
//! forked child crashed or hung, because GDBus's worker thread does not exist
//! in the child. Everything here runs on one thread of its own, on a private
//! connection, with a short limit per call.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::{null, null_mut};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fluxa_host::tv_look::{self, ColorSpace, TvLook};

/// The panels' gamut tables, which the TV applies to its own video.
const GAMUT_FILE: &str = "/usr/share/factory-data/WCR729.Bin";
const PAGE_TIMEOUT: Duration = Duration::from_secs(2);

/// Limit for one answer from the service.
const CALL_TIMEOUT_MS: c_int = 500;
const RETRY: Duration = Duration::from_secs(5);
/// How often to look whether the first video plays; costs one flag, no call.
const LOOK: Duration = Duration::from_millis(500);
/// Tries before the settings are read even though the TV still reports its
/// home screen's picture mode.
const HOME_TRIES: u32 = 12;

/// What the TV uses while its home screen is up, not the user's mode.
const MODE_HOME: i32 = 0x50019;
/// Values from GetGammaConfig.
const GAMMA_BT1886: i32 = 2;
const GAMMA_2_2: i32 = 4;

const NOW: i32 = 0;
const SAVED: i32 = 1;

/// None where the TV did not answer or returned an error.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PictureSettings {
    pub picture_mode: Option<i32>,
    pub saved_picture_mode: Option<i32>,
    /// 0 SDR, 1 HDR10, 2 HLG, 3 HDR10+.
    pub hdr_type: Option<i32>,
    /// 0 HLG, 1 ST.2084, 2 BT.1886, 3 S-curve, 4 2.2, 5 DICOM.
    pub gamma_config: Option<i32>,
    /// -3..3, the step beside the gamma type in the menu.
    pub gamma: Option<i32>,
    /// 0..50, neutral 25.
    pub color: Option<i32>,
    /// 0..30, neutral 15.
    pub tint: Option<i32>,
    /// 0..50, neutral 50.
    pub contrast: Option<i32>,
    /// -5..5, "Shadow Detail" in the menu.
    pub shadow_detail: Option<i32>,
    /// 0..50, "Brightness" in the menu. Acts on the panel, so it is only logged.
    pub backlight: Option<i32>,
    pub sharpness: Option<i32>,
    /// 0 Auto, 1 Native, 4 Custom.
    pub color_space: Option<i32>,
    /// The Custom colour space: red, green and blue for each of the menu's six
    /// colours, in the service's order. The TV builds a colour cube from them.
    pub custom_colors: Option<[[i32; 3]; 6]>,
    /// 0 Off, 1 Cool, 2 Standard, 3 Warm1, 4 Warm2, 9 Natural.
    pub color_tone: Option<i32>,
    /// 0..3, "Contrast Enhancer" in the menu.
    pub contrast_enhancer: Option<i32>,
    pub peak_brightness: Option<i32>,
    /// 1 when 20-point white balance is on.
    pub white_balance_20p: Option<i32>,
    /// Two-point white balance: three offsets and three gains, -50..50.
    pub white_balance: Option<[i32; 6]>,
}

static SETTINGS: Mutex<Option<PictureSettings>> = Mutex::new(None);

/// The settings as last read; None until the TV has answered.
pub fn settings() -> Option<PictureSettings> {
    SETTINGS.lock().ok().and_then(|settings| *settings)
}

/// Reads the settings now and once more when the first video plays, because
/// the TV may still report its home screen's mode at the start, and offers the
/// colour table made from them ("Match TV colors").
pub fn start(playing: Arc<AtomicBool>) {
    if std::env::var_os("FLUXA_AVOC").is_some_and(|value| value == "0") {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("fluxa-avoc".into())
        .spawn(move || run(&playing));
}

impl PictureSettings {
    /// The display gamma of the TV's SDR video. None for the types whose curve
    /// is not a plain exponent, or not known. BT.1886 was matched by eye on
    /// an S95C set to -1, so its other steps are relative to that.
    fn video_gamma(&self) -> Option<f64> {
        match self.gamma_config? {
            GAMMA_BT1886 => {
                Some(tv_look::TUNED_GAMMA * gamma_exponent(self.gamma?)? / gamma_exponent(-1)?)
            }
            GAMMA_2_2 => Some(2.2),
            _ => None,
        }
    }

    /// mpv options that repeat these settings for SDR video. Only values the
    /// TV reported are used. Shadow detail, white balance and tint are left
    /// out: the first two need a shader, and tint's direction is unproven.
    pub fn mpv_options(&self) -> Vec<(&'static str, String)> {
        let mut options = Vec::new();
        if self.hdr_type != Some(0) {
            return options;
        }
        let mut push = |name, value: f64| {
            if value.abs() >= 0.05 {
                options.push((name, format!("{value:.2}")));
            }
        };
        // The other gamma types do not use the step this way.
        if self.gamma_config == Some(GAMMA_BT1886)
            && let Some(exponent) = self.gamma.and_then(gamma_exponent)
        {
            push("gamma", -100.0 * exponent.ln() / 8f64.ln());
        }
        if let Some(color) = self.color {
            push("saturation", (color_gain(color) - 1.0) * 100.0);
        }
        if let Some(contrast) = self.contrast {
            push("contrast", (f64::from(contrast) + 70.0) / 1.2 - 100.0);
        }
        options
    }
}

/// The exponent the TV's gamma step adds to the picture's code values between
/// about 5 % and 50 %. The TV's own table fades back to 1 near white.
fn gamma_exponent(step: i32) -> Option<f64> {
    Some(match step {
        -3 => 1.137,
        -2 => 1.091,
        -1 => 1.046,
        0 => 1.0,
        1 => 0.955,
        2 => 0.909,
        3 => 0.863,
        _ => return None,
    })
}

/// How much the TV's Colour setting multiplies Cb and Cr by.
fn color_gain(color: i32) -> f64 {
    let n = f64::from(color.clamp(0, 50));
    let value = match color {
        ..=15 => 55.0 * n * 29.0 / 600.0,
        16..=30 => 55.0 - (30.0 - n),
        31..=35 => 55.0 + (n - 30.0),
        _ => 55.0 + (n - 33.0) * 45.0 / 17.0,
    };
    value / 50.0
}

fn run(playing: &AtomicBool) {
    let service = match Service::connect() {
        Ok(service) => service,
        Err(error) => {
            eprintln!("avoc: {error}");
            return;
        }
    };
    for _ in 0..HOME_TRIES {
        match service.get("GetPictureMode", NOW) {
            Ok(MODE_HOME) => std::thread::sleep(RETRY),
            Ok(_) => break,
            Err(error) => {
                eprintln!("avoc: GetPictureMode: {error}");
                return;
            }
        }
    }
    let first = service.read_all(true);
    eprintln!("avoc: {first:?}");
    eprintln!("avoc: mpv options {:?}", first.mpv_options());
    let source = LookSource::find();
    store(first, source.as_ref());
    while !playing.load(Ordering::Relaxed) {
        std::thread::sleep(LOOK);
    }
    let now = service.read_all(false);
    if now == first {
        eprintln!("avoc: unchanged at the first video");
    } else {
        eprintln!("avoc: changed by the first video: {}", changes(&first, &now));
        // During HDR the TV reports its HDR settings, which are not SDR's.
        if now.hdr_type == Some(0) {
            store(now, source.as_ref());
        }
    }
    // The first reading comes before the TV has seen much of the video: 1 is HDR10, 3 HDR10+.
    let mut shown = now.hdr_type;
    for _ in 0..24 {
        std::thread::sleep(std::time::Duration::from_secs(5));
        let kind = service.hdr_type();
        if kind != shown {
            eprintln!("avoc: the TV's HDR type is now {kind:?}, was {shown:?}");
            shown = kind;
        }
    }
}

fn store(settings: PictureSettings, source: Option<&LookSource>) {
    if let Ok(mut slot) = SETTINGS.lock() {
        *slot = Some(settings);
    }
    let space = (settings.hdr_type == Some(0))
        .then(|| ColorSpace::reported(settings.color_space, settings.custom_colors))
        .flatten();
    let look = match (source, space, settings.video_gamma()) {
        (Some(source), Some(space), Some(gamma)) => TvLook::new(&source.gamut, space, gamma),
        _ => None,
    };
    eprintln!(
        "avoc: colour table {}",
        match &look {
            Some(look) => format!("ready, scale {:.6}, gamma {:?}", look.scale, settings.video_gamma()),
            None => "none: nothing to correct, or not known for this TV".to_owned(),
        }
    );
    tv_look::offer(look);
    let look = match (source, space) {
        (Some(source), Some(space)) => TvLook::for_second_plane(&source.gamut, space),
        _ => None,
    };
    eprintln!(
        "avoc: colour space for the second plane {}",
        look.as_ref().map_or("none".to_owned(), |look| format!("ready, scale {:.6}", look.scale))
    );
    tv_look::offer_for_second_plane(look);
}

/// What the colour table needs besides the settings: this panel's own gamut
/// table, out of the TV's files.
struct LookSource {
    gamut: Vec<[i32; 3]>,
}

impl LookSource {
    fn find() -> Option<Self> {
        let model = model_name()?;
        let Some(panel) = tv_look::panel_of(&model) else {
            eprintln!("avoc: no colour table known for model {model}");
            return None;
        };
        match read_gamut(panel) {
            Ok(gamut) => {
                eprintln!("avoc: gamut table {panel} read for model {model}");
                tv_look::set_colours_known(true);
                Some(Self { gamut })
            }
            Err(error) => {
                eprintln!("avoc: gamut table {panel} for model {model}: {error}");
                None
            }
        }
    }
}

fn read_gamut(panel: usize) -> Result<Vec<[i32; 3]>, String> {
    let (start, length) = tv_look::gamut_range(panel);
    let mut file = std::fs::File::open(GAMUT_FILE).map_err(|error| error.to_string())?;
    let mut header = [0; tv_look::GAMUT_HEADER];
    let mut block = vec![0; length];
    file.read_exact(&mut header)
        .and_then(|()| file.seek(SeekFrom::Start(start)))
        .and_then(|_| file.read_exact(&mut block))
        .map_err(|error| error.to_string())?;
    tv_look::gamut_table(panel, &header, &block).ok_or_else(|| "unexpected contents".to_owned())
}

/// Such as QE65S95CATXXH: from Tizen, or else from the TV's own information page.
fn model_name() -> Option<String> {
    let system = system_model();
    if let Some(name) = system.as_deref().filter(|name| tv_look::panel_of(name).is_some()) {
        return Some(name.to_owned());
    }
    match page_model() {
        Ok(name) => Some(name),
        Err(error) => {
            eprintln!("avoc: model name: Tizen says {system:?}, information page: {error}");
            system
        }
    }
}

fn system_model() -> Option<String> {
    let info = crate::ffi::SystemInfo::load()
        .map_err(|error| eprintln!("avoc: {error}"))
        .ok()?;
    let mut text = null_mut();
    unsafe {
        (info.system_info_get_platform_string)(
            c"http://tizen.org/system/model_name".as_ptr(),
            &mut text,
        );
        crate::ffi::owned(text)
    }
}

fn page_model() -> Result<String, String> {
    let page = || -> std::io::Result<String> {
        let mut stream =
            TcpStream::connect_timeout(&([127, 0, 0, 1], 8001).into(), PAGE_TIMEOUT)?;
        stream.set_read_timeout(Some(PAGE_TIMEOUT))?;
        stream.write_all(b"GET /api/v2/ HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n")?;
        let mut answer = Vec::new();
        stream.take(1 << 16).read_to_end(&mut answer)?;
        Ok(String::from_utf8_lossy(&answer).into_owned())
    };
    let answer = page().map_err(|error| error.to_string())?;
    answer
        .split_once("\"modelName\"")
        .and_then(|(_, rest)| rest.split('"').nth(1))
        .map(str::to_owned)
        .ok_or_else(|| "no model name".to_owned())
}

/// The settings that differ, one "name: old -> new" each.
fn changes(old: &PictureSettings, new: &PictureSettings) -> String {
    let (old, new) = (format!("{old:#?}"), format!("{new:#?}"));
    let fields = |text: &str| -> Vec<String> {
        let mut fields: Vec<String> = Vec::new();
        for line in text.lines().skip(1) {
            // A field starts at the first indent level; its value may go on below.
            if line.starts_with("    ") && !line.starts_with("     ") && line.contains(": ") {
                fields.push(line.trim().to_owned());
            } else if let Some(field) = fields.last_mut() {
                field.push_str(line.trim());
            }
        }
        fields
    };
    fields(&old)
        .iter()
        .zip(fields(&new))
        .filter(|(old, new)| *old != new)
        .map(|(old, new)| {
            let value = new.split_once(": ").map_or(new.as_str(), |(_, value)| value);
            format!("{old} -> {value}")
        })
        .collect::<Vec<_>>()
        .join("; ")
}

type Pointer = *mut c_void;

/// The start of GLib's GError.
#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *const c_char,
}

struct Service {
    glib: GLib,
    connection: Pointer,
}

macro_rules! glib {
    ($($name:ident: fn($($argument:ty),*) $(-> $result:ty)?;)*) => {
        struct GLib { $($name: unsafe extern "C" fn($($argument),*) $(-> $result)?,)* }

        impl GLib {
            /// libgio links to libglib and libgobject, so it finds them all.
            unsafe fn load(library: &libloading::Library) -> Result<Self, String> {
                Ok(Self { $($name: *unsafe {
                    library.get(concat!(stringify!($name), "\0").as_bytes())
                }.map_err(|error| error.to_string())?,)* })
            }
        }
    };
}

glib! {
    g_dbus_address_get_for_bus_sync: fn(c_int, Pointer, *mut *mut GError) -> *mut c_char;
    g_dbus_connection_new_for_address_sync:
        fn(*const c_char, c_int, Pointer, Pointer, *mut *mut GError) -> Pointer;
    g_dbus_connection_call_sync: fn(
        Pointer, *const c_char, *const c_char, *const c_char, *const c_char, Pointer,
        *const c_void, c_int, c_int, Pointer, *mut *mut GError
    ) -> Pointer;
    g_variant_new_int32: fn(i32) -> Pointer;
    g_variant_new_tuple: fn(*const Pointer, usize) -> Pointer;
    g_variant_get_type_string: fn(Pointer) -> *const c_char;
    g_variant_n_children: fn(Pointer) -> usize;
    g_variant_get_child_value: fn(Pointer, usize) -> Pointer;
    g_variant_get_int32: fn(Pointer) -> i32;
    g_variant_get_byte: fn(Pointer) -> u8;
    g_variant_unref: fn(Pointer) -> ();
    g_object_unref: fn(Pointer) -> ();
    g_error_free: fn(*mut GError) -> ();
    g_free: fn(Pointer) -> ();
}

impl Service {
    fn connect() -> Result<Self, String> {
        const SYSTEM_BUS: c_int = 1;
        const CLIENT_TO_BUS: c_int = 1 | 8;
        unsafe {
            let library =
                libloading::Library::new("libgio-2.0.so.0").map_err(|error| error.to_string())?;
            let glib = GLib::load(&library)?;
            // GDBus keeps a thread running, so its code must stay loaded.
            std::mem::forget(library);
            let mut error = null_mut();
            let address =
                (glib.g_dbus_address_get_for_bus_sync)(SYSTEM_BUS, null_mut(), &mut error);
            if address.is_null() {
                return Err(glib.take_error(error));
            }
            let connection = (glib.g_dbus_connection_new_for_address_sync)(
                address,
                CLIENT_TO_BUS,
                null_mut(),
                null_mut(),
                &mut error,
            );
            (glib.g_free)(address.cast());
            if connection.is_null() {
                return Err(glib.take_error(error));
            }
            Ok(Self { glib, connection })
        }
    }

    fn hdr_type(&self) -> Option<i32> {
        self.call("GetHdrType", None).ok().map(|values| values[0])
    }

    /// Errors are logged only on the first reading, not on every one after it.
    fn read_all(&self, log: bool) -> PictureSettings {
        let report = |method: &str, error: String| {
            if log {
                eprintln!("avoc: {method}: {error}");
            }
        };
        let get = |method, save_type| {
            self.get(method, save_type)
                .map_err(|error| report(method, error))
                .ok()
        };
        PictureSettings {
            picture_mode: get("GetPictureMode", NOW),
            saved_picture_mode: get("GetPictureMode", SAVED),
            hdr_type: self
                .call("GetHdrType", None)
                .map_err(|error| report("GetHdrType", error))
                .ok()
                .map(|values| values[0]),
            gamma_config: get("GetGammaConfig", NOW),
            gamma: get("GetGamma", NOW),
            color: get("GetColorStrength", NOW),
            tint: get("GetColorTint", NOW),
            contrast: get("GetContrast", NOW),
            shadow_detail: get("GetBrightness", NOW),
            backlight: get("GetBacklight", NOW),
            sharpness: get("GetSharpness", NOW),
            color_space: get("GetColorSpace", NOW),
            custom_colors: self
                .custom_colors()
                .map_err(|error| report("GetColorSpaceCustomRgb", error))
                .ok(),
            color_tone: get("GetColorToneMode", NOW),
            contrast_enhancer: get("GetDynamicContrast", NOW),
            peak_brightness: get("GetPeakBrightness", NOW),
            white_balance_20p: get("Get20pWhiteBalance", NOW),
            white_balance: self
                .call("GetWhiteBalance", None)
                .map_err(|error| report("GetWhiteBalance", error))
                .ok()
                .and_then(|values| values.try_into().ok()),
        }
    }

    /// This method's argument is the colour, not where the value is saved.
    fn custom_colors(&self) -> Result<[[i32; 3]; 6], String> {
        let mut colors = [[0; 3]; 6];
        for (index, color) in colors.iter_mut().enumerate() {
            *color = self
                .call("GetColorSpaceCustomRgb", Some(index as i32))?
                .try_into()
                .map_err(|_| "unexpected answer".to_owned())?;
        }
        Ok(colors)
    }

    fn get(&self, method: &str, save_type: i32) -> Result<i32, String> {
        self.call(method, Some(save_type)).map(|values| values[0])
    }

    /// Calls a Get method. Every answer is the value (a byte, an int or an
    /// array of ints) followed by the service's own return code, 0 if fine.
    fn call(&self, method: &str, save_type: Option<i32>) -> Result<Vec<i32>, String> {
        const NO_AUTO_START: c_int = 1;
        let glib = &self.glib;
        let name = std::ffi::CString::new(method).map_err(|error| error.to_string())?;
        unsafe {
            let arguments: Vec<Pointer> = save_type
                .iter()
                .map(|value| (glib.g_variant_new_int32)(*value))
                .collect();
            let mut error = null_mut();
            // The call takes the argument tuple over.
            let reply = (glib.g_dbus_connection_call_sync)(
                self.connection,
                c"org.tizen.tv.avoc".as_ptr(),
                c"/org/tizen/tv/avoc".as_ptr(),
                c"org.tizen.tv.avoc.AvOutputControl".as_ptr(),
                name.as_ptr(),
                (glib.g_variant_new_tuple)(arguments.as_ptr(), arguments.len()),
                null(),
                NO_AUTO_START,
                CALL_TIMEOUT_MS,
                null_mut(),
                &mut error,
            );
            if reply.is_null() {
                return Err(glib.take_error(error));
            }
            let parts = glib.children(reply);
            let result = match parts.as_slice() {
                [values, code] => match (glib.ints(*values), glib.ints(*code).as_slice()) {
                    (values, [0]) if !values.is_empty() => Ok(values),
                    (_, [code]) if *code != 0 => Err(format!("service returned {code}")),
                    _ => Err("unexpected answer".to_owned()),
                },
                _ => Err("unexpected answer".to_owned()),
            };
            for part in parts {
                (glib.g_variant_unref)(part);
            }
            (glib.g_variant_unref)(reply);
            result
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        unsafe { (self.glib.g_object_unref)(self.connection) };
    }
}

impl GLib {
    unsafe fn children(&self, value: Pointer) -> Vec<Pointer> {
        unsafe {
            (0..(self.g_variant_n_children)(value))
                .map(|index| (self.g_variant_get_child_value)(value, index))
                .collect()
        }
    }

    /// A byte, an int or an array of ints. Empty for any other type.
    unsafe fn ints(&self, value: Pointer) -> Vec<i32> {
        unsafe {
            match CStr::from_ptr((self.g_variant_get_type_string)(value)).to_bytes() {
                b"y" => vec![i32::from((self.g_variant_get_byte)(value))],
                b"i" => vec![(self.g_variant_get_int32)(value)],
                b"ai" => self
                    .children(value)
                    .into_iter()
                    .map(|child| {
                        let number = (self.g_variant_get_int32)(child);
                        (self.g_variant_unref)(child);
                        number
                    })
                    .collect(),
                _ => Vec::new(),
            }
        }
    }

    unsafe fn take_error(&self, error: *mut GError) -> String {
        if error.is_null() {
            return "unknown D-Bus error".to_owned();
        }
        unsafe {
            let text = CStr::from_ptr((*error).message)
                .to_string_lossy()
                .into_owned();
            (self.g_error_free)(error);
            text
        }
    }
}
