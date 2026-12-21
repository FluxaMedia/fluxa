use super::*;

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
        let mini = player.filter(|player| player.minimized);
        let player = player.filter(|player| !player.minimized);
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
        let screens = Screens {
            home,
            settings,
            library,
            library_tab,
            discover,
            calendar,
            detail,
        };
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
        self.render_mounted(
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
            ambient,
            welcome.is_some() || profiles.is_some(),
            pre_present,
        )
    }
}
