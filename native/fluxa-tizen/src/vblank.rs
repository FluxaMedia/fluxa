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
    /// A refresh long ago, to measure the period against.
    from: Option<(u32, u64)>,
    period: u64,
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
        from: None,
        period: 16_683_333,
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
    match screen.from {
        Some((sequence, at)) => {
            let refreshes = wait.sequence.wrapping_sub(sequence);
            if refreshes > 7200 {
                screen.from = Some((wait.sequence, last));
            } else if refreshes >= 120 {
                let period = last.saturating_sub(at) / u64::from(refreshes);
                if (6_000_000..45_000_000).contains(&period) {
                    screen.period = period;
                } else {
                    screen.from = Some((wait.sequence, last));
                }
            }
        }
        None => screen.from = Some((wait.sequence, last)),
    }
    Some(Refresh {
        last: instant.checked_sub(Duration::from_nanos(ago))?,
        count: u64::from(wait.sequence),
        period: Duration::from_nanos(screen.period),
    })
}
