//! CPU tests for Hi10P, which the TV decodes on its CPU:
//! - what the CPU is and how fast it runs (once at start, and the clock of
//!   each core in the 10 s load line),
//! - Tizen's CPU boosting for the decoder's threads (documented as needing the
//!   partner privilege, which Fluxa's certificate cannot declare; the log
//!   shows whether Tizen accepts the call anyway), and a lower priority for
//!   picture loading, while the "Hi10P CPU boost" setting is on,
//! - whether Tizen's own picture buffers (tbm) are fast for the CPU to read,
//!   which decides whether the decoder could write straight into buffers the
//!   GPU reads (zero-copy).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{c_int, c_void};
use std::time::{Duration, Instant};

pub fn start() {
    let _ = std::thread::Builder::new()
        .name("fluxa-cpu".into())
        .spawn(|| {
            describe();
            probe_tbm();
            boost_loop();
        });
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|text| text.trim().to_owned())
}

fn cpus() -> usize {
    (0..16)
        .take_while(|n| std::path::Path::new(&format!("/sys/devices/system/cpu/cpu{n}")).exists())
        .count()
        .max(1)
}

fn describe() {
    let info = read("/proc/cpuinfo").unwrap_or_default();
    let mut seen = BTreeSet::new();
    for line in info.lines() {
        let key = line.split(':').next().unwrap_or("").trim();
        if matches!(key, "model name" | "Hardware" | "CPU implementer" | "CPU part" | "CPU variant" | "Features")
            && seen.insert(line.trim().to_owned())
        {
            eprintln!("cpu info: {}", line.trim());
        }
    }
    for n in 0..cpus() {
        let base = format!("/sys/devices/system/cpu/cpu{n}/cpufreq");
        let get = |name: &str| read(&format!("{base}/{name}")).unwrap_or_else(|| "-".into());
        eprintln!(
            "cpu{n}: governor {}, min {} max {} kHz (hardware max {}), steps {}",
            get("scaling_governor"),
            get("scaling_min_freq"),
            get("scaling_max_freq"),
            get("cpuinfo_max_freq"),
            get("scaling_available_frequencies"),
        );
    }
    eprintln!("cpu cgroup: {}", read("/proc/self/cgroup").unwrap_or_default().replace('\n', " | "));
    for path in [
        "/sys/fs/cgroup/cpu/cpu.cfs_quota_us",
        "/sys/fs/cgroup/cpu/cpu.cfs_period_us",
        "/sys/fs/cgroup/cpu/cpu.shares",
        "/sys/fs/cgroup/cpu.max",
        "/sys/fs/cgroup/cpu.weight",
    ] {
        if let Some(value) = read(path) {
            eprintln!("cpu cgroup: {path} = {value}");
        }
    }
}

/// Clock of each core in MHz and the hottest thermal zone, for the 10 s line.
pub fn clocks() -> String {
    let mhz: Vec<String> = (0..cpus())
        .map(|n| {
            read(&format!("/sys/devices/system/cpu/cpu{n}/cpufreq/scaling_cur_freq"))
                .and_then(|khz| khz.parse::<u64>().ok())
                .map(|khz| (khz / 1000).to_string())
                .unwrap_or_else(|| "-".into())
        })
        .collect();
    let hottest = (0..16)
        .filter_map(|n| read(&format!("/sys/class/thermal/thermal_zone{n}/temp"))?.parse::<i64>().ok())
        .max();
    let mut text = format!(" | cpu MHz {}", mhz.join("/"));
    if let Some(temp) = hottest {
        text.push_str(&format!(", hottest {:.0} C", temp as f64 / 1000.0));
    }
    text
}

#[repr(C)]
struct ResourcePid {
    pid: c_int,
    tid: *mut c_int,
    tid_count: c_int,
}

type SetBoost = unsafe extern "C" fn(ResourcePid, c_int, c_int, c_int) -> c_int;
type ClearBoost = unsafe extern "C" fn(ResourcePid) -> c_int;

/// The decoder's threads: FFmpeg's frame threads and mpv's decoder thread.
fn is_decoder(name: &str) -> bool {
    name.starts_with("av:") || name == "dec/video"
}

/// Work that can wait while the decoder needs the CPU: posters, effects,
/// thumbnails and Discord presence.
fn is_background(name: &str) -> bool {
    matches!(name, "fluxa-artwork" | "fluxa-effects" | "thumbnail" | "fluxa-discord" | "fluxa-projector")
}

fn threads() -> Vec<(c_int, String)> {
    let Ok(entries) = std::fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let tid = entry.file_name().to_str()?.parse::<c_int>().ok()?;
            let name = read(&format!("/proc/self/task/{tid}/comm"))?;
            Some((tid, name))
        })
        .collect()
}

/// Policy, priority and nice of a thread, from /proc.
fn sched(tid: c_int) -> String {
    let Some(stat) = read(&format!("/proc/self/task/{tid}/stat")) else {
        return "?".into();
    };
    let Some(close) = stat.rfind(')') else {
        return "?".into();
    };
    let fields: Vec<&str> = stat[close + 1..].split_whitespace().collect();
    // After the name: state is field 3, priority 18, nice 19, policy 41.
    let at = |n: usize| fields.get(n - 3).copied().unwrap_or("?");
    format!("policy {} prio {} nice {}", at(41), at(18), at(19))
}

fn level(setting: &str) -> c_int {
    match setting {
        "strong" => 1,
        "medium" => 2,
        "weak" => 3,
        _ => 0,
    }
}

#[cfg(target_os = "linux")]
unsafe extern "C" {
    /// Back to ordinary priority with every thread but those that show pictures.
    fn fluxa_calm_the_rest() -> c_int;
}

fn boost_loop() {
    let library = unsafe { libloading::Library::new("libcapi-system-resource.so.1") };
    let functions = library.as_ref().ok().and_then(|library| unsafe {
        Some((
            *library.get::<SetBoost>(b"resource_set_cpu_boosting\0").ok()?,
            *library.get::<ClearBoost>(b"resource_clear_cpu_boosting\0").ok()?,
        ))
    });
    if functions.is_none() {
        eprintln!("cpu boost: Tizen's CPU boosting is not available");
    }
    let pid = std::process::id() as c_int;
    let mut boosted: BTreeSet<c_int> = BTreeSet::new();
    let mut lowered: BTreeSet<c_int> = BTreeSet::new();
    let mut current = 0;
    // Scheduling of one boosted thread 5 s after boosting, to see what Tizen did.
    let mut recheck: Option<(Instant, c_int)> = None;
    let mut usage = ThreadUsage::default();
    loop {
        std::thread::sleep(Duration::from_secs(2));
        usage.tick();
        unsafe { fluxa_calm_the_rest() };
        let wanted = level(&std::env::var("FLUXA_CPU_BOOST").unwrap_or_default());
        let list = threads();
        let live: BTreeSet<c_int> = list.iter().map(|(tid, _)| *tid).collect();
        boosted.retain(|tid| live.contains(tid));
        lowered.retain(|tid| live.contains(tid));
        if let Some((set, clear)) = functions {
            if wanted != current && !boosted.is_empty() {
                let mut tids: Vec<c_int> = boosted.iter().copied().collect();
                let rc = unsafe { clear(ResourcePid { pid, tid: tids.as_mut_ptr(), tid_count: tids.len() as c_int }) };
                eprintln!("cpu boost: cleared on {} threads: {rc}", tids.len());
                boosted.clear();
            }
            current = wanted;
            if wanted != 0 {
                let mut new: Vec<c_int> = list
                    .iter()
                    .filter(|(tid, name)| is_decoder(name) && !boosted.contains(tid))
                    .map(|(tid, _)| *tid)
                    .collect();
                if !new.is_empty() {
                    let rc = unsafe {
                        set(ResourcePid { pid, tid: new.as_mut_ptr(), tid_count: new.len() as c_int }, wanted, 0, -1)
                    };
                    boosted.extend(new.iter().copied());
                    let first = new[0];
                    recheck = Some((Instant::now() + Duration::from_secs(5), first));
                    eprintln!(
                        "cpu boost: level {wanted} on {} decoder threads: {rc}; first is now {}",
                        new.len(),
                        sched(first)
                    );
                }
            }
        }
        if let Some((at, tid)) = recheck
            && Instant::now() >= at
        {
            eprintln!("cpu boost: 5 s later a decoder thread has {}", sched(tid));
            recheck = None;
        }
        // Lower priority (nice 5) for picture loading while boosting; back to
        // 0 when the setting is off. Raising nice needs no privilege.
        let nice = if wanted != 0 { 5 } else { 0 };
        for (tid, name) in &list {
            if !is_background(name) {
                continue;
            }
            let is_low = lowered.contains(tid);
            if (nice == 5) != is_low {
                let rc = unsafe { libc::setpriority(libc::PRIO_PROCESS, *tid as libc::id_t, nice) };
                if rc == 0 {
                    if nice == 5 {
                        lowered.insert(*tid);
                    } else {
                        lowered.remove(tid);
                    }
                }
            }
        }
    }
}

const fn fourcc(code: &[u8; 4]) -> u32 {
    (code[0] as u32) | (code[1] as u32) << 8 | (code[2] as u32) << 16 | (code[3] as u32) << 24
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TbmPlane {
    ptr: *mut u8,
    size: u32,
    offset: u32,
    stride: u32,
    reserved: [c_int; 3],
}

#[repr(C)]
struct TbmInfo {
    width: u32,
    height: u32,
    format: u32,
    bpp: u32,
    size: u32,
    num_planes: u32,
    planes: [TbmPlane; 4],
    // Room in case the TV's libtbm fills a bigger struct than the public header.
    spare: [u8; 1024],
}

type TbmCreate = unsafe extern "C" fn(c_int, c_int, u32, c_int) -> *mut c_void;
type TbmMap = unsafe extern "C" fn(*mut c_void, c_int, *mut TbmInfo) -> c_int;
type TbmUnmap = unsafe extern "C" fn(*mut c_void) -> c_int;
type TbmDestroy = unsafe extern "C" fn(*mut c_void) -> c_int;

/// MB/s for writing then reading `bytes` at `ptr`, with a checksum so the
/// reads are not optimised away.
fn speed(ptr: *mut u8, bytes: usize) -> (f64, f64) {
    let words = bytes / 8;
    let data = ptr.cast::<u64>();
    let start = Instant::now();
    for _ in 0..4 {
        for n in 0..words {
            unsafe { data.add(n).write_volatile(n as u64) };
        }
    }
    let write = start.elapsed().as_secs_f64();
    let start = Instant::now();
    let mut sum = 0u64;
    for _ in 0..4 {
        for n in 0..words {
            sum = sum.wrapping_add(unsafe { data.add(n).read_volatile() });
        }
    }
    let read = start.elapsed().as_secs_f64();
    std::hint::black_box(sum);
    let mb = (bytes * 4) as f64 / 1e6;
    (mb / write, mb / read)
}

fn probe_tbm() {
    const W: c_int = 1920;
    const H: c_int = 1080;
    let bytes = (W * H * 2) as usize;
    let mut heap = vec![0u8; bytes];
    let (w, r) = speed(heap.as_mut_ptr(), bytes);
    eprintln!("zero-copy probe: normal memory: write {w:.0} MB/s, read {r:.0} MB/s");
    for device in ["/dev/dma_heap/system", "/dev/dma_heap/linux,cma", "/dev/ion", "/dev/dri/card0", "/dev/dri/renderD128"] {
        let ok = std::fs::OpenOptions::new().read(true).write(true).open(device);
        eprintln!(
            "zero-copy probe: {device}: {}",
            match ok {
                Ok(_) => "opens".to_owned(),
                Err(error) => error.to_string(),
            }
        );
    }
    let Ok(library) = (unsafe { libloading::Library::new("libtbm.so.1") }) else {
        eprintln!("zero-copy probe: libtbm.so.1 not loadable");
        return;
    };
    let (Ok(create), Ok(map), Ok(unmap), Ok(destroy)) = (unsafe {
        (
            library.get::<TbmCreate>(b"tbm_surface_internal_create_with_flags\0"),
            library.get::<TbmMap>(b"tbm_surface_map\0"),
            library.get::<TbmUnmap>(b"tbm_surface_unmap\0"),
            library.get::<TbmDestroy>(b"tbm_surface_destroy\0"),
        )
    }) else {
        eprintln!("zero-copy probe: libtbm lacks the surface functions");
        return;
    };
    // Which formats the buffer manager offers; some backends need it set up first.
    type QueryFormats = unsafe extern "C" fn(*mut *mut u32, *mut u32) -> c_int;
    type BufmgrInit = unsafe extern "C" fn(c_int) -> *mut c_void;
    if let Ok(init) = unsafe { library.get::<BufmgrInit>(b"tbm_bufmgr_init\0") } {
        let bufmgr = unsafe { init(-1) };
        eprintln!("zero-copy probe: tbm_bufmgr_init: {}", if bufmgr.is_null() { "failed" } else { "ok" });
    }
    if let Ok(query) = unsafe { library.get::<QueryFormats>(b"tbm_surface_query_formats\0") } {
        let (mut list, mut count) = (std::ptr::null_mut::<u32>(), 0u32);
        let rc = unsafe { query(&mut list, &mut count) };
        let names: Vec<String> = (0..count as usize)
            .map(|n| {
                let code = unsafe { *list.add(n) };
                String::from_utf8_lossy(&code.to_le_bytes()).into_owned()
            })
            .collect();
        eprintln!("zero-copy probe: tbm formats ({rc}): {}", names.join(" "));
    }
    // TBM_BO_DEFAULT 0, TBM_BO_SCANOUT 1, TBM_BO_NONCACHABLE 2, TBM_BO_WC 4.
    for (code, flags, label) in [
        (b"GR88", 0, "default"),
        (b"GR88", 2, "non-cachable"),
        (b"R8  ", 0, "default"),
        (b"AR24", 0, "default"),
        (b"AR24", 2, "non-cachable"),
        (b"NV12", 0, "default"),
    ] {
        let format = String::from_utf8_lossy(code).trim().to_owned();
        let surface = unsafe { create(W, H, fourcc(code), flags) };
        if surface.is_null() {
            eprintln!("zero-copy probe: tbm {label} {format} 1920x1080: not created");
            continue;
        }
        let mut info: TbmInfo = unsafe { std::mem::zeroed() };
        // TBM_SURF_OPTION_READ 1 | TBM_SURF_OPTION_WRITE 2.
        let rc = unsafe { map(surface, 3, &mut info) };
        if rc == 0 && !info.planes[0].ptr.is_null() {
            let size = (info.planes[0].stride as usize * H as usize).min(info.planes[0].size as usize);
            let (w, r) = speed(info.planes[0].ptr, size.min(bytes));
            eprintln!(
                "zero-copy probe: tbm {label} {format} 1920x1080 (stride {}): write {w:.0} MB/s, read {r:.0} MB/s",
                info.planes[0].stride
            );
            unsafe { unmap(surface) };
        } else {
            eprintln!("zero-copy probe: tbm {label}: map failed {rc}");
        }
        unsafe { destroy(surface) };
    }
}

/// CPU time of each thread every 10 s, grouped by name (FFmpeg's decoder
/// threads av:* together), to see where Fluxa's CPU goes during playback.
#[derive(Default)]
struct ThreadUsage {
    last: HashMap<c_int, (String, u64)>,
    since: Option<Instant>,
}

impl ThreadUsage {
    fn tick(&mut self) {
        let since = *self.since.get_or_insert_with(Instant::now);
        if since.elapsed() < Duration::from_secs(10) && !self.last.is_empty() {
            return;
        }
        let mut now: HashMap<c_int, (String, u64)> = HashMap::new();
        for (tid, name) in threads() {
            let Some(stat) = read(&format!("/proc/self/task/{tid}/stat")) else {
                continue;
            };
            let Some(close) = stat.rfind(')') else {
                continue;
            };
            let fields: Vec<&str> = stat[close + 1..].split_whitespace().collect();
            // After the name: utime is field 14, stime 15.
            let ticks = fields.get(11).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0)
                + fields.get(12).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            now.insert(tid, (name, ticks));
        }
        if !self.last.is_empty() {
            let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
            let span = since.elapsed().as_secs_f64();
            let mut groups: BTreeMap<String, f64> = BTreeMap::new();
            for (tid, (name, ticks)) in &now {
                let before = self.last.get(tid).map(|(_, t)| *t).unwrap_or(0);
                let group = if name.starts_with("av:") { "av:* (decoder)".to_owned() } else { name.clone() };
                *groups.entry(group).or_default() += ticks.saturating_sub(before) as f64 / hz / span * 100.0;
            }
            let mut list: Vec<(String, f64)> = groups.into_iter().filter(|(_, pct)| *pct >= 1.0).collect();
            list.sort_by(|a, b| b.1.total_cmp(&a.1));
            let text: Vec<String> = list.iter().take(12).map(|(name, pct)| format!("{name} {pct:.0}%")).collect();
            if !text.is_empty() {
                eprintln!("threads 10s: {}", text.join(", "));
            }
        }
        self.last = now;
        self.since = Some(Instant::now());
    }
}
