//! Calls into mpv that wait for its core, made safe for a main loop the core
//! may be waiting for in turn.
//!
//! On Tizen, mpv opens and closes Samsung's player, and that player runs part
//! of its work on the app's main loop. When the main loop asked mpv something
//! at that moment, each waited for the other and Fluxa froze for good. So
//! there the question goes to another thread, and the main loop keeps serving
//! the platform until the answer is in.

use std::sync::OnceLock;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::ThreadId;
use std::time::Duration;

/// Runs what other threads have asked the main loop to do, waiting for it at
/// most this long.
pub type ServeMainLoop = fn(Duration);

/// Most answers come sooner; until then the main loop only waits.
const PATIENCE: Duration = Duration::from_millis(20);
const SERVE_FOR: Duration = Duration::from_millis(4);

static SERVE: OnceLock<(ThreadId, ServeMainLoop)> = OnceLock::new();

/// Makes the calling thread, the app's main loop, serve the platform while it
/// waits for mpv.
pub fn serve_main_loop_while_waiting(serve: ServeMainLoop) {
    let _ = SERVE.set((std::thread::current().id(), serve));
}

#[track_caller]
pub(crate) fn blocking<R>(call: impl FnOnce() -> R) -> R {
    match SERVE.get() {
        Some((main_loop, serve)) if *main_loop == std::thread::current().id() => {
            let began = std::time::Instant::now();
            let answer = elsewhere(call, *serve);
            let took = began.elapsed().as_millis();
            if took >= 10 {
                let from = std::panic::Location::caller();
                let (file, line) = (from.file(), from.line());
                log::warn!("UI thread: waited {took} ms for mpv's core ({file}:{line})");
            }
            answer
        }
        _ => call(),
    }
}

/// Runs something that waits for mpv elsewhere, while the calling main loop keeps
/// serving the platform. For closing only.
#[track_caller]
pub fn while_serving<R>(call: impl FnOnce() -> R) -> R {
    blocking(call)
}

type Job = Box<dyn FnOnce() + Send>;

fn worker() -> Option<&'static Sender<Job>> {
    static WORKER: OnceLock<Option<Sender<Job>>> = OnceLock::new();
    WORKER
        .get_or_init(|| {
            let (sender, jobs) = mpsc::channel::<Job>();
            std::thread::Builder::new()
                .name("mpv-ask".into())
                .spawn(move || jobs.into_iter().for_each(|job| job()))
                .ok()
                .map(|_| sender)
        })
        .as_ref()
}

/// Lets a value the caller waits for cross to the worker.
struct Lent<T>(T);
unsafe impl<T> Send for Lent<T> {}

impl<T> Lent<T> {
    fn take(self) -> T {
        self.0
    }
}

fn elsewhere<R>(call: impl FnOnce() -> R, serve: ServeMainLoop) -> R {
    let Some(worker) = worker() else {
        return call();
    };
    let (answer, result) = mpsc::channel();
    let lent = Lent((call, answer));
    let job: Box<dyn FnOnce() + Send + '_> = Box::new(move || {
        let (call, answer) = lent.take();
        let _ = answer.send(Lent(call()));
    });
    // The job borrows from the caller, which stays here until the job is done:
    // `result` only disconnects once the job has run or was dropped.
    let job: Job = unsafe { std::mem::transmute(job) };
    if let Err(unsent) = worker.send(job) {
        (unsent.0)();
    }
    let mut patience = PATIENCE;
    loop {
        match result.recv_timeout(patience) {
            Ok(value) => return value.take(),
            Err(RecvTimeoutError::Timeout) => serve(SERVE_FOR),
            Err(RecvTimeoutError::Disconnected) => panic!("a call into mpv did not return"),
        }
        patience = Duration::from_micros(200);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ASKED: Mutex<Option<Sender<()>>> = Mutex::new(None);

    /// What Samsung's player does: the call needs the caller's own loop first.
    #[test]
    fn a_call_that_needs_the_main_loop_still_returns() {
        let serve = |_: Duration| {
            if let Some(asked) = ASKED.lock().unwrap().take() {
                asked.send(()).unwrap();
            }
        };
        let caller = std::thread::current().id();
        let text = String::from("borrowed");
        let (length, ran_on) = elsewhere(
            || {
                let (sender, served) = mpsc::channel();
                *ASKED.lock().unwrap() = Some(sender);
                served
                    .recv_timeout(Duration::from_secs(5))
                    .expect("the main loop was never served");
                (text.len(), std::thread::current().id())
            },
            serve,
        );
        assert_eq!(length, 8);
        assert_ne!(ran_on, caller);
        assert_eq!(elsewhere(|| 7, |_| ()), 7);
    }

    #[test]
    fn other_threads_call_directly() {
        let here = std::thread::current().id();
        assert_eq!(blocking(|| std::thread::current().id()), here);
    }
}
