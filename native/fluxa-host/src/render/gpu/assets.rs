use super::*;

pub(crate) struct HostAssets<'a> {
    pub(super) background: Option<(fluxa_ui::gfx::TextureId, [u32; 2])>,
    pub(super) brand_mark: Option<fluxa_ui::gfx::TextureId>,
    pub(super) brand_colors: Option<[fluxa_geom::Color32; 2]>,
    pub(super) app_icons: &'a [(String, fluxa_ui::gfx::TextureHandle)],
    pub(super) ambient_glow: fluxa_ui::gfx::TextureId,
    pub(crate) artwork: &'a mut ArtworkLoader,
    pub(super) icons: &'a SvgIconRegistry,
    pub(super) profile_name: Option<&'a str>,
    pub(super) profile_avatar_url: Option<&'a str>,
    pub(super) custom_background: Option<&'a str>,
    pub(super) playback_unavailable: Option<&'a str>,
    pub(super) mirror: bool,
    pub(super) launch: &'a mut super::launch::LaunchClip,
    pub(super) context: fluxa_ui::gfx::Context,
}

impl HomeAssets for HostAssets<'_> {
    fn background_image(&self) -> Option<(fluxa_ui::gfx::TextureId, [u32; 2])> {
        self.background
    }
    fn active_profile_name(&self) -> Option<&str> {
        self.profile_name
    }
    fn playback_unavailable(&self) -> Option<&str> {
        self.playback_unavailable
    }
    fn launch_frame(&mut self, elapsed: f32) -> Option<fluxa_ui::gfx::TextureId> {
        fluxa_ui::capture::mark_dirty();
        self.launch.frame(&self.context, elapsed)
    }
    fn release_launch(&mut self) {
        self.launch.release();
    }
    fn brand_mark(&self) -> Option<fluxa_ui::gfx::TextureId> {
        self.brand_mark
    }
    fn brand_colors(&self) -> Option<[fluxa_geom::Color32; 2]> {
        self.brand_colors
    }
    fn app_icon(&self, id: &str) -> Option<fluxa_ui::gfx::TextureId> {
        self.app_icons
            .iter()
            .find(|(icon, _)| icon == id)
            .map(|(_, texture)| texture.id())
    }
    fn ambient_glow(&self) -> Option<fluxa_ui::gfx::TextureId> {
        Some(self.ambient_glow)
    }
    fn custom_background_url(&self) -> Option<&str> {
        self.custom_background
    }
    fn active_profile_avatar_url(&self) -> Option<&str> {
        self.profile_avatar_url
    }
    fn texture(&mut self, url: Option<&str>) -> Option<fluxa_ui::gfx::TextureId> {
        fluxa_ui::capture::mark_dirty();
        self.artwork.texture(url)
    }
    fn keep_texture(&mut self, texture: fluxa_ui::gfx::TextureId) -> bool {
        self.artwork.mark_used(texture)
    }
    fn has_native_emoji(&self) -> bool {
        crate::EMOJI_RASTERIZER.get().is_some()
    }
    fn emoji(&mut self, cluster: &str) -> Option<fluxa_ui::gfx::TextureId> {
        fluxa_ui::capture::mark_dirty();
        self.artwork.emoji(cluster)
    }
    fn texture_for(
        &mut self,
        url: Option<&str>,
        target_size: [u32; 2],
        priority: ArtworkPriority,
    ) -> Option<fluxa_ui::gfx::TextureId> {
        let texture = self
            .artwork
            .texture_for_priority(url, target_size, fetch_priority(priority));
        if texture.is_some() || artwork_expected(url) {
            fluxa_ui::capture::note_texture(url, Some((target_size, priority)), texture);
        }
        texture
    }
    fn animated_texture_for(
        &mut self,
        url: Option<&str>,
        target_size: [u32; 2],
        priority: ArtworkPriority,
    ) -> Option<AnimatedTexture> {
        fluxa_ui::capture::mark_dirty();
        self.artwork
            .animated_texture_for_priority(url, target_size, fetch_priority(priority))
    }
    fn media_texture_for(
        &mut self,
        url: Option<&str>,
        target_size: [u32; 2],
        priority: ArtworkPriority,
    ) -> Option<AnimatedTexture> {
        fluxa_ui::capture::mark_dirty();
        self.artwork
            .media_texture_for_priority(url, target_size, fetch_priority(priority))
    }
    fn prefetch_for(
        &mut self,
        url: Option<&str>,
        target_size: [u32; 2],
        priority: ArtworkPriority,
    ) {
        let _ = self
            .artwork
            .texture_for_priority(url, target_size, fetch_priority(priority));
    }
    fn prefetch_animated_for(
        &mut self,
        url: Option<&str>,
        target_size: [u32; 2],
        _priority: ArtworkPriority,
    ) {
        self.artwork
            .prefetch_animated_for_priority(url, target_size);
    }
    fn frosted_texture(&mut self, url: Option<&str>) -> Option<fluxa_ui::gfx::TextureId> {
        self.artwork.frosted(url)
    }
    fn wash_texture(&mut self, url: Option<&str>, seconds: f32) -> Option<fluxa_ui::gfx::TextureId> {
        self.artwork.wash(url, seconds)
    }
    fn artwork_tones(&self, url: Option<&str>) -> Option<[[u8; 3]; 2]> {
        self.artwork.tones(url)
    }
    fn artwork_focus(&self, url: Option<&str>) -> Option<std::sync::Arc<fluxa_artwork::Framing>> {
        self.artwork.focus(url)
    }
    fn texture_size(&self, url: Option<&str>) -> Option<[u32; 2]> {
        self.artwork.size(url)
    }
    fn texture_opaque(&self, url: Option<&str>) -> bool {
        self.artwork.opaque(url)
    }
    fn dom_images(&self) -> bool {
        crate::images::dom_images::enabled()
    }
    fn artwork_failed(&self, url: Option<&str>, target_size: [u32; 2]) -> bool {
        url.is_some_and(|url| self.artwork.failed(url, target_size))
    }
    fn cached_texture(&self, url: Option<&str>) -> Option<fluxa_ui::gfx::TextureId> {
        let texture = self.artwork.cached_texture(url);
        if url.is_some() {
            fluxa_ui::capture::note_texture(url, None, texture);
        }
        texture
    }
    fn icon(&self, name: &str) -> Option<fluxa_ui::gfx::TextureId> {
        let name = match (self.mirror, name) {
            (true, "ArrowLeft") => "ArrowRight",
            (true, "ArrowRight") => "ArrowLeft",
            (true, "ChevronRight") => "ChevronLeft",
            _ => name,
        };
        self.icons.texture(name)
    }
    fn logo(&self, name: &str) -> Option<(fluxa_ui::gfx::TextureId, fluxa_geom::Vec2)> {
        let texture = self.icons.textures.get(name)?;
        let [width, height] = texture.size();
        Some((texture.id(), fluxa_geom::vec2(width as f32 / height as f32, 1.0)))
    }
}

pub(crate) struct SvgIconRegistry {
    icons: HashMap<&'static str, fluxa_ui::gfx::TextureId>,
    pub(super) textures: HashMap<&'static str, fluxa_ui::gfx::TextureHandle>,
}

impl SvgIconRegistry {
    pub(crate) fn new(
        context: &fluxa_ui::gfx::Context,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: &mut Textures,
    ) -> Self {
        let mut icons = HashMap::new();
        for (name, svg) in ICONS {
            let Ok(image) = rasterize_svg(svg.as_bytes(), ICON_SIZE) else {
                host_log(format!("failed to rasterize shared SVG icon {name}"));
                continue;
            };
            icons.insert(*name, upload_mipmapped(device, queue, renderer, image));
        }
        let mut textures = HashMap::new();
        for (name, svg) in LOGOS {
            let side = if matches!(*name, "wordmark" | "mascot-error") {
                WORDMARK_SIZE
            } else {
                LOGO_SIZE
            };
            let Ok(image) = rasterize_svg(svg.as_bytes(), side) else {
                host_log(format!("failed to rasterize shared SVG logo {name}"));
                continue;
            };
            let image = fluxa_ui::gfx::ColorImage::from_rgba_premultiplied(
                [image.width() as usize, image.height() as usize],
                image.as_raw(),
            );
            let texture = context.load_texture(
                image,
                fluxa_ui::gfx::TextureOptions::LINEAR,
            );
            textures.insert(*name, texture);
        }
        Self { icons, textures }
    }

    pub(crate) fn texture(&self, name: &str) -> Option<fluxa_ui::gfx::TextureId> {
        self.icons
            .get(name)
            .copied()
            .or_else(|| self.textures.get(name).map(fluxa_ui::gfx::TextureHandle::id))
    }
}

pub(super) fn upload_mipmapped(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &mut Textures,
    image: image::RgbaImage,
) -> fluxa_ui::gfx::TextureId {
    let mut levels = vec![image];
    while levels
        .last()
        .is_some_and(|level| level.width() > 1 && level.height() > 1)
    {
        let prev = levels.last().unwrap();
        let (width, height) = (prev.width() / 2, prev.height() / 2);
        let next = image::RgbaImage::from_fn(width, height, |x, y| {
            let mut sum = [0u32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let pixel = prev.get_pixel(x * 2 + dx, y * 2 + dy);
                for channel in 0..4 {
                    sum[channel] += pixel[channel] as u32;
                }
            }
            image::Rgba(sum.map(|value| ((value + 2) / 4) as u8))
        });
        levels.push(next);
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fluxa-svg-icon"),
        size: wgpu::Extent3d {
            width: levels[0].width(),
            height: levels[0].height(),
            depth_or_array_layers: 1,
        },
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (mip, level) in levels.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: mip as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            level.as_raw(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(level.width() * 4),
                rows_per_image: Some(level.height()),
            },
            wgpu::Extent3d {
                width: level.width(),
                height: level.height(),
                depth_or_array_layers: 1,
            },
        );
    }
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    renderer.register_mipmapped(device, &view)
}

pub(crate) const BRAND_MARK_BYTES: &[u8] = include_bytes!("../../../assets/fluxa.png");

pub(super) fn hex_color(hex: &str) -> fluxa_geom::Color32 {
    let value = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0xFFFFFF);
    fluxa_geom::Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

pub(super) fn artwork_expected(url: Option<&str>) -> bool {
    url.and_then(fluxa_artwork::normalize_url).is_some()
}

pub(super) fn fetch_priority(priority: ArtworkPriority) -> ArtworkFetchPriority {
    match priority {
        ArtworkPriority::Hero => ArtworkFetchPriority::Hero,
        ArtworkPriority::Visible => ArtworkFetchPriority::Visible,
        ArtworkPriority::Prefetch => ArtworkFetchPriority::Prefetch,
    }
}
