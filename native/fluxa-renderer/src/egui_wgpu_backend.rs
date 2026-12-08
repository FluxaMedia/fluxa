//! egui paint backend implemented with WGPU.
//!
//! Shared screens hand egui paint output to this adapter. Platform hosts keep
//! ownership of their native surface and frame lifecycle, but do not own or
//! configure egui-wgpu's renderer/pipelines directly.

use std::hash::{BuildHasher, Hasher};

use egui::epaint::{ImageDelta, PaintCallback, Primitive};
use egui::{ClippedPrimitive, Rect, TextureId, TexturesDelta};
use egui_wgpu::{Renderer, RendererOptions};

use crate::glass::{GlassPane, GlassPass, GlassStyle};
use crate::mipmaps::Mipmaps;

pub use egui_wgpu::ScreenDescriptor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    pub geometry: u64,
    pub textures: u64,
}

pub fn fingerprint(
    paint_jobs: &[ClippedPrimitive],
    glass_of: impl Fn(&PaintCallback) -> Option<GlassStyle>,
) -> Option<Fingerprint> {
    let state = ahash::RandomState::with_seeds(0x51f0, 0x7c15, 0x9e37, 0x85eb);
    let mut geometry = state.build_hasher();
    let mut textures = state.build_hasher();
    let rect = |hasher: &mut ahash::AHasher, rect: Rect| {
        hasher.write(bytemuck::bytes_of(&[
            rect.min.x, rect.min.y, rect.max.x, rect.max.y,
        ]));
    };
    for job in paint_jobs {
        rect(&mut geometry, job.clip_rect);
        match &job.primitive {
            Primitive::Mesh(mesh) => {
                geometry.write_usize(mesh.vertices.len());
                geometry.write(bytemuck::cast_slice(&mesh.vertices));
                geometry.write(bytemuck::cast_slice(&mesh.indices));
                match mesh.texture_id {
                    TextureId::Managed(id) => textures.write_u64(id << 1),
                    TextureId::User(id) => textures.write_u64(id << 1 | 1),
                }
            }
            Primitive::Callback(callback) if crate::hole::is_hole(callback) => {
                rect(&mut geometry, callback.rect);
            }
            Primitive::Callback(callback) => {
                let style = glass_of(callback)?;
                rect(&mut geometry, callback.rect);
                geometry.write(bytemuck::bytes_of(&[
                    style.radius,
                    style.refraction,
                    style.bevel,
                    style.rim,
                ]));
                geometry.write(&style.tint.to_array());
            }
        }
    }
    Some(Fingerprint {
        geometry: geometry.finish(),
        textures: textures.finish(),
    })
}

pub struct EguiWgpuBackend {
    renderer: Renderer,
    glass: GlassPass,
    mipmaps: Option<Mipmaps>,
    flipped: bool,
}

impl EguiWgpuBackend {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let mut renderer = Renderer::new(device, format, RendererOptions::default());
        crate::hole::install(device, format, &mut renderer.callback_resources);
        Self {
            renderer,
            glass: GlassPass::new(device, format),
            mipmaps: None,
            flipped: std::env::var_os("WGPU_GL_DIRECT_PRESENT").is_some(),
        }
    }

    pub fn update_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: TextureId,
        delta: &ImageDelta,
    ) {
        self.renderer.update_texture(device, queue, id, delta);
        let Some(filter) = delta.options.mipmap_mode.filter(|_| delta.pos.is_none()) else {
            return;
        };
        let [width, height] = delta.image.size();
        if width == 0 || height == 0 {
            return;
        }
        let egui::ImageData::Color(image) = &delta.image;
        let rgba: Vec<u8> = image
            .pixels
            .iter()
            .flat_map(|pixel| pixel.to_array())
            .collect();
        let mipmaps = self.mipmaps.get_or_insert_with(|| Mipmaps::new(device));
        let view = mipmaps.texture(device, queue, [width as u32, height as u32], &rgba);
        let filter_mode = |filter| match filter {
            egui::TextureFilter::Nearest => wgpu::FilterMode::Nearest,
            egui::TextureFilter::Linear => wgpu::FilterMode::Linear,
        };
        self.renderer
            .update_egui_texture_from_wgpu_texture_with_sampler_options(
                device,
                &view,
                wgpu::SamplerDescriptor {
                    label: Some("fluxa-mipmapped-artwork"),
                    mag_filter: filter_mode(delta.options.magnification),
                    min_filter: filter_mode(delta.options.minification),
                    mipmap_filter: match filter {
                        egui::TextureFilter::Nearest => wgpu::MipmapFilterMode::Nearest,
                        egui::TextureFilter::Linear => wgpu::MipmapFilterMode::Linear,
                    },
                    ..Default::default()
                },
                id,
            );
    }

    pub fn update_buffers(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        paint_jobs: &[ClippedPrimitive],
        descriptor: &ScreenDescriptor,
    ) {
        let _ = self
            .renderer
            .update_buffers(device, queue, encoder, paint_jobs, descriptor);
    }

    pub fn render(
        &mut self,
        pass: &mut wgpu::RenderPass<'static>,
        paint_jobs: &[ClippedPrimitive],
        descriptor: &ScreenDescriptor,
    ) {
        self.renderer.render(pass, paint_jobs, descriptor);
    }

    pub fn render_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::TextureView,
        clear: wgpu::Color,
        paint_jobs: &[ClippedPrimitive],
        descriptor: &ScreenDescriptor,
        glass_of: impl Fn(&PaintCallback) -> Option<GlassStyle>,
    ) -> wgpu::CommandBuffer {
        let mut panes = Vec::new();
        let mut pane_jobs: Vec<usize> = Vec::new();
        for (index, job) in paint_jobs.iter().enumerate() {
            let Primitive::Callback(callback) = &job.primitive else {
                continue;
            };
            let Some(style) = glass_of(callback) else {
                continue;
            };
            pane_jobs.push(index);
            panes.push(GlassPane {
                rect: callback.rect,
                clip: job.clip_rect,
                style,
            });
        }

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("fluxa-frame"),
        });
        if panes.is_empty() {
            self.update_buffers(device, queue, &mut encoder, paint_jobs, descriptor);
            let mut pass = begin(&mut encoder, target, wgpu::LoadOp::Clear(clear));
            self.renderer.set_flipped(self.flipped);
            self.renderer.render(&mut pass, paint_jobs, descriptor);
            self.renderer.set_flipped(false);
            drop(pass);
            return encoder.finish();
        }

        let reach = BLUR_REACH_PX / descriptor.pixels_per_point + REFRACTION_REACH_PT;
        let wanted: Vec<Rect> = panes
            .iter()
            .map(|pane| pane.rect.intersect(pane.clip).expand(reach))
            .collect();
        let job_bounds: Vec<Option<Rect>> = paint_jobs.iter().map(bounds).collect();
        let mut group_of = vec![usize::MAX; panes.len()];
        let mut groups: Vec<usize> = Vec::new();
        for index in 0..panes.len() {
            if group_of[index] != usize::MAX {
                continue;
            }
            for later in index..panes.len() {
                let clear_of_jobs = (pane_jobs[index] + 1..pane_jobs[later]).all(|at| {
                    pane_jobs.contains(&at)
                        || job_bounds[at].is_none_or(|rect| !rect.intersects(wanted[later]))
                });
                let clear_of_panes =
                    (index..later).all(|before| !panes[before].rect.intersects(wanted[later]));
                if group_of[later] == usize::MAX
                    && (later == index || (clear_of_jobs && clear_of_panes))
                {
                    group_of[later] = groups.len();
                }
            }
            groups.push(index);
        }

        self.glass.prepare(
            device,
            queue,
            descriptor.size_in_pixels,
            descriptor.pixels_per_point,
            &panes,
            groups.len(),
            self.flipped,
        );
        self.update_buffers(device, queue, &mut encoder, paint_jobs, descriptor);
        let meshes_before = |end: usize| {
            paint_jobs[..end]
                .iter()
                .filter(|job| matches!(job.primitive, Primitive::Mesh(_)))
                .count()
        };

        for (group, &first) in groups.iter().enumerate() {
            let size = self.glass.scene_size(group);
            let small = ScreenDescriptor {
                size_in_pixels: size,
                pixels_per_point: descriptor.pixels_per_point * size[0] as f32
                    / descriptor.size_in_pixels[0] as f32,
            };
            let regions: Vec<Rect> = (first..panes.len())
                .filter(|&index| group_of[index] == group)
                .map(|index| wanted[index])
                .collect();
            let mut pass = begin(
                &mut encoder,
                self.glass.scene(group),
                wgpu::LoadOp::Clear(clear),
            );
            for &region in &regions {
                let mut cursor = 0;
                for earlier in 0..=first {
                    let end = pane_jobs[earlier];
                    self.renderer.render_within(
                        &mut pass,
                        &paint_jobs[cursor..end],
                        meshes_before(cursor),
                        &small,
                        |at, clip| match job_bounds[cursor + at] {
                            Some(rect) if rect.intersects(region) => clip.intersect(region),
                            _ => Rect::NOTHING,
                        },
                    );
                    cursor = end + 1;
                    let seen = panes[earlier].clip.intersect(region);
                    if earlier < first
                        && panes[earlier].rect.intersects(seen)
                        && let Some(clip) = scissor(seen, &small)
                    {
                        self.glass.draw(
                            &mut pass,
                            group_of[earlier],
                            panes.len() + earlier,
                            size,
                            clip,
                        );
                    }
                }
            }
            drop(pass);
            for region in regions {
                if let Some(region) = scissor(region, descriptor) {
                    self.glass.blur(&mut encoder, group, region);
                }
            }
        }

        let mut pass = begin(&mut encoder, target, wgpu::LoadOp::Clear(clear));
        self.renderer.set_flipped(self.flipped);
        let mut cursor = 0;
        for (index, &job) in pane_jobs.iter().enumerate() {
            self.renderer.render_from(
                &mut pass,
                &paint_jobs[cursor..job],
                meshes_before(cursor),
                descriptor,
            );
            cursor = job + 1;
            if let Some([x, y, width, height]) = scissor(panes[index].clip, descriptor) {
                let y = if self.flipped {
                    descriptor.size_in_pixels[1] - y - height
                } else {
                    y
                };
                let clip = [x, y, width, height];
                self.glass.draw(
                    &mut pass,
                    group_of[index],
                    index,
                    descriptor.size_in_pixels,
                    clip,
                );
            }
        }
        self.renderer.render_from(
            &mut pass,
            &paint_jobs[cursor..],
            meshes_before(cursor),
            descriptor,
        );
        self.renderer.set_flipped(false);
        drop(pass);
        encoder.finish()
    }

    pub fn free_texture(&mut self, id: &TextureId) {
        self.renderer.free_texture(id);
    }

    pub fn register_native_texture(
        &mut self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
        filter: wgpu::FilterMode,
    ) -> TextureId {
        self.renderer.register_native_texture(device, view, filter)
    }

    pub fn register_mipmapped_texture(
        &mut self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
    ) -> TextureId {
        self.renderer.register_native_texture_with_sampler_options(
            device,
            view,
            wgpu::SamplerDescriptor {
                label: Some("fluxa-mipmapped"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            },
        )
    }

    pub fn apply_texture_deltas(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        deltas: &TexturesDelta,
    ) {
        for (id, deltas) in &deltas.set {
            for delta in deltas {
                self.update_texture(device, queue, *id, delta);
            }
        }
    }

    pub fn free_textures<'a>(&mut self, ids: impl IntoIterator<Item = &'a egui::TextureId>) {
        for id in ids {
            self.free_texture(id);
        }
    }
}

fn begin(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'static> {
    encoder
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fluxa-egui-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        })
        .forget_lifetime()
}

const BLUR_REACH_PX: f32 = 48.0;
const REFRACTION_REACH_PT: f32 = 24.0;

fn bounds(job: &ClippedPrimitive) -> Option<Rect> {
    let rect = match &job.primitive {
        Primitive::Mesh(mesh) => {
            let mut rect = Rect::NOTHING;
            for vertex in &mesh.vertices {
                rect.extend_with(vertex.pos);
            }
            rect
        }
        Primitive::Callback(callback) => callback.rect,
    }
    .intersect(job.clip_rect);
    rect.is_positive().then_some(rect)
}

fn scissor(clip: Rect, descriptor: &ScreenDescriptor) -> Option<[u32; 4]> {
    let [width, height] = descriptor.size_in_pixels;
    let ppp = descriptor.pixels_per_point;
    let x0 = ((clip.min.x * ppp).round().max(0.0) as u32).min(width);
    let y0 = ((clip.min.y * ppp).round().max(0.0) as u32).min(height);
    let x1 = ((clip.max.x * ppp).round().max(0.0) as u32).clamp(x0, width);
    let y1 = ((clip.max.y * ppp).round().max(0.0) as u32).clamp(y0, height);
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
}
