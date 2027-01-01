use super::*;
use crate::geometry::flex::Insets;
use crate::theme::stylesheet::{Alignment, Justify as StyleJustify};
use crate::widgets::components::{InputKind};
use crate::widgets::kit::{Role, Type};
use fluxa_skin::{Resolved, ResolvedAction, truthy};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

mod glide;
mod inspect;
mod reveal;
mod layout;
mod lazy;
mod media;
pub(crate) mod grid;
mod mounted;
pub(crate) mod tiles;
pub use mounted::{crumble, 
    EditView, MountedSkin, PaintInput, SharedShaper, backdrop_size, episode_still_size, prime,
    set_edit_view,
};
pub(crate) use mounted::{ID_STRIDE, rgba, scene_quad, scene_rect, texture_key};
mod style;
mod window;
mod typography;

pub use self::inspect::{Inspected, InspectedStyle, inspected, inspecting, set_inspecting, settle_inspected};
pub use self::reveal::{grid_windows, reveal_shelf_card};
pub use self::lazy::set_realizer;
pub use self::media::{drag_pager, pager_at, release_pager};
use self::media::*;
pub use self::media::{
    PlayingVideo, VideoRequest, expanded_trailer, playing_video, set_expanded_trailer, player_video, set_player_video, SeekPreview, set_seek_preview,
    set_playing_video, take_video_request, video_playing, over_video};
use self::style::*;

#[derive(Clone, Debug, PartialEq)]
pub enum SkinTarget {
    Action(Arc<ResolvedAction>),
    Field(String, Option<Arc<ResolvedAction>>),
    Control,
}

pub struct SkinFrame {
    pub targets: Vec<(u64, SkinTarget)>,
    pub layout: HomeLayout,
}

static FIELD_KINDS: Mutex<Vec<(u64, InputKind)>> = Mutex::new(Vec::new());

pub(crate) fn field_kind(node: u64) -> Option<InputKind> {
    FIELD_KINDS
        .lock()
        .ok()?
        .iter()
        .find(|(id, _)| *id == node)
        .map(|(_, kind)| *kind)
}

thread_local! {
    static TOP_LAYER: Cell<bool> = const { Cell::new(false) };
}


fn calc_size(id: u32, view: Vec2, percent: Option<f32>) -> Option<f32> {
    crate::theme::stylesheet::math::get(id)?
        .eval(&crate::theme::stylesheet::math::Env::at(view, percent))
}

fn prop<'a>(node: &'a Resolved, key: &str) -> std::borrow::Cow<'a, str> {
    match node.props.get(key) {
        Some(Value::String(text)) => std::borrow::Cow::Borrowed(text.as_str()),
        Some(Value::Bool(true)) => std::borrow::Cow::Borrowed("true"),
        Some(Value::Bool(false)) => std::borrow::Cow::Borrowed("false"),
        Some(other) => std::borrow::Cow::Owned(fluxa_skin::display(other)),
        None => std::borrow::Cow::Borrowed(""),
    }
}
