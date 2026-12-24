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
    use super::by_kind;

    #[test]
    fn sums_by_kind() {
        let text = "a000-b000 rw-p 00000000 00:00 0 \nRss:   100 kB\nPss: 1 kB\n\
            b000-c000 rw-p 00000000 00:00 0          [heap]\nRss:   30 kB\nVmFlags: rd wr\n\
            c000-d000 rw-p 00000000 00:00 0 \nRss:   5 kB\n";
        let sums = by_kind(text);
        assert_eq!((sums["unnamed"], sums["C heap"]), (105, 30));
    }
}
