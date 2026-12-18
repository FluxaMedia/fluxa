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
        eprintln!("{line}");
        loads.clear();
        since = Instant::now();
        (last_cpu, last_own) = (now_cpu, now_own);
    }
}
