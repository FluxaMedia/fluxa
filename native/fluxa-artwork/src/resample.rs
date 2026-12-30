use image::RgbaImage;

const WEIGHT_BITS: u32 = 14;
const CARRIED_BITS: u32 = 5;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Filter {
    Triangle,
    Lanczos3,
}

impl Filter {
    fn support(self) -> f32 {
        match self {
            Self::Triangle => 1.0,
            Self::Lanczos3 => 3.0,
        }
    }

    fn weight(self, x: f32) -> f32 {
        match self {
            Self::Triangle => (1.0 - x.abs()).max(0.0),
            Self::Lanczos3 if x.abs() < 3.0 => sinc(x) * sinc(x / 3.0),
            Self::Lanczos3 => 0.0,
        }
    }
}

fn sinc(x: f32) -> f32 {
    if x == 0.0 {
        return 1.0;
    }
    let angle = x * std::f32::consts::PI;
    angle.sin() / angle
}

struct Span {
    from: usize,
    weights: Vec<i16>,
}

fn spans(source: u32, target: u32, filter: Filter) -> Vec<Span> {
    let ratio = source as f32 / target as f32;
    let spread = ratio.max(1.0);
    let reach = filter.support() * spread;
    (0..target)
        .map(|out| {
            let center = (out as f32 + 0.5) * ratio;
            let from = ((center - reach).floor().max(0.0) as u32).min(source - 1);
            let to = ((center + reach).ceil() as u32).clamp(from + 1, source);
            let raw = (from..to)
                .map(|at| filter.weight((at as f32 + 0.5 - center) / spread))
                .collect::<Vec<_>>();
            let sum = raw.iter().sum::<f32>();
            let one = 1_i32 << WEIGHT_BITS;
            let mut weights = raw
                .iter()
                .map(|weight| (weight / sum * one as f32).round() as i16)
                .collect::<Vec<_>>();
            let short = one - weights.iter().map(|weight| i32::from(*weight)).sum::<i32>();
            if let Some(peak) = weights.iter_mut().max() {
                *peak += short as i16;
            }
            Span {
                from: from as usize,
                weights,
            }
        })
        .collect()
}

pub(crate) fn resample(image: &RgbaImage, size: [u32; 2], filter: Filter) -> RgbaImage {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 || size[0] == 0 || size[1] == 0 {
        return RgbaImage::new(size[0], size[1]);
    }
    let stride = width as usize * 4;
    let columns = spans(width, size[0], filter);
    let source = image.as_raw();
    let mut out = vec![0_u8; size[0] as usize * size[1] as usize * 4];
    let mut sums = vec![0_i32; stride];
    let mut row = vec![0_i16; stride];
    let keep = WEIGHT_BITS - CARRIED_BITS;
    let drop = WEIGHT_BITS + CARRIED_BITS;
    for (line, rows) in out
        .chunks_exact_mut(size[0] as usize * 4)
        .zip(spans(height, size[1], filter))
    {
        sums.fill(1 << (keep - 1));
        for (offset, &weight) in rows.weights.iter().enumerate() {
            let at = (rows.from + offset) * stride;
            for (sum, &value) in sums.iter_mut().zip(&source[at..at + stride]) {
                *sum += i32::from(i16::from(value)) * i32::from(weight);
            }
        }
        for (value, &sum) in row.iter_mut().zip(&sums) {
            *value = (sum >> keep) as i16;
        }
        for (pixel, column) in line.chunks_exact_mut(4).zip(&columns) {
            let mut sum = [1_i32 << (drop - 1); 4];
            let taps = &row[column.from * 4..][..column.weights.len() * 4];
            for (tap, &weight) in taps.chunks_exact(4).zip(&column.weights) {
                for (sum, &value) in sum.iter_mut().zip(tap) {
                    *sum += i32::from(value) * i32::from(weight);
                }
            }
            for (channel, sum) in pixel.iter_mut().zip(sum) {
                *channel = (sum >> drop).clamp(0, 255) as u8;
            }
        }
    }
    RgbaImage::from_raw(size[0], size[1], out).expect("resampled rows fill the image")
}

pub(crate) fn premultiply(image: &mut RgbaImage) {
    for pixel in image.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        if alpha == 255 {
            continue;
        }
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, imageops::FilterType};

    fn detailed(width: u32, height: u32) -> RgbaImage {
        let mut noise = 7_u32;
        RgbaImage::from_fn(width, height, |x, y| {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let edge = if (x / 9 + y / 7) % 2 == 0 { 255 } else { 0 };
            Rgba([
                edge,
                (noise >> 24) as u8,
                (x * 255 / width) as u8,
                (y * 255 / height) as u8,
            ])
        })
    }

    #[test]
    fn matches_the_image_crate_within_rounding() {
        for (from, to) in [
            ([640, 360], [280, 158]),
            ([500, 281], [280, 157]),
            ([97, 61], [96, 60]),
            ([40, 30], [111, 77]),
            ([5, 300], [1, 9]),
        ] {
            let source = detailed(from[0], from[1]);
            for (ours, theirs) in [
                (Filter::Triangle, FilterType::Triangle),
                (Filter::Lanczos3, FilterType::Lanczos3),
            ] {
                let mine = resample(&source, to, ours);
                let reference = image::imageops::resize(&source, to[0], to[1], theirs);
                let worst = mine
                    .iter()
                    .zip(reference.iter())
                    .map(|(a, b)| a.abs_diff(*b))
                    .max();
                assert!(worst <= Some(1), "{from:?} to {to:?} drifts by {worst:?}");
            }
        }
    }

    #[test]
    #[ignore]
    fn tile_frame_cost() {
        let source = detailed(500, 281);
        let time = |work: &dyn Fn()| {
            let started = std::time::Instant::now();
            (0..200).for_each(|_| work());
            started.elapsed() / 200
        };
        let ours = time(&|| drop(resample(&source, [280, 157], Filter::Triangle)));
        let theirs = time(&|| {
            drop(image::imageops::resize(
                &source,
                280,
                157,
                FilterType::Triangle,
            ));
        });
        println!("ours {ours:?} image {theirs:?}");
    }
}
