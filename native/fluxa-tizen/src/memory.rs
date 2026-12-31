fn swapped(smaps: &str) -> Vec<(usize, usize, u64)> {
    let mut found = Vec::new();
    let mut area = None;
    for line in smaps.lines() {
        let first = line.split_whitespace().next().unwrap_or_default();
        if let Some(kb) = line.strip_prefix("Swap:") {
            let kb: u64 = kb
                .split_whitespace()
                .next()
                .and_then(|kb| kb.parse().ok())
                .unwrap_or(0);
            if let (Some((start, len)), 1..) = (area, kb) {
                found.push((start, len, kb));
            }
        } else if let Some((start, end)) = first.split_once('-').filter(|_| !first.ends_with(':')) {
            area = usize::from_str_radix(start, 16)
                .ok()
                .zip(usize::from_str_radix(end, 16).ok())
                .map(|(start, end)| (start, end.saturating_sub(start)));
        }
    }
    found
}

fn fitting(mut areas: Vec<(usize, usize, u64)>, mut room: u64) -> Vec<(usize, usize, u64)> {
    areas.sort_by_key(|area| area.2);
    areas.retain(|area| {
        let fits = area.2 <= room;
        room = if fits { room - area.2 } else { 0 };
        fits
    });
    areas
}

#[cfg(target_os = "linux")]
pub(crate) fn on_key() {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let Ok(mut last) = LAST.lock() else { return };
    let idle = last
        .replace(Instant::now())
        .is_some_and(|last| last.elapsed() > Duration::from_secs(30));
    if idle {
        bring_back(true);
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn bring_back(all: bool) {
    use std::time::Instant;
    let _ = std::thread::Builder::new().name("memory-back".into()).spawn(move || {
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let kb: u64 = status
            .lines()
            .find_map(|line| line.strip_prefix("VmSwap:"))
            .and_then(|kb| kb.split_whitespace().next()?.parse().ok())
            .unwrap_or(0);
        if kb < 8 * 1024 {
            return;
        }
        let began = Instant::now();
        let areas = swapped(&std::fs::read_to_string("/proc/self/smaps").unwrap_or_default());
        let read = began.elapsed().as_millis();
        let info = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let field = |name: &str| -> u64 {
            info.lines()
                .find_map(|line| line.strip_prefix(name))
                .and_then(|kb| kb.split_whitespace().next()?.parse().ok())
                .unwrap_or(0)
        };
        let (free, spare) = (field("MemAvailable:"), field("MemTotal:") / 12);
        let areas = if all { areas } else { fitting(areas, free.saturating_sub(spare)) };
        for (start, len, _) in &areas {
            unsafe { libc::madvise(*start as *mut _, *len, libc::MADV_WILLNEED) };
        }
        eprintln!(
            "memory: the TV had swapped out {} MB, {} MB in {} areas brought back in {} ms ({read} ms to find them), {} MB free before",
            kb / 1024, areas.iter().map(|area| area.2).sum::<u64>() / 1024, areas.len(),
            began.elapsed().as_millis(), free / 1024
        );
    });
}

#[cfg(test)]
mod tests {
    use super::{fitting, swapped};

    #[test]
    fn brings_back_only_what_fits() {
        let areas = vec![(1, 1, 50), (2, 1, 10), (3, 1, 30)];
        assert_eq!(fitting(areas.clone(), 45), [(2, 1, 10), (3, 1, 30)]);
        assert_eq!(fitting(areas.clone(), 90).len(), 3);
        assert!(fitting(areas, 0).is_empty());
    }

    #[test]
    fn finds_swapped_areas() {
        let text = "a000-b000 rw-p 00000000 00:00 0 \nRss:   100 kB\nSwap:   0 kB\nSwapPss: 0 kB\n\
            b000-d000 rw-p 00000000 00:00 0          [heap]\nSwap:   30 kB\nVmFlags: rd wr\n";
        assert_eq!(swapped(text), [(0xb000, 0x2000, 30)]);
    }
}
