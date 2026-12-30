use std::collections::{HashMap, VecDeque};

use fluxa_scene::{TextureId, TexturesDelta};

use crate::mipmaps;

const POOL_BYTES: u64 = 16 << 20;

struct Entry {
    texture: Option<Owned>,
    bind: wgpu::BindGroup,
}

struct Owned {
    texture: wgpu::Texture,
    smooth: bool,
}

#[derive(Clone, Copy)]
struct Shape {
    size: [u32; 2],
    format: wgpu::TextureFormat,
    levels: u32,
    smooth: bool,
}

impl Owned {
    fn fits(&self, shape: Shape) -> bool {
        self.smooth == shape.smooth
            && self.texture.format() == shape.format
            && self.texture.width() == shape.size[0]
            && self.texture.height() == shape.size[1]
            && self.texture.mip_level_count() == shape.levels
    }

    fn bytes(&self) -> u64 {
        let (width, height) = self.texture.format().block_dimensions();
        let block = self.texture.format().block_copy_size(None).unwrap_or(4);
        let base = u64::from(self.texture.width() / width)
            * u64::from(self.texture.height() / height)
            * u64::from(block);
        if self.texture.mip_level_count() > 1 {
            base * 4 / 3
        } else {
            base
        }
    }
}

pub struct Textures {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    mipmapped: wgpu::Sampler,
    entries: HashMap<TextureId, Entry>,
    pool: VecDeque<Entry>,
    pooled: u64,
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
            pool: VecDeque::new(),
            pooled: 0,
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
        Some(&self.entries.get(&id)?.texture.as_ref()?.texture)
    }

    pub fn apply(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, delta: &TexturesDelta) {
        for id in &delta.free {
            self.free(*id);
        }
        for (id, upload) in &delta.set {
            let size = [upload.image.size[0] as u32, upload.image.size[1] as u32];
            if size[0] == 0 || size[1] == 0 {
                continue;
            }
            let smooth = upload.options.mipmaps;
            let shape = Shape {
                size,
                format: mipmaps::FORMAT,
                levels: if smooth { mipmaps::levels(size) } else { 1 },
                smooth,
            };
            self.store(device, *id, shape, |texture| {
                mipmaps::write(queue, texture, upload.image.as_raw())
            });
        }
    }

    pub fn upload_blocks(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        size: [u32; 2],
        blocks: &[u8],
    ) -> TextureId {
        let id = self.take_id();
        let shape = Shape {
            size,
            format,
            levels: 1,
            smooth: true,
        };
        let (width, height) = format.block_dimensions();
        let block = format.block_copy_size(None).unwrap_or(4);
        self.store(device, id, shape, |texture| {
            queue.write_texture(
                texture.as_image_copy(),
                blocks,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size[0] / width * block),
                    rows_per_image: Some(size[1] / height),
                },
                texture.size(),
            );
        });
        id
    }

    fn store(
        &mut self,
        device: &wgpu::Device,
        id: TextureId,
        shape: Shape,
        write: impl FnOnce(&wgpu::Texture),
    ) {
        let fits = |entry: &Entry| entry.texture.as_ref().is_some_and(|owned| owned.fits(shape));
        if let Some(entry) = self.entries.get(&id)
            && fits(entry)
            && let Some(owned) = &entry.texture
        {
            write(&owned.texture);
            return;
        }
        self.free(id);
        let entry = match self.pool.iter().position(fits).and_then(|at| self.pool.remove(at)) {
            Some(entry) => {
                self.pooled -= entry.texture.as_ref().map_or(0, Owned::bytes);
                entry
            }
            None => self.create(device, shape),
        };
        if let Some(owned) = &entry.texture {
            write(&owned.texture);
        }
        self.entries.insert(id, entry);
    }

    fn create(&self, device: &wgpu::Device, shape: Shape) -> Entry {
        let texture = mipmaps::create(device, shape.size, shape.format, shape.levels);
        let view = texture.create_view(&Default::default());
        let sampler = if shape.smooth {
            &self.mipmapped
        } else {
            &self.sampler
        };
        Entry {
            bind: bind(device, &self.layout, &view, sampler),
            texture: Some(Owned {
                texture,
                smooth: shape.smooth,
            }),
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
        let Some(entry) = self.entries.remove(&id) else {
            return;
        };
        let Some(bytes) = entry.texture.as_ref().map(Owned::bytes) else {
            return;
        };
        self.pooled += bytes;
        self.pool.push_back(entry);
        while self.pooled > POOL_BYTES {
            let Some(oldest) = self.pool.pop_front() else {
                break;
            };
            self.pooled -= oldest.texture.as_ref().map_or(0, Owned::bytes);
        }
    }

    fn take_id(&mut self) -> TextureId {
        let id = TextureId::User(self.next);
        self.next += 1;
        id
    }

    fn register(&mut self, bind: wgpu::BindGroup) -> TextureId {
        let id = self.take_id();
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
