use super::*;
use fluxa_artwork::BlockFormat;

const SMALL_SHARED_MEMORY_KB: u64 = 8 * 1024 * 1024;

#[cfg(not(target_arch = "wasm32"))]
pub(super) const BACKEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub(super) struct Display(raw_window_handle::RawDisplayHandle);

#[cfg(not(target_arch = "wasm32"))]
unsafe impl Send for Display {}

#[cfg(not(target_arch = "wasm32"))]
unsafe impl Sync for Display {}

#[cfg(not(target_arch = "wasm32"))]
impl raw_window_handle::HasDisplayHandle for Display {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(self.0) })
    }
}

impl Gpu {
    pub(crate) async fn create(
        surface: NativeSurface,
        size: [u32; 2],
        density: f32,
        artwork_cache_dir: Option<PathBuf>,
        opener: Option<DeviceOpener>,
    ) -> Result<Self, String> {
        welcome::start_shaper();
        host_log(format!(
            "GPU init start: surface={}x{}, density={density:.2}",
            size[0], size[1]
        ));
        let mut errors = Vec::new();
        for &backend in surface.backends {
            host_log(format!("Trying {} backend", backend.label()));
            match Self::attempt(
                &surface,
                size,
                density,
                artwork_cache_dir.clone(),
                backend,
                opener.clone(),
            )
            .await
            {
                Ok(gpu) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    if !errors.is_empty() {
                        fluxa_crash::capture(
                            "GPU backend fell back",
                            &[
                                ("gpu.used", backend.label()),
                                ("gpu.adapter", &gpu.adapter_name),
                                ("gpu.failed", &errors.join("; ")),
                            ],
                        );
                    }
                    host_log(format!(
                        "GPU ready: {} ({})",
                        gpu.adapter_name,
                        backend.label()
                    ));
                    return Ok(gpu);
                }
                Err(error) => {
                    host_log(format!("{} backend failed: {error}", backend.label()));
                    errors.push(format!("{}: {error}", backend.label()));
                }
            }
        }
        Err(format!("no GPU backend succeeded ({})", errors.join("; ")))
    }

    pub(super) async fn attempt(
        surface: &NativeSurface,
        size: [u32; 2],
        density: f32,
        artwork_cache_dir: Option<PathBuf>,
        backend: GraphicsBackend,
        opener: Option<DeviceOpener>,
    ) -> Result<Self, String> {
        #[cfg(target_arch = "wasm32")]
        {
            Self::create_for_backend(
                surface,
                size,
                density,
                artwork_cache_dir,
                backends_for(backend),
                opener,
            )
            .await
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (sender, receiver) = std::sync::mpsc::channel();
            let surface = surface.clone();
            std::thread::spawn(move || {
                let result = pollster::block_on(Self::create_for_backend(
                    &surface,
                    size,
                    density,
                    artwork_cache_dir,
                    backends_for(backend),
                    opener,
                ));
                let _ = sender.send(result);
            });
            receiver
                .recv_timeout(BACKEND_TIMEOUT)
                .unwrap_or_else(|_| Err(format!("no answer after {}s", BACKEND_TIMEOUT.as_secs())))
        }
    }

    pub(super) async fn create_for_backend(
        native_surface: &NativeSurface,
        size: [u32; 2],
        density: f32,
        artwork_cache_dir: Option<PathBuf>,
        backends: wgpu::Backends,
        opener: Option<DeviceOpener>,
    ) -> Result<Self, String> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = backends;
        #[cfg(not(target_arch = "wasm32"))]
        if let wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(display),
            ..
        } = (native_surface.target)()?
        {
            descriptor.display = Some(Box::new(Display(display)));
        }
        let instance = wgpu::Instance::new(descriptor);
        let surface = unsafe {
            instance
                .create_surface_unsafe((native_surface.target)()?)
                .map_err(|error| error.to_string())?
        };
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            })
            .await
            .map_err(|error| error.to_string())?;
        let info = adapter.get_info();
        let adapter_name = info.name.clone();
        host_log(format!(
            "Adapter selected: {:?} / {}",
            info.backend, info.name
        ));
        let required_limits = if cfg!(target_arch = "wasm32") {
            wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())
        } else {
            wgpu::Limits::default().or_worse_values_from(&adapter.limits())
        };
        let (block_format, required_features) = block_textures(&adapter);
        fluxa_artwork::set_block_format(block_format);
        host_log(format!("Block-compressed artwork: {block_format:?}"));
        let device_descriptor = wgpu::DeviceDescriptor {
            label: Some("fluxa-host-device"),
            required_features,
            required_limits,
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        };
        let (device, queue) = match opener {
            Some(opener) => opener(&adapter, &device_descriptor)?,
            None => adapter
                .request_device(&device_descriptor)
                .await
                .map_err(|error| error.to_string())?,
        };
        host_log("Device requested successfully");
        let capabilities = surface.get_capabilities(&adapter);
        host_log(format!(
            "Surface color spaces: {}; hdr output: {:?}; display: {:?}",
            crate::playback::hdr::describe(&capabilities),
            crate::playback::hdr::pick_hdr_output(&capabilities),
            surface.display_hdr_info(&adapter)
        ));
        let linear_blend =
            !cfg!(target_os = "android") && adapter.get_info().backend != wgpu::Backend::Gl;
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(|format| format.is_srgb() == linear_blend)
            .or_else(|| capabilities.formats.first().copied())
            .ok_or_else(|| "surface has no compatible format".to_owned())?;
        let hdr_output = crate::playback::hdr::requested()
            .then(|| crate::playback::hdr::pick_hdr_output(&capabilities))
            .flatten();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | (capabilities.usages & wgpu::TextureUsages::COPY_DST),
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size[0].max(1),
            height: size[1].max(1),
            present_mode: if capabilities
                .present_modes
                .contains(&wgpu::PresentMode::Mailbox)
            {
                wgpu::PresentMode::Mailbox
            } else {
                wgpu::PresentMode::Fifo
            },
            alpha_mode: surface_alpha_mode(&capabilities.alpha_modes),
            view_formats: if format.is_srgb() {
                vec![format.remove_srgb_suffix()]
            } else {
                vec![]
            },
            desired_maximum_frame_latency: 3,
        };
        surface.configure(&device, &config);
        host_log(format!(
            "Surface configured: {:?} {:?}, {}x{}, {:?} of {:?}",
            config.format,
            config.color_space,
            config.width,
            config.height,
            config.present_mode,
            capabilities.present_modes
        ));
        let background = {
            let [r, g, b, a] = fluxa_ui::background().to_srgba_unmultiplied();
            Some(fluxa_theme::Color::rgba(
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                f32::from(a) / 255.0,
            ))
        };
        let clear = background
            .ok_or(())
            .map(|color| wgpu::Color {
                r: f64::from(color.r),
                g: f64::from(color.g),
                b: f64::from(color.b),
                a: f64::from(color.a),
            })
            .unwrap_or(wgpu::Color {
                r: 0.0235,
                g: 0.0235,
                b: 0.0235,
                a: 1.0,
            });
        let egui_context = egui::Context::default();
        egui_context.set_fonts(fluxa_ui::fonts::definitions());
        fluxa_ui::gfx::Context::from_backend(&egui_context).silence_layout_debug();
        let brand_mark = image::load_from_memory(BRAND_MARK_BYTES).ok().map(|image| {
            let image = image.to_rgba8();
            egui_context.load_texture(
                "fluxa-brand-mark",
                egui::ColorImage::from_rgba_unmultiplied(
                    [image.width() as usize, image.height() as usize],
                    image.as_raw(),
                ),
                egui::TextureOptions::LINEAR,
            )
        });
        let ambient_glow = {
            let image = fluxa_renderer::ambient_glow();
            egui_context.load_texture(
                "fluxa-ambient-glow",
                egui::ColorImage::from_rgba_unmultiplied(
                    [image.width() as usize, image.height() as usize],
                    image.as_raw(),
                ),
                egui::TextureOptions::LINEAR,
            )
        };
        host_log(format!("HDR output available: {}", hdr_output.is_some()));
        let mut egui_renderer = EguiWgpuBackend::new(&device, format);
        host_log("egui renderer created");
        let icons = SvgIconRegistry::new(&egui_context, &device, &queue, &mut egui_renderer);
        fluxa_ui::set_rating_logos(
            fluxa_ui::gfx::Context::from_backend(&egui_context),
            [
                "imdb",
                "mdblist",
                "letterboxd",
                "metacritic",
                "trakt",
                "rt-tomato-fresh",
                "rt-tomato-rotten",
            ]
            .into_iter()
            .filter_map(|name| {
                let texture = icons.textures.get(name)?;
                let [width, height] = texture.size();
                Some((
                    name,
                    texture.id(),
                    fluxa_geom::vec2(width as f32 / height as f32, 1.0),
                ))
            })
            .collect(),
        );
        host_log(format!(
            "Shared SVG icons uploaded: {}",
            icons.textures.len()
        ));
        let egui_renderer = SharedBackend::new(egui_renderer);
        let mut artwork = ArtworkLoader::new(artwork_cache_dir);
        artwork.uploader = Some(crate::images::texture::Uploader {
            device: device.clone(),
            queue: queue.clone(),
            renderer: egui_renderer.clone(),
        });
        let shaper = welcome::take_shaper();
        let mounted_welcome = welcome::MountedWelcome::new(
            &device,
            &queue,
            config.format.remove_srgb_suffix(),
            egui_renderer.lock().texture_layout(),
            shaper.clone(),
        );
        Ok(Self {
            instance: instance,
            _surface: native_surface.clone(),
            adapter,
            surface: Some(Arc::new(surface)),
            device,
            queue,
            config,
            clear_color: clear,
            egui_context,
            egui_renderer,
            presenter: None,
            presented: None,
            mounted_welcome: Some(mounted_welcome),
            shaper,
            under_modal: None,
            launch_warmed: false,
            launch_drawn_at: None,
            modifiers: Default::default(),
            icons,
            launch_clip: launch::LaunchClip::started(),
            theme_background: None,
            theme_epoch: u64::MAX,
            theme_assets_key: 0,
            brand_mark,
            brand_icon: fluxa_core::app_icon::default_app_icon(),
            app_icons: Vec::new(),
            ambient_glow,
            artwork,
            started_at: Instant::now(),
            density,
            keyboard: 0.0,
            font_scale: 1.0,
            reduced_motion: false,
            mirror: false,
            window_fullscreen: false,
            adapter_name,
            collect_text: false,
            hdr: None,
            hdr_output,
            sdr_format: format,
        })
    }
}

fn block_textures(adapter: &wgpu::Adapter) -> (Option<BlockFormat>, wgpu::Features) {
    let small_shared = adapter.get_info().device_type == wgpu::DeviceType::IntegratedGpu
        && fluxa_artwork::total_memory_kb().is_some_and(|total| total <= SMALL_SHARED_MEMORY_KB);
    if fluxa_artwork::low_memory() || small_shared {
        for (format, feature) in [
            (BlockFormat::Etc2, wgpu::Features::TEXTURE_COMPRESSION_ETC2),
            (BlockFormat::Bc1, wgpu::Features::TEXTURE_COMPRESSION_BC),
        ] {
            if adapter.features().contains(feature) {
                return (Some(format), feature);
            }
        }
    }
    (None, wgpu::Features::empty())
}
