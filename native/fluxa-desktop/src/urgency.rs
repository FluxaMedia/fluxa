const UI_NICE: i32 = -10;
const SLICE_NS: u64 = 100_000;

pub fn raise_ui_thread() {
    let own = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
    for nice in [own.min(UI_NICE), own] {
        let wanted = libc::sched_attr {
            size: size_of::<libc::sched_attr>() as u32,
            sched_policy: libc::SCHED_OTHER as u32,
            sched_flags: libc::SCHED_FLAG_RESET_ON_FORK as u64,
            sched_nice: nice,
            sched_priority: 0,
            sched_runtime: SLICE_NS,
            sched_deadline: 0,
            sched_period: 0,
        };
        if unsafe { libc::syscall(libc::SYS_sched_setattr, 0, &wanted, 0) } == 0 {
            return;
        }
    }
}
