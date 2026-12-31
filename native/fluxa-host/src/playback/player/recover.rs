use crate::Snapshot;
use std::sync::mpsc;

use web_time::SystemTime;

use super::*;

const PROBE_AFTER: Duration = Duration::from_secs(3);
const WAKE_GAP: Duration = Duration::from_secs(5);
const PROBE_RETRY: Duration = Duration::from_secs(3);
const FALLBACK_PROBE: &str = "1.1.1.1:443";
const MISSES_TO_LOSE: u32 = 3;
/// A server that sends nothing for this long is asked again, then given up.
const SOURCE_SILENT: Duration = Duration::from_secs(15);
/// The same before the first picture: some add-ons fetch the file only then.
const OPENING_SILENT: Duration = Duration::from_secs(30);
/// Data still comes, but far too slowly.
const SOURCE_SLOW: Duration = Duration::from_secs(45);
/// Silent again this soon after a new link: that server is gone.
const RELOAD_WORTH: Duration = Duration::from_secs(180);
const MAX_RECOVERIES: u64 = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Rescue {
    /// Starts the title over.
    Restart(f64),
    /// Asks the add-on's address again: it may lead to a server that answers.
    Reload(f64),
}

pub(super) struct Recovery {
    /// Position and buffered seconds, and when one of them last moved.
    progress: (f64, f64, Instant),
    reloaded: Option<Instant>,
    /// The source is given up (failover_command picks the next one).
    pub(super) dead: bool,
    last_tick: Instant,
    last_wall: SystemTime,
    trouble_since: Option<Instant>,
    net_lost: bool,
    misses: u32,
    woke: bool,
    gave_up: bool,
    last_good: f64,
    probe: Option<mpsc::Receiver<bool>>,
    probe_at: Instant,
}

impl Recovery {
    pub(super) fn stalled_for(&self) -> Duration {
        self.trouble_since
            .map_or(Duration::ZERO, |since| since.elapsed())
    }

    pub(super) fn new() -> Self {
        Self {
            progress: (0.0, 0.0, Instant::now()),
            reloaded: None,
            dead: false,
            last_tick: Instant::now(),
            last_wall: SystemTime::now(),
            trouble_since: None,
            net_lost: false,
            misses: 0,
            woke: false,
            gave_up: false,
            last_good: 0.0,
            probe: None,
            probe_at: Instant::now(),
        }
    }
}

pub(super) fn tick(player: &mut PlayerSession, snapshot: &Snapshot) -> Option<Rescue> {
    let now = Instant::now();
    let wall = SystemTime::now();
    let mono = now.duration_since(player.recovery.last_tick);
    let suspended = wall
        .duration_since(player.recovery.last_wall)
        .unwrap_or_default()
        .saturating_sub(mono);
    player.recovery.last_tick = now;
    player.recovery.last_wall = wall;
    if player.local || player.trailer.is_some() || player.cast_target.is_some() {
        return None;
    }
    let status = &player.status;
    if status.has_frame && !status.stalled && !status.seeking && status.position > 1.0 {
        player.recovery.last_good = status.position;
    }
    if player.loaded_url.is_none() {
        return None;
    }
    let slept = suspended >= WAKE_GAP && status.has_frame && !status.paused;
    let (position, buffered, _) = player.recovery.progress;
    if (status.position, status.buffered) != (position, buffered) {
        player.recovery.progress = (status.position, status.buffered, now);
    }
    let waiting = status.stalled || status.seeking;
    let trouble = !status.has_frame || waiting || status.error.is_some();
    if !trouble && !slept {
        player.recovery.trouble_since = None;
        player.recovery.probe = None;
        player.recovery.net_lost = false;
        player.recovery.misses = 0;
        player.recovery.woke = false;
        if std::mem::take(&mut player.recovery.gave_up) {
            player.error = None;
        }
        return None;
    }
    player.recovery.woke |= slept;
    let since = *player.recovery.trouble_since.get_or_insert(now);
    if let Some(probe) = player.recovery.probe.as_ref() {
        return match probe.try_recv() {
            Ok(true) => {
                player.recovery.probe = None;
                player.recovery.misses = 0;
                let silent = silent(player, now, since);
                if silent && probe_target(player, snapshot).is_some() {
                    let fresh = player
                        .recovery
                        .reloaded
                        .is_none_or(|at| at.elapsed() >= RELOAD_WORTH);
                    if player.status.has_frame && fresh {
                        player.recovery.reloaded = Some(now);
                        return Some(Rescue::Reload(resume_point(player)));
                    }
                    if queue::has_next_source(snapshot) {
                        player.resume_at = Some(resume_point(player)).filter(|at| *at > 1.0);
                        player.recovery.dead = true;
                        return None;
                    }
                }
                let silent = silent && player.status.has_frame;
                if silent && recoveries(player) >= MAX_RECOVERIES {
                    player.error =
                        Some(fluxa_ui::localized("player.error_server", &player.language));
                    player.recovery.gave_up = true;
                }
                let recover = player.recovery.net_lost
                    || player.recovery.woke
                    || player.status.error.is_some()
                    || (silent && recoveries(player) < MAX_RECOVERIES);
                if recover {
                    Some(Rescue::Restart(resume_point(player)))
                } else {
                    player.recovery.probe_at = now + PROBE_RETRY;
                    None
                }
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Ok(false) | Err(mpsc::TryRecvError::Disconnected) => {
                player.recovery.probe = None;
                player.recovery.misses += 1;
                player.recovery.net_lost |= player.recovery.misses >= MISSES_TO_LOSE;
                player.recovery.probe_at = now + PROBE_RETRY;
                None
            }
        };
    }
    if now < player.recovery.probe_at
        || (!player.recovery.woke && now.duration_since(since) < PROBE_AFTER)
    {
        return None;
    }
    let target = probe_target(player, snapshot).unwrap_or_else(|| FALLBACK_PROBE.to_owned());
    player.recovery.probe = Some(spawn_probe(target));
    None
}

fn silent(player: &PlayerSession, now: Instant, since: Instant) -> bool {
    let status = &player.status;
    let still = now.duration_since(player.recovery.progress.2.max(since));
    if status.has_frame {
        (status.stalled || status.seeking)
            && (still >= SOURCE_SILENT || now.duration_since(since) >= SOURCE_SLOW)
    } else {
        status.duration <= 0.0
            && still >= OPENING_SILENT
            && player
                .load_started
                .is_some_and(|at| at.elapsed() >= OPENING_SILENT)
    }
}

/// Opens the same source again at `at`, with the list of sources still at hand.
pub(super) fn reload(player: &mut PlayerSession, at: f64) {
    host_log(format!("player asks for a new link at {at:.1}s"));
    forget_video(player);
    player.resume_at = Some(at).filter(|at| *at > 1.0);
}

/// Back to the loading screen, until the next address shows its first picture.
pub(super) fn forget_video(player: &mut PlayerSession) {
    player.loaded_url = None;
    player.had_frame = false;
    player.shown_applied = false;
    player.tracks_restored = false;
    player.tracks_version = 0;
    player.tracks.clear();
    player.load_progress = 0.0;
    player.recovery.trouble_since = None;
    player.recovery.probe = None;
}

fn recoveries(player: &PlayerSession) -> u64 {
    player
        .meta
        .get("recoveries")
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

fn resume_point(player: &PlayerSession) -> f64 {
    if player.status.has_frame && player.status.position > 1.0 {
        player.status.position
    } else {
        player
            .recovery
            .last_good
            .max(player.resume_at.unwrap_or(0.0))
    }
}

fn probe_target(player: &PlayerSession, snapshot: &Snapshot) -> Option<String> {
    let stream = overlay::current_stream(player, snapshot)?;
    let url = stream
        .get("playableUrl")
        .or_else(|| stream.get("url"))
        .and_then(Value::as_str)?;
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?']).next()?;
    let authority = authority.rsplit('@').next()?;
    if authority.starts_with("127.") || authority.starts_with("localhost") {
        return None;
    }
    let port = match scheme {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    Some(if authority.contains(':') {
        authority.to_owned()
    } else {
        format!("{authority}:{port}")
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_probe(target: String) -> mpsc::Receiver<bool> {
    use std::net::ToSocketAddrs;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let reachable = [target.as_str(), FALLBACK_PROBE, "8.8.8.8:443"]
            .into_iter()
            .any(|host| {
                host.to_socket_addrs().is_ok_and(|mut addrs| {
                    addrs.any(|addr| {
                        std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(4)).is_ok()
                    })
                })
            });
        let _ = tx.send(reachable);
    });
    rx
}

#[cfg(target_arch = "wasm32")]
fn spawn_probe(_target: String) -> mpsc::Receiver<bool> {
    let (tx, rx) = mpsc::channel();
    let _ = tx.send(true);
    rx
}

pub(super) fn restart(state: &mut RendererState, at: f64, snapshot: &Snapshot) {
    let Some(player) = state.player.as_ref() else {
        return;
    };
    let stream = overlay::current_stream(player, snapshot);
    let woke = player.recovery.woke;
    let mut item = player.meta.clone();
    if let Some(fields) = item.as_object_mut() {
        fields.remove("pickSource");
        if player.external.as_ref().is_some_and(|handoff| !handoff.takes_over()) {
            fields.insert("playHere".to_owned(), true.into());
        }
        fields.insert("timeOffset".to_owned(), json!(at as i64));
        fields.insert(
            "lastVideoId".to_owned(),
            snapshot
                .pointer("/player/currentVideoId")
                .cloned()
                .unwrap_or(Value::Null),
        );
        fields.insert(
            "lastStreamIndex".to_owned(),
            snapshot
                .pointer("/player/currentStreamIndex")
                .cloned()
                .unwrap_or(Value::Null),
        );
        fields.insert(
            "lastStreamUrl".to_owned(),
            stream
                .and_then(|stream| stream.get("playableUrl").or_else(|| stream.get("url")))
                .cloned()
                .unwrap_or(Value::Null),
        );
        fields.insert(
            "lastStream".to_owned(),
            stream.cloned().unwrap_or(Value::Null),
        );
        fields.insert("recovering".to_owned(), Value::Bool(true));
        fields.insert("recoveries".to_owned(), json!(recoveries(player) + 1));
        fields.insert("startPaused".to_owned(), Value::Bool(woke || player.status.paused));
        fields.insert(
            "lastStreamTitle".to_owned(),
            stream
                .and_then(|stream| stream.get("title").or_else(|| stream.get("name")))
                .cloned()
                .unwrap_or(Value::Null),
        );
    }
    host_log(format!("player restarting playback at {at:.1}s"));
    close(state);
    state
        .pending_native_actions
        .push(NativeAction::StartPlayback { item });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ago(seconds: u64) -> Instant {
        Instant::now() - Duration::from_secs(seconds)
    }

    fn sources(count: usize) -> Snapshot {
        let streams: Vec<_> = (0..count)
            .map(|index| json!({"url": format!("https://a.example/{index}")}))
            .collect();
        Snapshot::from_value(json!({"player": {
            "currentStreams": streams,
            "currentStreamIndex": 0,
            "currentUrl": "https://a.example/0",
        }}))
    }

    /// Hangs in a jump to 983 s for `seconds`, while the network answers.
    fn hanging(seconds: u64) -> PlayerSession {
        let mut player = PlayerSession::new(json!({}));
        player.loaded_url = Some("https://a.example/0".to_owned());
        player.load_started = Some(ago(600));
        player.status = VideoStatus {
            has_frame: true,
            seeking: true,
            position: 983.0,
            duration: 1400.0,
            ..VideoStatus::default()
        };
        player.recovery.progress = (983.0, 0.0, ago(seconds));
        player.recovery.trouble_since = Some(ago(seconds));
        online(&mut player);
        player
    }

    fn online(player: &mut PlayerSession) {
        let (answer, probe) = mpsc::channel();
        answer.send(true).unwrap();
        player.recovery.probe = Some(probe);
    }

    #[test]
    fn a_short_wait_is_left_alone() {
        assert_eq!(tick(&mut hanging(8), &sources(3)), None);
    }

    #[test]
    fn a_jump_that_hangs_asks_for_a_new_link_then_takes_the_next_source() {
        let sources = sources(3);
        let mut player = hanging(16);
        assert_eq!(tick(&mut player, &sources), Some(Rescue::Reload(983.0)));
        reload(&mut player, 983.0);
        assert_eq!((player.loaded_url.as_ref(), player.resume_at), (None, Some(983.0)));

        let again = std::mem::replace(&mut player, hanging(16));
        player.recovery.reloaded = again.recovery.reloaded;
        assert_eq!(tick(&mut player, &sources), None);
        let next = queue::failover_command(&mut player, &sources).unwrap();
        assert_eq!(next["type"], "playerPlaybackFailed");
        assert_eq!(player.resume_at, Some(983.0));
        assert!(!player.recovery.dead);
    }

    #[test]
    fn the_only_source_is_started_over() {
        let mut player = hanging(16);
        player.recovery.reloaded = Some(ago(20));
        assert_eq!(tick(&mut player, &sources(1)), Some(Rescue::Restart(983.0)));
    }

    #[test]
    fn a_source_that_never_opens_is_given_up() {
        let mut player = hanging(31);
        player.status = VideoStatus::default();
        player.recovery.progress = (0.0, 0.0, ago(31));
        player.recovery.last_good = 500.0;
        player.load_started = Some(ago(31));
        assert_eq!(tick(&mut player, &sources(2)), None);
        assert!(queue::failover_command(&mut player, &sources(2)).is_some());
        assert_eq!(player.resume_at, Some(500.0));
    }

    #[test]
    fn data_that_trickles_in_gets_more_time() {
        let mut player = hanging(20);
        player.recovery.progress.2 = ago(2);
        assert_eq!(tick(&mut player, &sources(3)), None);
        player.recovery.trouble_since = Some(ago(46));
        online(&mut player);
        assert_eq!(tick(&mut player, &sources(3)), Some(Rescue::Reload(983.0)));
    }
}
