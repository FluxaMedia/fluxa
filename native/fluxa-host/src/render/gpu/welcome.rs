use std::collections::HashMap;

use super::presenter;
use super::*;
use fluxa_renderer::scene::SceneRenderer;
use fluxa_scene::{Node, Scene};
use fluxa_text::{GlyphAtlas, Shaper};

type Fast = std::hash::BuildHasherDefault<fluxa_ui::FastHasher>;

const WORDMARK: u64 = 1;
const PRESENT_WAIT: Duration = Duration::from_millis(4);

pub(super) struct MountedWelcome {
    skin: fluxa_ui::MountedSkin,
    scene: Scene,
    atlas: GlyphAtlas,
    shaper: fluxa_ui::SharedShaper,
    renderer: SceneRenderer,
    mounted: HashMap<u64, Vec<u32>, Fast>,
    route: Option<Route>,
    overlays: Vec<layers::Overlay>,
    wordmark: Option<f32>,
    pointer: Option<fluxa_geom::Pos2>,
    down: bool,
    pub(super) stale: bool,
    idle: u32,
}

const PLAYER_BASE: u64 = 1;
const LAUNCH: u64 = 2;
const PLAYER_CUE: u64 = 3;
const AMBIENT: u64 = 4;

fn node_id(widget: u64, slot: u32) -> u64 {
    (widget << 24) | slot as u64
}

fn build_shaper() -> Shaper {
    let mut shaper = Shaper::new();
    for face in fluxa_ui::fonts::faces() {
        match face.family {
            Some(family) => shaper.register_as(face.data, family, face.weight),
            None => shaper.register(face.data),
        }
    }
    for data in ADDED.lock().unwrap().iter() {
        shaper.register(data.clone());
    }
    shaper.set_stack(
        "Manrope, Noto Sans Arabic, Noto Sans Hebrew, Twemoji Mozilla, emoji, system-ui, sans-serif",
    );
    shaper.warm();
    shaper
}

static ADDED: std::sync::Mutex<Vec<Vec<u8>>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn keep_font(data: Vec<u8>) {
    ADDED.lock().unwrap().push(data);
}

static AHEAD: std::sync::Mutex<Option<std::thread::JoinHandle<Shaper>>> =
    std::sync::Mutex::new(None);

pub(super) fn start_shaper() {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut ahead = AHEAD.lock().unwrap();
        if ahead.is_none() {
            *ahead = Some(std::thread::spawn(build_shaper));
        }
    }
}

pub(super) fn take_shaper() -> fluxa_ui::SharedShaper {
    let ahead = AHEAD.lock().unwrap().take();
    let shaper = ahead
        .and_then(|thread| thread.join().ok())
        .unwrap_or_else(build_shaper);
    std::sync::Arc::new(std::sync::Mutex::new(shaper))
}

impl super::Gpu {
    pub(crate) fn add_font(&mut self, data: Vec<u8>) {
        if let Some(mounted) = self.mounted_welcome.as_mut() {
            if let Ok(mut shaper) = mounted.shaper.lock() {
                shaper.add(data);
            }
            mounted.stale = true;
        }
    }

    pub(crate) fn reveal_chain(&self, node: u64) -> Vec<fluxa_ui::Reveal> {
        self.mounted_welcome
            .as_ref()
            .map_or_else(Vec::new, |mounted| mounted.skin.reveal_chain(node))
    }
}

impl Gpu {
    /// The TV's colours for mpv's pictures; `None` draws them as they are.
    pub(crate) fn set_look(&mut self, table: Option<&fluxa_renderer::scene::LookTable<'_>>) {
        if let Some(mounted) = self.mounted_welcome.as_mut() {
            mounted.renderer.set_look(&self.device, &self.queue, table);
            mounted.stale = true;
        }
    }

    pub(crate) fn draw_with_look(&mut self, texture: fluxa_ui::gfx::TextureId) {
        if let Some(mounted) = self.mounted_welcome.as_mut() {
            mounted.renderer.draw_with_look(texture_key(texture));
        }
    }
}

impl MountedWelcome {
    pub(super) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        layout: &wgpu::BindGroupLayout,
        shaper: fluxa_ui::SharedShaper,
    ) -> Self {
        let mut renderer = SceneRenderer::new(device, queue, format, layout);
        // The TV's colours for video: compiled when the first one opened, this held
        // the UI for 70 to 340 ms.
        if crate::images::dom_images::plane() {
            renderer.prepare_look(device);
        }
        let wordmark = fluxa_renderer::svg_icons::LOGOS
            .iter()
            .find(|(name, _)| *name == "wordmark")
            .and_then(|(_, svg)| fluxa_renderer::svg_icons::rasterize_svg(svg.as_bytes(), 512).ok())
            .map(|image| {
                renderer.upload_rgba(
                    device,
                    queue,
                    WORDMARK,
                    [image.width(), image.height()],
                    image.as_raw(),
                );
                image.width() as f32 / image.height() as f32
            });
        Self {
            skin: fluxa_ui::MountedSkin::default(),
            scene: Scene::new(),
            atlas: GlyphAtlas::new(),
            shaper,
            renderer,
            mounted: HashMap::default(),
            overlays: layers::Overlay::stack(),
            wordmark,
            route: None,
            pointer: None,
            down: false,
            stale: true,
            idle: 0,
        }
    }
}

impl Gpu {
    pub(super) fn render_mounted(
        &mut self,
        extra: crate::skins::Extra<'_>,
        screens: &Screens<'_>,
        route: Route,
        viewport: Viewport,
        focused: Option<u64>,
        raw_input: fluxa_ui::gfx::FrameInput,
        events: Vec<fluxa_input::Event>,
        custom_background: Option<&str>,
        home: &HomeModel,
        specs: Vec<layers::Spec>,
        player: Option<&PlayerModel>,
        ambient: Option<&fluxa_ui::AmbientView>,
        picking: bool,
        pre_present: Option<&PrePresent>,
        timer: &mut FrameTimer,
    ) -> Result<FrameOutput, String> {
        timer.mark("specs");
        let tree = crate::skins::tree(screens, route, extra);
        let bare = tree.is_none() && player.is_some();
        fluxa_ui::set_skin_cue(player.is_some() && !bare);
        let source = match tree {
            Some(tree) => tree,
            None if bare => Arc::new(Vec::new()),
            None => return Err("Mounted skin is unavailable".to_owned()),
        };
        timer.mark("tree");
        let artwork_ready =
            !self.artwork.fetcher.has_foreground_pending() && !self.artwork.converting();
        let mut launching = false;
        let mounted = self.mounted_welcome.get_or_insert_with(|| {
            let backend = self.textures.lock();
            MountedWelcome::new(
                &self.device,
                &self.queue,
                self.sdr_format.remove_srgb_suffix(),
                backend.layout(),
                self.shaper.clone(),
            )
        });
        let scale = self.density;
        let mut updates: Vec<(u64, Option<Vec<(u32, Node)>>)> = Vec::new();
        let mut painted = None;
        let mut stacked: Vec<(bool, fluxa_ui::SkinFrame)> = Vec::new();
        if mounted.route != Some(route) {
            mounted.route = Some(route);
            mounted.skin.stop_glides();
        }
        mounted.skin.set_glide_scroll(home.glide_scroll);
        mounted.skin.set_row_offsets(&home.row_scroll_offsets);
        mounted.skin.set_pane_offsets(&home.pane_scroll_offsets);
        mounted.scene.set_glass(
            !fluxa_ui::reduce_motion() && home.form_factor != fluxa_ui::UiFormFactorJson::Tv,
        );
        for event in &events {
            match event {
                fluxa_input::Event::PointerMoved(at) => mounted.pointer = Some(*at),
                fluxa_input::Event::PointerGone => mounted.pointer = None,
                fluxa_input::Event::PointerButton {
                    pos,
                    button: fluxa_input::PointerButton::Primary,
                    pressed,
                    ..
                } => {
                    mounted.pointer = Some(*pos);
                    mounted.down = *pressed;
                }
                _ => {}
            }
        }
        let pointer = mounted.pointer;
        let down = mounted.down;
        let ((), output) = self.ui.run(raw_input, |context| {
            let mut assets = HostAssets {
                background: self
                    .theme_background
                    .as_ref()
                    .map(|(texture, size)| (texture.id(), *size)),
                brand_mark: self
                    .brand_mark
                    .as_ref()
                    .map(fluxa_ui::gfx::TextureHandle::id),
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
                context: self.ui.clone(),
            };
            if let Some(player) = player {
                updates.push((
                    PLAYER_BASE,
                    Some(fluxa_ui::player_base(&context, viewport, player)),
                ));
                if bare {
                    updates.push((
                        PLAYER_CUE,
                        Some(fluxa_ui::player_cue(viewport, player, &mounted.shaper)),
                    ));
                }
            }
            if let Some(view) = ambient {
                updates.push((
                    AMBIENT,
                    Some(fluxa_ui::ambient_nodes(
                        &context,
                        viewport,
                        view,
                        &mut assets,
                        &mounted.shaper,
                    )),
                ));
            }
            let elapsed = fluxa_ui::launch_elapsed(
                context.input(|input| input.time()) as f32,
                picking,
                artwork_ready,
            );
            crate::system::launch_sound::follow(elapsed);
            launching = fluxa_ui::launch_holds(elapsed);
            if elapsed < fluxa_ui::LAUNCH_SECONDS {
                let frame = fluxa_ui::HomeAssets::launch_frame(&mut assets, elapsed);
                updates.push((
                    LAUNCH,
                    Some(fluxa_ui::launch_nodes(viewport, frame, elapsed)),
                ));
                context.request_repaint();
            } else {
                fluxa_ui::HomeAssets::release_launch(&mut assets);
            }
            let resolved: Vec<Option<(std::sync::Arc<Vec<fluxa_skin::Resolved>>, f32)>> =
                specs.iter().map(layers::Spec::shown).collect();
            let covering = resolved
                .iter()
                .rposition(|entry| entry.as_ref().is_some_and(|(tree, _)| layers::modal(tree)));
            let below = |index: Option<usize>| match covering {
                Some(top) => index.is_none_or(|index| index < top),
                None => false,
            };
            let pointer_for = |index: Option<usize>| {
                pointer
                    .filter(|_| !below(index))
                    .map(|at| fluxa_ui::gfx::Pos2::new(at.x, at.y))
            };
            mounted.skin.refresh_logos(&assets);
            let arranging = web_time::Instant::now();
            let arranged = mounted.skin.arrange(
                &source,
                viewport,
                &mounted.shaper,
                scale,
                mounted.wordmark.unwrap_or(1.0),
            );
            if arranged && scene_stats_enabled() {
                host_log(format!(
                    "Arrange: {:.2} ms",
                    arranging.elapsed().as_secs_f64() * 1000.0
                ));
            }
            timer.mark("arrange");
            let painting = web_time::Instant::now();
            painted = Some(mounted.skin.paint(
                &mounted.shaper,
                scale,
                focused,
                mounted.wordmark.map(|_| WORDMARK),
                &mut assets,
                fluxa_ui::PaintInput {
                    context: &context,
                    pointer: pointer_for(None),
                    down,
                    opacity: 1.0,
                },
                |id, nodes| updates.push((id, nodes)),
            ));
            if scene_stats_enabled() && arranged {
                host_log(format!(
                    "Paint: {:.2} ms",
                    painting.elapsed().as_secs_f64() * 1000.0
                ));
            }
            timer.mark("paint");
            let nothing = Arc::new(Vec::new());
            for (index, (spec, entry)) in specs.iter().zip(resolved).enumerate() {
                let overlay = &mut mounted.overlays[spec.slot];
                let Some((tree, opacity)) = entry else {
                    if !overlay.skin.is_bare() {
                        overlay.skin.arrange(
                            &nothing,
                            viewport,
                            &mounted.shaper,
                            scale,
                            mounted.wordmark.unwrap_or(1.0),
                        );
                        overlay.skin.paint(
                            &mounted.shaper,
                            scale,
                            None,
                            None,
                            &mut assets,
                            fluxa_ui::PaintInput {
                                context: &context,
                                pointer: None,
                                down: false,
                                opacity: 1.0,
                            },
                            |id, nodes| updates.push((id, nodes)),
                        );
                    }
                    if !overlay.skin.leaving() {
                        overlay.skin = layers::fresh(spec.slot);
                    }
                    continue;
                };
                let blocks = layers::modal(&tree);
                overlay.skin.refresh_logos(&assets);
                overlay.skin.hold(spec.held);
                overlay.skin.arrange(
                    &tree,
                    if spec.slot == layers::UNDER {
                        viewport
                    } else {
                        viewport.with_scroll_y(0.0)
                    },
                    &mounted.shaper,
                    scale,
                    mounted.wordmark.unwrap_or(1.0),
                );
                overlay.skin.set_glide_scroll(true);
                if !overlay.skin.reveal_held()
                    && let Some(node) = focused
                {
                    overlay.skin.reveal(node);
                }
                let behind = spec.slot == layers::UNDER;
                let frame = overlay.skin.paint(
                    &mounted.shaper,
                    scale,
                    focused,
                    None,
                    &mut assets,
                    fluxa_ui::PaintInput {
                        context: &context,
                        pointer: pointer_for(Some(index)).filter(|_| !behind),
                        down,
                        opacity,
                    },
                    |id, nodes| updates.push((id, nodes)),
                );
                if !behind {
                    stacked.push((blocks, frame));
                }
            }
            if fluxa_ui::settle_inspected() {
                context.request_repaint();
            }
        });
        timer.mark("overlays");
        if !output.textures.set.is_empty() || !output.textures.free.is_empty() {
            self.presenter.settle();
        }
        {
            let mut backend = self.textures.lock();
            backend.apply(&self.device, &self.queue, &output.textures);
            for (id, _) in &output.textures.set {
                mounted.scene.invalidate_texture(id.key());
            }
            for id in &output.textures.free {
                mounted.scene.invalidate_texture(id.key());
            }
            let live = player
                .and_then(|model| model.video)
                .into_iter()
                .chain(ambient.and_then(|view| view.video))
                .chain(fluxa_ui::player_video(&self.ui))
                // With the video on a plane of the TV its place in the window stays the
                // same: drawing it again made every change of the controls a full screen.
                .filter(|_| !crate::playback::window_is_clear())
                .chain(fluxa_ui::playing_video(&self.ui).map(|playing| playing.texture));
            for id in live {
                mounted.scene.invalidate_texture(id.key());
            }
        }
        let repaint = output.repaint_after;
        let frame = painted.ok_or_else(|| "Mounted skin did not paint".to_owned())?;
        for region in mounted.skin.scroll_regions() {
            fluxa_ui::report_scroll_region(&self.ui, region);
        }
        let content = mounted.skin.content_height();
        let mut layout = crate::skins::remember(frame);
        if launching || ambient.is_some() {
            layout.focusable.clear();
        }
        for (blocks, frame) in stacked {
            if blocks {
                layout.focusable.clear();
            }
            draw::merge(&mut layout, crate::skins::remember_more(frame));
        }
        layout.scroll_max = Some((content - viewport.height).max(0.0));
        for event in &events {
            match event {
                fluxa_input::Event::PointerButton {
                    pos,
                    button: fluxa_input::PointerButton::Primary,
                    pressed: false,
                    ..
                } => {
                    layout.activated = layout
                        .target_at(fluxa_ui::gfx::Pos2::new(pos.x, pos.y))
                        .map(|(id, _)| id);
                }
                _ => {}
            }
        }
        if let Some(at) = mounted.pointer {
            layout.hovered = layout.target_at(fluxa_ui::gfx::Pos2::new(at.x, at.y));
        }
        let mut seen = std::collections::HashSet::<u64, Fast>::with_capacity_and_hasher(
            updates.len(),
            Fast::default(),
        );
        for (widget, nodes) in updates {
            seen.insert(widget);
            let Some(nodes) = nodes else {
                continue;
            };
            let slots = mounted.mounted.entry(widget).or_default();
            if !slots.iter().eq(nodes.iter().map(|(slot, _)| slot)) {
                for slot in slots
                    .iter()
                    .filter(|slot| !nodes.iter().any(|(kept, _)| kept == *slot))
                {
                    mounted.scene.remove(node_id(widget, *slot));
                }
                slots.clear();
                slots.extend(nodes.iter().map(|(slot, _)| *slot));
            }
            for (slot, node) in nodes {
                mounted.scene.set(node_id(widget, slot), node);
            }
        }
        let gone: Vec<u64> = mounted
            .mounted
            .keys()
            .filter(|widget| !seen.contains(widget))
            .copied()
            .collect();
        for widget in gone {
            for slot in mounted.mounted.remove(&widget).unwrap_or_default() {
                mounted.scene.remove(node_id(widget, slot));
            }
        }
        if let Some(id) = focused
            && crate::skins::is_field(id)
        {
            let original = crate::skins::field_text(id).unwrap_or_default();
            let mut text = original.clone();
            for event in events {
                match event {
                    fluxa_input::Event::Text(value) | fluxa_input::Event::Paste(value) => {
                        text.extend(value.chars().filter(|c| !c.is_control()));
                    }
                    fluxa_input::Event::Key {
                        key: fluxa_input::Key::Backspace,
                        pressed: true,
                        ..
                    } => {
                        text.pop();
                    }
                    _ => {}
                }
            }
            if text != original {
                layout.text_input_node = Some(id);
                layout.text_input = Some(text);
            }
        }
        if crate::images::dom_images::enabled() {
            crate::images::dom_images::lift(&mounted.scene);
        } else if crate::images::dom_images::plane() {
            crate::images::dom_images::lift_plane(&mounted.scene, scale);
        }
        if let Some(hdr) = self.hdr.as_mut() {
            hdr.set_video_rect(crate::images::dom_images::video_rect(&mounted.scene, scale));
            hdr.report_first_video(&self.adapter.get_info());
            mounted.stale |= std::mem::take(&mut hdr.dirty);
        }
        self.artwork.hold_uploads(mounted.skin.moving());
        timer.mark("scene");
        let started = web_time::Instant::now();
        let free = self.presenter.idle();
        let mut drawn = if !free {
            None
        } else {
            let backend = self.textures.lock();
            timer.mark("textures");
            mounted.renderer.render(
                &self.device,
                &self.queue,
                &mut mounted.scene,
                &mut mounted.atlas,
                scale,
                if player.is_some_and(|model| model.passthrough || model.video_hole) {
                    wgpu::Color::TRANSPARENT
                } else {
                    clear_value(fluxa_ui::background(), false)
                },
                [self.config.width, self.config.height],
                &backend,
            )
        };
        timer.mark("encode");
        mounted.stale |= drawn.is_some();
        note_drawn(drawn.is_some().then(|| mounted.renderer.stats()));
        if drawn.is_some() && player.is_some() {
            note_window(mounted.renderer.stats().largest);
        }
        if drawn.is_some() {
            if scene_stats_enabled() {
                let stats = mounted.renderer.stats();
                let total = u64::from(self.config.width) * u64::from(self.config.height);
                host_log(format!(
                    "Scene frame: {} px ({:.1}%), {} rects, {} draws, {} instances, {} backdrops, {:.2} ms encode, {} idle before",
                    stats.pixels,
                    stats.pixels as f64 * 100.0 / total.max(1) as f64,
                    stats.rects,
                    stats.draws,
                    stats.instances,
                    stats.backdrops,
                    started.elapsed().as_secs_f64() * 1000.0,
                    std::mem::take(&mut mounted.idle),
                ));
            }
        } else if free {
            mounted.idle += 1;
        }
        timer.mark("submit");
        mounted.stale |= self.presenter.take_failure();
        let repaint = match free {
            true => repaint,
            false if presenter::woken() => Duration::ZERO,
            false => PRESENT_WAIT,
        };
        if free && mounted.stale {
            let Some(surface) = self.surface.as_ref() else {
                if let Some(commands) = drawn.take() {
                    let _guard = fluxa_renderer::queue_gate::guard();
                    self.queue.submit([commands]);
                }
                return Err("surface detached".into());
            };
            if let Some(hdr) = self.hdr.as_mut() {
                self.presenter.exclusive(|| {
                    if let Some(commands) = drawn.take() {
                        let _guard = fluxa_renderer::queue_gate::guard();
                        self.queue.submit([commands]);
                    }
                    let frame = match surface.get_current_texture() {
                        wgpu::CurrentSurfaceTexture::Success(frame)
                        | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
                        _ => return Err("Welcome surface frame unavailable".to_owned()),
                    };
                    let target =
                        hdr.ui_target(&self.device, [self.config.width, self.config.height]);
                    let copy = mounted
                        .renderer
                        .present(&self.device, &target)
                        .ok_or("Welcome frame is missing")?;
                    let view = frame.texture.create_view(&Default::default());
                    let composed = hdr.compose(&self.device, &self.queue, &view);
                    {
                        let _guard = fluxa_renderer::queue_gate::guard();
                        self.queue.submit(std::iter::once(copy).chain(composed));
                    }
                    if let Some(pre_present) = pre_present {
                        pre_present();
                    }
                    let _guard = fluxa_renderer::queue_gate::guard();
                    self.queue.present(frame);
                    Ok(())
                })?;
            } else {
                let damage = drawn.as_ref().and_then(|_| mounted.renderer.damage());
                self.presenter.show(presenter::Frame {
                    surface: surface.clone(),
                    source: mounted
                        .renderer
                        .frame()
                        .ok_or("Welcome frame is missing")?
                        .clone(),
                    hook: pre_present.cloned(),
                    commands: drawn.take(),
                    picture: crate::render::refresh::taken_picture(),
                    damage,
                });
            }
            timer.mark("present");
            mounted.stale = false;
        }
        let cursor = match layout.hovered {
            Some((node, _)) if crate::skins::is_field(node) => fluxa_ui::gfx::CursorIcon::Text,
            Some(_) => fluxa_ui::gfx::CursorIcon::PointingHand,
            None => fluxa_ui::gfx::CursorIcon::Default,
        };
        Ok(FrameOutput {
            layout,
            cursor,
            copied: None,
            wants_keyboard: focused.is_some_and(crate::skins::is_field),
            text_runs: Vec::new(),
            click_targets: Vec::new(),
            field: None,
            caret: None,
            repaint_delay: repaint,
        })
    }
}

fn texture_key(id: fluxa_ui::gfx::TextureId) -> fluxa_scene::TextureKey {
    match id {
        fluxa_ui::gfx::TextureId::Managed(id) => fluxa_scene::external(true, id),
        fluxa_ui::gfx::TextureId::User(id) => fluxa_scene::external(false, id),
    }
}

static DRAWN: std::sync::Mutex<(u64, usize, usize, usize)> = std::sync::Mutex::new((0, 0, 0, 0));

/// Every 10 s how often the window changed over a video, and where most: each change is
/// work for the GPU and the TV's window system beside the video.
fn note_window(largest: [u32; 4]) {
    type Seen = (Option<web_time::Instant>, HashMap<[u32; 4], u32>, Vec<String>);
    static SEEN: std::sync::LazyLock<std::sync::Mutex<Seen>> =
        std::sync::LazyLock::new(Default::default);
    let mut seen = SEEN.lock().unwrap_or_else(|error| error.into_inner());
    let since = *seen.0.get_or_insert_with(web_time::Instant::now);
    *seen.1.entry(largest).or_default() += 1;
    if seen.2.len() < 200 {
        let [x, y, w, h] = largest;
        seen.2.push(format!("{}:{w}x{h}@{x},{y}", since.elapsed().as_millis()));
    }
    if since.elapsed() < Duration::from_secs(10) {
        return;
    }
    let total: u32 = seen.1.values().sum();
    let mut most: Vec<_> = seen.1.drain().collect();
    most.sort_by_key(|(_, times)| std::cmp::Reverse(*times));
    host_log(format!(
        "window 10s: changed {total} times | {}",
        most.iter()
            .take(6)
            .map(|([x, y, w, h], times)| format!("{times}x {w}x{h} at {x},{y}"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    host_log(format!("window 10s: {}", crate::render::frame::passes()));
    seen.2.clear();
    seen.0 = None;
}

fn note_drawn(stats: Option<fluxa_renderer::scene::Stats>) {
    *DRAWN.lock().unwrap_or_else(|error| error.into_inner()) = stats
        .map(|stats| (stats.pixels, stats.rects, stats.draws, stats.backdrops))
        .unwrap_or_default();
}

/// What the last frame drew anew, for the log of slow frames.
pub(crate) fn drawn_last() -> String {
    let (pixels, rects, draws, backdrops) = *DRAWN.lock().unwrap_or_else(|error| error.into_inner());
    format!("drew {} kpx in {rects} rects, {draws} draws, {backdrops} blurs", pixels / 1000)
}

fn scene_stats_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FLUXA_SCENE_STATS").is_some())
}
