#![recursion_limit = "256"]
use crate::gfx::{Align2, Color32, FontId, Id, Pos2, Rect, RichText, Sense, TextureId, Vec2};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, hash::Hash, sync::OnceLock, time::Duration};

pub use util::fast::Fx as FastHasher;
mod geometry;
mod input;
mod render;
mod screens;
mod theme;
mod util;
mod widgets;
pub use render::fonts;
pub use util::capture;
pub use util::stats;
pub mod gfx;
mod model;
mod skin;

use geometry::flex::*;
pub use geometry::layout::*;
pub use geometry::metrics::*;
use input::interact::FocusNode;
pub use input::interact::{
    Dir, Neighbors, Pinch, begin_focus_frame, is_auto_node, pinch, set_auto_focus,
    take_focus_barrier, take_focus_neighbors, take_focus_targets,
};
pub use input::navigation::*;
pub use input::nodes::*;
pub use input::scroll_physics::{ScrollFeel, ScrollMotion, VelocityTracker, drag as scroll_drag};
pub use input::scroll_region::{
    ScrollAxis, ScrollId, ScrollRegion, report_scroll_region, set_strip_offset, take_scroll_regions,
};
pub use model::*;
use render::draw::*;
use render::paint::*;
pub use screens::home::*;
pub use screens::home_category::{HomeCategory, home_category, set_home_category};
pub use skin::{
    BUILT_NODES, CARD_HITS, CARD_MISSES, EditView, MountedSkin, PaintInput, PlayingVideo, SharedShaper,
    SkinFrame, SkinTarget, VideoRequest, draw_skin, draw_skin_faded, draw_skin_overlay,
    draw_skin_pinned, draw_skin_transient, expanded_trailer, grid_windows, pager_swipe,
    reveal_shelf_card, row_strip, set_expanded_trailer, player_video, playing_video, set_player_video, set_playing_video,
    set_edit_view, set_realizer, skin_group_rect, take_skips, take_video_request, transient_opacity,
    video_playing, prime,
};
use theme::style::*;
pub(crate) use theme::stylesheet::vars;
pub use theme::stylesheet::{reload_styles, reload_styles_with};
pub use util::memo::Memo;
pub use widgets::card_logos::{enable_card_logos, resolve_card_logos, take_wanted_logos};
pub use widgets::components::{
    DetailModalOutcome, detail_modal_is_open, push_detail_modal_outcome, set_detail_modal_open,
    set_screen_covered, set_ui_settled, take_detail_modal_outcome,
};
pub use widgets::sidebar::{
    set_immersive, set_nav_focus, set_nav_live, set_nav_search, set_nav_sidebar, take_nav_search,
};
pub fn metric(name: &str) -> f32 {
    vars::px(name)
}
pub use screens::update::set_nav_update;

pub use input::haptics::{Haptic, buzz, take_haptic};
pub use input::ime::{ImeOp, ImeState};
pub use screens::ambient::{
    AmbientView, HOLD_AT as AMBIENT_HOLD_AT, MOTION_COUNT as AMBIENT_MOTIONS,
    OVERLAY_IN as AMBIENT_FADE_IN, OVERLAY_OUT as AMBIENT_FADE_OUT,
    SLIDE_SECONDS as AMBIENT_SLIDE_SECONDS, ambient_nodes, draw_ambient, next_motion as next_ambient_motion,
};
pub use screens::calendar::calendar_data;
pub use theme::motion::{page_transition, reduce_motion, set_reduce_motion};
pub use widgets::card_registry::{card_preview, card_raw, register_cards};
pub use widgets::components::{
    ActionMenuItem, DOM_TRAILER, FocusedField, Glass, ImageFit, ImageHole, InputKind,
    LAUNCH_SECONDS, NODE_DISCOVER_RECENT_BASE, PendingField, SubtitleLook, VideoHole,
    caret_flip_after, caret_rect, discover_recent, dismiss_text_toolbar, draw_launch, launch_nodes,
    focused_field, input_kind, is_text_node, keyboard_inset, launch_elapsed, launch_holds,
    launch_waiting, request_field_focus, set_input_caret, set_keyboard_inset, set_liquid_glass,
    set_pending_field, text_grip_hit,
};
pub use widgets::poster_overlay::{
    Enrichment, NumberColor, NumberStyle, Personal, PersonalIndex, PosterOverlays, TopNumbers,
    poster_rank, set_poster_enrichment, set_poster_landscape, set_poster_overlays,
    set_poster_personal, set_rating_logos, set_top_numbers,
};

pub use screens::detail::detail_data;
pub use screens::folder::folder_data;
pub use screens::gallery::draw_gallery;
pub use screens::guide::guide_data;
pub use screens::guide::{
    GuideChannel, GuideModel, GuideProgramme, NODE_GUIDE_CELL_SPAN, NODE_GUIDE_ROW_STRIDE,
};
pub use screens::player::{
    ChapterSpan, NextEpisodeCard, PanelRow, PanelStep, PlayerModel, PlayerOptions, PlayerPanel,
    PlayerSource, PlayerToast, SegmentSpan, SkipCard, SkipKind, SourceBadge, StatsSection,
    SyncRole, ToastGauge, content_warning_duration, draw_player_with, format_time, player_base, player_cue, set_skin_cue,
    has_recommendations_view, has_sources_view, is_sources_modal, player_data, player_data_for,
    player_skinnable, player_toast_data, recommendations_data, sources_data, subtitle_lift,
    torrent_status_lines,
};
pub use screens::profiles::{
    PinFailure, PinPrompt, PinPurpose, ProfileAvatar, ProfileAvatarPack, ProfileDraft,
    ProfileEntry, ProfilePickerSettings, ProfilesMode, ProfilesModel, ProfilesRequest,
    profiles_data,
};
pub use screens::settings::{
    ACCOUNT_PROVIDERS, ADDON_NAME_LIMIT, APP_ICON_KEY, AccountPrompt, AmbientCatalogRow,
    BadgeCustomRow, BadgePackRow, CollectionEdit, CollectionListRow, DetailSectionRow, FieldKind,
    FolderEdit, FormatterPresetRow, FormatterRow, POSTER_FIELDS, PlayerBadgeChoice,
    REPORT_BODY_LIMIT, REPORT_TITLE_LIMIT, SETTINGS_SECTIONS, SettingsModel, SettingsRow,
    SettingsSearchEntry, SettingsSection, ShortcutRow, SpeedState, SpeedView, UpdateState,
    UpdateView, account_source, account_source_state, addon_action, addon_action_node,
    addon_configure_url, addon_enabled, addon_title, addon_tracking_consent, addon_transport_url,
    addons_page, badge_input, badge_input_label, category_pages, collection_input,
    collection_input_label, collection_view_modes, dialog_data, kit_section, option_label,
    plugin_config_fields, plugin_config_input, poster_field, server_index, server_input,
    settings_data, settings_link_url, settings_model_from_core_snapshot, settings_page_for_node,
    settings_row_by_index, settings_row_label, settings_search_entries, setup_accepts,
    setup_export, subtitle_style_rows,
};
pub use screens::watch_together::{
    WatchChatView, WatchMemberView, WatchTicket, WatchTogetherModel, WatchTogetherRequest,
    waiting_member, watch_data,
};
pub use screens::welcome::{WelcomeModel, WelcomeQr, WelcomeRequest, welcome_data};

pub fn draw_target_outlines(context: &crate::gfx::Context, layout: &HomeLayout) {
    let painter = context.layer_painter(crate::gfx::LayerId::new(
        crate::gfx::Order::Debug,
        crate::gfx::Id::new("fluxa-target-outlines"),
    ));
    for (node, rect) in &layout.focusable {
        painter.rect_stroke(
            *rect,
            0.0,
            crate::gfx::Stroke::new(1.0, crate::vars::paint("debug-outline")),
            crate::gfx::StrokeKind::Inside,
        );
        painter.text(
            rect.left_top(),
            crate::gfx::Align2::LEFT_TOP,
            node.to_string(),
            crate::gfx::FontId::monospace(9.0),
            crate::vars::paint("debug-outline"),
        );
    }
}

pub fn draw_focus(
    context: &crate::gfx::Context,
    viewport: Viewport,
    layout: &HomeLayout,
    focused: Option<u64>,
    in_player: bool,
    scope: u64,
) {
    let painter = context.layer_painter(crate::gfx::LayerId::new(
        crate::gfx::Order::Debug,
        crate::gfx::Id::new("fluxa-focus"),
    ));
    widgets::components::focus_ring(
        &painter,
        &layout.focusable,
        focused,
        viewport,
        in_player,
        scope,
    );
}

static SKIN_STRINGS: std::sync::RwLock<Vec<(String, std::sync::Arc<HashMap<String, String>>)>> =
    std::sync::RwLock::new(Vec::new());

pub fn set_skin_strings(tables: impl IntoIterator<Item = (String, HashMap<String, String>)>) {
    if let Ok(mut slot) = SKIN_STRINGS.write() {
        *slot = tables
            .into_iter()
            .map(|(code, table)| (code, std::sync::Arc::new(table)))
            .collect();
    }
}

fn skin_string(key: &str, language: &str) -> Option<String> {
    let tables = SKIN_STRINGS.read().ok()?;
    let code = tables
        .iter()
        .filter(|(code, _)| {
            language.starts_with(code.as_str()) || (code == "he" && language.starts_with("iw"))
        })
        .max_by_key(|(code, _)| code.len())?;
    code.1.get(key).cloned()
}

fn skin_english(key: &str) -> Option<String> {
    let tables = SKIN_STRINGS.read().ok()?;
    tables
        .iter()
        .find(|(code, _)| code == "en")?
        .1
        .get(key)
        .cloned()
}

pub fn localized(key: &str, language: &str) -> String {
    localized_or(key, key, language)
}

pub fn localized_or(key: &str, fallback: &str, language: &str) -> String {
    static ENGLISH: OnceLock<serde_json::Value> = OnceLock::new();
    static TURKISH: OnceLock<serde_json::Value> = OnceLock::new();
    static ARABIC: OnceLock<serde_json::Value> = OnceLock::new();
    static HEBREW: OnceLock<serde_json::Value> = OnceLock::new();
    let english = ENGLISH.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../shared/skins/default/languages/english_us.json"
        ))
        .expect("English translations")
    });
    let selected = if language.starts_with("tr") {
        TURKISH.get_or_init(|| {
            serde_json::from_str(include_str!(
                "../../../shared/skins/default/languages/tr_tr.json"
            ))
            .expect("Turkish translations")
        })
    } else if language.starts_with("ar") {
        ARABIC.get_or_init(|| {
            serde_json::from_str(include_str!(
                "../../../shared/skins/default/languages/ar.json"
            ))
            .expect("Arabic translations")
        })
    } else if language.starts_with("he") || language.starts_with("iw") {
        HEBREW.get_or_init(|| {
            serde_json::from_str(include_str!(
                "../../../shared/skins/default/languages/he.json"
            ))
            .expect("Hebrew translations")
        })
    } else {
        english
    };
    if let Some(found) = skin_string(key, language) {
        return found;
    }
    selected
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .or_else(|| skin_english(key))
        .or_else(|| {
            english
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| fallback.to_owned())
}

pub trait Root {
    fn get(&self, name: &str) -> Option<&serde_json::Value>;
    fn pointer(&self, path: &str) -> Option<&serde_json::Value>;
    fn shared(&self, _name: &str) -> Option<std::sync::Arc<serde_json::Value>> {
        None
    }
}

impl Root for serde_json::Value {
    fn get(&self, name: &str) -> Option<&serde_json::Value> {
        serde_json::Value::get(self, name)
    }

    fn pointer(&self, path: &str) -> Option<&serde_json::Value> {
        serde_json::Value::pointer(self, path)
    }
}

fn snapshot_language(snapshot: &impl Root) -> String {
    snapshot
        .pointer("/settings/values/language")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("en")
        .to_owned()
}

fn tv_default(key: &str) -> bool {
    manifest_settings()
        .iter()
        .any(|entry| entry["key"] == key && entry["tvDefault"] == true)
}

fn manifest_settings() -> &'static [serde_json::Value] {
    static SETTINGS: OnceLock<Vec<serde_json::Value>> = OnceLock::new();
    SETTINGS.get_or_init(|| {
        let mut manifest: serde_json::Value = serde_json::from_str(include_str!(
            "../../../core/fluxa-core/settings/settings-manifest.json"
        ))
        .expect("Core settings manifest");
        match manifest["settings"].take() {
            serde_json::Value::Array(settings) => settings,
            _ => Vec::new(),
        }
    })
}

fn setting_default(key: &str) -> Option<&'static serde_json::Value> {
    static DEFAULTS: OnceLock<HashMap<String, serde_json::Value>> = OnceLock::new();
    DEFAULTS
        .get_or_init(|| {
            manifest_settings()
                .iter()
                .filter_map(|entry| {
                    Some((
                        entry.get("key")?.as_str()?.to_owned(),
                        entry.get("default")?.clone(),
                    ))
                })
                .collect()
        })
        .get(key)
}

#[cfg(test)]
mod tests;

pub(crate) fn strings_sig(hasher: &mut impl std::hash::Hasher) {
    if let Ok(tables) = SKIN_STRINGS.read() {
        for (code, table) in tables.iter() {
            code.hash(hasher);
            (std::sync::Arc::as_ptr(table) as usize).hash(hasher);
        }
    }
}
