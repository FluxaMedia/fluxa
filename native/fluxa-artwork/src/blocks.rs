use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use image::RgbaImage;

const MAX_SIDE: u32 = 1536;
const MODIFIERS: [[i32; 2]; 8] = [
    [2, 8],
    [5, 17],
    [9, 29],
    [13, 42],
    [18, 60],
    [24, 80],
    [33, 106],
    [47, 183],
];

static SELECTED: AtomicU8 = AtomicU8::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockFormat {
    Etc2,
    Bc1,
}

impl BlockFormat {
    pub(super) fn cache_magic(self) -> &'static [u8] {
        match self {
            Self::Etc2 => b"FXAE3",
            Self::Bc1 => b"FXAB3",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Packed {
    pub format: BlockFormat,
    pub width: u32,
    pub height: u32,
    pub blocks: Arc<[u8]>,
}

pub fn set_block_format(format: Option<BlockFormat>) {
    let code = match format {
        None => 0,
        Some(BlockFormat::Etc2) => 1,
        Some(BlockFormat::Bc1) => 2,
    };
    SELECTED.store(code, Ordering::Relaxed);
}

pub fn resident_estimate([width, height]: [u32; 2]) -> usize {
    let pixels = width as usize * height as usize;
    if selected().is_some() && width.max(height) <= MAX_SIDE {
        pixels / 2
    } else {
        pixels * 4
    }
}

pub(super) fn selected() -> Option<BlockFormat> {
    match SELECTED.load(Ordering::Relaxed) {
        1 => Some(BlockFormat::Etc2),
        2 => Some(BlockFormat::Bc1),
        _ => None,
    }
}

pub(super) fn eligible(image: &RgbaImage) -> bool {
    let (width, height) = image.dimensions();
    selected().is_some()
        && width.min(height) >= 4
        && width.max(height) <= MAX_SIDE
        && image.pixels().all(|pixel| pixel[3] == 255)
}

pub(super) fn packed_len(width: u32, height: u32) -> usize {
    width as usize * height as usize / 2
}

pub(super) fn pack(image: &RgbaImage, format: BlockFormat) -> Packed {
    let (width, height) = (image.width() & !3, image.height() & !3);
    let (left, top) = ((image.width() - width) / 2, (image.height() - height) / 2);
    let mut blocks = Vec::with_capacity(packed_len(width, height));
    for block_y in (0..height).step_by(4) {
        for block_x in (0..width).step_by(4) {
            let mut texels = [[0i32; 3]; 16];
            for (index, texel) in texels.iter_mut().enumerate() {
                let (x, y) = (index as u32 / 4, index as u32 % 4);
                let pixel = image.get_pixel(left + block_x + x, top + block_y + y);
                *texel = [pixel[0] as i32, pixel[1] as i32, pixel[2] as i32];
            }
            blocks.extend_from_slice(&match format {
                BlockFormat::Etc2 => etc2_block(&texels).to_be_bytes(),
                BlockFormat::Bc1 => bc1_block(&texels).to_le_bytes(),
            });
        }
    }
    Packed {
        format,
        width,
        height,
        blocks: blocks.into(),
    }
}

fn second_half(index: usize, flip: bool) -> bool {
    if flip { index % 4 >= 2 } else { index / 4 >= 2 }
}

fn average(texels: &[[i32; 3]; 16], flip: bool, second: bool) -> [i32; 3] {
    let mut sum = [0; 3];
    for (index, texel) in texels.iter().enumerate() {
        if second_half(index, flip) == second {
            for channel in 0..3 {
                sum[channel] += texel[channel];
            }
        }
    }
    sum.map(|value| (value + 4) / 8)
}

struct Half {
    error: i32,
    table: u64,
    indices: u64,
}

fn fit(texels: &[[i32; 3]; 16], flip: bool, second: bool, base: [i32; 3]) -> Half {
    let mut best = Half {
        error: i32::MAX,
        table: 0,
        indices: 0,
    };
    let spread = (0..16)
        .filter(|&index| second_half(index, flip) == second)
        .map(|index| ((0..3).map(|c| texels[index][c] - base[c]).sum::<i32>() / 3).abs())
        .max()
        .unwrap_or(0);
    let covering = MODIFIERS
        .iter()
        .position(|[_, large]| *large >= spread)
        .unwrap_or(MODIFIERS.len() - 1);
    for (table, [small, large]) in MODIFIERS
        .into_iter()
        .enumerate()
        .take(covering + 1)
        .skip(covering.saturating_sub(1))
    {
        let mut error = 0;
        let mut indices = 0u64;
        for (index, texel) in texels.iter().enumerate() {
            if second_half(index, flip) != second {
                continue;
            }
            let shift = (0..3).map(|c| texel[c] - base[c]).sum::<i32>() / 3;
            let big = shift.abs() * 2 > small + large;
            let negative = shift < 0;
            let magnitude = if big { large } else { small };
            let modifier = if negative { -magnitude } else { magnitude };
            for channel in 0..3 {
                let difference = texel[channel] - (base[channel] + modifier).clamp(0, 255);
                error += difference * difference;
            }
            indices |= (negative as u64) << (16 + index) | (big as u64) << index;
        }
        if error < best.error {
            best = Half {
                error,
                table: table as u64,
                indices,
            };
        }
    }
    best
}

fn scatter(texels: &[[i32; 3]; 16], flip: bool) -> i32 {
    let halves = [false, true].map(|second| average(texels, flip, second));
    texels
        .iter()
        .enumerate()
        .map(|(index, texel)| {
            let mean = halves[second_half(index, flip) as usize];
            (0..3).map(|c| (texel[c] - mean[c]).pow(2)).sum::<i32>()
        })
        .sum()
}

fn etc2_block(texels: &[[i32; 3]; 16]) -> u64 {
    let flip = scatter(texels, true) < scatter(texels, false);
    let first = average(texels, flip, false);
    let second = average(texels, flip, true);
    let five = first.map(|v| (v * 31 + 127) / 255);
    let delta: [i32; 3] =
        std::array::from_fn(|c| (second[c] * 31 + 127) / 255 - five[c]);
    let (colors, bases, differential) = if delta.iter().all(|d| (-4..=3).contains(d)) {
        let expand = |v: i32| (v << 3) | (v >> 2);
        let colors = (0..3).fold(0u64, |bits, c| {
            bits << 8 | (five[c] as u64) << 3 | (delta[c] & 7) as u64
        });
        let other = std::array::from_fn(|c| expand(five[c] + delta[c]));
        (colors, [five.map(expand), other], 1)
    } else {
        let one = first.map(|v| (v * 15 + 127) / 255);
        let two = second.map(|v| (v * 15 + 127) / 255);
        let colors = (0..3).fold(0u64, |bits, c| {
            bits << 8 | (one[c] as u64) << 4 | two[c] as u64
        });
        (colors, [one.map(|v| v * 17), two.map(|v| v * 17)], 0)
    };
    let a = fit(texels, flip, false, bases[0]);
    let b = fit(texels, flip, true, bases[1]);
    colors << 40
        | a.table << 37
        | b.table << 34
        | differential << 33
        | (flip as u64) << 32
        | a.indices
        | b.indices
}

fn to_565(color: [i32; 3]) -> u64 {
    let [r, g, b] = color;
    (((r * 31 + 127) / 255) << 11 | ((g * 63 + 127) / 255) << 5 | ((b * 31 + 127) / 255)) as u64
}

fn from_565(color: u64) -> [i32; 3] {
    let color = color as i32;
    let (r, g, b) = (color >> 11, (color >> 5) & 63, color & 31);
    [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
}

fn bc1_endpoints(texels: &[[i32; 3]; 16]) -> [[i32; 3]; 2] {
    let mut low = [255; 3];
    let mut high = [0; 3];
    let mut mean = [0; 3];
    for texel in texels {
        for c in 0..3 {
            low[c] = low[c].min(texel[c]);
            high[c] = high[c].max(texel[c]);
            mean[c] += texel[c];
        }
    }
    let mean = mean.map(|sum: i32| sum / 16);
    let widest = (0..3).max_by_key(|&c| high[c] - low[c]).unwrap_or(1);
    for c in 0..3 {
        let inset = (high[c] - low[c]) / 16;
        low[c] += inset;
        high[c] -= inset;
    }
    for c in (0..3).filter(|&c| c != widest) {
        let covariance: i32 = texels
            .iter()
            .map(|texel| (texel[c] - mean[c]) * (texel[widest] - mean[widest]))
            .sum();
        if covariance < 0 {
            std::mem::swap(&mut low[c], &mut high[c]);
        }
    }
    [high, low]
}

fn bc1_block(texels: &[[i32; 3]; 16]) -> u64 {
    let [first, second] = bc1_endpoints(texels).map(to_565);
    let (first, second) = (first.max(second), first.min(second));
    if first == second {
        return first | second << 16;
    }
    let (a, b) = (from_565(first), from_565(second));
    let palette: [[i32; 3]; 4] = [
        a,
        b,
        std::array::from_fn(|c| (2 * a[c] + b[c]) / 3),
        std::array::from_fn(|c| (a[c] + 2 * b[c]) / 3),
    ];
    let mut block = first | second << 16;
    for (index, texel) in texels.iter().enumerate() {
        let distance = |color: &[i32; 3]| -> i32 {
            (0..3).map(|c| (texel[c] - color[c]).pow(2)).sum()
        };
        let nearest = (0..4).min_by_key(|&i| distance(&palette[i])).unwrap_or(0);
        let position = index % 4 * 4 + index / 4;
        block |= (nearest as u64) << (32 + position * 2);
    }
    block
}
