//! The TV screen's latest refresh, from the display driver's own counter.
//! `DRM_IOCTL_WAIT_VBLANK` with a relative wait of 0 only reads it and returns
//! at once.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use fluxa_host::refresh::Refresh;

const DRM_VBLANK_RELATIVE: u32 = 1;

/// `union drm_wait_vblank`; the request uses the first two fields.
#[repr(C)]
#[derive(Default)]
struct WaitVblank {
    kind: u32,
    sequence: u32,
    seconds: libc::c_long,
    micros: libc::c_long,
}

/// `_IOWR('d', 0x3a, union drm_wait_vblank)`
const WAIT_VBLANK: u32 =
    (3 << 30) | ((std::mem::size_of::<WaitVblank>() as u32) << 16) | ((b'd' as u32) << 8) | 0x3a;

struct Screen {
    card: libc::c_int,
    rate: Rate,
}

/// The time between refreshes. The TV changes it by itself: to 60 Hz for a
/// 24 fps video it decodes, for example.
struct Rate {
    /// A refresh some seconds ago, to measure the period against.
    from: Option<(u32, u64)>,
    /// A refresh a moment ago, to notice a change.
    near: Option<(u32, u64)>,
    period: u64,
}

impl Rate {
    const fn new() -> Self {
        Self {
            from: None,
            near: None,
            period: 16_683_333,
        }
    }

    /// Takes the number and time (ns) of the latest refresh.
    fn add(&mut self, sequence: u32, at: u64) {
        const PLAUSIBLE: std::ops::Range<u64> = 6_000_000..45_000_000;
        let since = |(number, time): (u32, u64)| {
            let refreshes = sequence.wrapping_sub(number);
            (refreshes, at.saturating_sub(time) / u64::from(refreshes.max(1)))
        };
        let now = (sequence, at);
        let (refreshes, period) = since(*self.near.get_or_insert(now));
        if refreshes >= 12 {
            self.near = Some(now);
            if PLAUSIBLE.contains(&period) && period.abs_diff(self.period) > self.period / 25 {
                self.period = period;
                self.from = Some(now);
                return;
            }
        }
        let (refreshes, period) = since(*self.from.get_or_insert(now));
        if refreshes >= 120 {
            if PLAUSIBLE.contains(&period) {
                self.period = period;
            }
            if refreshes > 600 {
                self.from = Some(now);
            }
        }
    }
}

pub fn start() {
    fluxa_host::refresh::set_reader(read);
    match read() {
        Some(_) => eprintln!("screen refresh: readable from the display driver"),
        None => eprintln!("screen refresh: not readable, picture timing cannot follow it"),
    }
}

fn read() -> Option<Refresh> {
    static SCREEN: Mutex<Option<Screen>> = Mutex::new(None);
    let mut screen = SCREEN.lock().ok()?;
    let screen = screen.get_or_insert_with(|| Screen {
        card: unsafe {
            libc::open(
                c"/dev/dri/card0".as_ptr(),
                libc::O_RDWR | libc::O_CLOEXEC,
            )
        },
        rate: Rate::new(),
    });
    if screen.card < 0 {
        return None;
    }
    let mut wait = WaitVblank {
        kind: DRM_VBLANK_RELATIVE,
        ..WaitVblank::default()
    };
    if unsafe { libc::ioctl(screen.card, WAIT_VBLANK as _, &mut wait) } != 0 {
        return None;
    }
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    let instant = Instant::now();
    let now = now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64;
    let last = wait.seconds as u64 * 1_000_000_000 + wait.micros as u64 * 1000;
    let ago = now.checked_sub(last).filter(|ago| *ago < 100_000_000)?;
    let before = screen.rate.period;
    screen.rate.add(wait.sequence, last);
    let period = screen.rate.period;
    if period.abs_diff(before) > before / 25 {
        eprintln!("screen refresh: now {:.2} Hz", 1e9 / period as f64);
    }
    Some(Refresh {
        last: instant.checked_sub(Duration::from_nanos(ago))?,
        count: u64::from(wait.sequence),
        period: Duration::from_nanos(period),
    })
}

#[cfg(test)]
mod tests {
    use super::Rate;

    #[test]
    fn a_new_rate_is_noticed_at_once() {
        let mut rate = Rate::new();
        let (mut number, mut at) = (0, 0);
        for period in [20_000_000, 16_683_333, 20_000_000] {
            for step in 0..3000 {
                number += 2;
                at += 2 * period;
                rate.add(number, at);
                assert!(step < 12 || rate.period.abs_diff(period) < 100, "{step}: {}", rate.period);
            }
        }
        // Nothing read for a while, and the rate changed meanwhile.
        rate.add(number + 1000, at + 1000 * 18_000_000);
        for step in 1..12 {
            rate.add(number + 1000 + 2 * step, at + 1000 * 18_000_000 + 2 * u64::from(step) * 16_683_333);
        }
        assert!(rate.period.abs_diff(16_683_333) < 100, "{}", rate.period);
    }
}
