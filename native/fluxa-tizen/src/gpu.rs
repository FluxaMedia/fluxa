//! GPU and CPU load in fluxa.log every 10 s, to see how much room the TV's GPU
//! has during playback. The GPU load is the Mali driver's own reading for its
//! clock controller (updated every 20 ms), as a percentage of the GPU's
//! current clock; the TV does not show the clock itself.

use std::time::{Duration, Instant};

const LOAD: &str = "/sys/class/misc/mali0/device/dvfs_usage";
const EVERY: Duration = Duration::from_secs(10);

pub fn start() {
    if std::fs::read_to_string(LOAD).is_err() {
        eprintln!("gpu: {LOAD} is not readable, no GPU load in the log");
        return;
    }
    let _ = std::thread::Builder::new()
        .name("fluxa-gpu".into())
        .spawn(run);
}

/// Busy and total time of all cores, in clock ticks.
fn cpu() -> Option<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let times: Vec<u64> = stat
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .take(8)
        .filter_map(|v| v.parse().ok())
        .collect();
    if times.len() < 5 {
        return None;
    }
    let total: u64 = times.iter().sum();
    Some((total - times[3] - times[4], total))
}

/// This process's CPU time, in clock ticks.
fn own() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let fields: Vec<&str> = stat[stat.rfind(')')? + 1..].split_whitespace().collect();
    Some(fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?)
}

fn cores() -> u64 {
    std::fs::read_to_string("/proc/stat")
        .map(|stat| {
            stat.lines()
                .filter(|l| l.starts_with("cpu") && l.as_bytes().get(3).is_some_and(u8::is_ascii_digit))
                .count() as u64
        })
        .unwrap_or(1)
        .max(1)
}

fn run() {
    let cores = cores();
    let mut loads: Vec<u32> = Vec::with_capacity(600);
    let mut since = Instant::now();
    let (mut last_cpu, mut last_own) = (cpu(), own());
    loop {
        if let Some(load) = std::fs::read_to_string(LOAD)
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok())
        {
            loads.push(load);
        }
        std::thread::sleep(Duration::from_millis(20));
        if since.elapsed() < EVERY {
            continue;
        }
        let (now_cpu, now_own) = (cpu(), own());
        let mut line = String::from("gpu 10s:");
        if loads.is_empty() {
            line.push_str(" no load readings");
        } else {
            loads.sort_unstable();
            let at = |share: f64| loads[((loads.len() - 1) as f64 * share) as usize];
            let avg = loads.iter().map(|&v| v as u64).sum::<u64>() / loads.len() as u64;
            let full = loads.iter().filter(|&&v| v >= 90).count() * 100 / loads.len();
            line.push_str(&format!(
                " load avg {avg}% p50 {}% p90 {}% max {}%, at 90% or more {full}% of the time ({} readings)",
                at(0.5),
                at(0.9),
                loads[loads.len() - 1],
                loads.len()
            ));
        }
        if let (Some((busy0, total0)), Some((busy1, total1))) = (last_cpu, now_cpu)
            && total1 > total0
        {
            let span = (total1 - total0) as f64;
            line.push_str(&format!(
                " | cpu: TV {:.0}% of {}",
                (busy1 - busy0) as f64 / span * 100.0 * cores as f64,
                cores * 100
            ));
            if let (Some(own0), Some(own1)) = (last_own, now_own) {
                line.push_str(&format!(
                    ", Fluxa {:.0}%",
                    own1.saturating_sub(own0) as f64 / (span / cores as f64) * 100.0
                ));
            }
        }
        line.push_str(&clock_settings());
        eprintln!("{line}");
        loads.clear();
        since = Instant::now();
        (last_cpu, last_own) = (now_cpu, now_own);
    }
}

/// The GPU and CPU clock settings Samsung's own services change around video
/// playback (fastvideo turns the GPU's clock scaling off, screend writes its
/// limit), since the GPU load above is relative to the current clock.
fn clock_settings() -> String {
    let read = |path: &str| {
        std::fs::read_to_string(path)
            .map(|text| {
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if text.is_empty() { "-".to_owned() } else { text }
            })
            .unwrap_or_else(|_| "?".to_owned())
    };
    let gpu = "/sys/devices/platform/soc/sdp_gpu";
    let cpu = "/sys/devices/system/cpu/cpu0/cpufreq";
    format!(
        " | gpu clock: scaling {}, limit {}..{}, throttle {}, status {} | cpu clock {} max {}",
        read(&format!("{gpu}/dvfs_on")),
        read(&format!("{gpu}/min_freq_limit")),
        read(&format!("{gpu}/max_freq_limit")),
        read(&format!("{gpu}/thermal_throttle_on")),
        read(&format!("{gpu}/gpu_status")),
        read(&format!("{cpu}/cpuinfo_cur_freq")),
        read(&format!("{cpu}/scaling_max_freq")),
    )
}

/// For the GPU load test setting: mpv user shaders that add 1 to 16 passes
/// over the full picture, each reading 16 neighbouring pixels the way a
/// deblocking filter does, to find how much GPU time is left while a video
/// plays. Written next to the log; mpv loads one with glsl-shaders.
pub fn write_load_shaders(data: &std::path::Path) {
    let dir = data.join("gpu-load");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let pass = |n: usize| {
        format!(
            "//!HOOK MAIN\n//!BIND HOOKED\n//!DESC GPU load test pass {n}\n\
             vec4 hook() {{\n    vec4 here = HOOKED_tex(HOOKED_pos);\n    vec4 sum = vec4(0.0);\n\
             \x20   for (int i = 0; i < 8; i++) {{\n\
             \x20       sum += HOOKED_texOff(vec2(float(i - 4), 0.0));\n\
             \x20       sum += HOOKED_texOff(vec2(0.0, float(i - 4)));\n    }}\n\
             \x20   return mix(here, sum / 16.0, 1.0 / 4096.0);\n}}\n\n"
        )
    };
    for count in [1, 2, 4, 8, 16] {
        let text: String = (1..=count).map(pass).collect();
        let _ = std::fs::write(dir.join(format!("load-{count}.glsl")), text);
    }
    // Plain full-picture copies (one read per pixel), to weigh what one
    // copy of the picture costs, such as the one into Fluxa's own texture.
    let copy = |n: usize| {
        format!(
            "//!HOOK MAIN\n//!BIND HOOKED\n//!DESC GPU load test copy {n}\n\
             vec4 hook() {{\n    return HOOKED_tex(HOOKED_pos) * (1.0 - 1.0 / 8192.0);\n}}\n\n"
        )
    };
    for count in [1, 2, 4] {
        let text: String = (1..=count).map(copy).collect();
        let _ = std::fs::write(dir.join(format!("load-c{count}.glsl")), text);
    }
    unsafe { std::env::set_var("FLUXA_GPU_LOAD_DIR", &dir) };
}
