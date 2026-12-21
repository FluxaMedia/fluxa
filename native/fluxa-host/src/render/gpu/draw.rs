use super::*;

const SEARCH_RESERVED: u64 = 384;

pub(super) struct Page<'a> {
    pub(super) screens: &'a Screens<'a>,
    pub(super) viewport: Viewport,
    pub(super) route: Route,
    pub(super) origin: Route,
    pub(super) folder: &'a fluxa_ui::FolderModel,
    pub(super) folder_tab: usize,
    pub(super) guide: &'a fluxa_ui::GuideModel,
    pub(super) welcome: Option<&'a mut fluxa_ui::WelcomeModel>,
    pub(super) profiles: Option<&'a mut fluxa_ui::ProfilesModel>,
    pub(super) player: Option<&'a PlayerModel>,
    pub(super) focused: Option<u64>,
    pub(super) keyboard: f32,
    pub(super) logical_size: [u32; 2],
}

pub(super) struct Overlays<'a> {
    pub(super) screens: &'a Screens<'a>,
    pub(super) viewport: Viewport,
    pub(super) route: Route,
    pub(super) mini: Option<&'a PlayerModel>,
    pub(super) menu: Option<&'a crate::menus::card_menu::MenuView>,
    pub(super) search: Option<&'a serde_json::Value>,
    pub(super) ambient: Option<&'a fluxa_ui::AmbientView>,
    pub(super) watch_together: Option<&'a mut fluxa_ui::WatchTogetherModel>,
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
}

pub(super) fn draw_page(
    context: &egui::Context,
    page: Page<'_>,
    assets: &mut HostAssets<'_>,
    under_modal: &mut Option<UnderModal>,
    layout: &mut HomeLayout,
) {
    let Page {
        screens,
        viewport,
        route,
        origin,
        folder,
        folder_tab,
        guide,
        welcome,
        profiles,
        player,
        focused,
        keyboard,
        logical_size,
    } = page;
    if let Some(scene) = crate::render::preview::gallery() {
        fluxa_ui::draw_gallery(
            fluxa_ui::gfx::Context::from_backend(context),
            viewport,
            &scene,
            assets,
        );
    } else if let Some(welcome) = welcome {
        let above_keyboard = Viewport {
            height: (viewport.height - keyboard).max(0.0),
            ..viewport
        };
        let tree = crate::skins::tree(screens, route, crate::skins::Extra::Welcome(&*welcome));
        if let Some(tree) = tree {
            let frame = fluxa_ui::draw_skin(
                fluxa_ui::gfx::Context::from_backend(context),
                above_keyboard,
                &tree,
                assets,
            );
            *layout = crate::skins::remember(frame);
        }
    } else if let Some(profiles) = profiles {
        crate::screens::profiles::sync_skin_fields(profiles);
        let tree = crate::skins::tree(screens, route, crate::skins::Extra::Profiles(&*profiles));
        if let Some(tree) = tree {
            let frame = fluxa_ui::draw_skin(
                fluxa_ui::gfx::Context::from_backend(context),
                viewport,
                &tree,
                assets,
            );
            *layout = crate::skins::remember(frame);
        }
    } else if let Some(player) = player {
        if fluxa_ui::is_sources_modal(viewport, player) {
            let size = [logical_size[0] as u32, logical_size[1] as u32];
            let reuse = under_modal.as_ref().is_some_and(|cached| {
                cached.route == origin
                    && cached.size == size
                    && cached.settled
                    && cached.drawn.elapsed() < UNDER_MODAL_REFRESH
            });
            if reuse {
                if let Some(cached) = under_modal.as_ref() {
                    context.memory_mut(|memory| {
                        for (layer, state) in &cached.areas {
                            memory.areas_mut().set_state(*layer, *state);
                        }
                    });
                    context.graphics_mut(|graphics| *graphics = cached.layers.clone());
                }
            } else {
                let under = viewport.with_scroll_y(0.0);
                if let Some(tree) = crate::skins::tree(
                    screens,
                    origin,
                    crate::skins::Extra::for_route(origin, folder, folder_tab, guide),
                ) {
                    fluxa_ui::draw_skin(
                        fluxa_ui::gfx::Context::from_backend(context),
                        under,
                        &tree,
                        assets,
                    );
                }
                let shapes = under_shapes(context);
                let settled = under_modal.as_ref().is_some_and(|previous| {
                    previous.route == origin && previous.size == size && previous.shapes == shapes
                });
                *under_modal = (!context.will_discard()).then(|| UnderModal {
                    route: origin,
                    size,
                    drawn: web_time::Instant::now(),
                    settled,
                    areas: under_areas(context),
                    shapes,
                    layers: context.graphics(|graphics| graphics.clone()),
                });
            }
        } else {
            *under_modal = None;
        }
        let sources_view = fluxa_ui::has_sources_view(player);
        let recommendations_view = fluxa_ui::has_recommendations_view(player);
        let tree = (fluxa_ui::player_skinnable(player) || sources_view || recommendations_view)
            .then(|| {
                crate::skins::tree(
                    screens,
                    route,
                    if recommendations_view {
                        crate::skins::Extra::Recommendations(player)
                    } else if sources_view {
                        crate::skins::Extra::Sources(player)
                    } else {
                        crate::skins::Extra::Player(player)
                    },
                )
            })
            .flatten();
        *layout = fluxa_ui::draw_player_with(
            fluxa_ui::gfx::Context::from_backend(context),
            viewport,
            player,
            assets,
            focused,
        );
        if let Some(tree) = tree {
            if recommendations_view {
                fluxa_ui::set_player_video(
                    fluxa_ui::gfx::Context::from_backend(context),
                    skin_video(player.video),
                );
            }
            let frame = fluxa_ui::draw_skin_overlay(
                fluxa_ui::gfx::Context::from_backend(context),
                viewport,
                &tree,
                assets,
            );
            let skin = crate::skins::remember(frame);
            layout.seek_to = skin.seek_to.or(layout.seek_to);
            merge(layout, skin);
        }
    } else if let Some(tree) = crate::skins::tree(
        screens,
        route,
        crate::skins::Extra::for_route(route, folder, folder_tab, guide),
    ) {
        let frame = fluxa_ui::draw_skin(
            fluxa_ui::gfx::Context::from_backend(context),
            viewport,
            &tree,
            assets,
        );
        *layout = crate::skins::remember(frame);
    }
}

pub(super) fn skin_video(texture: Option<egui::TextureId>) -> Option<egui::TextureId> {
    if crate::images::dom_images::plane() {
        texture.map(|_| fluxa_ui::DOM_TRAILER)
    } else {
        texture
    }
}

pub(super) fn draw_overlays(
    context: &egui::Context,
    overlays: Overlays<'_>,
    assets: &mut HostAssets<'_>,
    layout: &mut HomeLayout,
) {
    let Overlays {
        screens,
        viewport,
        route,
        mini,
        menu,
        search,
        ambient,
        watch_together,
        over_player,
        over_welcome,
        window_fullscreen,
    } = overlays;
    let settings = screens.settings;
    if let Some(mini) = mini {
        let skinned = crate::skins::tree(screens, route, crate::skins::Extra::Mini(mini));
        if let Some(tree) = skinned {
            let backend = fluxa_ui::gfx::Context::from_backend(context);
            fluxa_ui::set_player_video(&backend, skin_video(mini.video));
            let frame = fluxa_ui::draw_skin_pinned(&backend, viewport, &tree, assets, 96);
            let skin = crate::skins::remember_more(frame);
            merge(layout, skin);
        }
    }
    let backend = fluxa_ui::gfx::Context::from_backend(context);
    let modal_tree = fluxa_ui::detail_modal_is_open(&backend)
        .then(|| crate::skins::tree(screens, route, crate::skins::Extra::Modal))
        .flatten();
    if let Some(frame) = fluxa_ui::draw_skin_transient(
        &backend,
        viewport,
        modal_tree.as_ref(),
        assets,
        "detail-modal",
        256,
    ) {
        let skin = crate::skins::remember_more(frame);
        merge(layout, skin);
    }
    let skinned = menu
        .as_ref()
        .and_then(|menu| crate::skins::tree(screens, route, crate::skins::Extra::Menu(menu)));
    if let Some(frame) = fluxa_ui::draw_skin_transient(
        &fluxa_ui::gfx::Context::from_backend(context),
        viewport,
        skinned.as_ref(),
        assets,
        "menu",
        fluxa_ui::MENU_RESERVED,
    ) {
        let skin = crate::skins::remember_more(frame);
        merge(layout, skin);
    }
    let skinned = search
        .and_then(|data| crate::skins::tree(screens, route, crate::skins::Extra::Search(data)));
    if let Some(frame) = fluxa_ui::draw_skin_transient(
        &fluxa_ui::gfx::Context::from_backend(context),
        viewport,
        skinned.as_ref(),
        assets,
        "search",
        SEARCH_RESERVED,
    ) {
        let skin = crate::skins::remember_more(frame);
        merge(layout, skin);
    }
    if let Some(ambient) = ambient {
        fluxa_ui::draw_ambient(
            fluxa_ui::gfx::Context::from_backend(context),
            viewport,
            ambient,
            assets,
        );
    }
    if let Some(model) = watch_together {
        let skinned = crate::skins::tree(screens, route, crate::skins::Extra::Watch(model));
        if let Some(tree) = skinned {
            let frame = fluxa_ui::draw_skin_pinned(
                fluxa_ui::gfx::Context::from_backend(context),
                viewport,
                &tree,
                assets,
                128,
            );
            let skin = crate::skins::remember_more(frame);
            merge(layout, skin);
        }
    }
    if !over_player
        && let fluxa_ui::UpdateState::Available(version) = &settings.update.state
        && settings.update.popup
    {
        let skinned = crate::skins::tree(screens, route, crate::skins::Extra::Update(version));
        if let Some(tree) = skinned {
            let frame = fluxa_ui::draw_skin_pinned(
                fluxa_ui::gfx::Context::from_backend(context),
                viewport,
                &tree,
                assets,
                64,
            );
            let skin = crate::skins::remember_more(frame);
            merge(layout, skin);
        }
    }
    let dialog = fluxa_ui::dialog_data(settings);
    if route == Route::Settings
        && !dialog.is_null()
        && let Some(tree) = crate::skins::tree(screens, route, crate::skins::Extra::Dialog(&dialog))
    {
        let frame = fluxa_ui::draw_skin_pinned(
            fluxa_ui::gfx::Context::from_backend(context),
            viewport,
            &tree,
            assets,
            192,
        );
        let skin = crate::skins::remember_more(frame);
        merge(layout, skin);
    }
    if !over_player && !over_welcome {
        let expanded = fluxa_ui::expanded_trailer(&backend);
        let extra = match &expanded {
            Some(trailer) => crate::skins::Extra::Trailer(trailer),
            None => {
                crate::skins::Extra::Window(window_fullscreen, fluxa_ui::video_playing(&backend))
            }
        };
        let skinned = crate::skins::tree(screens, route, extra);
        if let Some(tree) = skinned {
            let frame = fluxa_ui::draw_skin_pinned(
                fluxa_ui::gfx::Context::from_backend(context),
                viewport,
                &tree,
                assets,
                32,
            );
            let skin = crate::skins::remember_more(frame);
            merge(layout, skin);
        }
    }
}

pub(super) fn finish_focus(
    context: &egui::Context,
    viewport: Viewport,
    layout: &mut HomeLayout,
    focused: Option<u64>,
    playing: bool,
    page: u64,
) {
    if fluxa_ui::take_focus_barrier(fluxa_ui::gfx::Context::from_backend(context)) {
        layout.focusable.clear();
    }
    let (bound, activated) =
        fluxa_ui::take_focus_targets(fluxa_ui::gfx::Context::from_backend(context));
    layout.focusable.extend(bound);
    layout.hovered = context
        .input(|input| input.pointer.hover_pos())
        .and_then(|pointer| {
            layout
                .focusable
                .iter()
                .rev()
                .find(|(_, rect)| rect.contains(pointer))
                .copied()
        });
    layout.neighbors.extend(fluxa_ui::take_focus_neighbors(
        fluxa_ui::gfx::Context::from_backend(context),
    ));
    layout.activated = layout.activated.or(activated);
    fluxa_ui::draw_focus(
        fluxa_ui::gfx::Context::from_backend(context),
        viewport,
        layout,
        focused,
        playing,
        page,
    );
    if context.output(|output| output.cursor_icon) == egui::CursorIcon::Default
        && let Some(pointer) = context.input(|input| input.pointer.hover_pos())
        && layout
            .focusable
            .iter()
            .any(|(_, rect)| rect.contains(pointer))
    {
        context.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if crate::render::preview::outlines() {
        fluxa_ui::draw_target_outlines(fluxa_ui::gfx::Context::from_backend(context), layout);
    }
}

pub(super) fn draw_notices(
    context: &egui::Context,
    screens: &Screens<'_>,
    viewport: Viewport,
    route: Route,
    player: Option<&PlayerModel>,
    assets: &mut HostAssets<'_>,
    launch: f32,
) {
    let home = screens.home;
    if let Some(tip) = home.hover_tip.as_ref() {
        let skinned = crate::skins::tree(screens, route, crate::skins::Extra::Tip(tip));
        if let Some(tree) = skinned {
            fluxa_ui::draw_skin_overlay(
                fluxa_ui::gfx::Context::from_backend(context),
                viewport,
                &tree,
                assets,
            );
        }
    }
    if let Some(player) = player
        && let Some((data, opacity)) = fluxa_ui::player_toast_data(
            player,
            viewport.form_factor == fluxa_ui::UiFormFactor::Mobile,
        )
        && let Some(tree) =
            crate::skins::tree(screens, route, crate::skins::Extra::PlayerToast(&data))
    {
        fluxa_ui::draw_skin_faded(
            fluxa_ui::gfx::Context::from_backend(context),
            viewport,
            &tree,
            assets,
            opacity,
        );
    }
    if let Some((text, opacity)) = home.notice.as_ref() {
        let skinned = crate::skins::tree(screens, route, crate::skins::Extra::Toast(text));
        if let Some(tree) = skinned {
            fluxa_ui::draw_skin_faded(
                fluxa_ui::gfx::Context::from_backend(context),
                viewport,
                &tree,
                assets,
                *opacity,
            );
        }
    }
    fluxa_ui::draw_launch(
        fluxa_ui::gfx::Context::from_backend(context),
        viewport,
        assets,
        launch,
    );
}
