//! `/cmd/memory?value=who`: which threads use the processor for 10 s, and where the
//! busiest of them is. For tests.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};

const SLOTS: usize = 6000;
const DEPTH: usize = 20;
static ROWS: [AtomicU32; SLOTS * DEPTH] = [const { AtomicU32::new(0) }; SLOTS * DEPTH];
static TAKEN: AtomicUsize = AtomicUsize::new(0);
static FROM: AtomicUsize = AtomicUsize::new(0);
static TO: AtomicUsize = AtomicUsize::new(0);

/// The place, and what on the stack looks like a return into this library.
#[cfg(target_arch = "arm")]
unsafe extern "C" fn sample(_: libc::c_int, _: *mut libc::siginfo_t, context: *mut libc::c_void) {
    let regs = unsafe { &(*(context as *const libc::ucontext_t)).uc_mcontext };
    let slot = TAKEN.fetch_add(1, Relaxed);
    if slot >= SLOTS {
        return;
    }
    let row = &ROWS[slot * DEPTH..][..DEPTH];
    row[0].store(regs.arm_pc as u32, Relaxed);
    row[1].store(regs.arm_lr as u32, Relaxed);
    let (from, to, sp) = (FROM.load(Relaxed), TO.load(Relaxed), regs.arm_sp as usize);
    let mut at = 2;
    for word in 0..700 {
        let value = unsafe { std::ptr::read_volatile((sp + word * 4) as *const usize) };
        if (from..to).contains(&value) {
            row[at].store(value as u32, Relaxed);
            at += 1;
            if at == DEPTH {
                break;
            }
        }
    }
}

fn ticks() -> HashMap<i32, (String, u64)> {
    let read = |path: String| std::fs::read_to_string(path).unwrap_or_default();
    std::fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let tid: i32 = entry.file_name().to_str()?.parse().ok()?;
            let stat = read(format!("/proc/self/task/{tid}/stat"));
            let (head, tail) = stat.rsplit_once(')')?;
            let at = |n: usize| tail.split_whitespace().nth(n).and_then(|v| v.parse::<u64>().ok());
            Some((tid, (head.split_once('(')?.1.to_owned(), at(11)? + at(12)?)))
        })
        .collect()
}

pub fn look() {
    std::thread::spawn(|| {
        let before = ticks();
        std::thread::sleep(std::time::Duration::from_secs(5));
        let mut used: Vec<(u64, i32, String)> = ticks()
            .into_iter()
            .map(|(tid, (name, now))| (now - before.get(&tid).map_or(0, |old| old.1).min(now), tid, name))
            .collect();
        used.sort_by(|a, b| b.cmp(a));
        let pid = unsafe { libc::getpid() };
        eprintln!("WHO threads {} pid {pid}: {}", used.len(), used.iter().take(14)
            .map(|(t, tid, name)| format!("{name}/{tid} {:.1}%", *t as f64 / 5.0)).collect::<Vec<_>>().join(", "));
        #[cfg(target_arch = "arm")]
        if let Some((_, tid, name)) = used.iter().find(|one| one.2.starts_with("DN_")) {
            places(pid, *tid, name);
        }
    });
}

#[cfg(target_arch = "arm")]
fn places(pid: i32, tid: i32, name: &str) {
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let here = places as *const () as usize;
    let range = |line: &str| {
        let (from, to) = line.split_whitespace().next()?.split_once('-')?;
        Some((usize::from_str_radix(from, 16).ok()?, usize::from_str_radix(to, 16).ok()?))
    };
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    unsafe { libc::dladdr(here as *const libc::c_void, &mut info) };
    for line in maps.lines().filter(|line| line.contains("r-xp")) {
        if let Some((from, to)) = range(line).filter(|(from, to)| (*from..*to).contains(&here)) {
            FROM.store(from, Relaxed);
            TO.store(to, Relaxed);
        }
        eprintln!("WHOMAP {line}");
    }
    eprintln!("WHOBASE {:x} thread {name}/{tid}", info.dli_fbase as usize);
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = sample as *const () as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
        libc::sigaction(libc::SIGPROF, &action, std::ptr::null_mut());
    }
    TAKEN.store(0, Relaxed);
    ROWS.iter().for_each(|entry| entry.store(0, Relaxed));
    let path = format!("/proc/self/task/{tid}/stat");
    let began = std::time::Instant::now();
    while began.elapsed().as_secs() < 5 {
        std::thread::sleep(std::time::Duration::from_millis(3));
        let running = std::fs::read_to_string(&path)
            .is_ok_and(|stat| stat.rsplit_once(')').is_some_and(|(_, tail)| tail.trim_start().starts_with('R')));
        if running {
            unsafe { libc::syscall(libc::SYS_tgkill, pid, tid, libc::SIGPROF) };
        }
    }
    let taken = TAKEN.load(Relaxed).min(SLOTS);
    eprintln!("WHO {taken} samples");
    for slot in 0..taken {
        let row: Vec<String> = ROWS[slot * DEPTH..][..DEPTH].iter().map(|entry| entry.load(Relaxed))
            .take_while(|place| *place != 0).map(|place| format!("{place:x}")).collect();
        eprintln!("WHOAT {}", row.join(" "));
    }
}
