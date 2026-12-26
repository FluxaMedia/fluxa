use std::sync::Arc;

use fluxa_skin::Resolved;
use fluxa_ui::MountedSkin;

use super::*;

pub(super) const MINI: usize = 0;
pub(super) const MODAL: usize = 1;
pub(super) const MENU: usize = fluxa_ui::MENU_LAYER - 1;
pub(super) const SEARCH: usize = 3;
pub(super) const WATCH: usize = 4;
pub(super) const UPDATE: usize = 5;
pub(super) const DIALOG: usize = 6;
pub(super) const WINDOW: usize = 7;
pub(super) const TIP: usize = 8;
pub(super) const TOAST: usize = 9;
pub(super) const PLAYER_TOAST: usize = 10;
pub(super) const UNDER: usize = 11;
pub(super) const INSPECTOR: usize = 12;
pub(super) const COUNT: usize = 13;

#[derive(Clone, Copy)]
pub(super) enum Fade {
    Plain,
    Transient(&'static str),
    Opacity(f32),
}

pub(super) struct Spec {
    pub(super) slot: usize,
    pub(super) tree: Option<Arc<Vec<Resolved>>>,
    pub(super) fade: Fade,
}

pub(super) struct Overlay {
    pub(super) skin: MountedSkin,
    pub(super) last: Option<Arc<Vec<Resolved>>>,
}

impl Overlay {
    pub(super) fn stack() -> Vec<Self> {
        (0..COUNT)
            .map(|slot| Self {
                skin: fresh(slot),
                last: None,
            })
            .collect()
    }

    pub(super) fn resolve(
        &mut self,
        context: &fluxa_ui::gfx::Context,
        spec: &Spec,
    ) -> Option<(Arc<Vec<Resolved>>, f32)> {
        match spec.fade {
            Fade::Plain => spec.tree.clone().map(|tree| (tree, 1.0)),
            Fade::Opacity(opacity) => spec.tree.clone().map(|tree| (tree, opacity)),
            Fade::Transient(key) => {
                let opacity = fluxa_ui::transient_opacity(context, key, spec.tree.is_some());
                if spec.tree.is_some() {
                    self.last = spec.tree.clone();
                }
                if opacity <= 0.0 {
                    self.last = None;
                    return None;
                }
                self.last.clone().map(|tree| (tree, opacity))
            }
        }
    }
}

pub(super) fn fresh(slot: usize) -> MountedSkin {
    if slot == UNDER {
        MountedSkin::beneath()
    } else if slot == INSPECTOR {
        MountedSkin::stacked(slot + 1).uninspected()
    } else {
        MountedSkin::stacked(slot + 1)
    }
}

pub(super) fn specs(
    overlays: &Overlays<'_>,
    context: &fluxa_ui::gfx::Context,
    player: Option<&PlayerModel>,
    under: Option<Arc<Vec<Resolved>>>,
) -> Vec<Spec> {
    let screens = overlays.screens;
    let route = overlays.route;
    let settings = screens.settings;
    let home = screens.home;
    let mut specs = Vec::new();
    fluxa_ui::set_seek_preview(
        context,
        player.map(|player| fluxa_ui::SeekPreview {
            thumbnail: player.thumbnail,
            chapters: player.chapters.clone(),
        }),
    );
    if let Some(mini) = overlays.mini {
        fluxa_ui::set_player_video(context, super::draw::skin_video(mini.video));
    }
    specs.push(Spec {
        slot: MINI,
        tree: overlays
            .mini
            .and_then(|mini| crate::skins::tree(screens, route, crate::skins::Extra::Mini(mini))),
        fade: Fade::Plain,
    });
    let modal = fluxa_ui::detail_modal_is_open(context)
        .then(|| crate::skins::tree(screens, route, crate::skins::Extra::Modal))
        .flatten();
    specs.push(Spec {
        slot: MODAL,
        tree: modal,
        fade: Fade::Transient("detail-modal"),
    });
    specs.push(Spec {
        slot: MENU,
        tree: overlays
            .menu
            .and_then(|menu| crate::skins::tree(screens, route, crate::skins::Extra::Menu(menu))),
        fade: Fade::Transient("menu"),
    });
    specs.push(Spec {
        slot: SEARCH,
        tree: overlays
            .search
            .and_then(|data| crate::skins::tree(screens, route, crate::skins::Extra::Search(data))),
        fade: Fade::Transient("search"),
    });
    specs.push(Spec {
        slot: WATCH,
        tree: overlays.watch_together.as_deref().and_then(|model| {
            crate::skins::tree(screens, route, crate::skins::Extra::Watch(model))
        }),
        fade: Fade::Plain,
    });
    let update = match &settings.update.state {
        fluxa_ui::UpdateState::Available(version)
            if !overlays.over_player && settings.update.popup =>
        {
            crate::skins::tree(screens, route, crate::skins::Extra::Update(version))
        }
        _ if !overlays.over_player
            && !overlays.over_welcome
            && !settings.update.whats_new.is_null() =>
        {
            crate::skins::tree(
                screens,
                route,
                crate::skins::Extra::WhatsNew(&settings.update.whats_new),
            )
        }
        _ => None,
    };
    specs.push(Spec {
        slot: UPDATE,
        tree: update,
        fade: Fade::Plain,
    });
    let dialog = fluxa_ui::dialog_data(settings);
    let dialog = (route == Route::Settings && !dialog.is_null())
        .then(|| crate::skins::tree(screens, route, crate::skins::Extra::Dialog(&dialog)))
        .flatten();
    specs.push(Spec {
        slot: DIALOG,
        tree: dialog,
        fade: Fade::Plain,
    });
    let window = (!overlays.over_player && !overlays.over_welcome)
        .then(|| {
            let expanded = fluxa_ui::expanded_trailer(context);
            let extra = match &expanded {
                Some(trailer) => crate::skins::Extra::Trailer(trailer),
                None => crate::skins::Extra::Window(overlays.window_fullscreen),
            };
            crate::skins::tree(screens, route, extra)
        })
        .flatten();
    specs.push(Spec {
        slot: WINDOW,
        tree: window,
        fade: Fade::Plain,
    });
    specs.push(Spec {
        slot: TIP,
        tree: home
            .hover_tip
            .as_ref()
            .and_then(|tip| crate::skins::tree(screens, route, crate::skins::Extra::Tip(tip))),
        fade: Fade::Plain,
    });
    let (toast, opacity) = match home.notice.as_ref() {
        Some((text, opacity)) => (
            crate::skins::tree(screens, route, crate::skins::Extra::Toast(text)),
            *opacity,
        ),
        None => (None, 1.0),
    };
    specs.push(Spec {
        slot: TOAST,
        tree: toast,
        fade: Fade::Opacity(opacity),
    });
    specs.push(Spec {
        slot: UNDER,
        tree: under,
        fade: Fade::Plain,
    });
    let (player_toast, player_opacity) = player
        .and_then(|player| {
            fluxa_ui::player_toast_data(
                player,
                overlays.viewport.form_factor == fluxa_ui::UiFormFactor::Mobile,
            )
        })
        .map_or((None, 1.0), |(data, opacity)| {
            (
                crate::skins::tree(screens, route, crate::skins::Extra::PlayerToast(&data)),
                opacity,
            )
        });
    specs.push(Spec {
        slot: PLAYER_TOAST,
        tree: player_toast,
        fade: Fade::Opacity(player_opacity),
    });
    let inspector = fluxa_ui::inspected().and_then(|found| {
        let data = crate::skins::inspector_data(&found, settings.language());
        crate::skins::tree(screens, route, crate::skins::Extra::Inspector(&data))
    });
    specs.push(Spec {
        slot: INSPECTOR,
        tree: inspector,
        fade: Fade::Plain,
    });
    specs
}

pub(super) fn modal(tree: &[Resolved]) -> bool {
    tree.iter().any(|node| {
        node.props.get("modal").is_some_and(fluxa_skin::truthy) || modal(&node.children)
    })
}
