//! `/cmd/memory`: what this process holds, by kind, and how much of it is freed
//! memory that the C library keeps. `?value=trim` then gives that back to the TV and
//! measures again. For tests: reading the maps takes a moment.

use std::collections::BTreeMap;

/// Which kind a mapping belongs to, by its name in /proc/self/smaps.
fn kind(name: &str) -> &'static str {
    match name {
        "" => "unnamed",
        "[heap]" => "C heap",
        _ if name.starts_with("[stack") => "stacks",
        _ if name.starts_with("[anon:") => "named by its owner",
        _ if name.contains("mali") => "graphics driver",
        _ if name.contains("tbm") || name.contains("dmabuf") || name.contains("/dev/dri") => "shared pictures",
        _ if name.contains(".so") => "libraries",
        _ => "other files",
    }
}

/// Resident kB per kind, from the text of /proc/self/smaps.
fn by_kind(smaps: &str) -> BTreeMap<&'static str, u64> {
    let mut sums = BTreeMap::new();
    let mut current = "unnamed";
    for line in smaps.lines() {
        if let Some(rss) = line.strip_prefix("Rss:") {
            let kb: u64 = rss.split_whitespace().next().and_then(|kb| kb.parse().ok()).unwrap_or(0);
            *sums.entry(current).or_insert(0) += kb;
        } else if line.split_whitespace().next().is_some_and(|first| first.contains('-') && !first.ends_with(':')) {
            current = kind(line.split_whitespace().skip(5).collect::<Vec<_>>().join(" ").as_str());
        }
    }
    sums
}

/// The mappings with swapped-out pages, from the text of /proc/self/smaps: start, length
/// and swapped kB.
fn swapped(smaps: &str) -> Vec<(usize, usize, u64)> {
    let mut found = Vec::new();
    let mut area = None;
    for line in smaps.lines() {
        let first = line.split_whitespace().next().unwrap_or_default();
        if let Some(kb) = line.strip_prefix("Swap:") {
            let kb: u64 = kb.split_whitespace().next().and_then(|kb| kb.parse().ok()).unwrap_or(0);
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

/// Called for every press of a key. During a long pause the TV swaps out what Fluxa does
/// not use (180 MB under its screensaver), decoded pictures among it. Playing on then
/// waited for each of them, 8 pictures of 50 to 180 ms. The first press after a while
/// brings them back at once, before they are needed.
#[cfg(target_os = "linux")]
pub(crate) fn on_key() {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let Ok(mut last) = LAST.lock() else { return };
    let idle = last.replace(Instant::now()).is_some_and(|last| last.elapsed() > Duration::from_secs(30));
    if !idle {
        return;
    }
    let _ = std::thread::Builder::new().name("memory-back".into()).spawn(|| {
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
        for (start, len, _) in &areas {
            // Only a hint to read pages in. An area that is gone by now is an error, no harm.
            unsafe { libc::madvise(*start as *mut _, *len, libc::MADV_WILLNEED) };
        }
        eprintln!(
            "memory: the TV had swapped out {} MB, {} areas brought back in {} ms ({read} ms to find them)",
            kb / 1024, areas.len(), began.elapsed().as_millis()
        );
    });
}

#[cfg(target_os = "linux")]
fn report(when: &str) {
    let smaps = std::fs::read_to_string("/proc/self/smaps").unwrap_or_default();
    let kinds: Vec<String> =
        by_kind(&smaps).iter().map(|(kind, kb)| format!("{kind} {} MB", kb / 1024)).collect();
    let info = unsafe { libc::mallinfo() };
    let mb = |bytes: libc::c_int| (bytes as u32) >> 20;
    eprintln!(
        "memory {when}: resident {} | C library: in use {} MB, freed but kept {} MB, large blocks {} MB",
        kinds.join(", "), mb(info.uordblks), mb(info.fordblks), mb(info.hblkhd)
    );
}

#[cfg(target_os = "linux")]
pub(crate) fn show(trim: bool) {
    std::thread::spawn(move || {
        report("now");
        if trim {
            let began = std::time::Instant::now();
            unsafe { libc::malloc_trim(0) };
            eprintln!("memory: giving freed memory back took {} ms", began.elapsed().as_millis());
            report("after giving back");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{by_kind, swapped};

    #[test]
    fn finds_swapped_areas() {
        let text = "a000-b000 rw-p 00000000 00:00 0 \nRss:   100 kB\nSwap:   0 kB\nSwapPss: 0 kB\n\
            b000-d000 rw-p 00000000 00:00 0          [heap]\nSwap:   30 kB\nVmFlags: rd wr\n";
        assert_eq!(swapped(text), [(0xb000, 0x2000, 30)]);
    }

    #[test]
    fn sums_by_kind() {
        let text = "a000-b000 rw-p 00000000 00:00 0 \nRss:   100 kB\nPss: 1 kB\n\
            b000-c000 rw-p 00000000 00:00 0          [heap]\nRss:   30 kB\nVmFlags: rd wr\n\
            c000-d000 rw-p 00000000 00:00 0 \nRss:   5 kB\n";
        let sums = by_kind(text);
        assert_eq!((sums["unnamed"], sums["C heap"]), (105, 30));
    }
}
