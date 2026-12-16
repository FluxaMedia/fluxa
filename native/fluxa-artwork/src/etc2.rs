use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use image::RgbaImage;

const MAX_SIDE: u32 = 640;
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

static ENABLED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug)]
pub struct Packed {
    pub width: u32,
    pub height: u32,
    pub blocks: Arc<[u8]>,
}

pub fn set_etc2(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn resident_estimate([width, height]: [u32; 2]) -> usize {
    let pixels = width as usize * height as usize;
    if enabled() && width.max(height) <= MAX_SIDE {
        pixels / 2
    } else {
        pixels * 4
    }
}

pub(super) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub(super) fn eligible(image: &RgbaImage) -> bool {
    let (width, height) = image.dimensions();
    enabled()
        && width.min(height) >= 4
        && width.max(height) <= MAX_SIDE
        && image.pixels().all(|pixel| pixel[3] == 255)
}

pub(super) fn packed_len(width: u32, height: u32) -> usize {
    width as usize * height as usize / 2
}

pub(super) fn pack(image: &RgbaImage) -> Packed {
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
            blocks.extend_from_slice(&encode_block(&texels).to_be_bytes());
        }
    }
    Packed {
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
    for (table, [small, large]) in MODIFIERS.into_iter().enumerate() {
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

fn encode_block(texels: &[[i32; 3]; 16]) -> u64 {
    let mut best = (i32::MAX, 0);
    for flip in [false, true] {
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
        let error = a.error + b.error;
        if error < best.0 {
            let block = colors << 40
                | a.table << 37
                | b.table << 34
                | differential << 33
                | (flip as u64) << 32
                | a.indices
                | b.indices;
            best = (error, block);
        }
    }
    best.1
}
