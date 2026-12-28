use crate::Snapshot;
use std::sync::mpsc::Receiver;

use fluxa_effects::{SessionHandle, core_value};
use serde_json::{Value, json};

use super::*;

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(20);
const NO_PROGRESS_TIMEOUT: Duration = Duration::from_secs(15);
const HOLD_LIMIT: Duration = Duration::from_secs(120);

pub(super) struct SeekPreviews {
    wanted: bool,
    plan: ThumbnailPlan,
    pregenerate: bool,
    resolving: Option<(Receiver<Option<Value>>, Instant)>,
    manifest: Option<Receiver<Option<Vec<u8>>>>,
    server: Option<(String, String)>,
    loaded_at: Option<Instant>,
    holding: bool,
    progress: Option<ThumbnailProgress>,
}

pub(super) fn wanted(settings: &SettingsModel) -> bool {
    settings.bool_value("seekThumbnailEnabled")
}

pub(super) fn follow_setting(
    player: &mut PlayerSession,
    settings: &SettingsModel,
    snapshot: &Snapshot,
    session: Option<&SessionHandle>,
    video: &mut dyn VideoBackend,
) {
    let wanted = wanted(settings);
    let Some(url) = player.loaded_url.clone() else {
        return;
    };
    if player
        .seek_previews
        .as_ref()
        .is_none_or(|previews| previews.wanted == wanted)
    {
        return;
    }
    let trickplay = wanted.then(|| trickplay::from_snapshot(snapshot)).flatten();
    let mut previews = SeekPreviews::begin(
        settings,
        snapshot,
        &player.meta,
        session,
        trickplay.is_some(),
    );
    previews.pregenerate = false;
    previews.plan.cache = player
        .seek_previews
        .as_mut()
        .and_then(|previews| previews.plan.cache.take());
    video.thumbnails(&previews.initial_plan(&url));
    if player
        .seek_previews
        .as_ref()
        .is_some_and(|previews| previews.holding)
    {
        video.release_start();
    }
    player.seek_previews = Some(previews);
    player.trickplay = trickplay;
    player.thumbnail = None;
    player.thumbnail_requested = None;
    player.filmstrip = Default::default();
}

pub(super) fn follow_server(player: &mut PlayerSession, video: &mut dyn VideoBackend) {
    let (Some(previews), Some(url)) = (player.seek_previews.as_mut(), player.loaded_url.as_deref())
    else {
        return;
    };
    let failed = match previews.server_answer() {
        Some(answer) => {
            player.trickplay = answer;
            player.trickplay.is_none()
        }
        None => player
            .trickplay
            .as_ref()
            .is_some_and(|trickplay| !trickplay.usable()),
    };
    if failed {
        player.trickplay = None;
        player.thumbnail_requested = None;
        previews.pregenerate = false;
        previews.generate_locally(url, video);
    }
}

impl SeekPreviews {
    pub(super) fn begin(
        settings: &SettingsModel,
        snapshot: &Snapshot,
        meta: &Value,
        session: Option<&SessionHandle>,
        media_server: bool,
    ) -> Self {
        let planned = core_value("trickplayPlan", json!({"settings": settings.values}))
            .unwrap_or(Value::Null);
        let flag = |key: &str| planned.get(key).and_then(Value::as_bool).unwrap_or(false);
        let source = planned.get("source").unwrap_or(&Value::Null);
        let external = source.get("kind").and_then(Value::as_str) != Some("stream");
        let enabled = flag("enabled") && !media_server;
        let video_id = snapshot
            .pointer("/player/currentVideoId")
            .or_else(|| meta.get("id"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let server = (source.get("kind").and_then(Value::as_str) == Some("server"))
            .then(|| source.get("id").and_then(Value::as_str))
            .flatten()
            .map(|base| (base.to_owned(), video_id.clone()));
        let manifest =
            session
                .zip(server.as_ref())
                .filter(|_| enabled)
                .and_then(|(session, (base, id))| {
                    let url = core_value(
                        "trickplayServerManifest",
                        json!({"base": base, "videoId": id}),
                    )?;
                    Some(session.fetch_bytes(url.as_str()?.to_owned()))
                });
        let enabled = enabled && server.is_none();
        let external = external && server.is_none();
        let resolving = session.filter(|_| enabled && external).map(|session| {
            let payload = json!({
                "contentType": meta.get("type").and_then(Value::as_str).unwrap_or("movie"),
                "videoId": video_id,
                "source": source,
                "regex": planned.get("regex"),
            });
            (session.resolve_trickplay_source(payload), Instant::now())
        });
        Self {
            wanted: wanted(settings),
            plan: ThumbnailPlan {
                enabled,
                url: None,
                headers: Vec::new(),
                interval: planned
                    .get("interval")
                    .and_then(Value::as_f64)
                    .unwrap_or(10.0),
                sheet: flag("sheet"),
                keyframes: flag("keyframesOnly"),
                hold: false,
                cache: None,
            },
            pregenerate: flag("pregenerate"),
            resolving,
            manifest,
            server,
            loaded_at: None,
            holding: false,
            progress: None,
        }
    }

    pub(super) fn keep_in(&mut self, file: Option<String>) {
        self.plan.cache = file;
    }

    pub(super) fn interval(&self) -> f64 {
        self.plan.interval
    }

    pub(super) fn server_answer(&mut self) -> Option<Option<trickplay::Trickplay>> {
        let bytes = match self.manifest.as_ref()?.try_recv() {
            Ok(bytes) => bytes,
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Err(_) => None,
        };
        self.manifest = None;
        let source = self.server.take().zip(bytes).and_then(|((base, id), bytes)| {
            let manifest: Value = serde_json::from_slice(&bytes).ok()?;
            let source = core_value(
                "trickplayServerSource",
                json!({"base": base, "videoId": id, "manifest": manifest}),
            )?;
            serde_json::from_value(source).ok()
        });
        Some(source.map(trickplay::from_source))
    }

    fn generate_locally(&mut self, stream_url: &str, video: &mut dyn VideoBackend) {
        self.plan.enabled = true;
        self.plan.url = None;
        self.plan.headers = Vec::new();
        video.thumbnails(&self.initial_plan(stream_url));
    }

    pub(super) fn ready_to_load(&mut self) -> bool {
        if !self.pregenerate {
            return true;
        }
        self.poll_source();
        self.resolving.is_none()
    }

    pub(super) fn initial_plan(&mut self, stream_url: &str) -> ThumbnailPlan {
        let mut plan = self.plan.clone();
        if plan.url.is_none() && self.resolving.is_none() && !is_loopback(stream_url) {
            plan.url = Some(stream_url.to_owned());
        }
        if self.resolving.is_some() {
            plan.enabled = false;
        }
        plan.hold = self.pregenerate && plan.enabled;
        self.holding = plan.hold;
        plan
    }

    pub(super) fn loaded(&mut self) {
        self.loaded_at = Some(Instant::now());
    }

    pub(super) fn holding(&self) -> Option<Option<ThumbnailProgress>> {
        self.holding.then_some(self.progress)
    }

    pub(super) fn preparing(&self) -> bool {
        self.pregenerate && self.resolving.is_some()
    }

    pub(super) fn tick(&mut self, stream_url: &str, video: &mut dyn VideoBackend) {
        if self.poll_source() {
            let mut plan = self.plan.clone();
            if plan.url.is_none() && !is_loopback(stream_url) {
                plan.url = Some(stream_url.to_owned());
            }
            plan.hold = self.holding;
            video.thumbnails(&plan);
        }
        let Some(loaded_at) = self.loaded_at.filter(|_| self.holding) else {
            return;
        };
        self.progress = video
            .thumbnail_progress()
            .filter(|progress| progress.count > 0);
        let finished = self
            .progress
            .is_some_and(|progress| progress.done >= progress.count);
        let stalled = self.progress.is_none() && loaded_at.elapsed() >= NO_PROGRESS_TIMEOUT;
        if finished || stalled || loaded_at.elapsed() >= HOLD_LIMIT {
            self.holding = false;
            video.release_start();
        }
    }

    fn poll_source(&mut self) -> bool {
        let Some((receiver, since)) = self.resolving.as_ref() else {
            return false;
        };
        let picked = match receiver.try_recv() {
            Ok(picked) => picked,
            Err(std::sync::mpsc::TryRecvError::Empty) if since.elapsed() < RESOLVE_TIMEOUT => {
                return false;
            }
            Err(_) => None,
        };
        self.resolving = None;
        if let Some(picked) = picked {
            self.plan.url = picked.get("url").and_then(Value::as_str).map(str::to_owned);
            self.plan.headers = picked
                .get("headers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|pair| {
                    Some((
                        pair.get(0)?.as_str()?.to_owned(),
                        pair.get(1)?.as_str()?.to_owned(),
                    ))
                })
                .collect();
        }
        true
    }
}

fn is_loopback(url: &str) -> bool {
    ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|prefix| url.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Recorder {
        plans: Vec<bool>,
        released: bool,
    }

    impl VideoBackend for Recorder {
        fn load(&mut self, _: &wgpu::Instance, _: &wgpu::Device, _: &str) {}
        fn stop(&mut self) {}
        fn command(&mut self, _: VideoCommand) {}
        fn render(&mut self, _: &wgpu::Device) -> Option<wgpu::TextureView> {
            None
        }
        fn status(&mut self) -> VideoStatus {
            VideoStatus::default()
        }
        fn thumbnails(&mut self, plan: &ThumbnailPlan) {
            self.plans.push(plan.enabled);
        }
        fn release_start(&mut self) {
            self.released = true;
        }
    }

    fn settings(on: bool) -> SettingsModel {
        fluxa_ui::settings_model_from_core_snapshot(&json!({
            "settings": {"values": {"seekThumbnailEnabled": on, "trickplayMode": "pregenerate"}}
        }))
    }

    #[test]
    fn switching_the_setting_mid_playback_stops_and_restarts_generation() {
        let snapshot = Snapshot::from_value(json!({}));
        let mut video = Recorder::default();
        let mut player = PlayerSession::new(json!({}));
        let url = "https://example.com/video.mkv";
        player.loaded_url = Some(url.to_owned());
        let mut previews =
            SeekPreviews::begin(&settings(true), &snapshot, &player.meta, None, false);
        assert!(previews.initial_plan(url).hold);
        player.seek_previews = Some(previews);

        for on in [true, false, false, true] {
            follow_setting(&mut player, &settings(on), &snapshot, None, &mut video);
        }

        assert_eq!(video.plans, [false, true]);
        assert!(video.released);
        assert!(player.seek_previews.unwrap().holding().is_none());
    }

    #[test]
    fn unreachable_trickplay_server_falls_back_to_the_playing_stream() {
        let snapshot = Snapshot::from_value(json!({}));
        let mut video = Recorder::default();
        let mut player = PlayerSession::new(json!({}));
        player.loaded_url = Some("https://example.com/video.mkv".to_owned());
        let mut previews =
            SeekPreviews::begin(&settings(true), &snapshot, &player.meta, None, true);
        let (reply, manifest) = std::sync::mpsc::channel();
        previews.manifest = Some(manifest);
        previews.server = Some(("https://example.com".to_owned(), "tt1".to_owned()));
        player.seek_previews = Some(previews);

        follow_server(&mut player, &mut video);
        assert!(video.plans.is_empty());
        reply.send(None).unwrap();
        follow_server(&mut player, &mut video);
        follow_server(&mut player, &mut video);

        assert_eq!(video.plans, [true]);
        assert!(player.trickplay.is_none());
    }
}
