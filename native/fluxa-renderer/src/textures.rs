use std::collections::HashMap;

use fluxa_scene::{TextureId, TexturesDelta};

use crate::mipmaps;

struct Entry {
    texture: Option<wgpu::Texture>,
    bind: wgpu::BindGroup,
}

pub struct Textures {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    mipmapped: wgpu::Sampler,
    entries: HashMap<TextureId, Entry>,
    next: u64,
}

impl Textures {
    pub fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fluxa-textures"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = |mipmap_filter| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("fluxa-textures"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter,
                ..Default::default()
            })
        };
        Self {
            layout,
            sampler: sampler(wgpu::MipmapFilterMode::Nearest),
            mipmapped: sampler(wgpu::MipmapFilterMode::Linear),
            entries: HashMap::new(),
            next: 0,
        }
    }

    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    pub fn bind_group(&self, id: TextureId) -> Option<&wgpu::BindGroup> {
        self.entries.get(&id).map(|entry| &entry.bind)
    }

    pub fn texture(&self, id: TextureId) -> Option<&wgpu::Texture> {
        self.entries.get(&id)?.texture.as_ref()
    }

    pub fn apply(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, delta: &TexturesDelta) {
        for (id, upload) in &delta.set {
            let size = [upload.image.size[0] as u32, upload.image.size[1] as u32];
            if size[0] == 0 || size[1] == 0 {
                continue;
            }
            let data = upload.image.as_raw();
            let (texture, sampler) = if upload.options.mipmaps {
                (mipmaps::texture(device, queue, size, data), &self.mipmapped)
            } else {
                (flat(device, queue, size, data), &self.sampler)
            };
            let view = texture.create_view(&Default::default());
            let bind = bind(device, &self.layout, &view, sampler);
            self.entries.insert(
                *id,
                Entry {
                    texture: Some(texture),
                    bind,
                },
            );
        }
        for id in &delta.free {
            self.entries.remove(id);
        }
    }

    pub fn register_native(&mut self, device: &wgpu::Device, view: &wgpu::TextureView) -> TextureId {
        let bind = bind(device, &self.layout, view, &self.sampler);
        self.register(bind)
    }

    pub fn register_mipmapped(
        &mut self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
    ) -> TextureId {
        let bind = bind(device, &self.layout, view, &self.mipmapped);
        self.register(bind)
    }

    pub fn free(&mut self, id: TextureId) {
        self.entries.remove(&id);
    }

    fn register(&mut self, bind: wgpu::BindGroup) -> TextureId {
        let id = TextureId::User(self.next);
        self.next += 1;
        self.entries.insert(
            id,
            Entry {
                texture: None,
                bind,
            },
        );
        id
    }
}

fn flat(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    [width, height]: [u32; 2],
    data: &[u8],
) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fluxa-texture"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: None,
        },
        size,
    );
    texture
}

fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("fluxa-texture"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}
