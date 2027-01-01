use bytemuck::{Pod, Zeroable};

const STRIDE: u64 = 256;
const MAX_LEVELS: usize = 3;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    texel: [f32; 2],
    offset: f32,
    pad: f32,
    shift: [f32; 2],
    unused: [f32; 2],
    color: [f32; 4],
}

#[derive(Clone, Copy)]
pub(super) struct Blur {
    pub region: [f32; 4],
    pub radius: f32,
    pub shift: [f32; 2],
    pub color: [f32; 4],
}

pub(super) fn shape(radius: f32) -> (usize, f32, f32) {
    let levels = (((radius / 1.5).max(1.0).log2().ceil()) as usize).clamp(1, MAX_LEVELS);
    let offset = (radius / (0.9 * (1 << levels) as f32)).clamp(0.6, 3.0);
    (levels, offset, (offset * (2 << levels) as f32).ceil() + 2.0)
}

pub(super) struct Level {
    pub view: wgpu::TextureView,
    pub bind: wgpu::BindGroup,
    size: [u32; 2],
}

pub(super) struct Chain {
    levels: usize,
    offset: f32,
    region: [u32; 4],
    first: usize,
}

impl Chain {
    pub fn region(&self) -> [u32; 4] {
        self.region
    }
}

pub(super) struct Backdrop {
    format: wgpu::TextureFormat,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    params_layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    params_bind: wgpu::BindGroup,
    capacity: u64,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    blit: wgpu::RenderPipeline,
    over: wgpu::RenderPipeline,
    tint: wgpu::RenderPipeline,
    layers: Vec<Level>,
    size: [u32; 2],
    pub screen: Option<Level>,
    levels: Vec<Level>,
}

fn params_bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("fluxa-backdrop-params"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer,
                offset: 0,
                size: wgpu::BufferSize::new(size_of::<Params>() as u64),
            }),
        }],
    })
}

fn params_buffer(device: &wgpu::Device, capacity: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("fluxa-backdrop-params"),
        size: capacity,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Backdrop {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        texture_layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("blur.wgsl"));
        let params_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fluxa-backdrop-params"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(size_of::<Params>() as u64),
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fluxa-backdrop"),
            bind_group_layouts: &[Some(&params_layout), Some(texture_layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("fluxa-backdrop"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let capacity = STRIDE * 8;
        let params = params_buffer(device, capacity);
        Self {
            format,
            texture_layout: texture_layout.clone(),
            sampler: sampler.clone(),
            params_bind: params_bind(device, &params_layout, &params),
            params_layout,
            params,
            capacity,
            down: pipeline("down", None),
            up: pipeline("up", None),
            blit: pipeline("blit", None),
            over: pipeline("blit", Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
            tint: pipeline("tint", Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
            layers: Vec::new(),
            size: [0; 2],
            screen: None,
            levels: Vec::new(),
        }
    }

    fn level(&self, device: &wgpu::Device, size: [u32; 2]) -> Level {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fluxa-backdrop-level"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fluxa-backdrop-level"),
            layout: &self.texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        Level { view, bind, size }
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
        blurs: &[Blur],
        depth: usize,
    ) -> Vec<Chain> {
        let size = size.map(|side| side.max(1));
        if self.size != size {
            self.size = size;
            self.screen = Some(self.level(device, size));
            self.levels = (1..=MAX_LEVELS as u32)
                .map(|shift| self.level(device, size.map(|side| side.div_ceil(1 << shift).max(1))))
                .collect();
            self.layers.clear();
        }
        while self.layers.len() < depth {
            let layer = self.level(device, size);
            self.layers.push(layer);
        }
        let mut chains = Vec::new();
        let mut slots = 0;
        for blur in blurs {
            let (levels, offset, reach) = shape(blur.radius);
            let levels = if blur.radius > 0.0 { levels } else { 0 };
            let [x0, y0, x1, y1] = blur.region;
            let x0 = (x0 - reach).max(0.0) as u32;
            let y0 = (y0 - reach).max(0.0) as u32;
            let x1 = ((x1 + reach).ceil() as u32).min(size[0]);
            let y1 = ((y1 + reach).ceil() as u32).min(size[1]);
            chains.push(Chain {
                levels,
                offset,
                region: [
                    x0.min(size[0] - 1),
                    y0.min(size[1] - 1),
                    x1.saturating_sub(x0).max(1),
                    y1.saturating_sub(y0).max(1),
                ],
                first: slots,
            });
            slots += Self::slots(levels) + 1;
        }
        let needed = slots as u64 * STRIDE;
        if needed > self.capacity {
            self.capacity = needed.next_power_of_two();
            self.params = params_buffer(device, self.capacity);
            self.params_bind = params_bind(device, &self.params_layout, &self.params);
        }
        let mut bytes = vec![0u8; needed as usize];
        for (chain, blur) in chains.iter().zip(blurs) {
            let mut write = |slot: usize, params: Params| {
                let at = slot * STRIDE as usize;
                bytes[at..at + size_of::<Params>()].copy_from_slice(bytemuck::bytes_of(&params));
            };
            let mut params = Params::zeroed();
            params.offset = chain.offset;
            for pass in 0..Self::slots(chain.levels) {
                let source = self.source_size(chain, pass);
                params.texel = [1.0 / source[0] as f32, 1.0 / source[1] as f32];
                write(chain.first + pass, params);
            }
            params.shift = [blur.shift[0] / size[0] as f32, blur.shift[1] / size[1] as f32];
            params.color = blur.color;
            write(chain.first + Self::slots(chain.levels), params);
        }
        if !bytes.is_empty() {
            queue.write_buffer(&self.params, 0, &bytes);
        }
        chains
    }

    fn slots(levels: usize) -> usize {
        (2 * levels).saturating_sub(1)
    }

    pub fn layer(&self, depth: usize) -> Option<&wgpu::TextureView> {
        self.layers.get(depth).map(|layer| &layer.view)
    }

    pub fn composite(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        chain: &Chain,
        depth: usize,
        shadow: bool,
        scissors: &[[u32; 4]],
    ) {
        let Some(layer) = self.layers.get(depth) else {
            return;
        };
        let soft = if chain.levels == 0 {
            &layer.bind
        } else {
            &self.levels[0].bind
        };
        let slot = chain.first + Self::slots(chain.levels);
        let [x, y, width, height] = chain.region;
        for &[sx, sy, sw, sh] in scissors {
            let (left, top) = (sx.max(x), sy.max(y));
            let (right, bottom) = ((sx + sw).min(x + width), (sy + sh).min(y + height));
            if right <= left || bottom <= top {
                continue;
            }
            pass.set_scissor_rect(left, top, right - left, bottom - top);
            pass.set_bind_group(0, &self.params_bind, &[(slot as u64 * STRIDE) as u32]);
            if shadow {
                pass.set_pipeline(&self.tint);
                pass.set_bind_group(1, soft, &[]);
                pass.draw(0..3, 0..1);
                pass.set_pipeline(&self.over);
                pass.set_bind_group(1, &layer.bind, &[]);
                pass.draw(0..3, 0..1);
            } else {
                pass.set_pipeline(&self.over);
                pass.set_bind_group(1, soft, &[]);
                pass.draw(0..3, 0..1);
            }
        }
    }

    fn source_size(&self, chain: &Chain, pass: usize) -> [u32; 2] {
        if pass < chain.levels {
            match pass {
                0 => self.size,
                n => self.levels[n - 1].size,
            }
        } else {
            self.levels[2 * chain.levels - 1 - pass].size
        }
    }

    fn scissor(&self, region: [u32; 4], shift: usize, target: [u32; 2]) -> [u32; 4] {
        let x0 = (region[0] >> shift).min(target[0] - 1);
        let y0 = (region[1] >> shift).min(target[1] - 1);
        let x1 = ((region[0] + region[2]).div_ceil(1 << shift) + 1).min(target[0]);
        let y1 = ((region[1] + region[3]).div_ceil(1 << shift) + 1).min(target[1]);
        [x0, y0, (x1 - x0).max(1), (y1 - y0).max(1)]
    }

    fn fullscreen(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        slot: usize,
        source: &wgpu::BindGroup,
        target: &wgpu::TextureView,
        scissor: Option<[u32; 4]>,
        clear: Option<wgpu::Color>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fluxa-backdrop"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if let Some([x, y, width, height]) = scissor {
            pass.set_scissor_rect(x, y, width, height);
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.params_bind, &[(slot as u64 * STRIDE) as u32]);
        pass.set_bind_group(1, source, &[]);
        pass.draw(0..3, 0..1);
    }

    pub fn blur(&self, encoder: &mut wgpu::CommandEncoder, chain: &Chain, layer: Option<usize>) {
        let source = match layer {
            Some(depth) => self.layers.get(depth),
            None => self.screen.as_ref(),
        };
        let Some(first) = source else {
            return;
        };
        let clear = layer.map(|_| wgpu::Color::TRANSPARENT);
        for shift in 1..=chain.levels {
            let source = match shift {
                1 => &first.bind,
                n => &self.levels[n - 2].bind,
            };
            let target = &self.levels[shift - 1];
            let scissor = self.scissor(chain.region, shift, target.size);
            self.fullscreen(
                encoder,
                &self.down,
                chain.first + shift - 1,
                source,
                &target.view,
                Some(scissor),
                clear,
            );
        }
        for (step, shift) in (1..chain.levels).rev().enumerate() {
            let source = &self.levels[shift];
            let target = &self.levels[shift - 1];
            let scissor = self.scissor(chain.region, shift, target.size);
            self.fullscreen(
                encoder,
                &self.up,
                chain.first + chain.levels + step,
                &source.bind,
                &target.view,
                Some(scissor),
                clear,
            );
        }
    }

    pub fn blurred(&self) -> &wgpu::BindGroup {
        &self.levels[0].bind
    }

    pub fn present(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        clear: wgpu::Color,
        scissors: &[[u32; 4]],
    ) {
        let Some(screen) = &self.screen else {
            return;
        };
        if scissors.is_empty() {
            self.fullscreen(encoder, &self.blit, 0, &screen.bind, target, None, Some(clear));
        }
        for scissor in scissors {
            self.fullscreen(encoder, &self.blit, 0, &screen.bind, target, Some(*scissor), None);
        }
    }
}
