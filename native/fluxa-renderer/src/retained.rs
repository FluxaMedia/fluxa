//! Persistent UI paint nodes using epaint for fonts and tessellation.

use std::collections::BTreeMap;

use egui::epaint::{
    ClippedShape, ImageDelta, Shape, TextOptions, tessellator::Tessellator, text::Fonts,
};
use egui::{Align2, ClippedPrimitive, Color32, FontDefinitions, FontId, Pos2, Rect, TextureId};

use crate::egui_wgpu_backend::{EguiWgpuBackend, ScreenDescriptor};

pub type ElementId = u64;

#[derive(Clone, PartialEq)]
pub enum Content {
    Shape(Shape),
    Text {
        position: Pos2,
        anchor: Align2,
        text: String,
        font: FontId,
        color: Color32,
    },
}

#[derive(Clone, PartialEq)]
pub struct Element {
    pub layer: i32,
    pub clip: Rect,
    pub content: Content,
}

struct Entry {
    element: Element,
    visible: bool,
    shape: Option<Shape>,
    jobs: Option<Vec<ClippedPrimitive>>,
}

pub struct RetainedUi {
    entries: BTreeMap<ElementId, Entry>,
    fonts: Fonts,
    scale: Option<f32>,
    atlas_size: [usize; 2],
    jobs: Vec<ClippedPrimitive>,
    dirty: bool,
}

impl RetainedUi {
    pub fn new(fonts: FontDefinitions) -> Self {
        Self {
            entries: BTreeMap::new(),
            fonts: Fonts::new(TextOptions::default(), fonts),
            scale: None,
            atlas_size: [0; 2],
            jobs: Vec::new(),
            dirty: true,
        }
    }

    pub fn fonts_mut(&mut self) -> &mut Fonts {
        &mut self.fonts
    }

    pub fn set(&mut self, id: ElementId, element: Element) {
        if let Some(entry) = self.entries.get_mut(&id) {
            if entry.element == element {
                return;
            }
            if entry.element.content != element.content {
                entry.shape = None;
                entry.jobs = None;
            } else if entry.element.clip != element.clip {
                entry.jobs = None;
            }
            entry.element = element;
        } else {
            self.entries.insert(
                id,
                Entry {
                    element,
                    visible: true,
                    shape: None,
                    jobs: None,
                },
            );
        }
        self.dirty = true;
    }

    /// Hide or show a mounted node while keeping its prepared geometry.
    pub fn set_visible(&mut self, id: ElementId, visible: bool) {
        if let Some(entry) = self.entries.get_mut(&id) {
            self.dirty |= entry.visible != visible;
            entry.visible = visible;
        }
    }

    pub fn remove(&mut self, id: ElementId) {
        self.dirty |= self.entries.remove(&id).is_some();
    }

    /// Returns the number of nodes tessellated for this update.
    pub fn prepare(&mut self, scale: f32) -> usize {
        if self.scale != Some(scale) {
            for entry in self.entries.values_mut() {
                entry.shape = None;
                entry.jobs = None;
            }
            self.scale = Some(scale);
            self.dirty = true;
        }
        if !self.dirty && self.atlas_size == self.fonts.texture_atlas().size() {
            return 0;
        }

        let mut fonts = self.fonts.with_pixels_per_point(scale);
        for entry in self
            .entries
            .values_mut()
            .filter(|entry| entry.visible && entry.shape.is_none())
        {
            entry.shape = Some(match &entry.element.content {
                Content::Shape(shape) => shape.clone(),
                Content::Text {
                    position,
                    anchor,
                    text,
                    font,
                    color,
                } => Shape::text(&mut fonts, *position, *anchor, text, font.clone(), *color),
            });
        }

        let atlas = self.fonts.texture_atlas();
        let atlas_changed = self.atlas_size != atlas.size();
        self.atlas_size = atlas.size();
        let mut count = 0;
        for entry in self.entries.values_mut() {
            if atlas_changed {
                entry.jobs = None;
            }
            if entry.visible && entry.jobs.is_none() {
                let mut tessellator = Tessellator::new(
                    scale,
                    Default::default(),
                    atlas.size(),
                    atlas.prepared_discs(),
                );
                entry.jobs = Some(tessellator.tessellate_shapes(vec![ClippedShape {
                    clip_rect: entry.element.clip,
                    transform_after_tessellation: Default::default(),
                    shape: entry.shape.as_ref().unwrap().clone(),
                }]));
                count += 1;
            }
        }
        let mut ordered: Vec<_> = self
            .entries
            .values()
            .filter(|entry| entry.visible)
            .collect();
        ordered.sort_by_key(|entry| entry.element.layer);
        self.jobs.clear();
        self.jobs.extend(
            ordered
                .into_iter()
                .flat_map(|entry| entry.jobs.as_ref().unwrap())
                .cloned(),
        );
        self.dirty = false;
        count
    }

    pub fn jobs(&self) -> &[ClippedPrimitive] {
        &self.jobs
    }

    pub fn take_font_delta(&mut self) -> Option<ImageDelta> {
        self.fonts.font_image_delta()
    }
}

/// Owns the atlas and texture namespace for a retained surface.
pub struct RetainedRenderer {
    backend: EguiWgpuBackend,
}

impl RetainedRenderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self {
            backend: EguiWgpuBackend::new(device, format),
        }
    }

    /// Texture zero is reserved for glyphs and untextured primitives.
    pub fn update_image(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: TextureId,
        delta: &ImageDelta,
    ) {
        assert_ne!(id, TextureId::default());
        self.backend.update_texture(device, queue, id, delta);
    }

    pub fn free_image(&mut self, id: TextureId) {
        assert_ne!(id, TextureId::default());
        self.backend.free_texture(&id);
    }

    /// Use the same tree for the lifetime of this renderer.
    pub fn render(
        &mut self,
        ui: &mut RetainedUi,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::TextureView,
        clear: wgpu::Color,
        screen: &ScreenDescriptor,
    ) -> wgpu::CommandBuffer {
        ui.prepare(screen.pixels_per_point);
        if let Some(delta) = ui.take_font_delta() {
            self.backend
                .update_texture(device, queue, TextureId::default(), &delta);
        }
        self.backend
            .render_frame(device, queue, target, clear, ui.jobs(), screen, |_| None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "desktop-demo")]
    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn vulkan_text_and_image_readback() {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        assert_eq!(adapter.get_info().backend, wgpu::Backend::Vulkan);
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("retained test target"),
            size: wgpu::Extent3d {
                width: 128,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let screen = ScreenDescriptor {
            size_in_pixels: [128, 64],
            pixels_per_point: 1.0,
        };
        let clip = Rect::from_min_size(Pos2::ZERO, fluxa_geom::vec2(128.0, 64.0));
        let mut ui = RetainedUi::new(FontDefinitions::default());
        let mut renderer = RetainedRenderer::new(&device, format);
        let image_id = TextureId::Managed(1);
        renderer.update_image(
            &device,
            &queue,
            image_id,
            &ImageDelta::full(
                egui::ColorImage::filled([2, 2], Color32::RED),
                egui::TextureOptions::NEAREST,
            ),
        );
        ui.set(
            1,
            Element {
                clip,
                layer: 0,
                content: Content::Shape(Shape::image(
                    image_id,
                    Rect::from_min_size(fluxa_geom::pos2(4.0, 4.0), fluxa_geom::vec2(24.0, 40.0)),
                    Rect::from_min_max(Pos2::ZERO, fluxa_geom::pos2(1.0, 1.0)),
                    Color32::WHITE,
                )),
            },
        );
        ui.set(
            2,
            Element {
                clip,
                layer: 1,
                content: Content::Text {
                    position: fluxa_geom::pos2(40.0, 4.0),
                    anchor: Align2::LEFT_TOP,
                    text: "Fluxa".into(),
                    font: FontId::proportional(24.0),
                    color: Color32::WHITE,
                },
            },
        );

        let view = texture.create_view(&Default::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 512 * 64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(512),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        queue.submit([
            renderer.render(&mut ui, &device, &queue, &view, wgpu::Color::BLACK, &screen),
            encoder.finish(),
        ]);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let pixels = readback.slice(..).get_mapped_range().unwrap();
        let image_pixel = (12 * 128 + 12) * 4;
        assert_eq!(&pixels[image_pixel..image_pixel + 4], &[255, 0, 0, 255]);
        assert!(pixels.chunks_exact(4).enumerate().any(|(i, pixel)| {
            i % 128 >= 40 && pixel[0] > 200 && pixel[1] > 200 && pixel[2] > 200
        }));
        assert_eq!(ui.prepare(1.0), 0);
    }

    #[test]
    fn text_and_poster_persist_and_can_change_independently() {
        let mut ui = RetainedUi::new(FontDefinitions::default());
        let clip = Rect::from_min_size(Pos2::ZERO, fluxa_geom::vec2(640.0, 480.0));
        let poster = |x| Element {
            layer: 0,
            clip,
            content: Content::Shape(Shape::image(
                TextureId::Managed(1),
                Rect::from_min_size(fluxa_geom::pos2(x, 40.0), fluxa_geom::vec2(120.0, 180.0)),
                Rect::from_min_max(Pos2::ZERO, fluxa_geom::pos2(1.0, 1.0)),
                Color32::WHITE,
            )),
        };
        ui.set(1, poster(0.0));
        ui.set(
            2,
            Element {
                layer: 1,
                clip,
                content: Content::Text {
                    position: Pos2::ZERO,
                    anchor: Align2::LEFT_TOP,
                    text: "Fluxa".into(),
                    font: FontId::proportional(24.0),
                    color: Color32::WHITE,
                },
            },
        );
        assert_eq!(ui.prepare(1.0), 2);
        assert!(ui.take_font_delta().is_some());
        assert_eq!(ui.jobs().len(), 2);
        assert_eq!(ui.prepare(1.0), 0);
        ui.set(1, poster(20.0));
        assert_eq!(ui.prepare(1.0), 1);
        assert!(ui.take_font_delta().is_none());
        ui.set_visible(1, false);
        assert_eq!(ui.prepare(1.0), 0);
        assert_eq!(ui.jobs().len(), 1);
        ui.set_visible(1, true);
        assert_eq!(ui.prepare(1.0), 0);
        assert_eq!(ui.jobs().len(), 2);
        ui.remove(1);
        assert_eq!(ui.prepare(1.0), 0);
        assert_eq!(ui.jobs().len(), 1);
    }
}
