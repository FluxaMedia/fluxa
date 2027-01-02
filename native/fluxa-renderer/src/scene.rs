mod backdrop;
mod layers;
mod pipelines;

use std::collections::HashMap;

use fluxa_text::{COLOR_SIDE, GlyphAtlas, MASK_SIDE};
use wgpu::util::DeviceExt;

use fluxa_scene::{Damage, GLYPH_TEXTURE, Instance, RAMP_TEXELS, Ramp, Rect, Scene, TextureKey};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    size: [f32; 2],
    srgb: f32,
    pad: f32,
}

struct Retained {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: [u32; 2],
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub pixels: u64,
    pub rects: usize,
    pub draws: usize,
    pub instances: usize,
    pub backdrops: usize,
}

pub struct SceneRenderer {
    pipelines: pipelines::Pipelines,
    replace: wgpu::RenderPipeline,
    erase: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
    frame: Option<Retained>,
    last_clear: Option<[f64; 4]>,
    glass_drawn: bool,
    touched: Vec<TextureKey>,
    stats: Stats,
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    texture_layout: wgpu::BindGroupLayout,
    linear: wgpu::Sampler,
    images: HashMap<TextureKey, wgpu::BindGroup>,
    instances: wgpu::Buffer,
    capacity: u64,
    ramp_layout: wgpu::BindGroupLayout,
    ramp_texture: wgpu::Texture,
    gradient_texture: wgpu::Texture,
    ramp_bind: wgpu::BindGroup,
    ramp_rows: u32,
    ramps_sent: Vec<Ramp>,
    globals_sent: [f32; 3],
    glyphs: wgpu::Texture,
    emoji: wgpu::Texture,
    uploaded: bool,
    pending: std::ops::Range<u32>,
    srgb: bool,
    backdrop: Option<backdrop::Backdrop>,
    layered: Vec<[u32; 4]>,
    presentation: crate::present::Presentation,
    damage: Option<Vec<[u32; 4]>>,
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
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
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
        let flat = ["GLYPH", "IMAGE", "RAMP", "ROUNDED", "SHADOW", "EDGES", "TURNED"].map(|name| (name, 0.0));
        let replace = build_pipeline(device, &layout, &shader, format, None, &flat);
        let cut = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let erase = build_pipeline(
            device,
            &layout,
            &shader,
            format,
            Some(wgpu::BlendState { color: cut, alpha: cut }),
            &[],
        );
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
        let glyphs = atlas_texture(device, MASK_SIDE, wgpu::TextureFormat::R8Unorm);
        let emoji = atlas_texture(device, COLOR_SIDE, wgpu::TextureFormat::Rgba8Unorm);
        let (ramp_texture, gradient_texture, ramp_bind) =
            ramp_resources(device, &ramp_layout, 1, &emoji);
        let mut renderer = Self {
            pipelines: pipelines::Pipelines::new(device, layout, shader, format),
            replace,
            erase,
            format,
            frame: None,
            last_clear: None,
            glass_drawn: false,
            touched: Vec::new(),
            stats: Stats::default(),
            globals,
            globals_bind,
            texture_layout: texture_layout.clone(),
            linear,
            images: HashMap::new(),
            instances,
            capacity,
            ramp_layout,
            ramp_texture,
            gradient_texture,
            ramp_bind,
            ramp_rows: 1,
            ramps_sent: Vec::new(),
            globals_sent: [f32::NAN; 3],
            glyphs: glyphs.clone(),
            emoji,
            uploaded: false,
            pending: 0..0,
            srgb: format.is_srgb(),
            backdrop: None,
            layered: Vec::new(),
            presentation: Default::default(),
            damage: None,
        };
        renderer.upload_rgba(device, queue, 0, [1, 1], &[255; 4]);
        renderer.adopt(device, GLYPH_TEXTURE, glyphs);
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
        self.touched.push(key);
        self.adopt(device, key, texture);
    }

    pub fn remove_texture(&mut self, key: TextureKey) {
        self.touched.push(key);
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
            ],
        });
        self.images.insert(key, bind);
    }

    fn sync_glyphs(&self, queue: &wgpu::Queue, atlas: &mut GlyphAtlas) {
        for upload in atlas.take_uploads() {
            let (texture, bytes) = if upload.color {
                (&self.emoji, 4)
            } else {
                (&self.glyphs, 1)
            };
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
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
                    bytes_per_row: Some(upload.width * bytes),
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

    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn damage(&self) -> Option<Vec<[u32; 4]>> {
        self.damage.clone()
    }

    pub fn frame(&self) -> Option<&wgpu::Texture> {
        self.frame.as_ref().map(|frame| &frame.texture)
    }

    pub fn forget_frame(&mut self) {
        self.frame = None;
    }

    pub fn present(&self, device: &wgpu::Device, target: &wgpu::Texture) -> Option<wgpu::CommandBuffer> {
        let frame = self.frame.as_ref()?;
        Some(
            self.presentation
                .encode(device, &frame.texture, target, None, false),
        )
    }

    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &mut Scene,
        atlas: &mut GlyphAtlas,
        scale: f32,
        clear: wgpu::Color,
        size_px: [u32; 2],
        external: &crate::textures::Textures,
    ) -> Option<wgpu::CommandBuffer> {
        for key in self.touched.drain(..) {
            scene.invalidate_texture(key);
        }
        if self.frame.as_ref().is_none_or(|frame| frame.size != size_px) {
            self.frame = Some(self.retain(device, size_px));
            scene.invalidate_all();
        }
        let clear_key = [clear.r, clear.g, clear.b, clear.a];
        if self.last_clear != Some(clear_key) {
            self.last_clear = Some(clear_key);
            scene.invalidate_all();
        }
        scene.prepare(scale, atlas);
        let fresh = scene.take_upload();
        if !fresh.is_empty() {
            self.pending = if self.pending.is_empty() {
                fresh
            } else {
                self.pending.start.min(fresh.start)..self.pending.end.max(fresh.end)
            };
        }
        let mut damage = scene.take_damage();
        self.sync_glyphs(queue, atlas);
        let batches = scene.batches();
        let plan = layers::Plan::of(batches, size_px, self.srgb);
        let mut backdrop = None;
        let mut frosted = Vec::new();
        let mut layered = Vec::new();
        if !plan.frosts.is_empty() || !plan.groups.is_empty() {
            let mut pass = self.backdrop.take().unwrap_or_else(|| {
                backdrop::Backdrop::new(
                    device,
                    self.format,
                    &self.texture_layout,
                    &self.linear,
                )
            });
            let blurs: Vec<_> = plan
                .frosts
                .iter()
                .chain(plan.groups.iter().map(|group| &group.blur))
                .copied()
                .collect();
            let mut chains = pass.prepare(device, queue, size_px, &blurs, plan.depth());
            layered = chains.split_off(plan.frosts.len());
            frosted = chains;
            backdrop = Some(pass);
        }
        let regions: Vec<[u32; 4]> = frosted
            .iter()
            .map(backdrop::Chain::region)
            .chain(plan.groups.iter().map(|group| group.region))
            .collect();
        if !damage.is_empty() {
            if backdrop.is_some() && self.glass_drawn {
                let mut stale = regions.clone();
                stale.extend_from_slice(&self.layered);
                widen_to_blur(&mut damage, &stale, size_px);
            } else if backdrop.is_some() || !self.layered.is_empty() {
                damage.add_all();
            }
            self.layered = plan.groups.iter().map(|group| group.region).collect();
        }
        damage.settle(size_px);
        let scissors = damage.scissors(size_px);
        if scissors.is_empty() {
            if backdrop.is_some() {
                self.backdrop = backdrop;
            }
            self.stats = Stats::default();
            return None;
        }
        let whole = damage.is_full();
        let scene_bytes: &[u8] = bytemuck::cast_slice(scene.instances());
        let cleared: Vec<Instance> = if whole {
            Vec::new()
        } else {
            let color = [
                (clear.r * clear.a) as f32,
                (clear.g * clear.a) as f32,
                (clear.b * clear.a) as f32,
                clear.a as f32,
            ];
            scissors
                .iter()
                .map(|[x, y, w, h]| {
                    let (x, y, w, h) = (*x as f32, *y as f32, *w as f32, *h as f32);
                    Instance::solid(
                        [x - 4.0, y - 4.0, w + 8.0, h + 8.0],
                        [x, y, x + w, y + h],
                        color,
                    )
                })
                .collect()
        };
        let clear_bytes: &[u8] = bytemuck::cast_slice(&cleared);
        let mut upload = !self.uploaded;
        let total = (scene_bytes.len() + clear_bytes.len()) as u64;
        if total > self.capacity {
            self.capacity = total.next_power_of_two();
            self.instances = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("fluxa-scene-instances"),
                size: self.capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            upload = true;
        }
        let stride = size_of::<Instance>();
        let stale = if upload {
            0..scene_bytes.len()
        } else {
            let end = scene_bytes.len().min(self.pending.end as usize * stride);
            end.min(self.pending.start as usize * stride)..end
        };
        upload |= !stale.is_empty();
        self.pending = 0..0;
        if !stale.is_empty() {
            queue.write_buffer(&self.instances, stale.start as u64, &scene_bytes[stale]);
            self.uploaded = true;
        }
        if !clear_bytes.is_empty() {
            queue.write_buffer(&self.instances, scene_bytes.len() as u64, clear_bytes);
        }
        let ramps = scene.ramps();
        let needed = (ramps.len() as u32).max(1);
        if needed > self.ramp_rows {
            self.ramp_rows = needed.next_power_of_two();
            (self.ramp_texture, self.gradient_texture, self.ramp_bind) =
                ramp_resources(device, &self.ramp_layout, self.ramp_rows, &self.emoji);
            self.ramps_sent.clear();
        }
        if ramps != self.ramps_sent && !ramps.is_empty() {
            self.ramps_sent.clear();
            self.ramps_sent.extend_from_slice(ramps);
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
            let texels: Vec<[u8; 8]> = ramps.iter().flat_map(gradient_row).collect();
            queue.write_texture(
                self.gradient_texture.as_image_copy(),
                bytemuck::cast_slice(&texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(GRADIENT_TEXELS * 8),
                    rows_per_image: Some(ramps.len() as u32),
                },
                wgpu::Extent3d {
                    width: GRADIENT_TEXELS,
                    height: ramps.len() as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        let globals = [size_px[0] as f32, size_px[1] as f32, if self.srgb { 1.0 } else { 0.0 }];
        if self.globals_sent != globals {
            self.globals_sent = globals;
            queue.write_buffer(
                &self.globals,
                0,
                bytemuck::bytes_of(&Globals {
                    size: [size_px[0] as f32, size_px[1] as f32],
                    srgb: if self.srgb { 1.0 } else { 0.0 },
                    pad: 0.0,
                }),
            );
        }
        let first_clear = (scene_bytes.len() / size_of::<Instance>()) as u32;
        let view = &self.frame.as_ref()?.view;
        let mut draws = 0;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("fluxa-scene-frame"),
        });
        let canvas = backdrop
            .as_ref()
            .and_then(|pass| pass.screen.as_ref())
            .map_or(view, |screen| &screen.view);
        self.pipelines
            .request(batches.iter().filter(|batch| !batch.erase).map(|batch| batch.features));
        let mut segments = vec![Segment::default()];
        let mut open = Vec::new();
        let mut skipped = 0;
        for step in &plan.steps {
            match *step {
                layers::Step::Open(index) => {
                    let group = &plan.groups[index];
                    if skipped > 0 || !covers(&scissors, group.region) {
                        skipped += 1;
                        continue;
                    }
                    open.push(group.depth);
                    segments.push(Segment {
                        depth: Some(group.depth),
                        fresh: true,
                        ..Segment::default()
                    });
                }
                layers::Step::Close(index) => {
                    if skipped > 0 {
                        skipped -= 1;
                        continue;
                    }
                    open.pop();
                    segments.push(Segment {
                        depth: open.last().copied(),
                        closed: Some(index),
                        ..Segment::default()
                    });
                }
                layers::Step::Frost(index) => {
                    if skipped == 0 {
                        segments.push(Segment {
                            depth: open.last().copied(),
                            frost: Some(index),
                            ..Segment::default()
                        });
                    }
                }
                layers::Step::Draw(index) => {
                    if skipped == 0
                        && let Some(segment) = segments.last_mut()
                    {
                        segment.batches.push(index);
                    }
                }
            }
        }
        for (index, segment) in segments.iter().enumerate() {
            if let Some(offscreen) = &backdrop {
                if let Some(chain) = segment.frost.and_then(|at| frosted.get(at))
                    && covers(&scissors, chain.region())
                {
                    offscreen.blur(&mut encoder, chain, None);
                }
                if let Some(at) = segment.closed {
                    offscreen.blur(&mut encoder, &layered[at], Some(plan.groups[at].depth));
                }
            }
            let target = match segment.depth {
                Some(depth) => backdrop.as_ref().and_then(|offscreen| offscreen.layer(depth))?,
                None => canvas,
            };
            let load = if segment.fresh {
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
            } else if index == 0 && whole {
                wgpu::LoadOp::Clear(clear)
            } else {
                wgpu::LoadOp::Load
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("fluxa-scene-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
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
            if let (Some(offscreen), Some(at)) = (&backdrop, segment.closed) {
                let group = &plan.groups[at];
                offscreen.composite(&mut pass, &layered[at], group.depth, group.shadow, &scissors);
                draws += 1;
            }
            pass.set_bind_group(0, &self.globals_bind, &[]);
            pass.set_bind_group(2, &self.ramp_bind, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            for (n, [x, y, w, h]) in scissors.iter().enumerate() {
                pass.set_scissor_rect(*x, *y, *w, *h);
                if !whole && index == 0 {
                    let at = first_clear + n as u32;
                    pass.set_pipeline(&self.replace);
                    pass.set_bind_group(1, self.images.get(&0), &[]);
                    pass.draw(0..4, at..at + 1);
                    draws += 1;
                }
                for batch in segment.batches.iter().map(|&at| &batches[at]) {
                    let runs = if whole {
                        vec![batch.range.clone()]
                    } else {
                        scene.runs(batch.range.clone(), [*x, *y, *w, *h])
                    };
                    if runs.is_empty() {
                        continue;
                    }
                    let pipeline = if batch.erase {
                        &self.erase
                    } else {
                        self.pipelines.get(batch.features)
                    };
                    pass.set_pipeline(pipeline);
                    let bind = if batch.backdrop.is_some() {
                        backdrop.as_ref().map(backdrop::Backdrop::blurred)
                    } else if fluxa_scene::is_external(batch.texture) {
                        external.bind_group(fluxa_scene::TextureId::from_key(batch.texture))
                    } else {
                        self.images.get(&batch.texture)
                    };
                    let Some(bind) = bind else {
                        continue;
                    };
                    pass.set_bind_group(1, bind, &[]);
                    for run in runs {
                        pass.draw(0..4, run);
                        draws += 1;
                    }
                }
            }
        }
        if let Some(pass) = &backdrop {
            pass.present(&mut encoder, view, clear, if whole { &[] } else { &scissors });
        }
        self.glass_drawn = backdrop.is_some();
        self.damage = (!whole).then(|| scissors.clone());
        self.backdrop = backdrop;
        self.stats = Stats {
            pixels: fluxa_scene::area(&scissors),
            rects: scissors.len(),
            draws,
            instances: scene.instances().len(),
            backdrops: batches.iter().filter(|batch| batch.backdrop.is_some()).count(),
        };
        Some(encoder.finish())
    }

    fn retain(&self, device: &wgpu::Device, size: [u32; 2]) -> Retained {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fluxa-scene-frame"),
            size: wgpu::Extent3d {
                width: size[0].max(1),
                height: size[1].max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        Retained { texture, view, size }
    }
}

fn build_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
    constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
            4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32
        ];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fluxa-scene"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants,
                    ..Default::default()
                },
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attributes,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants,
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend,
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
    })
}

fn specialised(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    features: u32,
) -> wgpu::RenderPipeline {
    let has = |feature: u32| f64::from(u8::from(features & feature != 0));
    let over = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    };
    build_pipeline(
        device,
        layout,
        shader,
        format,
        Some(wgpu::BlendState { color: over, alpha: over }),
        &[
            ("GLYPH", has(fluxa_scene::GLYPHS)),
            ("IMAGE", has(fluxa_scene::IMAGES)),
            ("RAMP", has(fluxa_scene::RAMPS_USED)),
            ("ROUNDED", has(fluxa_scene::ROUNDED_CLIP)),
            ("SHADOW", has(fluxa_scene::SHADOWS)),
            ("EDGES", has(fluxa_scene::SOFT_EDGES)),
            ("TURNED", has(fluxa_scene::TURNED_QUADS)),
        ],
    )
}

fn overlaps(a: [u32; 4], b: [u32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

fn covers(scissors: &[[u32; 4]], region: [u32; 4]) -> bool {
    scissors.iter().any(|scissor| overlaps(*scissor, region))
}

fn contains(outer: [u32; 4], inner: [u32; 4]) -> bool {
    outer[0] <= inner[0]
        && outer[1] <= inner[1]
        && outer[0] + outer[2] >= inner[0] + inner[2]
        && outer[1] + outer[3] >= inner[1] + inner[3]
}

#[derive(Default)]
struct Segment {
    depth: Option<usize>,
    fresh: bool,
    closed: Option<usize>,
    frost: Option<usize>,
    batches: Vec<usize>,
}

fn widen_to_blur(damage: &mut Damage, regions: &[[u32; 4]], size: [u32; 2]) {
    let mut grew = true;
    while grew {
        grew = false;
        for &region in regions {
            let scissors = damage.scissors(size);
            if covers(&scissors, region) && !scissors.iter().any(|&s| contains(s, region)) {
                damage.add(Rect::new(
                    region[0] as f32,
                    region[1] as f32,
                    region[2] as f32,
                    region[3] as f32,
                ));
                grew = true;
            }
        }
    }
}

fn ramp_resources(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    rows: u32,
    emoji: &wgpu::Texture,
) -> (wgpu::Texture, wgpu::Texture, wgpu::BindGroup) {
    let gradients = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fluxa-scene-gradients"),
        size: wgpu::Extent3d {
            width: GRADIENT_TEXELS,
            height: rows,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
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
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(
                    &emoji.create_view(&Default::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(
                    &gradients.create_view(&Default::default()),
                ),
            },
        ],
    });
    (texture, gradients, bind)
}

const GRADIENT_TEXELS: u32 = 256;

// Half floats: in 8 bits a dark gray times its opacity rounds to a few levels that
// jump back and forth against the fade, which shows as lines.
fn gradient_row(ramp: &Ramp) -> impl Iterator<Item = [u8; 8]> + '_ {
    (0..GRADIENT_TEXELS).map(|texel| {
        let t = texel as f32 / (GRADIENT_TEXELS - 1) as f32;
        let at = |stop: usize| ramp.stops[stop / 4][stop % 4];
        let last = ramp.colors.len() - 1;
        let segment = (1..last).rev().find(|stop| t >= at(*stop)).unwrap_or(0);
        let span = (at(segment + 1) - at(segment)).max(0.00001);
        let mix = ((t - at(segment)) / span).clamp(0.0, 1.0);
        let (low, high) = (ramp.colors[segment], ramp.colors[segment + 1]);
        let mut texel = [0; 8];
        for (channel, bytes) in texel.chunks_exact_mut(2).enumerate() {
            let value = low[channel] + (high[channel] - low[channel]) * mix;
            bytes.copy_from_slice(&half::f16::from_f32(value.clamp(0.0, 1.0)).to_le_bytes());
        }
        texel
    })
}

fn atlas_texture(device: &wgpu::Device, side: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fluxa-glyph-atlas"),
        size: wgpu::Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

#[cfg(all(test, feature = "desktop-demo"))]
mod tests {
    use super::*;
    use fluxa_scene::*;
    use fluxa_text::GlyphAtlas;
    use fluxa_text::{Align, Shaper, Style};

    const WIDTH: u32 = 256;
    const HEIGHT: u32 = 128;
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    struct Rig {
        device: wgpu::Device,
        queue: wgpu::Queue,
        backend: crate::textures::Textures,
        renderer: SceneRenderer,
        atlas: GlyphAtlas,
        scene: Scene,
    }

    impl Rig {
        fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
            let backend = crate::textures::Textures::new(device);
            let renderer = SceneRenderer::new(device, queue, FORMAT, backend.layout());
            Self {
                device: device.clone(),
                queue: queue.clone(),
                backend,
                renderer,
                atlas: GlyphAtlas::new(),
                scene: Scene::new(),
            }
        }

        fn draw(&mut self) -> Option<Stats> {
            let commands = self.renderer.render(
                &self.device,
                &self.queue,
                &mut self.scene,
                &mut self.atlas,
                1.0,
                wgpu::Color {
                    r: 0.1,
                    g: 0.2,
                    b: 0.3,
                    a: 1.0,
                },
                [WIDTH, HEIGHT],
                &self.backend,
            )?;
            self.queue.submit([commands]);
            Some(self.renderer.stats())
        }

        fn pixels(&self) -> Vec<u8> {
            let texture = self.renderer.frame().unwrap();
            let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (WIDTH * HEIGHT * 4) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = self.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(WIDTH * 4),
                        rows_per_image: None,
                    },
                },
                texture.size(),
            );
            self.queue.submit([encoder.finish()]);
            readback
                .slice(..)
                .map_async(wgpu::MapMode::Read, |result| result.unwrap());
            self.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            let data = readback.slice(..).get_mapped_range().unwrap().to_vec();
            data
        }
    }

    fn gpu() -> (wgpu::Device, wgpu::Queue) {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        pollster::block_on(adapter.request_device(&Default::default())).unwrap()
    }

    fn card(x: f32, y: f32, w: f32, radius: f32, red: u8, border: bool) -> Node {
        Node {
            layer: 1,
            clip: Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32),
            rounded: None,
            primitive: Primitive::Quad {
                rect: Rect::new(x, y, w, 40.0),
                radii: [radius; 4],
                fill: Fill::linear(
                    &[(0.0, Rgba([red, 40, 90, 255])), (1.0, Rgba([20, 200, 120, 200]))],
                    35.0,
                ),
                border: border.then_some(Border {
                    width: 2.0,
                    color: Rgba([255, 255, 255, 220]),
                }),
                picture: None,
                backdrop: 0.0,
            },
        }
    }

    fn label(shaped: &std::sync::Arc<fluxa_text::Shaped>, x: f32, y: f32) -> Node {
        Node {
            layer: 2,
            clip: Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32),
            rounded: None,
            primitive: Primitive::Text {
                origin: [x, y],
                shaped: shaped.clone(),
                color: Rgba::WHITE,
                scale: 1.0,
            },
        }
    }

    fn populate(scene: &mut Scene, shaped: &std::sync::Arc<fluxa_text::Shaped>, hovered: usize, scroll: f32) {
        scene.set(
            1,
            Node {
                layer: 0,
                clip: Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32),
                rounded: None,
                primitive: Primitive::Quad {
                    rect: Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32),
                    radii: [0.0; 4],
                    fill: Fill::linear(
                        &[(0.0, Rgba([10, 10, 30, 255])), (1.0, Rgba([60, 20, 70, 255]))],
                        160.0,
                    ),
                    border: None,
                    picture: None,
                    backdrop: 0.0,
                },
            },
        );
        for index in 0..4usize {
            let on = index == hovered;
            let x = 8.0 + index as f32 * 60.0;
            let y = 20.0 + scroll;
            let (x, w) = if on { (x - 3.0, 56.0) } else { (x, 50.0) };
            scene.set(10 + index as u64, card(x, y, w, if on { 14.0 } else { 6.0 }, 200, on));
            scene.set(30 + index as u64, label(shaped, x + 4.0, y + 8.0 + scroll * 0.5));
        }
    }

    fn shaped() -> std::sync::Arc<fluxa_text::Shaped> {
        Shaper::new().shape(
            "Fluxa",
            Style {
                size: 14.0,
                weight: 500.0,
                line_height: None,
                italic: false,
                tracking: 0.0,
                family: None,
                align: Align::Start,
                lines: 0,
            },
            None,
        )
    }

    fn assert_same(incremental: &mut Rig, fresh: &mut Rig) {
        incremental.draw().expect("damaged frame");
        fresh.draw().expect("full frame");
        assert!(
            incremental.pixels() == fresh.pixels(),
            "damaged render differs from a full render"
        );
    }

    fn frosted_card() -> Node {
        Node {
            layer: 5,
            clip: Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32),
            rounded: None,
            primitive: Primitive::Quad {
                rect: Rect::new(60.0, 20.0, 120.0, 60.0),
                radii: [8.0; 4],
                fill: Fill::Solid(Rgba([0, 0, 0, 40])),
                border: None,
                picture: None,
                backdrop: 6.0,
            },
        }
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn a_blurred_layer_bleeds_past_its_box_and_a_drop_shadow_falls_beside_it() {
        use fluxa_scene::{Effect, Filter};
        let (device, queue) = gpu();
        let mut rig = Rig::new(&device, &queue);
        let boxed = |x: f32, effects: Vec<Effect>| Node {
            layer: 0,
            clip: Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32),
            rounded: None,
            primitive: Primitive::Layered {
                effects: effects.into(),
                inner: Box::new(Primitive::Quad {
                    rect: Rect::new(x, 20.0, 40.0, 40.0),
                    radii: [0.0; 4],
                    fill: Fill::Solid(Rgba([255, 255, 255, 255])),
                    border: None,
                    picture: None,
                    backdrop: 0.0,
                }),
            },
        };
        let blur = Effect {
            key: 1,
            filter: Filter::Blur(6.0),
        };
        let shadow = Effect {
            key: 2,
            filter: Filter::Shadow {
                offset: [50.0, 0.0],
                blur: 0.0,
                color: Rgba([255, 0, 0, 255]),
            },
        };
        rig.scene.set(1, boxed(20.0, vec![blur]));
        rig.scene.set(2, boxed(100.0, vec![shadow]));
        rig.draw().unwrap();
        let pixels = rig.pixels();
        let at = |x: u32, y: u32| {
            let from = ((y * WIDTH + x) * 4) as usize;
            [pixels[from], pixels[from + 1]]
        };
        let edge = at(17, 40)[0];
        assert!(edge > 40 && edge < 220, "{edge}");
        assert!(at(40, 40)[0] > 240, "{:?}", at(40, 40));
        assert_eq!(at(120, 40), [255, 255]);
        assert_eq!(at(170, 40), [255, 0]);
        assert_eq!(at(195, 40), [25, 51]);
        rig.scene.remove(1);
        rig.draw().unwrap();
        let pixels = rig.pixels();
        assert_eq!(pixels[((40 * WIDTH + 17) * 4) as usize], 25);
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn rings_inset_shadows_and_conic_fills_reach_the_target() {
        let (device, queue) = gpu();
        let mut rig = Rig::new(&device, &queue);
        let node = |primitive| Node {
            layer: 0,
            clip: Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32),
            rounded: None,
            primitive,
        };
        let white = Rgba([255, 255, 255, 255]);
        rig.scene.set(
            1,
            node(Primitive::Ring {
                rect: Rect::new(0.0, 0.0, 40.0, 40.0),
                radii: [12.0; 4],
                widths: [4.0; 4],
                sides: 0b0001,
                dash: 0.0,
                color: white,
            }),
        );
        rig.scene.set(
            2,
            node(Primitive::Inset {
                rect: Rect::new(50.0, 0.0, 40.0, 40.0),
                radii: [0.0; 4],
                offset: [0.0, 0.0],
                spread: 6.0,
                blur: 0.0,
                color: white,
            }),
        );
        rig.scene.set(
            3,
            node(Primitive::Quad {
                rect: Rect::new(100.0, 0.0, 40.0, 40.0),
                radii: [0.0; 4],
                fill: Fill::swept(
                    &[(0.0, white), (0.5, white), (0.5, Rgba([0, 0, 0, 255]))],
                    fluxa_scene::Sweep::Conic(0.0),
                ),
                border: None,
                picture: None,
                backdrop: 0.0,
            }),
        );
        rig.scene.set(
            4,
            node(Primitive::Toned {
                tone: fluxa_scene::Tone::brightness(0.2),
                inner: Box::new(Primitive::Quad {
                    rect: Rect::new(150.0, 0.0, 40.0, 40.0),
                    radii: [0.0; 4],
                    fill: Fill::Solid(white),
                    border: None,
                    picture: None,
                    backdrop: 0.0,
                }),
            }),
        );
        rig.draw().unwrap();
        let pixels = rig.pixels();
        let red = |x: u32, y: u32| pixels[((y * WIDTH + x) * 4) as usize];
        assert_eq!(red(170, 20), 51);
        assert_eq!([red(20, 1), red(20, 20), red(20, 38)], [255, 25, 25]);
        assert_eq!([red(52, 20), red(70, 20), red(88, 20)], [255, 25, 255]);
        assert_eq!([red(135, 20), red(105, 20)], [255, 0]);
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn node_under_backdrop_blur_redraws_the_blur() {
        let (device, queue) = gpu();
        let mut incremental = Rig::new(&device, &queue);
        let mut fresh = Rig::new(&device, &queue);
        for rig in [&mut incremental, &mut fresh] {
            rig.scene.set(1, card(40.0, 10.0, 40.0, 0.0, 200, false));
            rig.scene.set(2, card(150.0, 60.0, 40.0, 0.0, 30, false));
            rig.scene.set(3, frosted_card());
        }
        assert_same(&mut incremental, &mut fresh);
        incremental.scene.set(1, card(40.0, 10.0, 40.0, 0.0, 20, false));
        fresh.scene.set(1, card(40.0, 10.0, 40.0, 0.0, 20, false));
        assert_same(&mut incremental, &mut fresh);
        incremental.scene.set(2, card(150.0, 64.0, 40.0, 0.0, 220, false));
        fresh.scene.set(2, card(150.0, 64.0, 40.0, 0.0, 220, false));
        assert_same(&mut incremental, &mut fresh);
    }

    fn blur_rigs(device: &wgpu::Device, queue: &wgpu::Queue) -> (Rig, Rig) {
        let mut pair = (Rig::new(device, queue), Rig::new(device, queue));
        for rig in [&mut pair.0, &mut pair.1] {
            rig.scene.set(1, card(40.0, 10.0, 40.0, 0.0, 200, false));
            rig.scene.set(2, card(46.0, 84.0, 10.0, 0.0, 90, false));
            rig.scene.set(3, card(215.0, 80.0, 30.0, 0.0, 30, false));
            rig.scene.set(4, frosted_card());
        }
        assert_same(&mut pair.0, &mut pair.1);
        pair
    }

    fn change(incremental: &mut Rig, fresh: &mut Rig, id: u64, node: Node) {
        incremental.scene.set(id, node.clone());
        fresh.scene.set(id, node);
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn change_inside_blur_reach_matches_a_full_render() {
        let (device, queue) = gpu();
        let (mut incremental, mut fresh) = blur_rigs(&device, &queue);
        change(&mut incremental, &mut fresh, 2, card(46.0, 84.0, 10.0, 0.0, 250, false));
        assert_same(&mut incremental, &mut fresh);
        change(&mut incremental, &mut fresh, 1, card(44.0, 12.0, 40.0, 0.0, 10, false));
        assert_same(&mut incremental, &mut fresh);
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn change_far_from_blur_stays_partial() {
        let (device, queue) = gpu();
        let (mut incremental, mut fresh) = blur_rigs(&device, &queue);
        change(&mut incremental, &mut fresh, 3, card(215.0, 80.0, 30.0, 0.0, 220, false));
        let stats = incremental.draw().expect("damaged frame");
        assert!(stats.pixels < (WIDTH * HEIGHT) as u64 / 4);
        fresh.draw().expect("full frame");
        assert!(incremental.pixels() == fresh.pixels());
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn moving_the_blur_quad_matches_a_full_render() {
        let (device, queue) = gpu();
        let (mut incremental, mut fresh) = blur_rigs(&device, &queue);
        let mut moved = frosted_card();
        if let Primitive::Quad { rect, .. } = &mut moved.primitive {
            rect.x = 100.0;
        }
        change(&mut incremental, &mut fresh, 4, moved);
        assert_same(&mut incremental, &mut fresh);
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn rect_and_text_reach_the_target() {
        let (device, queue) = gpu();
        let shaped = shaped();
        let mut rig = Rig::new(&device, &queue);
        rig.scene.set(
            1,
            card(4.0, 4.0, 40.0, 8.0, 255, false),
        );
        rig.scene.set(2, label(&shaped, 60.0, 4.0));
        rig.draw().unwrap();
        let pixels = rig.pixels();
        let at = |x: usize, y: usize| &pixels[(y * WIDTH as usize + x) * 4..][..4];
        assert!(at(150, 100).iter().zip([26u8, 51, 77, 255]).all(|(a, b)| a.abs_diff(b) <= 1));
        assert_ne!(at(24, 24), at(150, 100));
        assert!(pixels.chunks_exact(4).enumerate().any(|(i, px)| {
            i % WIDTH as usize >= 60 && px[0] > 200 && px[1] > 200 && px[2] > 200
        }));
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn idle_scene_draws_nothing() {
        let (device, queue) = gpu();
        let shaped = shaped();
        let mut rig = Rig::new(&device, &queue);
        populate(&mut rig.scene, &shaped, 0, 0.0);
        assert!(rig.draw().is_some());
        populate(&mut rig.scene, &shaped, 0, 0.0);
        assert!(rig.draw().is_none());
        assert_eq!(rig.renderer.stats(), Stats::default());
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn first_frame_looks_the_same_once_its_shaders_are_ready() {
        let (device, queue) = gpu();
        let mut rig = Rig::new(&device, &queue);
        populate(&mut rig.scene, &shaped(), 1, 0.5);
        rig.draw().unwrap();
        let first = rig.pixels();
        rig.renderer.pipelines.settle();
        rig.scene.invalidate_all();
        rig.draw().unwrap();
        assert!(first == rig.pixels());
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn hover_redraw_matches_full_redraw() {
        let (device, queue) = gpu();
        let shaped = shaped();
        let mut incremental = Rig::new(&device, &queue);
        populate(&mut incremental.scene, &shaped, 0, 0.0);
        incremental.draw().unwrap();
        populate(&mut incremental.scene, &shaped, 2, 0.0);
        let mut fresh = Rig::new(&device, &queue);
        populate(&mut fresh.scene, &shaped, 2, 0.0);
        assert_same(&mut incremental, &mut fresh);
        let stats = incremental.renderer.stats();
        assert!(stats.pixels < (WIDTH * HEIGHT) as u64 / 2, "{stats:?}");
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn scroll_redraw_matches_full_redraw() {
        let (device, queue) = gpu();
        let shaped = shaped();
        let mut incremental = Rig::new(&device, &queue);
        populate(&mut incremental.scene, &shaped, 1, 0.0);
        incremental.draw().unwrap();
        for step in [3.0, 7.5] {
            populate(&mut incremental.scene, &shaped, 1, step);
            incremental.draw().unwrap();
        }
        populate(&mut incremental.scene, &shaped, 1, 12.25);
        let mut fresh = Rig::new(&device, &queue);
        populate(&mut fresh.scene, &shaped, 1, 12.25);
        assert_same(&mut incremental, &mut fresh);
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn hiding_and_removing_nodes_restores_what_was_underneath() {
        let (device, queue) = gpu();
        let shaped = shaped();
        let mut incremental = Rig::new(&device, &queue);
        populate(&mut incremental.scene, &shaped, 3, 0.0);
        incremental.draw().unwrap();
        incremental.scene.set_visible(13, false);
        incremental.scene.remove(31);
        let mut fresh = Rig::new(&device, &queue);
        populate(&mut fresh.scene, &shaped, 3, 0.0);
        fresh.scene.set_visible(13, false);
        fresh.scene.remove(31);
        assert_same(&mut incremental, &mut fresh);
    }

    #[test]
    fn dark_gray_fade_never_steps_back() {
        let gray = [0.047, 0.047, 0.047, 1.0];
        let mut ramp = Ramp {
            colors: [gray; fluxa_scene::MAX_STOPS],
            stops: [[1.0; 4]; 2],
            dir: [0.0; 4],
            tone: [[0.0; 4]; 3],
        };
        ramp.colors[0] = [0.0; 4];
        ramp.stops[0][0] = 0.0;
        let value = |texel: [u8; 8], at| half::f16::from_le_bytes([texel[at], texel[at + 1]]);
        let rows: Vec<_> = gradient_row(&ramp).collect();
        for pair in rows.windows(2) {
            assert!(value(pair[1], 0) > value(pair[0], 0));
            assert!(value(pair[1], 6) > value(pair[0], 6));
        }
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
                rounded: None,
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
        let backend = crate::textures::Textures::new(&device);
        let mut renderer = SceneRenderer::new(&device, &queue, format, backend.layout());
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
            wgpu::Color::BLACK,
            [64, 256],
            &backend,
        )
        .unwrap();
        let mut encoder = device.create_command_encoder(&Default::default());
        let texture = renderer.frame().unwrap();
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
                    rounded: None,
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
                rounded: None,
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
        let backend = crate::textures::Textures::new(&device);
        let mut renderer = SceneRenderer::new(&device, &queue, format, backend.layout());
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
                wgpu::Color::BLACK,
                [width, height],
                &backend,
            );
            let mut encoder = device.create_command_encoder(&Default::default());
            if copy {
                let texture = renderer.frame().unwrap();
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
            queue.submit(commands.into_iter().chain([encoder.finish()]));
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

    #[test]
    fn blur_widening_ends_when_covered_rects_trade_places() {
        let size = [1920, 1080];
        let mut damage = Damage::default();
        for [x, y] in [[200.0, 700.0], [1300.0, 800.0], [800.0, 800.0]] {
            damage.add(Rect::new(x, y, 60.0, 60.0));
        }
        let regions = [[810, 810, 40, 40], [1310, 810, 40, 40], [210, 710, 40, 40]];
        widen_to_blur(&mut damage, &regions, size);
        assert_eq!(damage.scissors(size).len(), 3);
    }
}
