//! A colour table for one texture: the TV gives its own video plane other
//! colours than the app's window, so what mpv draws goes through this table.

use fluxa_scene::TextureKey;
use wgpu::util::DeviceExt;

use super::pipelines::Pipelines;

/// `size` points per axis, red fastest, the change of each channel in 10 bits
/// around 512, in units of `scale` / 1023.
pub struct LookTable<'a> {
    pub size: u32,
    pub scale: f32,
    pub texels: &'a [u32],
}

const SAMPLED: &str = "        sampled = textureSample(tex, samp, sample_uv);\n";

const SHADER: &str = "
struct Look {
    scale: f32,
    spread: f32,
    start: f32,
    padding: f32,
};
@group(3) @binding(0) var look_table: texture_3d<f32>;
@group(3) @binding(1) var look_sampler: sampler;
@group(3) @binding(2) var<uniform> look: Look;

fn with_look(pixel: vec4<f32>) -> vec4<f32> {
    // Most of a subtitle picture is empty: no table read, and it stays exactly 0.
    if (pixel.a <= 0.0) {
        return pixel;
    }
    let color = clamp(pixel.rgb / pixel.a, vec3<f32>(0.0), vec3<f32>(1.0));
    let stored = textureSampleLevel(look_table, look_sampler, color * look.spread + look.start, 0.0).rgb;
    let change = (stored - 512.0 / 1023.0) * look.scale;
    return vec4<f32>(clamp(color + change, vec3<f32>(0.0), vec3<f32>(1.0)) * pixel.a, pixel.a);
}
";

fn source() -> String {
    let quad = include_str!("quad.wgsl").replace("\r\n", "\n");
    let looked = quad.replacen(
        SAMPLED,
        &format!(
            "{SAMPLED}        if (IMAGE && mode > 0.5 && mode < 1.5) {{\n            sampled = with_look(sampled);\n        }}\n"
        ),
        1,
    );
    debug_assert_ne!(looked, quad, "quad.wgsl samples its texture in another way now");
    looked + SHADER
}

pub(super) struct Look {
    pub(super) pipelines: Pipelines,
    layout: wgpu::BindGroupLayout,
    /// None while the look is switched off.
    table: Option<wgpu::BindGroup>,
    pub(super) texture: Option<TextureKey>,
}

impl Look {
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        groups: [&wgpu::BindGroupLayout; 3],
    ) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fluxa-look"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        multisampled: false,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(
                    2,
                    wgpu::BindingType::Buffer {
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(16),
                        ty: wgpu::BufferBindingType::Uniform,
                    },
                ),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fluxa-look"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let [globals, texture, ramps] = groups;
        let whole = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fluxa-look"),
            bind_group_layouts: &[Some(globals), Some(texture), Some(ramps), Some(&layout)],
            immediate_size: 0,
        });
        let mut pipelines = Pipelines::new(device, whole, shader, format);
        // What a video fills its window with.
        pipelines.request([fluxa_scene::IMAGES].into_iter());
        Self {
            pipelines,
            layout,
            table: None,
            texture: None,
        }
    }

    pub(super) fn set(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        table: Option<&LookTable<'_>>,
    ) {
        self.table = table.map(|table| self.bind(device, queue, table));
    }

    fn bind(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        table: &LookTable<'_>,
    ) -> wgpu::BindGroup {
        let size = wgpu::Extent3d {
            width: table.size,
            height: table.size,
            depth_or_array_layers: table.size,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fluxa-look"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgb10a2Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            bytemuck::cast_slice(table.texels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * table.size),
                rows_per_image: Some(table.size),
            },
            size,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fluxa-look"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let points = table.size as f32;
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fluxa-look"),
            contents: bytemuck::cast_slice(&[
                table.scale,
                (points - 1.0) / points,
                0.5 / points,
                0.0,
            ]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fluxa-look"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &texture.create_view(&wgpu::TextureViewDescriptor::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.as_entire_binding(),
                },
            ],
        })
    }

    /// The table, if `texture` is drawn with one.
    pub(super) fn of(&self, texture: TextureKey) -> Option<&wgpu::BindGroup> {
        self.table.as_ref().filter(|_| self.texture == Some(texture))
    }
}
