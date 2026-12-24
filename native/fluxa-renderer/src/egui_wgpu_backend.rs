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
use crate::mipmaps;

pub use egui_wgpu::{LookTable, ScreenDescriptor};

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
    flipped: bool,
}

impl EguiWgpuBackend {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let mut renderer = Renderer::new(device, format, RendererOptions::default());
        crate::hole::install(device, format, &mut renderer.callback_resources);
        Self {
            renderer,
            glass: GlassPass::new(device, format),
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
        let [width, height] = delta.image.size();
        let mipmapped =
            delta.options.mipmap_mode.is_some() && delta.pos.is_none() && width > 0 && height > 0;
        if !mipmapped {
            self.renderer.update_texture(device, queue, id, delta);
            return;
        }
        let egui::ImageData::Color(image) = &delta.image;
        let texture = mipmaps::texture(
            device,
            queue,
            [width as u32, height as u32],
            bytemuck::cast_slice(&image.pixels),
        );
        self.renderer
            .adopt_texture(device, id, texture, delta.options);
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

    pub fn prepare_look(&mut self, device: &wgpu::Device) {
        self.renderer.prepare_look(device);
    }

    /// The colour table for textures given to `draw_with_look`; `None` for off.
    pub fn set_look(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        table: Option<&LookTable<'_>>,
    ) {
        self.renderer.set_look(device, queue, table);
    }

    pub fn draw_with_look(&mut self, id: TextureId) {
        self.renderer.draw_with_look(id);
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

#[cfg(all(test, feature = "desktop-demo"))]
mod tests {
    use super::*;

    const WIDTH: u32 = 8;

    fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        if let Some(backends) = wgpu::Backends::from_env() {
            descriptor.backends = backends;
        }
        let instance = wgpu::Instance::new(descriptor);
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .ok()?;
        eprintln!("look test on {:?}", adapter.get_info());
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .ok()
    }

    fn target(device: &wgpu::Device, usage: wgpu::TextureUsages) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: WIDTH,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage,
            view_formats: &[],
        })
    }

    fn draw(
        backend: &mut EguiWgpuBackend,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        picture: TextureId,
    ) -> Vec<[u8; 4]> {
        let output = target(
            device,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(WIDTH as f32, 1.0));
        let mut mesh = egui::Mesh::with_texture(picture);
        mesh.add_rect_with_uv(
            rect,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        let jobs = [ClippedPrimitive {
            clip_rect: rect,
            primitive: Primitive::Mesh(mesh),
        }];
        let commands = backend.render_frame(
            device,
            queue,
            &output.create_view(&wgpu::TextureViewDescriptor::default()),
            wgpu::Color::TRANSPARENT,
            &jobs,
            &ScreenDescriptor {
                size_in_pixels: [WIDTH, 1],
                pixels_per_point: 1.0,
            },
            |_| None,
        );
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 256,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: None,
                },
            },
            output.size(),
        );
        queue.submit([commands, encoder.finish()]);
        readback.slice(..).map_async(wgpu::MapMode::Read, |_| ());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = readback.slice(..).get_mapped_range().unwrap();
        data[..WIDTH as usize * 4]
            .chunks_exact(4)
            .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
            .collect()
    }

    /// A table that takes a quarter off red and gives an eighth of it to green.
    #[test]
    fn the_look_changes_only_marked_textures() {
        let Some((device, queue)) = device() else {
            eprintln!("no graphics device: look test skipped");
            return;
        };
        let pixels: [[u8; 4]; WIDTH as usize] = [
            [0, 0, 0, 0],
            [200, 100, 40, 255],
            [100, 50, 20, 128],
            [255, 0, 0, 255],
            [0, 0, 255, 255],
            [128, 128, 128, 255],
            [255, 255, 255, 255],
            [1, 0, 0, 1],
        ];
        let picture = target(
            &device,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        queue.write_texture(
            picture.as_image_copy(),
            pixels.as_flattened(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(WIDTH * 4),
                rows_per_image: None,
            },
            picture.size(),
        );
        let view = picture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut backend = EguiWgpuBackend::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let plain =
            backend.register_native_texture(&device, &view, wgpu::FilterMode::Nearest);
        let marked =
            backend.register_native_texture(&device, &view, wgpu::FilterMode::Nearest);
        backend.draw_with_look(marked);

        const SIZE: u32 = 5;
        let scale = 0.25 * 1023.0 / 511.0;
        let stored = |change: f32| (change / scale * 1023.0).round() as i32 + 512;
        let texels: Vec<u32> = (0..SIZE.pow(3))
            .map(|index| {
                let red = (index % SIZE) as f32 / (SIZE - 1) as f32;
                let [r, g] = [stored(-red / 4.0), stored(red / 8.0)];
                r as u32 | (g as u32) << 10 | 512 << 20 | 3 << 30
            })
            .collect();
        let table = LookTable {
            size: SIZE,
            scale,
            texels: &texels,
        };

        assert_eq!(draw(&mut backend, &device, &queue, marked), pixels);
        backend.set_look(&device, &queue, Some(&table));
        assert_eq!(draw(&mut backend, &device, &queue, plain), pixels);
        let looked = draw(&mut backend, &device, &queue, marked);
        for (pixel, out) in pixels.iter().zip(&looked) {
            let [r, g, b, a] = pixel.map(f32::from);
            let wanted = if a == 0.0 {
                [r, g, b, a]
            } else {
                [r * 0.75, (g + r / 8.0).min(a), b, a]
            };
            for (value, wanted) in out.iter().zip(wanted) {
                assert!(
                    (f32::from(*value) - wanted).abs() <= 1.2,
                    "{pixel:?} -> {out:?}"
                );
            }
        }
        assert_eq!(looked[0], [0; 4]);
        backend.set_look(&device, &queue, None);
        assert_eq!(draw(&mut backend, &device, &queue, marked), pixels);
    }
}
