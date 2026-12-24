//! Says what everybody waits for while a frame of the UI stands still: one line per
//! thread that matters, from /proc. A thread in D with page faults waits for swapped-out
//! memory, two threads in futex at the same address wait for the same lock.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

const LOOKS_MS: [u128; 3] = [300, 1000, 3000];
const BETWEEN: Duration = Duration::from_millis(100);
/// Always shown, whatever they do (the kernel cuts names at 15 letters).
const OURS: [&str; 5] = ["fluxa-present", "mpv-draw", "mpv-ask", "video-path", "core"];

static FRAME: AtomicU32 = AtomicU32::new(0);
static MAIN: AtomicI32 = AtomicI32::new(0);

/// Around each frame, on the thread of the UI. Odd while one is being made.
pub fn frame() {
    if MAIN.load(Relaxed) == 0 {
        MAIN.store(unsafe { libc::syscall(libc::SYS_gettid) } as i32, Relaxed);
    }
    FRAME.fetch_add(1, Relaxed);
}

/// Processor time of the calling thread.
pub fn thread_cpu() -> Duration {
    let mut at = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut at) };
    Duration::new(at.tv_sec as u64, at.tv_nsec as u32)
}

pub fn start() {
    let _ = std::thread::Builder::new().name("fluxa-stall".into()).spawn(|| {
        let (mut seen, mut since, mut looks) = (0, Instant::now(), 0);
        loop {
            std::thread::sleep(BETWEEN);
            let now = FRAME.load(Relaxed);
            if now != seen {
                (seen, since, looks) = (now, Instant::now(), 0);
            }
            let stood = since.elapsed().as_millis();
            if now % 2 == 1 && looks < LOOKS_MS.len() && stood >= LOOKS_MS[looks] {
                looks += 1;
                tell(stood);
            }
        }
    });
}

#[derive(Debug, PartialEq)]
struct Task {
    name: String,
    state: char,
    faults: u64,
    ticks: u64,
}

/// Name, state, page faults that read storage or swap, processor time in 10 ms.
fn task(stat: &str) -> Option<Task> {
    let (head, rest) = stat.rsplit_once(')')?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let number = |at: usize| fields.get(at)?.parse::<u64>().ok();
    Some(Task {
        name: head.split_once('(')?.1.to_owned(),
        state: fields.first()?.chars().next()?,
        faults: number(9)?,
        ticks: number(11)? + number(12)?,
    })
}

fn tasks() -> BTreeMap<i32, Task> {
    let entries = std::fs::read_dir("/proc/self/task").into_iter().flatten().flatten();
    entries
        .filter_map(|entry| {
            let tid = entry.file_name().to_str()?.parse().ok()?;
            Some((tid, task(&std::fs::read_to_string(entry.path().join("stat")).ok()?)?))
        })
        .collect()
}

fn number(path: &str, key: &str) -> u64 {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}

fn tell(stood: u128) {
    let swapped_in = || number("/proc/vmstat", "pswpin ");
    let (before, pages) = (tasks(), swapped_in());
    std::thread::sleep(BETWEEN);
    let after = tasks();
    eprintln!(
        "stall: the UI stands still for {stood} ms | {} MB free, {} MB of Fluxa swapped out, the TV read {} pages back in 0.1 s",
        number("/proc/meminfo", "MemAvailable:") / 1024,
        number("/proc/self/status", "VmSwap:") / 1024,
        swapped_in().saturating_sub(pages),
    );
    let main = MAIN.load(Relaxed);
    for (tid, now) in &after {
        let (faults, ticks) = before
            .get(tid)
            .map_or((0, 0), |old| (now.faults.saturating_sub(old.faults), now.ticks.saturating_sub(old.ticks)));
        if *tid != main && !OURS.contains(&now.name.as_str()) && now.state != 'D' && faults == 0 && ticks < 3 {
            continue;
        }
        let read = |what: &str| {
            let text = std::fs::read_to_string(format!("/proc/self/task/{tid}/{what}"));
            text.map_or("?".into(), |text| text.trim().to_owned())
        };
        // The call's number, its first argument (the lock, for futex: 240) and where it was made.
        let call = read("syscall");
        let call: Vec<&str> = call.split_whitespace().collect();
        eprintln!(
            "stall: {}{}: {} in {}, call {} {} | {faults} pages from swap or storage, {} ms of processor in 0.1 s",
            now.name,
            if *tid == main { " (UI)" } else { "" },
            now.state,
            read("wchan"),
            call.first().unwrap_or(&"?"),
            call.get(1).unwrap_or(&""),
            ticks * 10,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Task, task};

    #[test]
    fn reads_a_name_with_brackets() {
        let stat = "12 (a (b) c) D 1 1 1 0 -1 4 100 0 7 0 20 3 0 0 20 0 9 0 5 6 7";
        let wanted = Task { name: "a (b) c".into(), state: 'D', faults: 7, ticks: 23 };
        assert_eq!(task(stat), Some(wanted));
    }
}
