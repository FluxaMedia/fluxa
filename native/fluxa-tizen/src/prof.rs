use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering::Relaxed};

const DEPTH: usize = 24;
const SLOTS: usize = 1 << 14;

static SAMPLES: [AtomicU32; SLOTS * DEPTH] = [const { AtomicU32::new(0) }; SLOTS * DEPTH];
static WRITTEN: AtomicUsize = AtomicUsize::new(0);
static TARGET: AtomicI32 = AtomicI32::new(0);
static IN_FRAME: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicU32 = AtomicU32::new(0);

fn now_ms() -> u32 {
    let mut at = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut at) };
    (at.tv_sec as u32)
        .wrapping_mul(1000)
        .wrapping_add((at.tv_nsec / 1_000_000) as u32)
}

pub fn frame(active: bool) {
    if TARGET.load(Relaxed) == 0 {
        TARGET.store(unsafe { libc::syscall(libc::SYS_gettid) } as i32, Relaxed);
    }
    if active {
        STARTED.store(now_ms(), Relaxed);
    }
    IN_FRAME.store(active, Relaxed);
}

#[cfg(target_arch = "arm")]
unsafe fn registers(context: *mut libc::c_void) -> [usize; 4] {
    let regs = unsafe { &(*(context as *const libc::ucontext_t)).uc_mcontext };
    [
        regs.arm_pc as usize,
        regs.arm_lr as usize,
        regs.arm_sp as usize,
        regs.arm_fp as usize,
    ]
}

#[cfg(not(target_arch = "arm"))]
unsafe fn registers(_: *mut libc::c_void) -> [usize; 4] {
    [0; 4]
}

unsafe extern "C" fn sample(_: libc::c_int, _: *mut libc::siginfo_t, context: *mut libc::c_void) {
    let [pc, lr, sp, mut fp] = unsafe { registers(context) };
    let slot = WRITTEN.fetch_add(1, Relaxed) % SLOTS * DEPTH;
    let into = now_ms().wrapping_sub(STARTED.load(Relaxed));
    let row = &SAMPLES[slot..slot + DEPTH];
    row[0].store(pc as u32, Relaxed);
    row[1].store(lr as u32, Relaxed);
    row[DEPTH - 1].store(into, Relaxed);
    let mut at = 2;
    while at < DEPTH - 1 && fp > sp && fp - sp < (1 << 20) && fp % 4 == 0 {
        let (next, ret) = unsafe {
            (
                std::ptr::read_volatile(fp as *const usize),
                std::ptr::read_volatile((fp + 4) as *const usize),
            )
        };
        row[at].store(ret as u32, Relaxed);
        at += 1;
        if next <= fp {
            break;
        }
        fp = next;
    }
    for entry in &row[at..DEPTH - 1] {
        entry.store(0, Relaxed);
    }
}

pub fn start() {
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = sample as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
        libc::sigaction(libc::SIGPROF, &action, std::ptr::null_mut());
    }
    std::thread::spawn(|| {
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        let found = unsafe { libc::dladdr(start as *const libc::c_void, &mut info) };
        let base = info.dli_fbase as usize;
        let pid = unsafe { libc::getpid() };
        let mut dumped = 0;
        let mut ticks = 0u32;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(1));
            let target = TARGET.load(Relaxed);
            if target != 0 && IN_FRAME.load(Relaxed) {
                unsafe { libc::syscall(libc::SYS_tgkill, pid, target, libc::SIGPROF) };
            }
            ticks += 1;
            if ticks % 4000 != 0 {
                continue;
            }
            if dumped == 0 {
                eprintln!(
                    "PROFBASE found={found} base={base:x} start={:x}",
                    start as usize
                );
                if let Ok(maps) = std::fs::read_to_string("/proc/self/maps") {
                    for line in maps.lines().filter(|line| line.contains("r-xp")) {
                        eprintln!("PROFMAP {line}");
                    }
                }
            }
            let written = WRITTEN.load(Relaxed);
            for index in dumped..written.min(dumped + SLOTS) {
                let row = &SAMPLES[index % SLOTS * DEPTH..][..DEPTH];
                let line: Vec<String> = row[..DEPTH - 1]
                    .iter()
                    .map(|entry| entry.load(Relaxed))
                    .take_while(|address| *address != 0)
                    .map(|address| format!("{address:x}"))
                    .collect();
                eprintln!("PROF t={} {}", row[DEPTH - 1].load(Relaxed), line.join(" "));
            }
            dumped = written;
        }
    });
}
