use super::*;

const LAUNCH_WARM_EVERY: web_time::Duration = web_time::Duration::from_millis(300);

pub(super) struct UnderModal {
    pub(super) route: Route,
    pub(super) size: [u32; 2],
    pub(super) drawn: web_time::Instant,
    pub(super) settled: bool,
    pub(super) areas: Vec<(egui::LayerId, egui::containers::AreaState)>,
    pub(super) shapes: Vec<egui::epaint::ClippedShape>,
    pub(super) layers: egui::layers::GraphicLayers,
}

pub(super) fn clear_value(color: fluxa_geom::Color32, srgb: bool) -> wgpu::Color {
    let [r, g, b, a] = if srgb {
        fluxa_geom::Rgba::from(color).to_array()
    } else {
        color.to_normalized_gamma_f32()
    };
    wgpu::Color {
        r: f64::from(r),
        g: f64::from(g),
        b: f64::from(b),
        a: f64::from(a),
    }
}

pub(super) fn under_areas(
    context: &egui::Context,
) -> Vec<(egui::LayerId, egui::containers::AreaState)> {
    let layers = context.memory(|memory| memory.areas().visible_layer_ids());
    layers
        .into_iter()
        .filter_map(|layer| Some((layer, egui::containers::AreaState::load(context, layer.id)?)))
        .collect()
}

pub(super) fn under_shapes(context: &egui::Context) -> Vec<egui::epaint::ClippedShape> {
    let layers: Vec<egui::LayerId> = context.memory(|memory| memory.layer_ids().collect());
    context.graphics(|graphics| {
        layers
            .into_iter()
            .filter_map(|layer| graphics.get(layer))
            .flat_map(|list| list.all_entries().cloned())
            .collect()
    })
}

pub(super) const UNDER_MODAL_REFRESH: Duration = Duration::from_secs(1);

impl Gpu {
    pub(crate) fn render(
        &mut self,
        route: Route,
        origin: Route,
        home: &HomeModel,
        library: &fluxa_ui::Memo<LibraryModel>,
        library_tab: LibraryTab,
        discover: &DiscoverModel,
        folder: &fluxa_ui::FolderModel,
        folder_tab: usize,
        calendar: &CalendarModel,
        guide: &fluxa_ui::GuideModel,
        detail: &DetailModel,
        settings: &SettingsModel,
        mut profiles: Option<&mut fluxa_ui::ProfilesModel>,
        mut welcome: Option<&mut fluxa_ui::WelcomeModel>,
        custom_background: Option<&str>,
        player: Option<&PlayerModel>,
        focused: Option<u64>,
        safe_bottom: f32,
        scroll_y: f32,
        events: Vec<fluxa_input::Event>,
        modifiers: fluxa_input::Modifiers,
        pre_present: Option<&PrePresent>,
        menu: Option<&crate::menus::card_menu::MenuView>,
        search: Option<&serde_json::Value>,
        ambient: Option<&fluxa_ui::AmbientView>,
        mut watch_together: Option<&mut fluxa_ui::WatchTogetherModel>,
        timer: &mut FrameTimer,
    ) -> Result<FrameOutput, String> {
        if let Some(error) = self.presenter.as_ref().and_then(Presenter::take_failure) {
            self.forget_presented();
            return Err(error);
        }
        let pipelined = pre_present.is_none() && self.hdr.is_none();
        if !pipelined {
            self.flush();
        }
        let mini = player.filter(|player| player.minimized);
        let player = player.filter(|player| !player.minimized);
        let hides_cursor =
            player.is_some_and(|player| !player.controls_visible && player.panel.is_none());
        let passthrough =
            player.is_some_and(|player| player.passthrough && player.recommendations.is_empty());
        self.artwork.poll(&self.egui_context);
        self.artwork.begin_frame();
        timer.mark("artwork");
        let screen_size = [self.config.width, self.config.height];
        let logical_size = [
            (screen_size[0] as f32 / self.density).round().max(1.0) as u32,
            (screen_size[1] as f32 / self.density).round().max(1.0) as u32,
        ];
        let side_inset =
            fluxa_ui::Viewport::new(logical_size[0], logical_size[1], home.form_factor.into())
                .side_inset;
        let input_events = events.clone();
        let raw_input = egui::RawInput {
            max_texture_side: Some(self.device.limits().max_texture_dimension_2d as usize),
            viewports: std::iter::once((
                egui::ViewportId::ROOT,
                egui::ViewportInfo {
                    native_pixels_per_point: Some(self.density),
                    ..Default::default()
                },
            ))
            .collect(),
            screen_rect: Some(EguiRect::from_min_size(
                Pos2::new(-side_inset, 0.0),
                Vec2::new(logical_size[0] as f32, logical_size[1] as f32),
            )),
            time: Some(self.started_at.elapsed().as_secs_f64()),
            events: (modifiers != self.modifiers)
                .then_some(egui::Event::ModifiersChanged(
                    crate::render::egui_input::egui_modifiers(modifiers),
                ))
                .into_iter()
                .chain(
                    events
                        .into_iter()
                        .map(crate::render::egui_input::egui_event),
                )
                .collect(),
            focused: true,
            ..Default::default()
        };
        self.modifiers = modifiers;
        let brand_icon = fluxa_core::app_icon::resolve_app_icon(settings.app_icon());
        if brand_icon.id != self.brand_icon.id {
            self.brand_icon = brand_icon;
            if let Some(image) = crate::app_icon_rgba(&brand_icon.id, 512) {
                self.brand_mark = Some(self.egui_context.load_texture(
                    "fluxa-brand-mark",
                    egui::ColorImage::from_rgba_premultiplied(
                        [image.width() as usize, image.height() as usize],
                        image.as_raw(),
                    ),
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        if route == Route::Settings && self.app_icons.is_empty() {
            for icon in fluxa_core::app_icon::app_icons() {
                if let Some(image) = crate::app_icon_rgba(&icon.id, 128) {
                    let texture = self.egui_context.load_texture(
                        format!("fluxa-app-icon-{}", icon.id),
                        egui::ColorImage::from_rgba_premultiplied(
                            [image.width() as usize, image.height() as usize],
                            image.as_raw(),
                        ),
                        egui::TextureOptions::LINEAR,
                    );
                    self.app_icons.push((icon.id.to_string(), texture));
                }
            }
        }
        self.sync_theme_assets();
        if let Some(id) = settings
            .value("themeId")
            .and_then(serde_json::Value::as_str)
        {
            fluxa_theme::theme::set_selected_theme(id);
        }
        fluxa_ui::set_liquid_glass(settings.bool_value("liquidGlass"));
        fluxa_ui::set_poster_landscape(settings.poster_landscape());
        fluxa_ui::set_nav_language(&home.language);
        fluxa_ui::set_poster_overlays(
            fluxa_ui::gfx::Context::from_backend(&self.egui_context),
            settings.poster_overlays(),
        );
        fluxa_ui::set_top_numbers(settings.top_numbers());
        fluxa_ui::set_poster_personal(
            fluxa_ui::gfx::Context::from_backend(&self.egui_context),
            library.personal.clone(),
        );
        let mut rendered_layout = HomeLayout::default();
        let screens = Screens {
            home,
            settings,
            library,
            library_tab,
            discover,
            calendar,
            detail,
        };
        if (welcome.is_some() && mounted_welcome_enabled())
            || (welcome.is_none() && profiles.is_some() && mounted_enabled(Route::Profiles))
            || (welcome.is_none()
                && profiles.is_none()
                && player.is_none()
                && mounted_enabled(route))
            || (welcome.is_none()
                && profiles.is_none()
                && player.is_some_and(|model| {
                    fluxa_ui::player_skinnable(model)
                        || fluxa_ui::has_sources_view(model)
                        || fluxa_ui::has_recommendations_view(model)
                })
                && mounted_enabled(Route::Player))
        {
            if let Some(model) = profiles.as_deref_mut() {
                crate::screens::profiles::sync_skin_fields(model);
            }
            let mut viewport =
                Viewport::new(logical_size[0], logical_size[1], home.form_factor.into())
                    .with_platform(home.platform)
                    .with_safe_bottom(safe_bottom)
                    .with_scroll_y(scroll_y);
            viewport.height = (viewport.height - self.keyboard).max(0.0);
            let extra = match (welcome.as_deref(), profiles.as_deref(), player) {
                (Some(model), _, _) => crate::skins::Extra::Welcome(model),
                (None, Some(model), _) => crate::skins::Extra::Profiles(model),
                (None, None, Some(model)) => {
                    if fluxa_ui::has_recommendations_view(model) {
                        crate::skins::Extra::Recommendations(model)
                    } else if fluxa_ui::has_sources_view(model) {
                        crate::skins::Extra::Sources(model)
                    } else {
                        crate::skins::Extra::Player(model)
                    }
                }
                (None, None, None) => crate::skins::Extra::for_route(route, folder, folder_tab, guide),
            };
            let overlays = Overlays {
                screens: &screens,
                viewport,
                route,
                mini,
                menu,
                search,
                ambient: None,
                watch_together: watch_together.as_deref_mut(),
                over_player: player.is_some() || profiles.is_some(),
                over_welcome: welcome.is_some(),
                window_fullscreen: self.window_fullscreen,
            };
            let under = player
                .filter(|model| fluxa_ui::is_sources_modal(viewport, model))
                .and_then(|_| {
                    crate::skins::tree(
                        &screens,
                        origin,
                        crate::skins::Extra::for_route(origin, folder, folder_tab, guide),
                    )
                });
            let specs = layers::specs(
                &overlays,
                &fluxa_ui::gfx::Context::from_backend(&self.egui_context),
                player,
                under,
            );
            return self.render_mounted(
                extra,
                &screens,
                route,
                viewport,
                focused,
                raw_input,
                input_events,
                custom_background,
                home,
                specs,
                player,
                pre_present,
            );
        }
        fluxa_ui::set_skin_cue(false);
        self.mounted_welcome = None;
        let keyboard = self.keyboard;
        let window_fullscreen = self.window_fullscreen;
        let _ = self.artwork.texture_for_priority(
            home.profile_avatar_url.as_deref(),
            [96, 96],
            ArtworkFetchPriority::Visible,
        );
        let mut under_modal = self.under_modal.take();
        let artwork_ready = self.launch_warmed
            && !self.artwork.fetcher.has_foreground_pending()
            && !self.artwork.converting();
        let (mut warmed, mut warmed_at) = (self.launch_warmed, self.launch_drawn_at);
        let output = self.egui_context.run_ui(raw_input, |ui| {
            let mut assets = HostAssets {
                background: self
                    .theme_background
                    .as_ref()
                    .map(|(texture, size)| (texture.id(), *size)),
                brand_mark: self.brand_mark.as_ref().map(egui::TextureHandle::id),
                brand_colors: Some([
                    hex_color(&self.brand_icon.from),
                    hex_color(&self.brand_icon.to),
                ]),
                app_icons: &self.app_icons,
                ambient_glow: self.ambient_glow.id(),
                artwork: &mut self.artwork,
                icons: &self.icons,
                profile_name: home.profile_name.as_deref(),
                profile_avatar_url: home.profile_avatar_url.as_deref(),
                custom_background,
                playback_unavailable: home.playback_unavailable.as_deref(),
                mirror: self.mirror,
                launch: &mut self.launch_clip,
                context: self.egui_context.clone(),
            };
            let viewport = Viewport::new(logical_size[0], logical_size[1], home.form_factor.into())
                .with_platform(home.platform)
                .with_safe_bottom(safe_bottom)
                .with_scroll_y(scroll_y);
            fluxa_ui::begin_focus_frame(fluxa_ui::gfx::Context::from_backend(ui.ctx()), focused);
            fluxa_ui::set_keyboard_inset(
                fluxa_ui::gfx::Context::from_backend(ui.ctx()),
                if welcome.is_some() {
                    0.0
                } else {
                    self.keyboard
                },
            );
            let page = if welcome.is_some() {
                102
            } else if profiles.is_some() {
                100
            } else if player.is_some() {
                101
            } else {
                route as u64
            };
            let context = ui.ctx();
            let launch = fluxa_ui::launch_elapsed(
                context.input(|input| input.time) as f32,
                welcome.is_some() || profiles.is_some(),
                artwork_ready,
            );
            crate::system::launch_sound::follow(launch);
            if !fluxa_ui::launch_holds(launch) {
                draw_page(
                    context,
                    Page {
                        screens: &screens,
                        viewport,
                        route,
                        origin,
                        folder,
                        folder_tab,
                        guide,
                        welcome: welcome.as_deref_mut(),
                        profiles: profiles.as_deref_mut(),
                        player,
                        focused,
                        keyboard,
                        logical_size,
                    },
                    &mut assets,
                    &mut under_modal,
                    &mut rendered_layout,
                );
                timer.mark("d-page");
                fluxa_ui::page_transition(
                    fluxa_ui::gfx::Context::from_backend(context),
                    page,
                    &[egui::Id::new("fluxa-shared-bottom-bar")],
                );
                timer.mark("d-trans");
                draw_overlays(
                    context,
                    Overlays {
                        screens: &screens,
                        viewport,
                        route,
                        mini,
                        menu,
                        search,
                        ambient,
                        watch_together: watch_together.as_deref_mut(),
                        over_player: player.is_some() || profiles.is_some(),
                        over_welcome: welcome.is_some(),
                        window_fullscreen,
                    },
                    &mut assets,
                    &mut rendered_layout,
                );
                timer.mark("d-over");
                finish_focus(
                    context,
                    viewport,
                    &mut rendered_layout,
                    focused.filter(|_| ambient.is_none()),
                    player.is_some(),
                    page,
                );
                timer.mark("d-focus");
                draw_notices(
                    context,
                    &screens,
                    viewport,
                    route,
                    player,
                    &mut assets,
                    launch,
                );
            } else {
                if !fluxa_ui::launch_waiting(launch) {
                } else if warmed_at.is_none() {
                    warmed_at = Some(web_time::Instant::now());
                } else if warmed_at.is_some_and(|at| at.elapsed() >= LAUNCH_WARM_EVERY) {
                    draw_page(
                        context,
                        Page {
                            screens: &screens,
                            viewport,
                            route,
                            origin,
                            folder,
                            folder_tab,
                            guide,
                            welcome: None,
                            profiles: None,
                            player,
                            focused,
                            keyboard,
                            logical_size,
                        },
                        &mut assets,
                        &mut under_modal,
                        &mut HomeLayout::default(),
                    );
                    warmed_at = Some(web_time::Instant::now());
                    warmed |= !home.cards.is_empty() && !home.is_loading;
                }
                draw_notices(
                    context,
                    &screens,
                    viewport,
                    route,
                    player,
                    &mut assets,
                    launch,
                );
            }
            timer.mark("d-notice");
        });
        self.under_modal = under_modal;
        self.launch_warmed = warmed;
        self.launch_drawn_at = warmed_at;
        self.present_frame(
            output,
            Presentation {
                layout: rendered_layout,
                logical_size,
                screen_size,
                side_inset,
                passthrough,
                pipelined,
                hides_cursor,
            },
            pre_present,
            timer,
        )
    }
}
