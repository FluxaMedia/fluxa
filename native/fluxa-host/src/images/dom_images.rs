use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use fluxa_scene::Scene;
use serde::Serialize;

static ENABLED: AtomicBool = AtomicBool::new(false);
static PLANE: AtomicBool = AtomicBool::new(false);
static HOLE: Mutex<PlaneHole> = Mutex::new(PlaneHole {
    rect: None,
    dirty: false,
});

struct PlaneHole {
    rect: Option<[f32; 4]>,
    dirty: bool,
}
static LATEST: Mutex<Published> = Mutex::new(Published {
    json: String::new(),
    dirty: false,
});

static LAUNCH: Mutex<Option<([f32; 4], f32)>> = Mutex::new(None);

struct Published {
    json: String,
    dirty: bool,
}

#[derive(Serialize)]
struct DomImage<'a> {
    url: &'a str,
    rect: [f32; 4],
    clip: [f32; 4],
    radius: f32,
    contain: bool,
    anchor: [f32; 2],
    video: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    launch: Option<f32>,
}

pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn set_plane(plane: bool) {
    PLANE.store(plane, Ordering::Relaxed);
}

pub fn plane() -> bool {
    PLANE.load(Ordering::Relaxed)
}

pub(crate) fn take_hole() -> Option<Option<[f32; 4]>> {
    let mut hole = HOLE.lock().ok()?;
    std::mem::take(&mut hole.dirty).then_some(hole.rect)
}

pub(crate) fn lift_plane(scene: &Scene, scale: f32) {
    let found = video_rect(scene, scale);
    if let Ok(mut hole) = HOLE.lock()
        && hole.rect != found
    {
        hole.rect = found;
        hole.dirty = true;
    }
}

pub(crate) fn video_rect(scene: &Scene, scale: f32) -> Option<[f32; 4]> {
    scene
        .holes()
        .filter(|(_, _, _, plane)| plane.video)
        .last()
        .map(|(rect, ..)| [rect.x, rect.y, rect.w, rect.h].map(|value| value * scale))
}

pub fn take() -> Option<String> {
    let mut latest = LATEST.lock().ok()?;
    if !std::mem::take(&mut latest.dirty) {
        return None;
    }
    Some(latest.json.clone())
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn show_launch(clip: Option<([f32; 4], f32)>) {
    if let Ok(mut launch) = LAUNCH.lock() {
        *launch = clip;
    }
}

pub(crate) fn lift(scene: &Scene) {
    let mut list: Vec<DomImage> = scene
        .holes()
        .map(|(rect, radius, clip, plane)| DomImage {
            url: &plane.url,
            rect: [rect.x, rect.y, rect.w, rect.h],
            clip: [clip.x, clip.y, clip.w, clip.h],
            radius,
            contain: plane.contain,
            anchor: plane.anchor,
            video: plane.video,
            launch: None,
        })
        .collect();
    if let Ok(launch) = LAUNCH.lock()
        && let Some((rect, opacity)) = *launch
    {
        list.push(DomImage {
            url: "",
            rect,
            clip: rect,
            radius: 0.0,
            contain: true,
            anchor: [0.5, 0.5],
            video: false,
            launch: Some(opacity),
        });
    }
    let Ok(json) = serde_json::to_string(&list) else {
        return;
    };
    if let Ok(mut latest) = LATEST.lock()
        && latest.json != json
    {
        latest.json = json;
        latest.dirty = true;
    }
}
