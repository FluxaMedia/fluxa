use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::Pending;

const FILE_LIMIT: u64 = 4 * 1024 * 1024;
const TAIL: u64 = 1024 * 1024;

/// Lines waiting for the storage; more are counted, not kept.
const WAITING_LIMIT: usize = 8192;
const FLUSH_LIMIT: Duration = Duration::from_millis(500);

struct Sink {
    file: File,
    dir: PathBuf,
    bytes: u64,
}

/// Held while writing, so only for the writing thread and `open`.
static SINK: Mutex<Option<Sink>> = Mutex::new(None);
static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
static WAITING: AtomicUsize = AtomicUsize::new(0);
static MISSED: AtomicUsize = AtomicUsize::new(0);

enum Job {
    Line(String),
    Flush(Sender<()>),
}

/// The thread that writes the file. The storage can stand still for 0.4 s while
/// something else is saved, and whoever logs a line (the UI, the player's
/// drawing) must not stand still with it.
fn writer() -> Option<&'static Sender<Job>> {
    static WRITER: OnceLock<Option<Sender<Job>>> = OnceLock::new();
    WRITER
        .get_or_init(|| {
            let (sender, jobs) = channel();
            std::thread::Builder::new()
                .name("session-log".into())
                .spawn(move || write_all(&jobs))
                .ok()
                .map(|_| sender)
        })
        .as_ref()
}

fn write_all(jobs: &Receiver<Job>) {
    while let Ok(first) = jobs.recv() {
        let mut text = String::new();
        let mut flushed = Vec::new();
        for job in std::iter::once(first).chain(jobs.try_iter()) {
            match job {
                Job::Line(line) => {
                    WAITING.fetch_sub(1, Ordering::Relaxed);
                    text.push_str(&line);
                    text.push('\n');
                }
                Job::Flush(done) => flushed.push(done),
            }
            if text.len() >= 64 * 1024 {
                break;
            }
        }
        let missed = MISSED.swap(0, Ordering::Relaxed);
        if missed > 0 {
            text.push_str(&format!("({missed} lines not written: the storage was too slow)\n"));
        }
        write(&text);
        for done in flushed {
            let _ = done.send(());
        }
    }
}

fn create(dir: &Path) -> Option<File> {
    OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(dir.join("session.log"))
        .ok()
}

pub(crate) fn open(data_dir: &Path, backlog: &[String]) {
    let dir = data_dir.join("logs");
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let _ = fs::rename(dir.join("session.log"), dir.join("previous.log"));
    let _ = fs::remove_file(dir.join("session.1.log"));
    let Some(mut file) = create(&dir) else {
        return;
    };
    let mut bytes = 0;
    for line in backlog {
        if writeln!(file, "{line}").is_ok() {
            bytes += line.len() as u64 + 1;
        }
    }
    // What the last run of this process still had waiting belongs to the old file.
    flush();
    if let Ok(mut known) = DIR.lock() {
        *known = Some(dir.clone());
    }
    if let Ok(mut sink) = SINK.lock() {
        *sink = Some(Sink { file, dir, bytes });
    }
}

pub(crate) fn is_open() -> bool {
    DIR.lock().is_ok_and(|dir| dir.is_some())
}

/// Never waits for the storage.
pub(crate) fn append(line: &str) {
    if !is_open() {
        return;
    }
    let Some(writer) = writer() else {
        return;
    };
    if WAITING.fetch_add(1, Ordering::Relaxed) >= WAITING_LIMIT
        || writer.send(Job::Line(line.to_owned())).is_err()
    {
        WAITING.fetch_sub(1, Ordering::Relaxed);
        MISSED.fetch_add(1, Ordering::Relaxed);
    }
}

fn flush() {
    flush_within(FLUSH_LIMIT);
}

/// Waits, not for long, until the lines so far are in the file.
pub fn flush_within(limit: Duration) {
    let (done, written) = channel();
    if writer().is_some_and(|writer| writer.send(Job::Flush(done)).is_ok()) {
        let _ = written.recv_timeout(limit);
    }
}

fn write(text: &str) {
    if text.is_empty() {
        return;
    }
    let Ok(mut guard) = SINK.lock() else {
        return;
    };
    let Some(sink) = guard.as_mut() else {
        return;
    };
    if sink.bytes > FILE_LIMIT {
        let _ = fs::rename(sink.dir.join("session.log"), sink.dir.join("session.1.log"));
        let Some(file) = create(&sink.dir) else {
            *guard = None;
            return;
        };
        sink.file = file;
        sink.bytes = 0;
    }
    if sink.file.write_all(text.as_bytes()).is_ok() {
        sink.bytes += text.len() as u64;
    }
}

fn tail(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL)))
        .ok()?;
    let mut buffer = Vec::new();
    file.read_to_end(&mut buffer).ok()?;
    Some(buffer)
}

pub(crate) fn attachments(fallback: &[String]) -> Vec<(String, Vec<u8>)> {
    let dir = DIR.lock().ok().and_then(|dir| dir.clone());
    let Some(dir) = dir else {
        return vec![("fluxa.log".to_owned(), fallback.join("\n").into_bytes())];
    };
    flush();
    let mut files = Vec::new();
    let mut session = tail(&dir.join("session.1.log")).unwrap_or_default();
    session.extend(tail(&dir.join("session.log")).unwrap_or_default());
    files.push(("fluxa.log".to_owned(), session));
    if let Some(previous) = tail(&dir.join("previous.log")) {
        files.push(("fluxa-previous-session.log".to_owned(), previous));
    }
    files
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    fn label(self) -> &'static str {
        match self {
            Level::Debug => "DEBUG",
            Level::Info => "INFO ",
            Level::Warn => "WARN ",
            Level::Error => "ERROR",
        }
    }
}

pub(crate) fn format(level: Level, target: &str, message: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() % 86_400;
    format!(
        "{:02}:{:02}:{:02}.{:03} {} {}: {}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
        now.subsec_millis(),
        level.label(),
        target,
        message
    )
}

pub(crate) fn pending(
    level: sentry::Level,
    message: &str,
    tags: &[(&str, &str)],
    extras: &[(&str, &str)],
    log: Vec<String>,
) -> Pending {
    let owned = |pairs: &[(&str, &str)]| {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    };
    Pending {
        level,
        message: message.to_owned(),
        tags: owned(tags),
        extras: owned(extras),
        files: attachments(&log),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_log_keeps_backlog_and_rotates_previous_run() {
        let dir = std::env::temp_dir().join(format!("fluxa-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        open(&dir, &["early".to_owned()]);
        append("first run");
        open(&dir, &["again".to_owned()]);
        append("second run");
        let files = attachments(&[]);
        let session = String::from_utf8(files[0].1.clone()).unwrap();
        let previous = String::from_utf8(files[1].1.clone()).unwrap();
        assert_eq!(session, "again\nsecond run\n");
        assert_eq!(previous, "early\nfirst run\n");

        // While the storage stands still (the writing thread holds SINK in its
        // write), a line costs its thread nothing, and order is kept.
        let still = SINK.lock().unwrap();
        let began = std::time::Instant::now();
        for n in 0..200 {
            append(&format!("line {n}"));
        }
        assert!(began.elapsed() < Duration::from_millis(100));
        // Closing the app waits for it only so long.
        let began = std::time::Instant::now();
        flush_within(Duration::from_millis(150));
        assert!(began.elapsed() < Duration::from_millis(250));
        drop(still);
        let session = String::from_utf8(attachments(&[])[0].1.clone()).unwrap();
        let wanted: String = (0..200).map(|n| format!("line {n}\n")).collect();
        assert_eq!(session, format!("again\nsecond run\n{wanted}"));
        let _ = fs::remove_dir_all(&dir);
    }
}
