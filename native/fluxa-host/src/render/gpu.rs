mod assets;
mod launch;
mod layers;
use crate::skins::Screens;
use assets::*;
pub(crate) use assets::{BRAND_MARK_BYTES, HostAssets, SvgIconRegistry};
mod probe;
pub(crate) use probe::{ClickTarget, TextRun};
mod create;
mod draw;
use draw::*;
mod presenter;
mod surface;
mod welcome;
pub(crate) use surface::surface_alpha_mode;
pub(crate) use welcome::{drawn_last, keep_font};
mod render;
use render::*;

use crate::render::backend::SharedTextures;
use crate::*;

pub(crate) struct Gpu {
    pub(crate) instance: wgpu::Instance,
    _surface: NativeSurface,
    adapter: wgpu::Adapter,
    presenter: presenter::Presenter,
    surface: Option<Arc<wgpu::Surface<'static>>>,
    pub(crate) device: wgpu::Device,
    queue: wgpu::Queue,
    pub(crate) config: wgpu::SurfaceConfiguration,
    pub(crate) ui: fluxa_ui::gfx::Context,
    pub(crate) textures: SharedTextures,
    /// Which colour table mpv's pictures are drawn with (`tv_look::wanted`).
    pub(crate) look: u32,
    mounted_welcome: Option<welcome::MountedWelcome>,
    shaper: fluxa_ui::SharedShaper,
    modifiers: fluxa_input::Modifiers,
    icons: SvgIconRegistry,
    launch_clip: launch::LaunchClip,
    theme_background: Option<(fluxa_ui::gfx::TextureHandle, [u32; 2])>,
    theme_epoch: u64,
    theme_assets_key: u64,
    brand_mark: Option<fluxa_ui::gfx::TextureHandle>,
    brand_icon: &'static fluxa_core::app_icon::AppIcon,
    app_icons: Vec<(String, fluxa_ui::gfx::TextureHandle)>,
    ambient_glow: fluxa_ui::gfx::TextureHandle,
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
    pub(crate) cursor: fluxa_ui::gfx::CursorIcon,
    pub(crate) copied: Option<String>,
    pub(crate) wants_keyboard: bool,
    pub(crate) text_runs: Vec<TextRun>,
    pub(crate) click_targets: Vec<ClickTarget>,
    pub(crate) field: Option<fluxa_ui::FocusedField>,
    pub(crate) caret: Option<[f32; 4]>,
    pub(crate) repaint_delay: Duration,
}

impl Gpu {
    pub(crate) fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    pub(crate) fn apply_reduced_motion(&mut self) {
        let reduced = fluxa_ui::reduce_motion();
        if reduced == self.reduced_motion {
            return;
        }
        self.reduced_motion = reduced;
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
        self.theme_background = fluxa_theme::user::active_background().and_then(|bytes| {
            let image = image::load_from_memory(&bytes)
                .ok()?
                .thumbnail(2048, 2048)
                .to_rgba8();
            let size = [image.width(), image.height()];
            let texture = self.ui.load_texture(
                fluxa_ui::gfx::ColorImage::from_rgba_unmultiplied(
                    [size[0] as usize, size[1] as usize],
                    image.as_raw(),
                ),
                fluxa_ui::gfx::TextureOptions::LINEAR,
            );
            Some((texture, size))
        });
    }

    pub(crate) fn apply_font_scale(&mut self, scale: f32) {
        if (self.font_scale - scale).abs() < f32::EPSILON {
            return;
        }
        self.font_scale = scale;
        self.ui.request_repaint();
    }
}

