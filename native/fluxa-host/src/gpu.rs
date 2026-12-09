mod assets;
use crate::skins::Screens;
use assets::*;
pub(super) use assets::{BRAND_MARK_BYTES, HostAssets, SvgIconRegistry};
mod probe;
use probe::*;
pub(super) use probe::{ClickTarget, TextRun};
mod create;
mod draw;
mod present;
use draw::*;
use present::*;
mod surface;
pub(super) use surface::surface_alpha_mode;
mod render;
use render::*;

use super::*;
use crate::presenter::{Drawn, Frame, Mesher, Presenter, SharedBackend};
use fluxa_renderer::glass::GlassStyle;

pub(super) struct Gpu {
    pub(super) instance: wgpu::Instance,
    _surface: NativeSurface,
    adapter: wgpu::Adapter,
    surface: Option<Arc<wgpu::Surface<'static>>>,
    pub(super) device: wgpu::Device,
    queue: wgpu::Queue,
    pub(super) config: wgpu::SurfaceConfiguration,
    clear_color: wgpu::Color,
    pub(super) egui_context: egui::Context,
    pub(super) egui_renderer: SharedBackend,
    presenter: Option<Presenter>,
    presented: Drawn,
    under_modal: Option<UnderModal>,
    modifiers: egui::Modifiers,
    icons: SvgIconRegistry,
    theme_background: Option<(egui::TextureHandle, [u32; 2])>,
    theme_epoch: u64,
    theme_assets_key: u64,
    brand_mark: Option<egui::TextureHandle>,
    brand_icon: &'static fluxa_core::app_icon::AppIcon,
    app_icons: Vec<(String, egui::TextureHandle)>,
    ambient_glow: egui::TextureHandle,
    pub(super) artwork: ArtworkLoader,
    started_at: Instant,
    pub(super) density: f32,
    pub(super) keyboard: f32,
    font_scale: f32,
    reduced_motion: bool,
    pub(super) mirror: bool,
    pub(super) window_fullscreen: bool,
    adapter_name: String,
    pub(super) collect_text: bool,
    hdr: Option<crate::hdr::HdrState>,
    hdr_output: Option<crate::hdr::HdrOutput>,
    sdr_format: wgpu::TextureFormat,
}

pub(super) struct FrameOutput {
    pub(super) layout: HomeLayout,
    pub(super) cursor: egui::CursorIcon,
    pub(super) copied: Option<String>,
    pub(super) wants_keyboard: bool,
    pub(super) text_runs: Vec<TextRun>,
    pub(super) click_targets: Vec<ClickTarget>,
    pub(super) field: Option<fluxa_ui::FocusedField>,
    pub(super) caret: Option<[f32; 4]>,
    pub(super) repaint_delay: Duration,
}

impl Gpu {
    pub(super) fn apply_reduced_motion(&mut self) {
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

    pub(super) fn apply_font_scale(&mut self, scale: f32) {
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
