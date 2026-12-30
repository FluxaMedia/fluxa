use super::*;

pub(crate) fn surface_alpha_mode(
    backend: wgpu::Backend,
    modes: &[wgpu::CompositeAlphaMode],
) -> wgpu::CompositeAlphaMode {
    if backend == wgpu::Backend::BrowserWebGpu {
        return wgpu::CompositeAlphaMode::PreMultiplied;
    }
    if cfg!(any(
        target_os = "android",
        target_os = "ios",
        target_os = "tvos",
        target_os = "macos"
    )) && let Some(mode) = [
        wgpu::CompositeAlphaMode::PreMultiplied,
        wgpu::CompositeAlphaMode::PostMultiplied,
        wgpu::CompositeAlphaMode::Inherit,
    ]
    .into_iter()
    .find(|mode| modes.contains(mode))
    {
        return mode;
    }
    modes
        .first()
        .copied()
        .unwrap_or(wgpu::CompositeAlphaMode::Auto)
}

pub(crate) fn view_formats(format: wgpu::TextureFormat) -> Vec<wgpu::TextureFormat> {
    if format.is_srgb() {
        vec![format.remove_srgb_suffix()]
    } else {
        vec![]
    }
}

impl Gpu {
    pub(crate) fn set_hdr_wanted(&mut self, wanted: bool) {
        let Some(surface) = self.surface.as_ref() else {
            return;
        };
        let display = surface.display_hdr_info(&self.adapter);
        let output = self
            .hdr_output
            .filter(|_| wanted && crate::playback::hdr::display_in_hdr_mode(&display));
        if output.is_some() == self.hdr.is_some() {
            return;
        }
        self.config.format = output.map_or(self.sdr_format, |output| output.format);
        self.config.color_space =
            output.map_or(wgpu::SurfaceColorSpace::Auto, |output| output.color_space);
        self.config.view_formats = view_formats(self.config.format);
        self.presenter.exclusive(|| {
            let _queue = fluxa_renderer::queue_gate::guard();
            surface.configure(&self.device, &self.config);
        });
        self.hdr = output.map(|output| {
            crate::playback::hdr::HdrState::new(&self.device, output, self.sdr_format, &display)
        });
        if self.hdr.is_none() {
            crate::playback::hdr::deactivate();
        }
        host_log(format!(
            "HDR output: {} (wanted {wanted}, display {})",
            self.hdr.is_some(),
            crate::playback::hdr::describe_display(&display)
        ));
        self.forget_presented();
    }

    pub(crate) fn hdr_active(&self) -> bool {
        self.hdr.is_some()
    }

    pub(crate) fn set_hdr_video(&mut self, view: Option<wgpu::TextureView>) {
        if let Some(hdr) = self.hdr.as_mut() {
            hdr.set_video(view);
        }
    }

    pub(crate) fn resize(&mut self, size: [u32; 2]) {
        self.forget_presented();
        self.config.width = size[0].max(1);
        self.config.height = size[1].max(1);
        if let Some(surface) = self.surface.as_ref() {
            self.presenter.exclusive(|| {
                let _queue = fluxa_renderer::queue_gate::guard();
                surface.configure(&self.device, &self.config);
            });
            if let Some(hdr) = self.hdr.as_mut() {
                hdr.refresh(&surface.display_hdr_info(&self.adapter));
            }
        }
    }

    pub(crate) fn ingest_artwork(&mut self) -> bool {
        let presenter = &self.presenter;
        self.artwork.ingest(&self.ui, || presenter.settle())
    }

    pub(crate) fn forget_presented(&mut self) {
        if let Some(mounted) = self.mounted_welcome.as_mut() {
            mounted.stale = true;
        }
    }

    pub(crate) fn detach_surface(&mut self) {
        self.forget_presented();
        let surface = &mut self.surface;
        self.presenter.exclusive(|| *surface = None);
    }

    pub(crate) fn attach_surface(
        &mut self,
        native_surface: NativeSurface,
        size: [u32; 2],
    ) -> Result<(), String> {
        let surface = unsafe {
            self.instance
                .create_surface_unsafe((native_surface.target)()?)
                .map_err(|error| error.to_string())?
        };
        let capabilities = surface.get_capabilities(&self.adapter);
        let supported = match self.config.color_space.to_color_spaces() {
            Some(space) => capabilities
                .color_spaces(self.config.format)
                .contains(space),
            None => capabilities.formats.contains(&self.config.format),
        };
        if !supported {
            return Err("surface format changed".to_owned());
        }
        self.config.width = size[0].max(1);
        self.config.height = size[1].max(1);
        self.presenter.exclusive(|| {
            let _queue = fluxa_renderer::queue_gate::guard();
            surface.configure(&self.device, &self.config);
        });
        self.surface = Some(Arc::new(surface));
        self.forget_presented();
        self._surface = native_surface;
        Ok(())
    }
}
