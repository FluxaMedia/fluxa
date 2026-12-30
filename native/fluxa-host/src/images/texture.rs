use std::sync::Arc;

use fluxa_artwork::{BlockFormat, Packed};

use crate::render::backend::SharedTextures;

#[derive(Clone)]
pub(crate) enum Pixels {
    Color(Arc<fluxa_ui::gfx::ColorImage>),
    Packed(Packed),
}

impl Pixels {
    pub(super) fn bytes(&self) -> usize {
        match self {
            Self::Color(image) => image.pixels.len() * 4,
            Self::Packed(packed) => packed.blocks.len(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Uploader {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    pub(crate) renderer: SharedTextures,
}

impl Uploader {
    pub(super) fn upload(&self, packed: &Packed) -> PackedTexture {
        let id = self.renderer.lock().upload_blocks(
            &self.device,
            &self.queue,
            match packed.format {
                BlockFormat::Etc2 => wgpu::TextureFormat::Etc2Rgb8Unorm,
                BlockFormat::Bc1 => wgpu::TextureFormat::Bc1RgbaUnorm,
            },
            [packed.width, packed.height],
            &packed.blocks,
        );
        PackedTexture {
            id,
            size: [packed.width as usize, packed.height as usize],
            bytes: packed.blocks.len(),
            renderer: self.renderer.clone(),
        }
    }
}

pub(super) struct PackedTexture {
    id: fluxa_ui::gfx::TextureId,
    size: [usize; 2],
    bytes: usize,
    renderer: SharedTextures,
}

impl Drop for PackedTexture {
    fn drop(&mut self) {
        self.renderer.lock().free(self.id);
    }
}

pub(super) enum ArtworkTexture {
    Managed(fluxa_ui::gfx::TextureHandle),
    Packed(PackedTexture),
}

impl ArtworkTexture {
    pub(super) fn id(&self) -> fluxa_ui::gfx::TextureId {
        match self {
            Self::Managed(texture) => texture.id(),
            Self::Packed(texture) => texture.id,
        }
    }

    pub(super) fn size(&self) -> [usize; 2] {
        match self {
            Self::Managed(texture) => texture.size(),
            Self::Packed(texture) => texture.size,
        }
    }

    pub(super) fn bytes(&self) -> usize {
        match self {
            Self::Managed(texture) => {
                let [width, height] = texture.size();
                width * height * 4
            }
            Self::Packed(texture) => texture.bytes,
        }
    }
}
