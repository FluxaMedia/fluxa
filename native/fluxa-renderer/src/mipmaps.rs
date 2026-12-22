pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn halve(size: [u32; 2], rgba: &[u8]) -> ([u32; 2], Vec<u8>) {
    let [width, height] = size.map(|side| side as usize);
    let half = size.map(|side| (side / 2).max(1));
    let mut out = Vec::with_capacity(half[0] as usize * half[1] as usize * 4);
    for y in 0..half[1] as usize {
        let rows = [y * 2, (y * 2 + 1).min(height - 1)];
        for x in 0..half[0] as usize {
            let columns = [x * 2, (x * 2 + 1).min(width - 1)];
            for channel in 0..4 {
                let sum: u32 = rows
                    .iter()
                    .flat_map(|row| columns.map(|column| (row * width + column) * 4 + channel))
                    .map(|at| u32::from(rgba[at]))
                    .sum();
                out.push(((sum + 2) / 4) as u8);
            }
        }
    }
    (half, out)
}

pub(crate) fn levels(size: [u32; 2]) -> u32 {
    size[0].max(size[1]).max(1).ilog2() + 1
}

pub(crate) fn create(
    device: &wgpu::Device,
    size: [u32; 2],
    format: wgpu::TextureFormat,
    levels: u32,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fluxa-artwork"),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

pub(crate) fn write(queue: &wgpu::Queue, texture: &wgpu::Texture, rgba: &[u8]) {
    let size = [texture.width(), texture.height()];
    let level = |level: u32, size: [u32; 2], rgba: &[u8]| {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size[0] * 4),
                rows_per_image: Some(size[1]),
            },
            wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
        );
    };
    level(0, size, rgba);
    let mut above: Option<([u32; 2], Vec<u8>)> = None;
    for index in 1..texture.mip_level_count() {
        let next = match &above {
            Some((size, rgba)) => halve(*size, rgba),
            None => halve(size, rgba),
        };
        level(index, next.0, &next.1);
        above = Some(next);
    }
}

pub(crate) fn texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: [u32; 2],
    rgba: &[u8],
) -> wgpu::Texture {
    let texture = create(device, size, FORMAT, levels(size));
    write(queue, &texture, rgba);
    texture
}

#[cfg(test)]
mod tests {
    use super::halve;

    #[test]
    fn odd_and_single_pixel_sides_stay_in_bounds() {
        let (size, out) = halve([3, 1], &[0, 0, 0, 0, 8, 8, 8, 8, 40, 40, 40, 40]);
        assert_eq!(size, [1, 1]);
        assert_eq!(out, [4, 4, 4, 4]);
    }
}
