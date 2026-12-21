mod assets;
mod launch;
mod layers;
use crate::skins::Screens;
use assets::*;
pub(crate) use assets::{BRAND_MARK_BYTES, HostAssets, SvgIconRegistry};
mod probe;
use probe::*;
pub(crate) use probe::{ClickTarget, TextRun};
mod create;
mod draw;
mod present;
use draw::*;
use present::*;
mod surface;
mod welcome;
pub(crate) use surface::surface_alpha_mode;
mod render;
use render::*;

use crate::render::presenter::{Drawn, Frame, Mesher, Presenter, SharedBackend};
use crate::*;
use fluxa_renderer::glass::GlassStyle;

pub(crate) fn mounted_enabled(route: Route) -> bool {
    static SCREENS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let screens = SCREENS.get_or_init(|| {
        let mut screens: Vec<String> = std::env::var("FLUXA_MOUNTED_SCREENS")
            .unwrap_or_default()
            .split(',')
            .map(|screen| screen.trim().to_owned())
            .filter(|screen| !screen.is_empty())
            .collect();
        if std::env::var_os("FLUXA_MOUNTED_HOME").is_some() {
            screens.push("home".to_owned());
        }
        screens
    });
    screens
        .iter()
        .any(|screen| screen == "all" || screen == route.as_str())
}

pub(crate) fn mounted_welcome_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FLUXA_MOUNTED_WELCOME").is_some())
}

pub(crate) struct Gpu {
    pub(crate) instance: wgpu::Instance,
    _surface: NativeSurface,
    adapter: wgpu::Adapter,
    surface: Option<Arc<wgpu::Surface<'static>>>,
    pub(crate) device: wgpu::Device,
    queue: wgpu::Queue,
    pub(crate) config: wgpu::SurfaceConfiguration,
    clear_color: wgpu::Color,
    pub(crate) egui_context: egui::Context,
    pub(crate) egui_renderer: SharedBackend,
    presenter: Option<Presenter>,
    presented: Drawn,
    mounted_welcome: Option<welcome::MountedWelcome>,
    under_modal: Option<UnderModal>,
    launch_warmed: bool,
    launch_drawn_at: Option<web_time::Instant>,
    modifiers: fluxa_input::Modifiers,
    icons: SvgIconRegistry,
    launch_clip: launch::LaunchClip,
    theme_background: Option<(egui::TextureHandle, [u32; 2])>,
    theme_epoch: u64,
    theme_assets_key: u64,
    brand_mark: Option<egui::TextureHandle>,
    brand_icon: &'static fluxa_core::app_icon::AppIcon,
    app_icons: Vec<(String, egui::TextureHandle)>,
    ambient_glow: egui::TextureHandle,
    pub(crate) artwork: ArtworkLoader,
    started_at: Instant,
    pub(crate) density: f32,
    pub(crate) keyboard: f32,
    font_scale: f32,
    reduced_motion: bool,
    pub(crate) mirror: bool,
    pub(crate) window_fullscreen: bool,
    adapter_name: String,
    pub(crate) collect_text: bool,
    hdr: Option<crate::playback::hdr::HdrState>,
    hdr_output: Option<crate::playback::hdr::HdrOutput>,
    sdr_format: wgpu::TextureFormat,
}

pub(crate) struct FrameOutput {
    pub(crate) layout: HomeLayout,
    pub(crate) cursor: egui::CursorIcon,
    pub(crate) copied: Option<String>,
    pub(crate) wants_keyboard: bool,
    pub(crate) text_runs: Vec<TextRun>,
    pub(crate) click_targets: Vec<ClickTarget>,
    pub(crate) field: Option<fluxa_ui::FocusedField>,
    pub(crate) caret: Option<[f32; 4]>,
    pub(crate) repaint_delay: Duration,
}

impl Gpu {
    pub(crate) fn apply_reduced_motion(&mut self) {
        let reduced = fluxa_ui::reduce_motion();
        if reduced == self.reduced_motion {
            return;
        }
        self.reduced_motion = reduced;
        let time = if reduced { 0.0 } else { 0.2 };
        self.egui_context
            .all_styles_mut(|style| style.animation_time = time);
    }

    fn sync_theme_assets(&mut self) {
        let epoch = fluxa_theme::theme::active_epoch();
        if epoch == self.theme_epoch {
            return;
        }
        self.theme_epoch = epoch;
        let key = fluxa_theme::user::assets_key();
        if key == self.theme_assets_key {
            return;
        }
        self.theme_assets_key = key;
        self.egui_context.set_fonts(fluxa_ui::fonts::definitions());
        self.theme_background = fluxa_theme::user::active_background().and_then(|bytes| {
            let image = image::load_from_memory(&bytes)
                .ok()?
                .thumbnail(2048, 2048)
                .to_rgba8();
            let size = [image.width(), image.height()];
            let texture = self.egui_context.load_texture(
                "fluxa-theme-background",
                egui::ColorImage::from_rgba_unmultiplied(
                    [size[0] as usize, size[1] as usize],
                    image.as_raw(),
                ),
                egui::TextureOptions::LINEAR,
            );
            Some((texture, size))
        });
    }

    pub(crate) fn apply_font_scale(&mut self, scale: f32) {
        if (self.font_scale - scale).abs() < f32::EPSILON {
            return;
        }
        self.font_scale = scale;
        egui::epaint::text::set_font_scale(scale);
        self.egui_context.set_fonts(fluxa_ui::fonts::definitions());
        self.egui_context.request_repaint();
    }
}

#[cfg(test)]
mod tests;
