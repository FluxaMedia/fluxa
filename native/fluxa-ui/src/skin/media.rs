use super::*;

#[derive(Clone, Debug)]
pub struct VideoRequest {
    pub item: String,
    pub urls: Vec<String>,
    pub delay: f64,
    pub hero: bool,
    pub kind: String,
}

#[derive(Clone, Debug)]
pub struct PlayingVideo {
    pub item: String,
    pub texture: crate::gfx::TextureId,
    pub subtitle: Option<String>,
    pub finished: bool,
}

pub fn take_video_request(context: &crate::gfx::Context) -> Option<VideoRequest> {
    context.data_mut(|data| {
        let request = data.get_temp::<VideoRequest>(Id::new("skin-video-request"));
        data.remove::<VideoRequest>(Id::new("skin-video-request"));
        request
    })
}

pub fn set_playing_video(context: &crate::gfx::Context, playing: Option<PlayingVideo>) {
    context.data_mut(|data| match playing {
        Some(playing) => data.insert_temp(Id::new("skin-video-playing"), playing),
        None => data.remove::<PlayingVideo>(Id::new("skin-video-playing")),
    });
}

pub fn playing_video(context: &crate::gfx::Context) -> Option<PlayingVideo> {
    context.data(|data| data.get_temp::<PlayingVideo>(Id::new("skin-video-playing")))
}

pub fn request_video(context: &crate::gfx::Context, request: VideoRequest) {
    context.data_mut(|data| data.insert_temp(Id::new("skin-video-request"), request));
}

pub fn video_playing(context: &crate::gfx::Context) -> bool {
    context
        .data(|data| data.get_temp::<PlayingVideo>(Id::new("skin-video-playing")))
        .is_some_and(|playing| !playing.finished)
}

pub fn over_video(context: &crate::gfx::Context, point: crate::gfx::Pos2) -> bool {
    context
        .data(|data| data.get_temp::<crate::gfx::Rect>(Id::new("skin-video-area")))
        .is_some_and(|area| area.contains(point))
}

pub fn set_expanded_trailer(context: &crate::gfx::Context, state: Option<Value>) {
    context.data_mut(|data| match state {
        Some(state) => data.insert_temp(Id::new("skin-video-expanded"), state),
        None => data.remove::<Value>(Id::new("skin-video-expanded")),
    });
}

pub fn expanded_trailer(context: &crate::gfx::Context) -> Option<Value> {
    context.data(|data| data.get_temp::<Value>(Id::new("skin-video-expanded")))
}

pub(super) type PagerState = (usize, f64, Option<usize>, f64);

pub(super) fn pager_step(state: PagerState, count: usize, delta: isize, now: f64) -> PagerState {
    let (index, ..) = state;
    let next = (index as isize + delta).rem_euclid(count as isize) as usize;
    (next, now, Some(index), now)
}

const ACTIVE_PAGER: &str = "skin-pager-active";

pub fn pager_swipe(context: &crate::gfx::Context, at: crate::gfx::Pos2, forward: bool) -> bool {
    let Some((rect, id, count)) =
        context.data(|data| data.get_temp::<(crate::gfx::Rect, Id, usize)>(Id::new(ACTIVE_PAGER)))
    else {
        return false;
    };
    if !rect.contains(at) {
        return false;
    }
    let now = context.input(|input| input.time());
    let current = context
        .data(|data| data.get_temp::<PagerState>(id))
        .unwrap_or((0, now, None, f64::NEG_INFINITY));
    let delta = if forward { 1 } else { -1 };
    context.data_mut(|data| data.insert_temp(id, pager_step(current, count, delta, now)));
    context.request_repaint();
    true
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeekPreview {
    pub thumbnail: Option<(f64, crate::gfx::TextureId)>,
    pub chapters: Vec<(f64, String)>,
}

impl SeekPreview {
    pub(super) fn chapter_at(&self, time: f64) -> Option<&str> {
        self.chapters
            .iter()
            .rev()
            .find(|(start, _)| *start <= time)
            .map(|(_, title)| title.trim())
            .filter(|title| !title.is_empty())
    }

    pub(super) fn thumbnail_near(&self, time: f64, duration: f64) -> Option<(f64, crate::gfx::TextureId)> {
        self.thumbnail
            .filter(|(at, _)| (at - time).abs() <= (duration / 40.0).max(10.0))
    }
}

pub fn set_seek_preview(context: &crate::gfx::Context, preview: Option<SeekPreview>) {
    context.data_mut(|data| match preview {
        Some(preview) => data.insert_temp(Id::new("skin-seek-preview"), preview),
        None => data.remove::<SeekPreview>(Id::new("skin-seek-preview")),
    });
}

pub(super) fn seek_preview(context: &crate::gfx::Context) -> SeekPreview {
    context
        .data(|data| data.get_temp::<SeekPreview>(Id::new("skin-seek-preview")))
        .unwrap_or_default()
}

pub fn player_video(context: &crate::gfx::Context) -> Option<crate::gfx::TextureId> {
    context.data(|data| data.get_temp::<crate::gfx::TextureId>(Id::new("skin-player-video")))
}

pub fn set_player_video(context: &crate::gfx::Context, texture: Option<crate::gfx::TextureId>) {
    context.data_mut(|data| match texture {
        Some(texture) => data.insert_temp(Id::new("skin-player-video"), texture),
        None => data.remove::<crate::gfx::TextureId>(Id::new("skin-player-video")),
    });
}
