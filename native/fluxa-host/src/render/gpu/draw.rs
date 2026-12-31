use super::*;

pub(super) struct Overlays<'a> {
    pub(super) screens: &'a Screens<'a>,
    pub(super) viewport: Viewport,
    pub(super) route: Route,
    pub(super) mini: Option<&'a PlayerModel>,
    pub(super) menu: Option<&'a crate::menus::card_menu::MenuView>,
    pub(super) search: Option<&'a serde_json::Value>,
    pub(super) watch_together: Option<&'a mut fluxa_ui::WatchTogetherModel>,
    pub(super) phone_entry: Option<&'a serde_json::Value>,
    pub(super) over_player: bool,
    pub(super) over_welcome: bool,
    pub(super) window_fullscreen: bool,
}

pub(super) fn merge(layout: &mut HomeLayout, skin: HomeLayout) {
    layout.activated = skin.activated.or(layout.activated.take());
    if skin.text_input_node.is_some() {
        layout.text_input = skin.text_input;
        layout.text_input_node = skin.text_input_node;
    }
    layout.focusable.extend(skin.focusable);
    layout.clipped.extend(skin.clipped);
    layout.scrolled.extend(skin.scrolled);
}

pub(super) fn skin_video(texture: Option<fluxa_ui::gfx::TextureId>) -> Option<fluxa_ui::gfx::TextureId> {
    if crate::images::dom_images::plane() {
        texture.map(|_| fluxa_ui::DOM_TRAILER)
    } else {
        texture
    }
}
