use super::commands::header_fields;
use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const FRAME_SAMPLES: u32 = 800;
const VOICE_RATE: u32 = 16_000;
const DEADLINE: Duration = Duration::from_secs(90);

#[derive(Clone, Debug, PartialEq)]
pub struct SpeechEnergy {
    pub start: f64,
    pub frame_seconds: f64,
    pub energies: Vec<f64>,
}

pub fn analyze_speech(url: &str, start: f64, length: f64) -> Receiver<Option<SpeechEnergy>> {
    let (sender, receiver) = channel();
    let url = url.to_owned();
    std::thread::spawn(move || {
        let _ = sender.send(run(&url, start, length));
    });
    receiver
}

static SCRATCH_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn set_scratch_dir(directory: PathBuf) {
    let _ = SCRATCH_DIR.set(directory);
}

fn scratch(extension: &str) -> PathBuf {
    static RUNS: AtomicU32 = AtomicU32::new(0);
    SCRATCH_DIR
        .get()
        .cloned()
        .unwrap_or_else(std::env::temp_dir)
        .join(format!(
            "fluxa-speech-{}-{}.{extension}",
            std::process::id(),
            RUNS.fetch_add(1, Ordering::Relaxed)
        ))
}

pub fn record(url: &str, start: f64, length: f64) -> Option<Vec<i16>> {
    let output = scratch("pcm");
    let path = output.to_string_lossy();
    let rate = VOICE_RATE.to_string();
    let heard = play(
        url,
        start,
        length,
        &[
            ("ao", "pcm"),
            ("ao-pcm-file", &path),
            ("ao-pcm-waveheader", "no"),
            ("audio-format", "s16"),
            ("audio-samplerate", &rate),
            ("audio-channels", "mono"),
        ],
    );
    let bytes = std::fs::read(&output).ok();
    let _ = std::fs::remove_file(&output);
    if !heard {
        return None;
    }
    let samples = bytes?
        .chunks_exact(2)
        .filter_map(|pair| Some(i16::from_le_bytes(pair.try_into().ok()?)))
        .collect();
    Some(samples)
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleLine {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub ass: Option<String>,
}

pub fn subtitle_lines(
    url: &str,
    track: &str,
    start: f64,
    length: f64,
) -> Option<Vec<SubtitleLine>> {
    let options = [
        ("sid", track),
        ("ao", "null"),
        ("ao-null-untimed", "yes"),
        ("keep-open", "yes"),
    ];
    open(url, start, length, &options, |api, handle| {
        let started = Instant::now();
        while started.elapsed() < DEADLINE {
            let event = unsafe { &*(api.mpv_wait_event)(handle, 0.1) };
            if event.event_id == MPV_EVENT_END_FILE {
                return None;
            }
            if finished(api, handle) {
                return lines(api, handle);
            }
        }
        None
    })
    .flatten()
}

fn finished(api: &MpvApi, handle: *mut MpvHandle) -> bool {
    let mut eof: c_int = 0;
    let code = unsafe {
        (api.mpv_get_property)(
            handle,
            c"eof-reached".as_ptr(),
            MPV_FORMAT_FLAG,
            (&mut eof as *mut c_int).cast(),
        )
    };
    code >= 0 && eof != 0
}

fn lines(api: &MpvApi, handle: *mut MpvHandle) -> Option<Vec<SubtitleLine>> {
    let mut node = MpvNode {
        data: MpvNodeData { int64: 0 },
        format: 0,
    };
    let code = unsafe {
        (api.mpv_get_property)(
            handle,
            c"sub-lines".as_ptr(),
            MPV_FORMAT_NODE,
            (&mut node as *mut MpvNode).cast(),
        )
    };
    if code < 0 {
        return None;
    }
    let found = unsafe { children(&node, MPV_FORMAT_NODE_ARRAY) }
        .iter()
        .filter_map(|entry| unsafe { line(entry) })
        .collect();
    unsafe { (api.mpv_free_node_contents)(&mut node) };
    Some(found)
}

unsafe fn children(node: &MpvNode, format: c_int) -> &[MpvNode] {
    if node.format != format {
        return &[];
    }
    let Some(list) = (unsafe { node.data.list.as_ref() }) else {
        return &[];
    };
    if list.values.is_null() {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(list.values, list.count.max(0) as usize) }
}

unsafe fn line(entry: &MpvNode) -> Option<SubtitleLine> {
    let values = unsafe { children(entry, MPV_FORMAT_NODE_MAP) };
    let keys = unsafe { entry.data.list.as_ref() }?.keys;
    let (mut start, mut end, mut text, mut ass) = (None, None, None, None);
    let string = |value: &MpvNode| {
        let value = unsafe { CStr::from_ptr(value.data.string) };
        value.to_string_lossy().into_owned()
    };
    for (index, value) in values.iter().enumerate() {
        let key = unsafe { CStr::from_ptr(*keys.add(index)) };
        match (key.to_bytes(), value.format) {
            (b"start", MPV_FORMAT_DOUBLE) => start = Some(unsafe { value.data.double }),
            (b"end", MPV_FORMAT_DOUBLE) => end = Some(unsafe { value.data.double }),
            (b"text", MPV_FORMAT_STRING) => text = Some(string(value)),
            (b"ass-full", MPV_FORMAT_STRING) => ass = Some(string(value)),
            _ => {}
        }
    }
    Some(SubtitleLine {
        start: start?,
        end: end?,
        text: text?,
        ass,
    })
}

fn run(url: &str, start: f64, length: f64) -> Option<SpeechEnergy> {
    let output = scratch("txt");
    let escaped = output
        .to_string_lossy()
        .replace('\\', "/")
        .replace(':', "\\:");
    let graph = format!(
        "lavfi=[aformat=sample_rates={VOICE_RATE}:channel_layouts=mono,asetnsamples=n={FRAME_SAMPLES}:p=0,astats=metadata=1:reset=1,ametadata=mode=print:key=lavfi.astats.Overall.RMS_level:file={escaped}]"
    );
    let _ = std::fs::remove_file(&output);
    let finished = play(
        url,
        start,
        length,
        &[("ao", "null"), ("ao-null-untimed", "yes"), ("af", &graph)],
    );
    let text = std::fs::read_to_string(&output).ok();
    let _ = std::fs::remove_file(&output);
    if !finished {
        return None;
    }
    let energies = text?
        .lines()
        .filter_map(|line| line.split_once("RMS_level="))
        .map(|(_, value)| match value.trim().parse::<f64>() {
            Ok(db) if db.is_finite() => 10f64.powf(db / 20.0),
            _ => 0.0,
        })
        .collect::<Vec<_>>();
    Some(SpeechEnergy {
        start,
        frame_seconds: f64::from(FRAME_SAMPLES) / f64::from(VOICE_RATE),
        energies,
    })
}

fn play(url: &str, start: f64, length: f64, output: &[(&str, &str)]) -> bool {
    open(url, start, length, output, wait_for_end).unwrap_or(false)
}

fn open<T>(
    url: &str,
    start: f64,
    length: f64,
    options: &[(&str, &str)],
    follow: impl FnOnce(&MpvApi, *mut MpvHandle) -> T,
) -> Option<T> {
    let api = MpvApi::load().ok()?;
    let handle = unsafe { (api.mpv_create)() };
    if handle.is_null() {
        return None;
    }
    let set = |name: &str, value: &str| {
        let (name, value) = (CString::new(name).ok()?, CString::new(value).ok()?);
        let result = unsafe { (api.mpv_set_option_string)(handle, name.as_ptr(), value.as_ptr()) };
        (result >= 0).then_some(())
    };
    let headers = REQUEST_HEADERS
        .get()
        .map(|provider| provider(url))
        .unwrap_or_default();
    let configured = (|| {
        set("terminal", "no")?;
        set("config", "no")?;
        set("vid", "no")?;
        set("sid", "no")?;
        set("audio-display", "no")?;
        set("start", &format!("{start:.1}"))?;
        set("length", &format!("{length:.1}"))?;
        if !headers.is_empty() {
            set("http-header-fields", &header_fields(&headers))?;
        }
        for (name, value) in options {
            set(name, value)?;
        }
        (unsafe { (api.mpv_initialize)(handle) } >= 0).then_some(())
    })();
    let result = configured.and_then(|()| {
        let url = CString::new(url).ok()?;
        let command = [c"loadfile".as_ptr(), url.as_ptr(), ptr::null()];
        (unsafe { (api.mpv_command)(handle, command.as_ptr()) } >= 0).then(|| follow(&api, handle))
    });
    unsafe { (api.mpv_terminate_destroy)(handle) };
    result
}

fn wait_for_end(api: &MpvApi, handle: *mut MpvHandle) -> bool {
    let started = Instant::now();
    while started.elapsed() < DEADLINE {
        let event = unsafe { &*(api.mpv_wait_event)(handle, 0.25) };
        if event.event_id == MPV_EVENT_END_FILE {
            let data = event.data as *const MpvEventEndFile;
            return !data.is_null() && unsafe { (*data).reason } == MPV_END_FILE_REASON_EOF;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs libmpv and FLUXA_TEST_AUDIO"]
    fn measures_tone_bursts() {
        let path = std::env::var("FLUXA_TEST_AUDIO").expect("FLUXA_TEST_AUDIO");
        let result = analyze_speech(&path, 0.0, 60.0)
            .recv()
            .expect("channel")
            .expect("analysis");
        assert!(result.energies.len() > 1000);
        let loud = result.energies.iter().filter(|e| **e > 0.1).count();
        let quiet = result.energies.iter().filter(|e| **e < 0.01).count();
        assert!(loud > 100 && quiet > 300, "loud {loud} quiet {quiet}");
    }
}
