//! Brings back what the TV swapped out. Test builds also say what this process holds
//! (`/cmd/memory`), by kind, and how much of it is freed memory that the C library keeps;
//! `?value=trim` gives that back to the TV and measures again.

#[cfg(any(feature = "tv-tests", test))]
use std::collections::BTreeMap;

#[cfg(any(feature = "tv-tests", test))]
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

#[cfg(any(feature = "tv-tests", test))]
/// Resident and swapped-out kB per kind, from the text of /proc/self/smaps. The TV swaps
/// parts of a paused app out: resident alone then falls though nothing was freed.
fn by_kind(smaps: &str) -> BTreeMap<&'static str, (u64, u64)> {
    let mut sums = BTreeMap::new();
    let mut current = "unnamed";
    for line in smaps.lines() {
        let kb = |rest: &str| rest.split_whitespace().next().and_then(|kb| kb.parse::<u64>().ok()).unwrap_or(0);
        if let Some(rss) = line.strip_prefix("Rss:") {
            sums.entry(current).or_insert((0, 0)).0 += kb(rss);
        } else if let Some(swap) = line.strip_prefix("Swap:") {
            sums.entry(current).or_insert((0, 0)).1 += kb(swap);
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

/// The areas whose swapped-out kB fit into `room`, smallest first: those are the many
/// parts of the program itself, the largest are pictures.
fn fitting(mut areas: Vec<(usize, usize, u64)>, mut room: u64) -> Vec<(usize, usize, u64)> {
    areas.sort_by_key(|area| area.2);
    areas.retain(|area| {
        let fits = area.2 <= room;
        room = if fits { room - area.2 } else { 0 };
        fits
    });
    areas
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
    if idle {
        bring_back(true);
    }
}

/// Reads swapped-out memory back, on a thread of its own: also when Fluxa comes to the
/// front, where it had shrunk to 46 MB and opening a video waited for the rest. `all`: the
/// user is about to play on, and needs the decoded pictures, the largest parts, first of
/// all. Else not more than fits beside what the TV needs: with too little free, one page
/// would push out another.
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
        // A twelfth of the TV's memory stays free for the TV and its player.
        let (free, spare) = (field("MemAvailable:"), field("MemTotal:") / 12);
        let areas = if all { areas } else { fitting(areas, free.saturating_sub(spare)) };
        for (start, len, _) in &areas {
            // Only a hint to read pages in. An area that is gone by now is an error, no harm.
            unsafe { libc::madvise(*start as *mut _, *len, libc::MADV_WILLNEED) };
        }
        eprintln!(
            "memory: the TV had swapped out {} MB, {} MB in {} areas brought back in {} ms ({read} ms to find them), {} MB free before",
            kb / 1024, areas.iter().map(|area| area.2).sum::<u64>() / 1024, areas.len(),
            began.elapsed().as_millis(), free / 1024
        );
    });
}

#[cfg(any(feature = "tv-tests", test))]
/// The unnamed areas by their size, from the text of /proc/self/smaps: size of one, how
/// many, resident and swapped-out kB together. The most first. Thread stacks, the memory
/// of Rust, .NET and the C library each have sizes of their own.
fn unnamed(smaps: &str) -> Vec<(usize, usize, u64)> {
    let mut sizes: BTreeMap<usize, (usize, u64)> = BTreeMap::new();
    let mut size = None;
    for line in smaps.lines() {
        let first = line.split_whitespace().next().unwrap_or_default();
        if let (Some(kb), Some(size)) = (line.strip_prefix("Rss:").or(line.strip_prefix("Swap:")), size) {
            let kb: u64 = kb.split_whitespace().next().and_then(|kb| kb.parse().ok()).unwrap_or(0);
            sizes.entry(size).or_default().1 += kb;
        } else if let Some((start, end)) = first.split_once('-').filter(|_| !first.ends_with(':')) {
            let named = line.split_whitespace().nth(5).is_some();
            let len = usize::from_str_radix(end, 16).ok().zip(usize::from_str_radix(start, 16).ok());
            size = len.filter(|_| !named).map(|(end, start)| end.saturating_sub(start) / 1024);
            if let Some(size) = size {
                sizes.entry(size).or_default().0 += 1;
            }
        }
    }
    let mut sizes: Vec<_> = sizes.into_iter().map(|(size, (count, kb))| (size, count, kb)).collect();
    sizes.sort_by_key(|&(_, _, kb)| std::cmp::Reverse(kb));
    sizes
}

#[cfg(all(target_os = "linux", feature = "tv-tests"))]
unsafe extern "C" {
    // Of mimalloc, Rust's allocator here (lib.rs).
    fn mi_collect(force: bool);
}

#[cfg(all(target_os = "linux", feature = "tv-tests"))]
fn report(when: &str) {
    let smaps = std::fs::read_to_string("/proc/self/smaps").unwrap_or_default();
    let sums = by_kind(&smaps);
    let kinds: Vec<String> =
        sums.iter().map(|(kind, (rss, swap))| format!("{kind} {}+{} MB", rss / 1024, swap / 1024)).collect();
    let (rss, swap) = sums.values().fold((0, 0), |all, one| (all.0 + one.0, all.1 + one.1));
    let info = unsafe { libc::mallinfo() };
    let mb = |bytes: libc::c_int| (bytes as u32) >> 20;
    eprintln!(
        "memory {when}: resident {} MB + swapped out {} MB = {} MB | {} | C library: in use {} MB, \
         free areas {} MB (most of it given back already), large blocks {} MB",
        rss / 1024, swap / 1024, (rss + swap) / 1024, kinds.join(", "), mb(info.uordblks), mb(info.fordblks), mb(info.hblkhd)
    );
    let areas: Vec<String> = unnamed(&smaps)
        .iter()
        .take(16)
        .map(|(size, count, kb)| format!("{count}x {size} kB: {:.1} MB", *kb as f32 / 1024.0))
        .collect();
    eprintln!("memory {when}: unnamed areas by size, with what is in use of them: {}", areas.join(", "));
}

#[cfg(all(target_os = "linux", feature = "tv-tests"))]
pub(crate) fn show(value: &str) {
    if value == "who" {
        return crate::who::look();
    }
    let (trim, collect) = (value == "trim", value == "collect");
    std::thread::spawn(move || {
        report("now");
        if trim || collect {
            let began = std::time::Instant::now();
            if trim {
                unsafe { libc::malloc_trim(0) };
            } else {
                unsafe { mi_collect(true) };
            }
            eprintln!("memory: giving freed memory back took {} ms", began.elapsed().as_millis());
            report("after giving back");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{by_kind, fitting, swapped, unnamed};

    #[test]
    fn sorts_unnamed_by_use() {
        let text = "a000-b000 rw-p 00000000 00:00 0 \nRss:   1 kB\nSwap:   1 kB\n\
            b000-d000 rw-p 00000000 00:00 0          [heap]\nRss:   30 kB\n\
            d000-e000 rw-p 00000000 00:00 0 \nRss:   2 kB\nSwap:   0 kB\n\
            e000-10000 rw-p 00000000 00:00 0 \nRss:   8 kB\nSwap:   0 kB\n";
        assert_eq!(unnamed(text), [(8, 1, 8), (4, 2, 4)]);
    }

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

    #[test]
    fn sums_by_kind() {
        let text = "a000-b000 rw-p 00000000 00:00 0 \nRss:   100 kB\nPss: 1 kB\nSwap: 7 kB\nSwapPss: 7 kB\n\
            b000-c000 rw-p 00000000 00:00 0          [heap]\nRss:   30 kB\nVmFlags: rd wr\n\
            c000-d000 rw-p 00000000 00:00 0 \nRss:   5 kB\n";
        let sums = by_kind(text);
        assert_eq!((sums["unnamed"], sums["C heap"]), ((105, 7), (30, 0)));
    }
}
