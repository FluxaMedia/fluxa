use serde_json::Value;
use std::sync::OnceLock;

struct Notifier {
    send: fn(&Value),
    schedules_releases: bool,
}

static NOTIFIER: OnceLock<Notifier> = OnceLock::new();

pub fn set_notifier(send: fn(&Value), schedules_releases: bool) {
    let _ = NOTIFIER.set(Notifier {
        send,
        schedules_releases,
    });
}

pub(crate) fn schedules_releases() -> bool {
    NOTIFIER
        .get()
        .is_some_and(|notifier| notifier.schedules_releases)
}

pub(crate) fn send(notice: &Value) {
    if let Some(notifier) = NOTIFIER.get() {
        (notifier.send)(notice);
    }
}
