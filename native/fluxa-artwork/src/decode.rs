use super::*;

const BACKDROP_WIDTH: u32 = 1000;

fn block_format_for(image: &RgbaImage) -> Option<BlockFormat> {
    crate::blocks::selected().filter(|_| crate::blocks::eligible(image))
}

fn cook(image: &RgbaImage, format: BlockFormat) -> Cooked {
    Cooked {
        packed: crate::blocks::pack(image, format),
        tones: edge_tones(image),
        focus: column_profile(image).into(),
        frost: frost(image),
    }
}

pub(super) async fn prepare_raster(
    client: &reqwest::Client,
    cache_path: Option<PathBuf>,
    source_url: &str,
    target_size: [u32; 2],
    priority: Priority,
    ticket: &Arc<Ticket>,
    read_slots: Gate,
    download_slots: Gate,
    decode_slots: Gate,
    animation_decode_slots: Gate,
    prefetch_decode_slots: Gate,
) -> Result<PreparedImage, String> {
    let raster = |image| PreparedImage {
        image,
        ..Default::default()
    };
    let packed = |cooked| PreparedImage {
        cooked: Some(cooked),
        ..Default::default()
    };
    if let Some(path) = cache_path.clone() {
        let (decode_permit, prefetch_permit, _) = acquire_decode_permits(
            read_slots,
            animation_decode_slots.clone(),
            prefetch_decode_slots.clone(),
            ticket,
            priority,
            false,
        )
        .await;
        let cached = blocking(move || {
            let _decode_permit = decode_permit;
            let _prefetch_permit = prefetch_permit;
            if let Some(format) = crate::blocks::selected()
                && let Some(cooked) = read_packed_cache(&path, format)
            {
                return Some(packed(cooked));
            }
            let image = read_raster_cache(&path)?;
            let Some(format) = block_format_for(&image) else {
                return Some(raster(image));
            };
            let cooked = cook(&image, format);
            write_packed_cache(&path, &cooked);
            Some(packed(cooked))
        })
        .await
        .ok()
        .flatten();
        if let Some(prepared) = cached {
            return Ok(prepared);
        }
    }
    let download_permit = download_slots.acquire(ticket).await;
    ticket.wanted()?;
    let bytes = fetch_bytes(client, &fetch_url(source_url, target_size)).await?;
    ticket.wanted()?;
    let (decode_permit, prefetch_permit, _) = acquire_decode_permits(
        decode_slots,
        animation_decode_slots,
        prefetch_decode_slots,
        ticket,
        priority,
        false,
    )
    .await;
    drop(download_permit);
    let ticket = Arc::clone(ticket);
    blocking(move || {
        let _decode_permit = decode_permit;
        let _prefetch_permit = prefetch_permit;
        ticket.wanted()?;
        let image = decode_target(&bytes, target_size)?;
        ticket.wanted()?;
        if let Some(format) = block_format_for(&image) {
            let cooked = cook(&image, format);
            if let Some(path) = cache_path {
                write_packed_cache(&path, &cooked);
            }
            return Ok(packed(cooked));
        }
        if let Some(path) = cache_path {
            store_raster(path, &image);
        }
        Ok(raster(image))
    })
    .await
    .map_err(|error| error.to_string())
    .and_then(|result| result)
}

pub(super) async fn prepare_animation(
    client: &reqwest::Client,
    cache_path: Option<PathBuf>,
    source_url: &str,
    target_size: [u32; 2],
    ticket: &Arc<Ticket>,
    download_slots: Gate,
    decode_slots: Gate,
    animation_decode_slots: Gate,
    prefetch_decode_slots: Gate,
) -> Result<PreparedImage, String> {
    if stream::is_video_url(source_url) {
        return Ok(PreparedImage {
            image: RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255])),
            animation: (!ticket.is_prefetch())
                .then(|| stream::MediaSource::Video(source_url.to_owned())),
            warm_only: ticket.is_prefetch(),
..Default::default()
});
    }
    let cache_path = cache_path
        .filter(|_| !source_url.starts_with("file://"))
        .map(|path| path.with_extension("source"));
    let cached = match cache_path.clone() {
        Some(path) => blocking(move || read_source_cache(&path))
            .await
            .ok()
            .flatten(),
        None => None,
    };
    let bytes: Arc<[u8]> = match cached {
        Some(bytes) => bytes.into(),
        None => {
            let _download_permit = download_slots.acquire(ticket).await;
            let bytes = fetch_bytes(client, source_url).await?;
            if let Some(path) = cache_path {
                let copy = bytes.clone();
                let _ = blocking(move || write_source_cache(&path, &copy)).await;
            }
            bytes.into()
        }
    };
    if ticket.is_prefetch() {
        return Ok(PreparedImage {
            image: RgbaImage::new(1, 1),
            animation: None,
            warm_only: true,
..Default::default()
});
    }
    let (decode_permit, prefetch_permit, animation_permit) = acquire_decode_permits(
        decode_slots,
        animation_decode_slots,
        prefetch_decode_slots,
        ticket,
        Priority::Visible,
        true,
    )
    .await;
    blocking(move || {
        let _decode_permit = decode_permit;
        let _prefetch_permit = prefetch_permit;
        let _animation_permit = animation_permit;
        match stream::FrameStream::open(Arc::clone(&bytes), target_size) {
            Ok(Some(stream)) => Ok(PreparedImage {
                image: stream.poster().clone(),
                animation: Some(stream::MediaSource::Bytes(bytes)),
                warm_only: false,
..Default::default()
}),
            _ => Ok(PreparedImage {
                image: decode_target(&bytes, target_size)?,
                animation: None,
                warm_only: false,
..Default::default()
}),
        }
    })
    .await
    .map_err(|error| error.to_string())
    .and_then(|result| result)
}

pub(super) async fn acquire_decode_permits(
    decode_slots: Gate,
    animation_decode_slots: Gate,
    prefetch_decode_slots: Gate,
    ticket: &Arc<Ticket>,
    priority: Priority,
    animated: bool,
) -> (Permit, Option<Permit>, Option<Permit>) {
    let prefetch_permit = if priority == Priority::Prefetch {
        Some(prefetch_decode_slots.acquire(ticket).await)
    } else {
        None
    };
    let animation_permit = if animated {
        Some(animation_decode_slots.acquire(ticket).await)
    } else {
        None
    };
    let decode_permit = decode_slots.acquire(ticket).await;
    (decode_permit, prefetch_permit, animation_permit)
}

pub type PlatformDecoder = fn(&[u8], [u32; 2]) -> Option<(u32, u32, Vec<u8>)>;

pub(super) static PLATFORM_DECODER: std::sync::OnceLock<PlatformDecoder> =
    std::sync::OnceLock::new();

pub fn set_platform_decoder(decoder: PlatformDecoder) {
    let _ = PLATFORM_DECODER.set(decoder);
}

pub(super) fn decode_target(bytes: &[u8], target_size: [u32; 2]) -> Result<RgbaImage, String> {
    let without_bom = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let trimmed = without_bom
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .map_or(without_bom, |index| &without_bom[index..]);
    if trimmed.starts_with(b"<svg") || trimmed.starts_with(b"<?xml") {
        let tree = resvg::usvg::Tree::from_data(trimmed, &resvg::usvg::Options::default())
            .map_err(|error| error.to_string())?;
        let size = tree.size();
        let scale = (target_size[0] as f32 / size.width().max(1.0))
            .min(target_size[1] as f32 / size.height().max(1.0));
        let width = (size.width() * scale).round().max(1.0) as u32;
        let height = (size.height() * scale).round().max(1.0) as u32;
        let mut pixmap = tiny_skia::Pixmap::new(width, height)
            .ok_or_else(|| "could not allocate SVG pixmap".to_owned())?;
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        // tiny-skia already produces premultiplied RGBA. Keep that layout:
        // egui-wgpu uses `src_factor = One`, so handing it straight-alpha
        // pixels creates bright/dark fringes around transparent logos.
        return RgbaImage::from_raw(width, height, pixmap.data().to_vec())
            .ok_or_else(|| "SVG pixmap had an invalid RGBA buffer".to_owned());
    }
    if let Some(decoder) = PLATFORM_DECODER.get()
        && let Some((width, height, pixels)) = decoder(bytes, target_size)
        && let Some(image) = RgbaImage::from_raw(width, height, pixels)
    {
        return Ok(resize_premultiplied(image, target_size));
    }
    #[cfg(target_os = "linux")]
    if let Some(image) = crate::turbojpeg::decode(bytes, Some(target_size)) {
        let filter = if target_size[0] >= BACKDROP_WIDTH {
            FilterType::Triangle
        } else {
            FilterType::Lanczos3
        };
        return Ok(resize_premultiplied_with_filter(image, target_size, filter));
    }
    #[cfg(target_os = "linux")]
    if let Some(image) = crate::libwebp::decode(bytes, target_size) {
        return Ok(image);
    }
    let mut reader = ImageReader::new(Cursor::new(bytes));
    reader = reader
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let opaque = reader.format() == Some(image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|error| error.to_string())?
        .into_rgba8();
    if opaque {
        Ok(resize_premultiplied(image, target_size))
    } else {
        Ok(resize_rgba_preserving_alpha(image, target_size))
    }
}

pub(super) fn resize_rgba_preserving_alpha(image: RgbaImage, target_size: [u32; 2]) -> RgbaImage {
    resize_rgba_preserving_alpha_with_filter(image, target_size, FilterType::Lanczos3)
}

pub(super) fn resize_rgba_preserving_alpha_with_filter(
    image: RgbaImage,
    target_size: [u32; 2],
    filter: FilterType,
) -> RgbaImage {
    // Resampling straight-alpha RGB mixes hidden transparent RGB values into
    // edge pixels. Premultiply first and keep the result premultiplied for
    // egui-wgpu's `src_factor = One` blending.
    let mut premultiplied = image;
    for pixel in premultiplied.pixels_mut() {
        let alpha = pixel[3] as u16;
        for channel in 0..3 {
            pixel[channel] = ((pixel[channel] as u16 * alpha + 127) / 255) as u8;
        }
    }
    resize_premultiplied_with_filter(premultiplied, target_size, filter)
}

pub(super) fn resize_premultiplied(image: RgbaImage, target_size: [u32; 2]) -> RgbaImage {
    resize_premultiplied_with_filter(image, target_size, FilterType::Lanczos3)
}

pub(super) fn resize_premultiplied_with_filter(
    image: RgbaImage,
    target_size: [u32; 2],
    filter: FilterType,
) -> RgbaImage {
    let (source_width, source_height) = image.dimensions();
    let scale = (target_size[0] as f32 / source_width.max(1) as f32)
        .min(target_size[1] as f32 / source_height.max(1) as f32)
        .min(1.0);
    let width = (source_width as f32 * scale).round().max(1.0) as u32;
    let height = (source_height as f32 * scale).round().max(1.0) as u32;
    if width == source_width && height == source_height {
        return image;
    }
    if scale <= 0.5 {
        return image::imageops::thumbnail(&image, width, height);
    }
    image::imageops::resize(&image, width, height, filter)
}

/// Resize an already-composited animation canvas to an exact tile size.
/// Unlike static artwork, every frame in an atlas must have identical
/// dimensions; aspect-preserving "fit inside" rounding can otherwise leave
/// adjacent frames one pixel apart after repeated budget-driven resizes.
pub(super) fn resize_rgba_exact_with_filter(
    image: RgbaImage,
    target_size: [u32; 2],
    filter: FilterType,
) -> RgbaImage {
    let mut premultiplied = image;
    for pixel in premultiplied.pixels_mut() {
        let alpha = pixel[3] as u16;
        for channel in 0..3 {
            pixel[channel] = ((pixel[channel] as u16 * alpha + 127) / 255) as u8;
        }
    }
    if premultiplied.dimensions() == (target_size[0], target_size[1]) {
        return premultiplied;
    }
    image::imageops::resize(&premultiplied, target_size[0], target_size[1], filter)
}
