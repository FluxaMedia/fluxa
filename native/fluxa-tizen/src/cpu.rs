//! The CPU during playback: keeps Tizen's real-time priority to the threads that show
//! pictures, and after trouble (log.rs) says every 10 s which threads were busy.

use std::collections::{BTreeMap, HashMap};
use std::ffi::c_int;
use std::time::{Duration, Instant};

pub fn start() {
    let _ = std::thread::Builder::new()
        .name("fluxa-cpu".into())
        .spawn(watch);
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

#[cfg(target_os = "linux")]
unsafe extern "C" {
    /// Back to ordinary priority with every thread but those that show pictures.
    fn fluxa_calm_the_rest() -> c_int;
}

fn watch() {
    let mut usage = ThreadUsage::default();
    loop {
        std::thread::sleep(Duration::from_secs(2));
        if crate::log::measure() {
            usage.tick();
        } else {
            usage = ThreadUsage::default();
        }
        unsafe { fluxa_calm_the_rest() };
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
