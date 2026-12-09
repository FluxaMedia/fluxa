use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;

const FATAL: [libc::c_int; 5] = [
    libc::SIGSEGV,
    libc::SIGBUS,
    libc::SIGILL,
    libc::SIGFPE,
    libc::SIGABRT,
];

static MARKER: OnceLock<CString> = OnceLock::new();
static mut PREVIOUS: [Option<libc::sigaction>; 5] = [None; 5];

fn marker_path(dir: &Path) -> std::path::PathBuf {
    dir.join("native-crash")
}

struct Report {
    buf: [u8; 768],
    len: usize,
}

impl Report {
    fn text(&mut self, bytes: &[u8]) {
        let room = self.buf.len() - self.len;
        let count = bytes.len().min(room);
        self.buf[self.len..self.len + count].copy_from_slice(&bytes[..count]);
        self.len += count;
    }

    fn hex(&mut self, mut value: usize) {
        let mut digits = [0u8; 16];
        let mut count = 0;
        loop {
            digits[count] = b"0123456789abcdef"[value & 15];
            count += 1;
            value >>= 4;
            if value == 0 {
                break;
            }
        }
        self.text(b"0x");
        while count > 0 {
            count -= 1;
            self.text(&digits[count..=count]);
        }
    }

    fn location(&mut self, key: &[u8], address: usize) {
        self.text(key);
        self.text(b"=");
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        if address != 0
            && unsafe { libc::dladdr(address as *const libc::c_void, &mut info) } != 0
            && !info.dli_fname.is_null()
        {
            let path = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }.to_bytes();
            let name = path.rsplit(|&byte| byte == b'/').next().unwrap_or(path);
            self.text(name);
            self.text(b"+");
            self.hex(address.wrapping_sub(info.dli_fbase as usize));
        } else {
            self.hex(address);
        }
        self.text(b"\n");
    }
}

#[cfg(all(any(target_os = "linux", target_os = "android"), target_arch = "arm"))]
unsafe fn registers(context: *mut libc::c_void) -> (usize, usize) {
    let context = unsafe { &*context.cast::<libc::ucontext_t>() };
    (
        context.uc_mcontext.arm_pc as usize,
        context.uc_mcontext.arm_lr as usize,
    )
}

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    target_arch = "aarch64"
))]
unsafe fn registers(context: *mut libc::c_void) -> (usize, usize) {
    let context = unsafe { &*context.cast::<libc::ucontext_t>() };
    (
        context.uc_mcontext.pc as usize,
        context.uc_mcontext.regs[30] as usize,
    )
}

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    target_arch = "x86_64"
))]
unsafe fn registers(context: *mut libc::c_void) -> (usize, usize) {
    let context = unsafe { &*context.cast::<libc::ucontext_t>() };
    (
        context.uc_mcontext.gregs[libc::REG_RIP as usize] as usize,
        0,
    )
}

#[cfg(not(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "arm", target_arch = "aarch64", target_arch = "x86_64")
)))]
unsafe fn registers(_: *mut libc::c_void) -> (usize, usize) {
    (0, 0)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
unsafe fn fault_address(info: *mut libc::siginfo_t) -> usize {
    unsafe { (*info).si_addr() as usize }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
unsafe fn fault_address(_: *mut libc::siginfo_t) -> usize {
    0
}

extern "C" fn on_fatal(
    signal: libc::c_int,
    info: *mut libc::siginfo_t,
    context: *mut libc::c_void,
) {
    if let Some(path) = MARKER.get() {
        let fd = unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
                0o600,
            )
        };
        if fd >= 0 {
            let mut report = Report {
                buf: [0; 768],
                len: 0,
            };
            report.text(b"signal=");
            report.hex(signal as usize);
            report.text(b"\n");
            if !info.is_null() {
                report.text(b"fault=");
                report.hex(unsafe { fault_address(info) });
                report.text(b"\n");
            }
            if !context.is_null() {
                let (pc, lr) = unsafe { registers(context) };
                report.location(b"pc", pc);
                report.location(b"lr", lr);
            }
            unsafe {
                libc::write(fd, report.buf.as_ptr().cast(), report.len);
                libc::close(fd);
            }
        }
    }
    if let Some(index) = FATAL.iter().position(|&known| known == signal) {
        unsafe {
            let previous = (&raw const PREVIOUS)
                .cast::<Option<libc::sigaction>>()
                .add(index);
            match *previous {
                Some(action) => {
                    libc::sigaction(signal, &action, std::ptr::null_mut());
                }
                None => {
                    libc::signal(signal, libc::SIG_DFL);
                }
            }
        }
    }
    unsafe {
        libc::raise(signal);
    }
}

pub(crate) fn arm(dir: &Path) {
    let Ok(path) = CString::new(marker_path(dir).as_os_str().as_bytes()) else {
        return;
    };
    if MARKER.set(path).is_err() {
        return;
    }
    for (index, signal) in FATAL.into_iter().enumerate() {
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_fatal
                as extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void)
                as libc::sighandler_t;
            action.sa_flags = libc::SA_SIGINFO;
            libc::sigemptyset(&mut action.sa_mask);
            let mut previous: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(signal, &action, &mut previous) == 0 {
                let slot = (&raw mut PREVIOUS)
                    .cast::<Option<libc::sigaction>>()
                    .add(index);
                *slot = Some(previous);
            }
        }
    }
}

pub(crate) fn report_previous(dir: &Path) {
    let path = marker_path(dir);
    let Ok(body) = std::fs::read_to_string(&path) else {
        return;
    };
    let _ = std::fs::remove_file(&path);
    let mut fields: Vec<(&str, &str)> = body
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    let signal = match fields.iter().position(|(key, _)| *key == "signal") {
        Some(index) => {
            let (_, value) = fields.remove(index);
            usize::from_str_radix(value.trim_start_matches("0x"), 16)
                .map(|number| number.to_string())
                .unwrap_or_else(|_| value.to_owned())
        }
        None => body.trim().trim_start_matches('0').to_owned(),
    };
    sentry::with_scope(
        |scope| {
            scope.set_tag("crash.signal", &signal);
            for (key, value) in &fields {
                scope.set_tag(&format!("crash.{key}"), value);
            }
        },
        || {
            let place = fields
                .iter()
                .find(|(key, _)| *key == "pc")
                .map(|(_, value)| format!(" at {value}"))
                .unwrap_or_default();
            sentry::capture_message(
                &format!("native crash in previous run (signal {signal}){place}"),
                sentry::Level::Fatal,
            )
        },
    );
    crate::flush();
}
