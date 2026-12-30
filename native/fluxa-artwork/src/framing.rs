use super::*;

pub(super) fn trim_transparent_margins(image: &mut RgbaImage) {
    let (width, height) = image.dimensions();
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for (x, y, pixel) in image.enumerate_pixels() {
        if pixel.0[3] > 8 {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    if right <= left || bottom <= top || (right - left == width && bottom - top == height) {
        return;
    }
    *image = image::imageops::crop_imm(image, left, top, right - left, bottom - top).to_image();
}

pub(super) fn transparent_ratio(image: &RgbaImage) -> f32 {
    let pixels = image.pixels().len().max(1);
    image.pixels().filter(|pixel| pixel.0[3] < 250).count() as f32 / pixels as f32
}

#[derive(Clone, Debug, Default)]
pub struct Framing {
    columns: Vec<f32>,
    faces: Vec<crate::faces::Face>,
}

impl Framing {
    pub(super) fn of(image: &RgbaImage) -> Self {
        Self {
            columns: column_profile(image),
            faces: crate::faces::faces(image),
        }
    }

    pub(super) fn pack(&self) -> Vec<f32> {
        std::iter::once(self.columns.len() as f32)
            .chain(self.columns.iter().copied())
            .chain(self.faces.iter().flat_map(|face| [face.left, face.right]))
            .collect()
    }

    pub(super) fn unpack(mut values: impl Iterator<Item = f32>) -> Option<Self> {
        let count = values.next()? as usize;
        let columns: Vec<_> = values.by_ref().take(count).collect();
        let edges: Vec<_> = values.collect();
        Some(Self {
            columns,
            faces: edges
                .chunks_exact(2)
                .map(|edge| crate::faces::Face { left: edge[0], right: edge[1] })
                .collect(),
        })
    }

    pub fn center(&self, visible: f32) -> f32 {
        crate::faces::center_on(&self.faces, visible)
            .unwrap_or_else(|| framing_center(&self.columns, visible))
    }
}

pub(super) const FOCUS_COLUMNS: usize = 96;

pub(super) fn column_profile(image: &RgbaImage) -> Vec<f32> {
    let (width, height) = image.dimensions();
    let w = FOCUS_COLUMNS;
    if width < w as u32 || height < 8 {
        return Vec::new();
    }
    let h = ((w as f32 * height as f32 / width as f32).round() as usize).max(3);
    let mut luma = vec![0.0f32; w * h];
    let mut sat = vec![0.0f32; w * h];
    let mut skin = vec![0.0f32; w * h];
    for row in 0..h {
        for column in 0..w {
            let x0 = column as u32 * width / w as u32;
            let x1 = ((column as u32 + 1) * width / w as u32).max(x0 + 1);
            let y0 = row as u32 * height / h as u32;
            let y1 = ((row as u32 + 1) * height / h as u32).max(y0 + 1);
            let stride = ((x1 - x0) / 3).max(1) as usize;
            let mut sum = [0.0f32; 3];
            let mut count = 0.0f32;
            for y in (y0..y1.min(height)).step_by(stride) {
                for x in (x0..x1.min(width)).step_by(stride) {
                    let [r, g, b, _] = image.get_pixel(x, y).0;
                    sum[0] += r as f32;
                    sum[1] += g as f32;
                    sum[2] += b as f32;
                    count += 1.0;
                }
            }
            let [r, g, b] = sum.map(|channel| channel / count.max(1.0) / 255.0);
            let i = row * w + column;
            let y = 0.299 * r + 0.587 * g + 0.114 * b;
            luma[i] = y;
            let high = r.max(g).max(b);
            let low = r.min(g).min(b);
            sat[i] = if high <= 0.0 {
                0.0
            } else {
                (high - low) / high
            };
            let cb = 128.0 + (-0.168736 * r - 0.331264 * g + 0.5 * b) * 255.0;
            let cr = 128.0 + (0.5 * r - 0.418688 * g - 0.081312 * b) * 255.0;
            skin[i] = if y > 0.15 && (77.0..=127.0).contains(&cb) && (133.0..=173.0).contains(&cr) {
                1.0
            } else {
                0.0
            };
        }
    }
    let mean = luma.iter().sum::<f32>() / luma.len() as f32;
    let mut columns = vec![0.0f32; w];
    for y in 1..h - 1 {
        let fraction = y as f32 / (h - 1) as f32;
        let row_weight = if fraction > 0.78 {
            0.35
        } else if fraction < 0.08 {
            0.6
        } else {
            1.0
        };
        for x in 1..w - 1 {
            let i = y * w + x;
            let gx = (luma[i - w + 1] + 2.0 * luma[i + 1] + luma[i + w + 1])
                - (luma[i - w - 1] + 2.0 * luma[i - 1] + luma[i + w - 1]);
            let gy = (luma[i + w - 1] + 2.0 * luma[i + w] + luma[i + w + 1])
                - (luma[i - w - 1] + 2.0 * luma[i - w] + luma[i - w + 1]);
            let edge = (gx * gx + gy * gy).sqrt().min(1.0);
            let contrast = (luma[i] - mean).abs();
            columns[x] +=
                (edge * 2.0 + sat[i] * 0.35 + contrast * 0.4 + skin[i] * 0.6) * row_weight;
        }
    }
    columns[0] = columns[1];
    columns[w - 1] = columns[w - 2];
    let smoothed: Vec<f32> = (0..w)
        .map(|x| {
            let from = x.saturating_sub(1);
            let to = (x + 1).min(w - 1);
            columns[from..=to].iter().sum::<f32>() / (to - from + 1) as f32
        })
        .collect();
    let total: f32 = smoothed.iter().sum();
    if total <= 0.0 {
        return Vec::new();
    }
    smoothed.into_iter().map(|value| value / total).collect()
}

pub(super) fn framing_center(profile: &[f32], visible: f32) -> f32 {
    let count = profile.len();
    if count == 0 || visible >= 0.97 {
        return 0.5;
    }
    let window = ((visible * count as f32).round() as usize).clamp(1, count);
    let max_start = count - window;
    if max_start == 0 {
        return 0.5;
    }
    let sums: Vec<f32> = (0..=max_start)
        .map(|start| profile[start..start + window].iter().sum())
        .collect();
    let (best_start, best) =
        sums.iter().enumerate().fold(
            (0, f32::MIN),
            |acc, (i, &v)| if v > acc.1 { (i, v) } else { acc },
        );
    if best <= sums[max_start / 2] * 1.2 {
        return 0.5;
    }
    let bias = (2.0 * best_start as f32 / max_start as f32 - 1.0) * 0.8;
    if bias.abs() < 0.06 {
        return 0.5;
    }
    let left = (1.0 - visible) * (1.0 + bias.clamp(-1.0, 1.0)) * 0.5;
    left + visible * 0.5
}

pub const FROST_SIZE: [u32; 2] = [24, 36];

pub(super) fn frost(image: &RgbaImage) -> std::sync::Arc<[u8]> {
    let [width, height] = FROST_SIZE;
    let small = image::imageops::thumbnail(image, width, height);
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0u32; 3];
            let mut count = 0;
            for ny in y.saturating_sub(1)..(y + 2).min(height) {
                for nx in x.saturating_sub(1)..(x + 2).min(width) {
                    let pixel = small.get_pixel(nx, ny).0;
                    for channel in 0..3 {
                        sum[channel] += u32::from(pixel[channel]);
                    }
                    count += 1;
                }
            }
            out.extend(sum.map(|value| (value / count) as u8));
            out.push(255);
        }
    }
    out.into()
}

fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.299 * r + 0.587 * g + 0.114 * b
}

fn accent(image: &RgbaImage) -> [u8; 3] {
    let (mut vivid, mut plain) = ([0.0f64; 4], [0.0f64; 4]);
    for (x, y, pixel) in image.enumerate_pixels() {
        if x % 4 != 0 || y % 4 != 0 || pixel.0[3] < 128 {
            continue;
        }
        let [r, g, b, _] = pixel.0.map(f64::from);
        let chroma = r.max(g).max(b) - r.min(g).min(b);
        let weight = (chroma / 255.0).powi(3) * (r.max(g).max(b) / 255.0);
        for (sum, weight) in [(&mut vivid, weight), (&mut plain, 1.0)] {
            sum[0] += r * weight;
            sum[1] += g * weight;
            sum[2] += b * weight;
            sum[3] += weight;
        }
    }
    let colorful = vivid[3] > plain[3] * 0.002;
    let sum = if colorful { vivid } else { plain };
    let color = [0, 1, 2].map(|channel| (sum[channel] / sum[3].max(1.0)) as f32);
    let (low, high) = if colorful { (135.0, 175.0) } else { (175.0, 215.0) };
    let now = luma(color);
    let target = now.clamp(low, high);
    color.map(|channel| {
        let moved = if target > now {
            channel + (255.0 - channel) * (target - now) / (255.0 - now)
        } else {
            channel * target / now.max(1.0)
        };
        moved.round().clamp(0.0, 255.0) as u8
    })
}

pub(super) fn edge_tones(image: &RgbaImage) -> [[u8; 3]; 2] {
    let (width, height) = image.dimensions();
    let average = |rows: std::ops::Range<u32>| {
        let mut sum = [0u64; 4];
        for y in rows.step_by(4) {
            for x in (0..width).step_by(4) {
                let [r, g, b, a] = image.get_pixel(x, y).0;
                sum[0] += r as u64;
                sum[1] += g as u64;
                sum[2] += b as u64;
                sum[3] += a as u64;
            }
        }
        let alpha = sum[3].max(1);
        [0, 1, 2].map(|channel| (sum[channel] * 255 / alpha).min(255) as u8)
    };
    [
        accent(image),
        average(height - height * 3 / 10..height),
    ]
}

#[cfg(test)]
mod accent_tests {
    use super::*;

    #[test]
    fn small_vivid_patch_wins_over_a_dark_grey_poster() {
        let image = RgbaImage::from_fn(64, 64, |x, _| {
            image::Rgba(if x < 8 { [220, 120, 20, 255] } else { [30, 30, 34, 255] })
        });
        let [r, g, b] = accent(&image);
        assert!(r > g && g > b, "{r} {g} {b}");
    }

    #[test]
    fn greyscale_poster_gets_a_light_neutral() {
        let image = RgbaImage::from_pixel(64, 64, image::Rgba([60, 60, 60, 255]));
        assert_eq!(accent(&image), [175; 3]);
    }
}
