mod backdrop;

use std::collections::HashMap;

use fluxa_text::GlyphAtlas;
use wgpu::util::DeviceExt;

use fluxa_scene::{GLYPH_TEXTURE, Instance, RAMP_TEXELS, Ramp, Scene, TextureKey};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    size: [f32; 2],
    srgb: f32,
    pad: f32,
}

struct Image {
    bind: wgpu::BindGroup,
    texture: wgpu::Texture,
}

pub struct SceneRenderer {
    pipeline: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    texture_layout: wgpu::BindGroupLayout,
    flags: wgpu::Buffer,
    linear: wgpu::Sampler,
    images: HashMap<TextureKey, Image>,
    instances: wgpu::Buffer,
    capacity: u64,
    ramp_layout: wgpu::BindGroupLayout,
    ramp_texture: wgpu::Texture,
    ramp_bind: wgpu::BindGroup,
    ramp_rows: u32,
    glyph_size: u32,
    uploaded: bool,
    srgb: bool,
    format: wgpu::TextureFormat,
    backdrop: Option<backdrop::Backdrop>,
}

impl SceneRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        texture_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("scene/quad.wgsl"));
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fluxa-scene-globals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let ramp_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fluxa-scene-ramps"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fluxa-scene"),
            bind_group_layouts: &[
                Some(&globals_layout),
                Some(texture_layout),
                Some(&ramp_layout),
            ],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
            4 => Float32x4, 5 => Float32x4, 6 => Float32x4
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fluxa-scene"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attributes,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let globals = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fluxa-scene-globals"),
            contents: bytemuck::bytes_of(&Globals {
                size: [1.0; 2],
                srgb: 0.0,
                pad: 0.0,
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let globals_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fluxa-scene-globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });
        let linear = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let capacity = 4096 * size_of::<Instance>() as u64;
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fluxa-scene-instances"),
            size: capacity,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (ramp_texture, ramp_bind) = ramp_resources(device, &ramp_layout, 1);
        let mut renderer = Self {
            pipeline,
            globals,
            globals_bind,
            texture_layout: texture_layout.clone(),
            flags: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("fluxa-scene-flags"),
                contents: &[0u8; 16],
                usage: wgpu::BufferUsages::UNIFORM,
            }),
            linear,
            images: HashMap::new(),
            instances,
            capacity,
            ramp_layout,
            ramp_texture,
            ramp_bind,
            ramp_rows: 1,
            glyph_size: 0,
            uploaded: false,
            srgb: format.is_srgb(),
            format,
            backdrop: None,
        };
        renderer.upload_rgba(device, queue, 0, [1, 1], &[255; 4]);
        renderer
    }

    pub fn upload_rgba(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: TextureKey,
        size: [u32; 2],
        rgba_premultiplied: &[u8],
    ) {
        let texture = crate::mipmaps::texture(device, queue, size, rgba_premultiplied);
        self.adopt(device, key, texture);
    }

    pub fn remove_texture(&mut self, key: TextureKey) {
        self.images.remove(&key);
    }

    fn adopt(&mut self, device: &wgpu::Device, key: TextureKey, texture: wgpu::Texture) {
        let view = texture.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fluxa-scene-texture"),
            layout: &self.texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.linear),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.flags.as_entire_binding(),
                },
            ],
        });
        self.images.insert(key, Image { bind, texture });
    }

    fn sync_glyphs(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, atlas: &mut GlyphAtlas) {
        if self.glyph_size != atlas.size() {
            self.glyph_size = atlas.size();
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("fluxa-glyph-atlas"),
                size: wgpu::Extent3d {
                    width: self.glyph_size,
                    height: self.glyph_size,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            self.adopt(device, GLYPH_TEXTURE, texture);
        }
        let Some(image) = self.images.get(&GLYPH_TEXTURE) else {
            return;
        };
        for upload in atlas.take_uploads() {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &image.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: upload.x,
                        y: upload.y,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &upload.data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(upload.width),
                    rows_per_image: Some(upload.height),
                },
                wgpu::Extent3d {
                    width: upload.width,
                    height: upload.height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &mut Scene,
        atlas: &mut GlyphAtlas,
        scale: f32,
        target: &wgpu::TextureView,
        clear: wgpu::Color,
        size_px: [u32; 2],
        external: &crate::egui_wgpu_backend::EguiWgpuBackend,
    ) -> wgpu::CommandBuffer {
        let changed = scene.prepare(scale, atlas);
        self.sync_glyphs(device, queue, atlas);
        let mut upload = changed || !self.uploaded;
        let bytes: &[u8] = bytemuck::cast_slice(scene.instances());
        if bytes.len() as u64 > self.capacity {
            self.capacity = (bytes.len() as u64).next_power_of_two();
            self.instances = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("fluxa-scene-instances"),
                size: self.capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            upload = true;
        }
        if upload && !bytes.is_empty() {
            queue.write_buffer(&self.instances, 0, bytes);
            self.uploaded = true;
        }
        let ramps = scene.ramps();
        let needed = (ramps.len() as u32).max(1);
        if needed > self.ramp_rows {
            self.ramp_rows = needed.next_power_of_two();
            (self.ramp_texture, self.ramp_bind) =
                ramp_resources(device, &self.ramp_layout, self.ramp_rows);
            upload = true;
        }
        if upload && !ramps.is_empty() {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.ramp_texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(ramps),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(RAMP_TEXELS * 16),
                    rows_per_image: Some(ramps.len() as u32),
                },
                wgpu::Extent3d {
                    width: RAMP_TEXELS,
                    height: ramps.len() as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        queue.write_buffer(
            &self.globals,
            0,
            bytemuck::bytes_of(&Globals {
                size: [size_px[0] as f32, size_px[1] as f32],
                srgb: if self.srgb { 1.0 } else { 0.0 },
                pad: 0.0,
            }),
        );
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("fluxa-scene-frame"),
        });
        let batches = scene.batches();
        let mut backdrop = None;
        let mut chains = Vec::new();
        if batches.iter().any(|batch| batch.backdrop.is_some()) {
            let mut pass = self.backdrop.take().unwrap_or_else(|| {
                backdrop::Backdrop::new(
                    device,
                    self.format,
                    &self.texture_layout,
                    &self.linear,
                    &self.flags,
                )
            });
            chains = pass.prepare(device, queue, size_px, batches);
            backdrop = Some(pass);
        }
        let canvas = backdrop
            .as_ref()
            .and_then(|pass| pass.screen.as_ref())
            .map_or(target, |screen| &screen.view);
        let mut ranges = Vec::new();
        let mut start = 0;
        for (index, batch) in batches.iter().enumerate() {
            if batch.backdrop.is_some() {
                ranges.push(start..index);
                start = index;
            }
        }
        ranges.push(start..batches.len());
        for (index, range) in ranges.into_iter().enumerate() {
            if let (Some(pass), Some(chain)) = (
                &backdrop,
                index.checked_sub(1).and_then(|at| chains.get(at)),
            ) {
                pass.blur(&mut encoder, chain);
            }
            let load = if index == 0 {
                wgpu::LoadOp::Clear(clear)
            } else {
                wgpu::LoadOp::Load
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("fluxa-scene-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: canvas,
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
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.globals_bind, &[]);
            pass.set_bind_group(2, &self.ramp_bind, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            for batch in &batches[range] {
                let bind = if batch.backdrop.is_some() {
                    backdrop.as_ref().map(backdrop::Backdrop::blurred)
                } else if fluxa_scene::is_external(batch.texture) {
                    let id = batch.texture & !fluxa_scene::EXTERNAL;
                    let texture = if id & 1 == 0 {
                        egui::TextureId::Managed(id >> 1)
                    } else {
                        egui::TextureId::User(id >> 1)
                    };
                    external.texture_bind_group(texture)
                } else {
                    self.images.get(&batch.texture).map(|image| &image.bind)
                };
                let Some(bind) = bind else {
                    continue;
                };
                pass.set_bind_group(1, bind, &[]);
                pass.draw(0..4, batch.range.clone());
            }
        }
        if let Some(pass) = &backdrop {
            pass.present(&mut encoder, target, clear);
        }
        self.backdrop = backdrop;
        encoder.finish()
    }
}

fn ramp_resources(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    rows: u32,
) -> (wgpu::Texture, wgpu::BindGroup) {
    debug_assert_eq!(size_of::<Ramp>(), RAMP_TEXELS as usize * 16);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fluxa-scene-ramps"),
        size: wgpu::Extent3d {
            width: RAMP_TEXELS,
            height: rows,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("fluxa-scene-ramps"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        }],
    });
    (texture, bind)
}

#[cfg(all(test, feature = "desktop-demo"))]
mod tests {
    use super::*;
    use fluxa_scene::*;
    use fluxa_text::GlyphAtlas;
    use fluxa_text::{Align, Shaper, Style};
    use std::sync::Arc;

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn rect_and_text_reach_the_target() {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 256,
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
        let mut shaper = Shaper::new();
        let shaped = shaper.shape(
            "Fluxa",
            Style {
                size: 24.0,
                weight: 400.0,
                line_height: 1.2,
                align: Align::Start,
                lines: 0,
            },
            None,
        );
        let clip = Rect::new(0.0, 0.0, 256.0, 64.0);
        let mut scene = Scene::new();
        scene.set(
            1,
            Node {
                layer: 0,
                clip,
                primitive: Primitive::Quad {
                    rect: Rect::new(4.0, 4.0, 40.0, 40.0),
                    radii: [8.0; 4],
                    fill: Fill::Solid(Rgba([255, 0, 0, 255])),
                    border: None,
                    picture: None,
                    backdrop: 0.0,
                },
            },
        );
        scene.set(
            2,
            Node {
                layer: 1,
                clip,
                primitive: Primitive::Text {
                    origin: [60.0, 4.0],
                    shaped: shaped,
                    color: Rgba::WHITE,
                },
            },
        );
        let mut atlas = GlyphAtlas::new();
        let backend = crate::egui_wgpu_backend::EguiWgpuBackend::new(&device, format);
        let mut renderer = SceneRenderer::new(&device, &queue, format, backend.texture_layout());
        let view = texture.create_view(&Default::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 1024 * 64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let commands = renderer.render(
            &device,
            &queue,
            &mut scene,
            &mut atlas,
            1.0,
            &view,
            wgpu::Color::BLACK,
            [256, 64],
            &backend,
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(1024),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        queue.submit([commands, encoder.finish()]);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let pixels = readback.slice(..).get_mapped_range().unwrap();
        let at = |x: usize, y: usize| &pixels[(y * 256 + x) * 4..(y * 256 + x) * 4 + 4];
        assert_eq!(at(24, 24), &[255, 0, 0, 255]);
        assert_eq!(at(4, 4), &[0, 0, 0, 255]);
        assert!(
            pixels
                .chunks_exact(4)
                .enumerate()
                .any(|(i, px)| { i % 256 >= 60 && px[0] > 200 && px[1] > 200 && px[2] > 200 })
        );
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn eight_stop_gradient_matches_cpu_reference() {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 64,
                height: 256,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let stops = [
            (0.0, Rgba([10, 20, 30, 0])),
            (0.38, Rgba([10, 20, 30, 0])),
            (0.52, Rgba([10, 20, 30, 56])),
            (0.64, Rgba([10, 20, 30, 128])),
            (0.76, Rgba([10, 20, 30, 191])),
            (0.88, Rgba([10, 20, 30, 235])),
            (0.95, Rgba([200, 40, 90, 250])),
            (1.0, Rgba([10, 20, 30, 255])),
        ];
        let fill = Fill::linear(&stops, 180.0);
        let mut scene = Scene::new();
        scene.set(
            1,
            Node {
                layer: 0,
                clip: Rect::new(0.0, 0.0, 64.0, 256.0),
                primitive: Primitive::Quad {
                    rect: Rect::new(0.0, 0.0, 64.0, 256.0),
                    radii: [0.0; 4],
                    fill,
                    border: None,
                    picture: None,
                    backdrop: 0.0,
                },
            },
        );
        let mut atlas = GlyphAtlas::new();
        let backend = crate::egui_wgpu_backend::EguiWgpuBackend::new(&device, format);
        let mut renderer = SceneRenderer::new(&device, &queue, format, backend.texture_layout());
        let view = texture.create_view(&Default::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 256 * 256,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let commands = renderer.render(
            &device,
            &queue,
            &mut scene,
            &mut atlas,
            1.0,
            &view,
            wgpu::Color::BLACK,
            [64, 256],
            &backend,
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        queue.submit([commands, encoder.finish()]);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let pixels = readback.slice(..).get_mapped_range().unwrap();
        for y in (0..256).step_by(7) {
            let t = (y as f32 + 0.5) / 256.0;
            let expected = fill.sample(t);
            let at = &pixels[y * 256 + 32 * 4..y * 256 + 32 * 4 + 4];
            for channel in 0..3 {
                let want = expected[channel] * 255.0;
                assert!(
                    (at[channel] as f32 - want).abs() <= 2.0,
                    "row {y} channel {channel}: got {} want {want}",
                    at[channel]
                );
            }
        }
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn backdrop_blurs_only_inside_the_quad() {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let (width, height) = (1280u32, 800u32);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let clip = Rect::new(0.0, 0.0, width as f32, height as f32);
        let mut scene = Scene::new();
        for index in 0..64u64 {
            let shade = if index % 2 == 0 { 255 } else { 0 };
            scene.set(
                index + 1,
                Node {
                    layer: 0,
                    clip,
                    primitive: Primitive::Quad {
                        rect: Rect::new(index as f32 * 20.0, 0.0, 20.0, height as f32),
                        radii: [0.0; 4],
                        fill: Fill::Solid(Rgba([shade, shade, shade, 255])),
                        border: None,
                        picture: None,
                        backdrop: 0.0,
                    },
                },
            );
        }
        scene.set(
            100,
            Node {
                layer: 1,
                clip,
                primitive: Primitive::Quad {
                    rect: Rect::new(400.0, 200.0, 400.0, 300.0),
                    radii: [24.0; 4],
                    fill: Fill::Solid(Rgba([0, 0, 0, 0])),
                    border: None,
                    picture: None,
                    backdrop: 16.0,
                },
            },
        );
        let mut atlas = GlyphAtlas::new();
        let backend = crate::egui_wgpu_backend::EguiWgpuBackend::new(&device, format);
        let mut renderer = SceneRenderer::new(&device, &queue, format, backend.texture_layout());
        let view = texture.create_view(&Default::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (width * 4 * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut frame = |scene: &mut Scene, copy: bool| {
            let commands = renderer.render(
                &device,
                &queue,
                scene,
                &mut atlas,
                1.0,
                &view,
                wgpu::Color::BLACK,
                [width, height],
                &backend,
            );
            let mut encoder = device.create_command_encoder(&Default::default());
            if copy {
                encoder.copy_texture_to_buffer(
                    texture.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &readback,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(width * 4),
                            rows_per_image: None,
                        },
                    },
                    texture.size(),
                );
            }
            queue.submit([commands, encoder.finish()]);
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        };
        frame(&mut scene, true);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        {
            let pixels = readback.slice(..).get_mapped_range().unwrap();
            let red = |x: u32, y: u32| pixels[((y * width + x) * 4) as usize];
            assert_eq!(red(410, 100), 255);
            assert_eq!(red(430, 100), 0);
            for x in [410, 430, 600] {
                let value = red(x, 350);
                assert!((70..=185).contains(&value), "x={x} value={value}");
            }
            assert_eq!(red(410, 20), 255);
        }
        readback.unmap();
        let mut time = |scene: &mut Scene, glass: bool| {
            scene.set_glass(glass);
            frame(scene, false);
            let start = std::time::Instant::now();
            for _ in 0..60 {
                frame(scene, false);
            }
            start.elapsed().as_secs_f64() * 1000.0 / 60.0
        };
        let flat = time(&mut scene, false);
        let frosted = time(&mut scene, true);
        println!("frame ms: flat {flat:.2} frosted {frosted:.2}");
    }
}
