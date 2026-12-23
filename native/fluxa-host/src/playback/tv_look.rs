//! The colours a TV gives its own video plane, as a table for what mpv draws.
//!
//! The TV turns BT.709 video into its panel's colours, adds the user's Custom
//! colour space and applies the user's gamma. The app's layer gets none of
//! these but a fixed curve of its own, so mpv's video looks too saturated
//! there, and subtitles do not match the TV's video beneath them.
//! The table is computed from what this TV reports and from the panel table in
//! its own files. With anything missing or unknown there is no table, and the
//! picture stays as it is.
//!
//! The arithmetic repeats the TV's own (17 points per axis, 512 = full light).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

/// Points per axis of the TV's tables.
const NODES: usize = 17;
const GRID: [i32; NODES] = [
    0, 16, 32, 48, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512,
];
/// Points per axis of the table the shader reads.
const SIZE: usize = 33;
const FULL: f64 = 512.0;
/// Between picture code and the light the TV's colour table works in. Found by
/// matching patches by eye on an S95C; 1.6 and 2.0 fit clearly worse.
const EXPONENT: f64 = 1.8;
/// The display gamma the app layer is shown with, on top of its curve.
const UI_GAMMA: f64 = 2.2;
/// The app layer's fixed curve: picture code in, code shown.
const UI_CURVE: [(f64, f64); 14] = [
    (0.0, 0.0),
    (0.0312, 0.0127),
    (0.0625, 0.0337),
    (0.125, 0.0889),
    (0.1875, 0.1567),
    (0.25, 0.2346),
    (0.3125, 0.3247),
    (0.375, 0.4001),
    (0.4375, 0.4666),
    (0.5, 0.5283),
    (0.625, 0.6448),
    (0.75, 0.7546),
    (0.875, 0.875),
    (1.0, 1.0),
];

type Rgb = [i32; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColorSpace {
    Auto,
    /// No colour table at all.
    Native,
    /// Red, green and blue (0..=100, neutral 50) for red, green, blue, yellow,
    /// cyan and magenta.
    Custom([Rgb; 6]),
}

impl ColorSpace {
    /// From the TV's settings service. None for the modes whose processing is
    /// unknown.
    pub fn reported(mode: Option<i32>, custom: Option<[Rgb; 6]>) -> Option<Self> {
        match mode? {
            0 => Some(Self::Auto),
            1 => Some(Self::Native),
            4 => custom
                .filter(|colors| colors.iter().flatten().all(|v| (0..=100).contains(v)))
                .map(Self::Custom),
            _ => None,
        }
    }
}

/// The number of a TV's panel in its gamut file, from its model name, such as
/// QE65S95CATXXH. Only models whose processing is known.
pub fn panel_of(model: &str) -> Option<usize> {
    let size = model
        .split_once("S95C")
        .map(|(front, _)| front.trim_start_matches(|c: char| !c.is_ascii_digit()))?;
    match size {
        "55" => Some(16),
        "65" | "77" => Some(17),
        _ => None,
    }
}

/// Where the BT.709 table of a panel starts in WCR729.Bin, and its length.
pub fn gamut_range(panel: usize) -> (u64, usize) {
    ((GAMUT_HEADER + panel * 3 * GAMUT_BLOCK) as u64, GAMUT_BLOCK)
}

pub const GAMUT_HEADER: usize = 24;
const GAMUT_BLOCK: usize = (NODES * NODES * NODES + 1) * 4;
const GAMUT_MAGIC: u32 = 0xbab0_bab0;

/// The panel's gamut table out of the file's header and that panel's block.
/// None unless both look exactly as expected.
pub fn gamut_table(panel: usize, header: &[u8], block: &[u8]) -> Option<Vec<Rgb>> {
    let word = |bytes: &[u8]| Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?));
    if word(header)? != GAMUT_MAGIC
        || block.len() != GAMUT_BLOCK
        || word(block)? != (panel as u32) << 16
    {
        return None;
    }
    let part = |word: u32, shift: u32| ((word >> shift) & 1023) as i32 - 128;
    let table: Vec<Rgb> = block[4..]
        .chunks_exact(4)
        .filter_map(|bytes| word(bytes))
        .map(|word| [part(word, 20), part(word, 10), part(word, 0)])
        .collect();
    // Greys must stay grey, or this is not the table it should be.
    (0..NODES)
        .map(|at| table[at * (NODES * NODES + NODES + 1)])
        .all(|[r, g, b]| (g - r).abs() <= 2 && (b - r).abs() <= 2)
        .then_some(table)
}

/// What the six Custom colours add at every point of the TV's table: a blend
/// between eight corners (black, the six, white) on three nested cubes.
fn custom_delta(colors: &[Rgb; 6]) -> Vec<Rgb> {
    /// The corner of each colour: red 1, green 2, blue 4.
    const CORNER: [usize; 6] = [1, 2, 4, 3, 6, 5];
    const SHELLS: [(i32, i32, f64); 3] = [(0, 384, 1.0), (64, 320, 0.67), (128, 256, 0.33)];
    let corners = SHELLS.map(|(low, high, weight)| {
        let mut shell: [Rgb; 8] = std::array::from_fn(|corner| {
            std::array::from_fn(|axis| if corner >> axis & 1 == 1 { high } else { low })
        });
        for (color, corner) in colors.iter().zip(CORNER) {
            for (value, setting) in shell[corner].iter_mut().zip(color) {
                *value += (64.0 * weight * f64::from(4 * setting - 200) / 400.0).round() as i32;
            }
        }
        shell
    });
    let mut cube: Vec<Rgb> = Vec::with_capacity(NODES * NODES * NODES);
    let mut deltas = Vec::with_capacity(NODES * NODES * NODES);
    for index in 0..NODES * NODES * NODES {
        let node = [index / 289, index / 17 % 17, index % 17];
        let point: Rgb = node.map(|n| GRID[n]);
        let low = *node.iter().min().unwrap_or(&0);
        let high = *node.iter().max().unwrap_or(&0);
        let color: Rgb = if low == high {
            point
        } else if high <= 14 {
            let shell = if low >= 8 && high <= 12 {
                2
            } else if low >= 4 && high <= 13 {
                1
            } else {
                0
            };
            between_corners(&corners[shell], SHELLS[shell].0, SHELLS[shell].1, point)
        } else {
            // Beyond the outer cube the change grows with the brightest channel.
            let axis = if node[0] > 14 {
                0
            } else if node[1] > 14 {
                1
            } else {
                2
            };
            let scale = GRID[node[axis]];
            let mut edge = node;
            edge[axis] = 14;
            let mut from = point;
            from[axis] = 384;
            let edge = cube[edge[0] * 289 + edge[1] * 17 + edge[2]];
            std::array::from_fn(|c| point[c] + (edge[c] - from[c]) * scale / 384)
        }
        .map(|value| value.clamp(-128, 895));
        cube.push(color);
        deltas.push(std::array::from_fn(|c| color[c] - point[c]));
    }
    deltas
}

fn between_corners(corners: &[Rgb; 8], low: i32, high: i32, point: Rgb) -> Rgb {
    let span = i64::from(high - low);
    let mut upper = 0;
    let t: [i64; 3] = std::array::from_fn(|axis| {
        let t = i64::from(point[axis] - low);
        if t == span {
            upper |= 1 << axis;
            0
        } else {
            t
        }
    });
    std::array::from_fn(|c| {
        let p: [i64; 8] = std::array::from_fn(|corner| i64::from(corners[corner | upper][c]));
        let value = p[0]
            + (p[1] - p[0]) * t[0] / span
            + (p[2] - p[0]) * t[1] / span
            + (p[4] - p[0]) * t[2] / span
            + (p[3] - p[1] - p[2] + p[0]) * t[0] * t[1] / span.pow(2)
            + (p[6] - p[2] - p[4] + p[0]) * t[1] * t[2] / span.pow(2)
            + (p[5] - p[1] - p[4] + p[0]) * t[0] * t[2] / span.pow(2)
            + (p[7] - p[3] - p[5] - p[6] + p[1] + p[2] + p[4] - p[0]) * t[0] * t[1] * t[2]
                / span.pow(3);
        value as i32
    })
}

fn tv_table(gamut: &[Rgb], space: ColorSpace) -> Vec<Rgb> {
    match space {
        ColorSpace::Auto => gamut.to_vec(),
        ColorSpace::Native => (0..NODES * NODES * NODES)
            .map(|n| [GRID[n / 289], GRID[n / 17 % 17], GRID[n % 17]])
            .collect(),
        ColorSpace::Custom(colors) => gamut
            .iter()
            .zip(custom_delta(&colors))
            .map(|(base, delta)| std::array::from_fn(|c| base[c] + delta[c]))
            .collect(),
    }
}

/// One colour (0..1, light) through the TV's table, blended between four
/// points, which keeps greys grey.
fn through(table: &[Rgb], light: [f64; 3]) -> [f64; 3] {
    let mut node = [0; 3];
    let mut part = [0.0; 3];
    for axis in 0..3 {
        let at = light[axis] * FULL;
        let mut index = 0;
        while index < NODES - 2 && f64::from(GRID[index + 1]) <= at {
            index += 1;
        }
        node[axis] = index;
        part[axis] = (at - f64::from(GRID[index])) / f64::from(GRID[index + 1] - GRID[index]);
    }
    let mut order = [0, 1, 2];
    order.sort_by(|a, b| part[*b].total_cmp(&part[*a]).then(a.cmp(b)));
    let [first, second, third] = order.map(|axis| part[axis]);
    let mut color = [0.0; 3];
    for (step, weight) in [1.0 - first, first - second, second - third, third]
        .into_iter()
        .enumerate()
    {
        let point = table[node[0] * 289 + node[1] * 17 + node[2]];
        for c in 0..3 {
            color[c] += weight * f64::from(point[c]) / FULL;
        }
        if step < 3 {
            node[order[step]] += 1;
        }
    }
    color
}

/// The code the app layer needs to show `shown`.
fn before_ui_curve(shown: f64) -> f64 {
    let shown = shown.clamp(0.0, 1.0);
    UI_CURVE
        .windows(2)
        .find(|pair| shown <= pair[1].1)
        .map_or(1.0, |pair| {
            let [(x0, y0), (x1, y1)] = [pair[0], pair[1]];
            x0 + (shown - y0) / (y1 - y0) * (x1 - x0)
        })
}

/// The share of a colour's light that red, green and blue carry.
const LUMA: [f64; 3] = [0.23, 0.70, 0.07];

fn luma(light: [f64; 3]) -> f64 {
    light[0] * LUMA[0] + light[1] * LUMA[1] + light[2] * LUMA[2]
}

/// How far `value` is from `from` to `to`, 0..1.
fn ramp(value: f64, from: f64, to: f64) -> f64 {
    ((value - from) / (to - from)).clamp(0.0, 1.0)
}

fn smooth(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

fn largest(color: [f64; 3]) -> f64 {
    color[0].max(color[1]).max(color[2])
}

fn smallest(color: [f64; 3]) -> f64 {
    color[0].min(color[1]).min(color[2])
}

/// How close a colour is to each full-strength one: red, green, blue, yellow,
/// cyan, magenta. 1 at that colour, next to nothing in muted ones.
fn corner_weights([r, g, b]: [f64; 3]) -> [f64; 6] {
    [
        r - g.max(b),
        g - r.max(b),
        b - r.max(g),
        r.min(g) - b,
        g.min(b) - r,
        r.min(b) - g,
    ]
    .map(|weight| weight.max(0.0).powi(4))
}

const CORNERS: [[f64; 3]; 6] = [
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, 1.0],
    [1.0, 1.0, 0.0],
    [0.0, 1.0, 1.0],
    [1.0, 0.0, 1.0],
];
/// The app light that matches the full-strength colours, before the last
/// steps of `Tuned::light`.
const CORNER_LIGHT: [[f64; 3]; 6] = [
    [0.7229855, 0.0593696, 0.0133068],
    [0.2160395, 0.8404516, 0.0693084],
    [0.0022163, 0.0198287, 0.9062834],
    [0.9797078, 0.9898934, 0.0783786],
    [0.2236782, 0.8647796, 0.9594790],
    [0.7019948, 0.0860083, 0.8031819],
];
/// The settings the curve below was matched at, by eye, on an S95C: these
/// Custom colours and BT.1886 with a step of -1.
const TUNED_COLORS: [Rgb; 6] = [
    [81, 65, 55],
    [65, 65, 58],
    [50, 54, 84],
    [57, 68, 52],
    [50, 50, 50],
    [76, 58, 70],
];
pub const TUNED_GAMMA: f64 = 2.44;

/// What the app draws to match the TV's video at the settings it was tuned at.
struct Tuned {
    table: Vec<Rgb>,
    corners: [[f64; 3]; 6],
}

impl Tuned {
    fn new(gamut: &[Rgb]) -> Self {
        let mut tuned = Self {
            table: tv_table(gamut, ColorSpace::Custom(TUNED_COLORS)),
            corners: [[0.0; 3]; 6],
        };
        tuned.corners = std::array::from_fn(|n| {
            let light = tuned.calculated(CORNERS[n]);
            std::array::from_fn(|c| CORNER_LIGHT[n][c] - light[c])
        });
        tuned
    }

    /// The light the TV's arithmetic gives, with the small changes that hold
    /// for whole groups of colours.
    fn calculated(&self, color: [f64; 3]) -> [f64; 3] {
        let [r, g, b] = color;
        let mut light = shown(&self.table, color)
            .map(|c| (0.96 + 0.04 * smooth(ramp(c, 0.84, 1.0))) * c.powf(TUNED_GAMMA));
        let level = luma(light);
        light = light.map(|l| level + (l - level) * 0.97);

        let red = ramp(r - g.max(b), 0.0, 0.45);
        let green = ramp(g - r.max(b), 0.25, 0.45);
        let cyan = ramp(g.min(b) - r, 0.0, 0.45);
        let brighter =
            0.0654877 * (b - g) + 0.031152 * red + 0.0102644 * green - 0.0068451 * cyan;
        light = light.map(|l| l * (1.0 + brighter.clamp(-0.06, 0.06)));

        let pink = ramp(r.min(b) - g, 0.0, 0.25);
        let coral = ramp(b - g, -0.12, -0.04) * ramp(r, 0.7, 1.0);
        let warm = ramp(r - g.max(b), 0.0, 0.2) * pink.max(coral);
        let cool = (b - r.min(g)).clamp(0.0, 0.5);
        let paler = (0.0371872 * warm + 0.0582895 * cool).clamp(-0.08, 0.08);
        let level = luma(light);
        light = light.map(|l| level + (l - level) * (1.0 - paler));
        light[0] *=
            1.0 + 0.0006959 * ramp(r - g.max(b), 0.0, 0.19) * (1.0 - ramp(b - g, 0.0, 0.2));
        light
    }

    /// The app's code for a picture colour.
    fn code(&self, color: [f64; 3]) -> [f64; 3] {
        let [r, g, b] = color;
        let (high, low) = (largest(color), smallest(color));
        let weights = corner_weights(color);
        let mut light = self.calculated(color);
        for (weight, corner) in weights.iter().zip(&self.corners) {
            for (light, change) in light.iter_mut().zip(corner) {
                *light += weight * change;
            }
        }
        light = light.map(|l| l.clamp(0.0, 1.0));

        // Any colour, but no grey, gets a little less red and green light.
        let colored = ramp(high - low, 0.0, 0.15);
        light[0] *= 1.0 - 0.02 * colored;
        let before = luma(light);
        light[1] *= 1.0 - 0.013 * colored;
        let after = luma(light);
        let level = if after > 0.0 { 1.0 + 0.6 * (before / after - 1.0) } else { 1.0 };
        let dark = ramp(high - low, 0.15, 0.39)
            * ramp(r.max(b) - g, 0.0, 0.40)
            * ramp(1.0 - high, 0.0, 0.2);
        light = light.map(|l| (l * level * (1.0 + 0.018 * dark)).clamp(0.0, 1.0));

        let red = ramp(r - low, 0.0, 0.5) * ramp(r - g.max(b), 0.0, 0.15);
        let skin = ramp((r - g).min(g - b), 0.05, 0.10);
        let level = (1.0 + (0.45 * (high - 0.77)).min(0.0) * red) * (1.0 - 0.008 * skin);
        light = light.map(|l| l * level);
        light[1] *= 1.0 - 0.018 * skin;
        light.map(|l| before_ui_curve(l.clamp(0.0, 1.0).powf(1.0 / UI_GAMMA)))
    }

    /// The picture colour that looks at the tuned settings as `wanted` does,
    /// starting from `color` and staying near it where none does exactly. Also the
    /// middle of the last steps: far from the tuned settings the search can end
    /// swinging between two that are equally near.
    fn counterpart(&self, color: [f64; 3], wanted: [f64; 3]) -> ([f64; 3], [f64; 3]) {
        const ROUNDS: usize = 50;
        const LAST: usize = 12;
        const STEP: f64 = 1e-3;
        const HOLD: f64 = 0.08;
        let mut found = color;
        let mut middle = [0.0; 3];
        for round in 0..ROUNDS {
            let now = shown(&self.table, found);
            let slope: [[f64; 3]; 3] = std::array::from_fn(|axis| {
                let mut near = found;
                near[axis] = (near[axis] + STEP).min(1.001);
                let near = shown(&self.table, near);
                std::array::from_fn(|c| (near[c] - now[c]) / STEP)
            });
            let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            let left = std::array::from_fn(|c| wanted[c] - now[c]);
            let matrix: [[f64; 3]; 3] = std::array::from_fn(|row| {
                std::array::from_fn(|column| {
                    dot(slope[row], slope[column]) + if row == column { HOLD } else { 0.0 }
                })
            });
            let side =
                std::array::from_fn(|row| dot(slope[row], left) - HOLD * (found[row] - color[row]));
            let step = solve(matrix, side);
            let next: [f64; 3] = std::array::from_fn(|c| (found[c] + 0.7 * step[c]).clamp(0.0, 1.0));
            let moved = largest(std::array::from_fn(|c| (next[c] - found[c]).abs()));
            found = next;
            if moved < 1e-6 {
                return (found, found);
            }
            if round >= ROUNDS - LAST {
                for c in 0..3 {
                    middle[c] += found[c] / LAST as f64;
                }
            }
        }
        (found, middle)
    }
}

fn solve(m: [[f64; 3]; 3], side: [f64; 3]) -> [f64; 3] {
    let determinant = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let whole = determinant(m);
    std::array::from_fn(|column| {
        let mut with = m;
        for row in 0..3 {
            with[row][column] = side[row];
        }
        determinant(with) / whole
    })
}

/// What the TV's table makes of a picture code. Greys stay as they are.
fn shown(table: &[Rgb], color: [f64; 3]) -> [f64; 3] {
    if color[0] == color[1] && color[0] == color[2] {
        return color;
    }
    through(table, color.map(|c| c.clamp(0.0, 1.0).powf(EXPONENT)))
        .map(|c| c.clamp(0.0, 1.0).powf(1.0 / EXPONENT))
}

/// How a gamma other than the tuned one changes a code: measured on greys at
/// steps of +2 and -3, where it moves light tones more than an exponent would,
/// and white too. Natural logarithm per share of change of the gamma.
const GAMMA_CODES: [f64; 9] = [
    0.1254902, 0.2509804, 0.3764706, 0.5019608, 0.6274510, 0.7529412, 0.8784314, 0.9411765, 1.0,
];
const LOWER_GAMMA: [f64; 9] = [
    -2.0331749, -1.6670466, -1.1468882, -0.8957691, -0.6884711, -0.5177576, -0.2912627, -0.1762206,
    -0.0910751,
];
const HIGHER_GAMMA: [f64; 9] = [
    -2.0399611, -1.2976399, -1.0209792, -0.8138050, -0.5390699, -0.3655707, -0.1995866, -0.2950946,
    -0.2382640,
];

/// `change` is the TV's gamma over the tuned one, minus 1.
fn with_gamma(code: f64, change: f64) -> f64 {
    let table = if change < 0.0 { &LOWER_GAMMA } else { &HIGHER_GAMMA };
    let strength = if code < GAMMA_CODES[0] {
        table[0] / GAMMA_CODES[0].ln() * code.max(1e-5).ln()
    } else {
        let at = GAMMA_CODES[1..8].partition_point(|known| *known <= code);
        let part = ramp(code, GAMMA_CODES[at], GAMMA_CODES[at + 1]);
        table[at] + part * (table[at + 1] - table[at])
    };
    (code * (change * strength).exp()).clamp(0.0, 1.0)
}

/// The gamma steps the full-strength colours were matched at, as `change`.
const STEP_PLUS_2: f64 = 0.909 / 1.046 - 1.0;
const STEP_MINUS_3: f64 = 1.137 / 1.046 - 1.0;
/// What full-strength colours still need there, in steps of 255.
const PURE_PLUS_2: [[f64; 3]; 6] = [
    [5.0395, -8.8430, -14.1606],
    [0.0; 3],
    [-11.6510, -3.3073, -9.5132],
    [2.8913, 1.7232, 5.2243],
    [7.8321, 11.0003, 0.3824],
    [0.0; 3],
];
const PURE_MINUS_3: [[f64; 3]; 6] = [
    [-5.8348, 0.6592, 4.4681],
    [0.0; 3],
    [0.0; 3],
    [-0.6493, -11.6976, -0.7803],
    [0.0; 3],
    [0.0; 3],
];
/// And reds of medium strength at -3.
const MEDIUM_RED: [f64; 3] = [-1.0, 3.0, 4.0];

/// Everything the table is computed from.
struct Match {
    tuned: Tuned,
    table: Vec<Rgb>,
    native: bool,
    change: f64,
    /// Whether to add what photos and the eye still found. Off only in tests.
    fine: bool,
}

impl Match {
    fn new(gamut: &[Rgb], space: ColorSpace, video_gamma: f64) -> Self {
        let change = video_gamma / TUNED_GAMMA - 1.0;
        Self {
            tuned: Tuned::new(gamut),
            table: tv_table(gamut, space),
            native: space == ColorSpace::Native,
            change: if change.abs() < 1e-6 { 0.0 } else { change },
            fine: true,
        }
    }

    /// What the app must draw for a picture colour (0..1) to look as it does
    /// on the TV's video plane: find the colour that looks the same at the
    /// tuned settings, and take what was matched for that one.
    fn look(&self, color: [f64; 3]) -> [f64; 3] {
        let mut code = self.at_gamma(color, self.change);
        if self.native {
            // Without a colour table strong colours look right untouched from
            // a gamma step of 0 up, but not yet at -1.
            const STEP_0: f64 = 1.0 / 1.046 - 1.0;
            let strong = smooth(ramp(largest(color) - smallest(color), 0.30, 0.45))
                * (self.change / STEP_0).clamp(0.0, 1.0);
            if strong > 0.0 {
                let there = self.at_gamma(color, STEP_0);
                for c in 0..3 {
                    code[c] += strong * (color[c] - there[c]);
                }
            }
        }
        code.map(|c| c.clamp(0.0, 1.0))
    }

    fn at_gamma(&self, color: [f64; 3], change: f64) -> [f64; 3] {
        let mut wanted = shown(&self.table, color);
        if change != 0.0 {
            wanted = wanted.map(|c| with_gamma(c, change));
        }
        if color[0] == color[1] && color[0] == color[2] {
            return self.tuned.code(wanted);
        }
        let (found, middle) = self.tuned.counterpart(color, wanted);
        let reached = shown(&self.tuned.table, found);
        // Found at the tuned settings, so it belongs to the colour that looks the same
        // there, and follows when the TV's settings change.
        let mut code = self.tuned.code(found);
        if self.fine {
            let (from, to) = (self.tuned.code(middle), self.tuned.code(measured(middle)));
            let change = dark_change(middle);
            for c in 0..3 {
                code[c] += to[c] - from[c] + change[c];
            }
        }
        for c in 0..3 {
            code[c] += wanted[c] - reached[c];
        }
        if change == 0.0 {
            return code;
        }
        let (pure, share) = if change < 0.0 {
            (&PURE_PLUS_2, change / STEP_PLUS_2)
        } else {
            (&PURE_MINUS_3, change / STEP_MINUS_3)
        };
        for (weight, extra) in corner_weights(color).iter().zip(pure) {
            for c in 0..3 {
                code[c] += share * weight * extra[c] / 255.0;
            }
        }
        if change > 0.0 {
            let [r, g, b] = color;
            let red = (r - g.max(b)).clamp(0.0, 1.0);
            let medium = 4.0 * red * (1.0 - red) * (1.0 - ramp((g - b).abs(), 0.0, 0.09));
            for c in 0..3 {
                code[c] += share * medium * MEDIUM_RED[c] / 255.0;
            }
        }
        code
    }
}

/// How bright a picture code is, for the two corrections below.
fn level([r, g, b]: [f64; 3]) -> f64 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn recolored(color: [f64; 3], brightness: f64, strength: f64) -> [f64; 3] {
    let level = level(color);
    color.map(|c| (brightness * (level + strength * (c - level))).clamp(0.0, 1.0))
}

/// A picture colour, changed by what the app layer beside the TV's video still
/// showed at the tuned settings, in photos and by eye. Warm colours: dark muted
/// ones came out up to 4 % too dark, most slightly too strong. The pure ones were
/// right at full strength, where they had been matched, but not below: blue too
/// bright, magenta with too much red, cyan with too little. The rest was right,
/// and greys stay as they are.
fn measured(color: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = color;
    let high = largest(color);
    if high <= 0.0 {
        return color;
    }
    // Measured at 110, 191 and 255 of 255.
    let medium = smooth(ramp(high, 0.43, 0.75));
    let full = smooth(ramp(high, 0.75, 1.0));

    let strength = (high - smallest(color)) / high;
    let pure = ramp(strength, 0.65, 0.95);
    let muted = smooth(ramp(strength, 0.1, 0.4)) * (1.0 - pure);
    let dark = 1.0 - ramp(level(color), 0.30, 0.72);
    let warm = smooth(ramp((r - b) / high, 0.1, 0.35));
    // Very dark, brown needed nothing, and navy and purple were slightly too strong.
    let brown = ramp(high, 0.235, 0.42);
    let very_dark = 1.0 - ramp(high, 0.3, 0.5);
    let blueish = muted * smooth(ramp((b - g) / high, 0.1, 0.35));
    let cool = blueish * very_dark;
    let light_blue = blueish - cool;
    // Light pink was slightly too bright, most of all its red.
    let pink = smooth(ramp((b - g) / high, 0.0, 0.08))
        * smooth(ramp((r - g) / high, 0.1, 0.25))
        * ramp(high, 0.5, 0.85)
        * (1.0 - pure);
    // Muted greens were slightly too strong, and dark ones too bright.
    let green = muted * smooth(ramp((g - r.max(b)) / high, 0.1, 0.3));
    let mut out = recolored(
        color,
        1.0 + warm * (0.037 * dark * muted * brown - 0.007 * pure * medium) + 0.02 * cool
            + (0.012 - 0.022 * dark) * green
            + 0.012 * light_blue
            - 0.005 * pink,
        1.0 - 0.02 * warm * (1.0 - pure * (1.0 - medium)) - 0.075 * cool - 0.05 * green - 0.04 * light_blue - 0.01 * pink,
    );
    // Skin in shadow was slightly too pink.
    let skin = warm * dark * brown * (1.0 - smooth(ramp(strength, 0.4, 0.55)));
    out[1] *= 1.0 + 0.011 * skin;
    out[2] *= 1.0 - 0.015 * skin;
    let near = |distance: f64| (distance / high).max(0.0).powi(3);
    out[2] *= 1.0 - 0.037 * (1.0 - full) * near(b - r.max(g));
    out[0] *= 1.0 - (0.035 - 0.009 * medium) * (1.0 - full) * near(r.min(b) - g);
    out[0] += high * (0.25 * medium - 0.17 * full) * near(g.min(b) - r);
    out
}

/// Dark pure colours looked grey beside the video: the parts that should be nearly
/// off were too high, the more so the darker the colour. No picture colour can
/// lower those, so the app layer's code is changed. Measured on photos, blue and magenta picked by eye.
fn dark_change(color: [f64; 3]) -> [f64; 3] {
    // Of 255, for red, green, blue, cyan, magenta and yellow.
    const AT_60: [[f64; 3]; 6] = [
        [-2.1, -12.4, -9.8],
        [-3.9, -1.2, -7.3],
        [-6.4, -7.3, 0.3],
        [-2.5, -0.4, -0.5],
        [-0.7, -6.9, -1.6],
        [-1.9, -2.4, -11.7],
    ];
    const AT_110: [[f64; 3]; 6] = [
        [1.0, -3.9, -2.9],
        [-1.9, -2.2, -5.4],
        [-8.4, -5.8, -0.1],
        [0.4, 0.3, -0.2],
        [-0.2, -6.7, -0.1],
        [-0.1, -1.1, -3.4],
    ];
    dark_steps(color, &AT_60, &AT_110)
}

/// Steps of 255 for dark pure colours, from what red, green, blue, cyan, magenta and
/// yellow need at 60 and at 110. Nothing from 191 up, and for muted colours.
fn dark_steps(
    color: [f64; 3],
    at_60_table: &[[f64; 3]; 6],
    at_110_table: &[[f64; 3]; 6],
) -> [f64; 3] {
    let high = largest(color);
    if high <= 0.0 {
        return [0.0; 3];
    }
    let pure = ramp((high - smallest(color)) / high, 0.65, 0.95);
    let near_110 = ramp(high * 255.0, 60.0, 110.0);
    let (at_60, at_110) = (
        pure * (1.0 - near_110) * (high * 255.0 / 60.0).min(1.0),
        pure * near_110 * (1.0 - ramp(high * 255.0, 110.0, 191.0)),
    );
    // How much of each of the six the colour is made of.
    let [r, g, b] = color;
    let parts = [r - g.max(b), g - r.max(b), b - r.max(g), g.min(b) - r, r.min(b) - g, r.min(g) - b];
    std::array::from_fn(|c| {
        let sum = |table: &[[f64; 3]; 6]| -> f64 {
            parts.iter().zip(table).map(|(part, change)| part.max(0.0) / high * change[c]).sum()
        };
        (at_60 * sum(at_60_table) + at_110 * sum(at_110_table)) / 255.0
    })
}

/// What dark pure colours on the second plane still need after `weaker`: red, green
/// and yellow came out too dark and too strong. Measured against the app layer.
fn second_plane_change(color: [f64; 3]) -> [f64; 3] {
    const AT_60: [[f64; 3]; 6] =
        [[2.2, 1.2, -0.5], [1.6, 2.4, 0.9], [0.0; 3], [0.0; 3], [-0.5, 0.2, 0.5], [1.3, 1.6, 1.4]];
    const AT_110: [[f64; 3]; 6] =
        [[0.0, 1.0, 0.0], [2.4, 1.1, 2.7], [0.0; 3], [0.4, -0.3, 0.0], [0.0; 3], [2.5, 2.7, 5.2]];
    let pure = dark_steps(color, &AT_60, &AT_110);
    let soft = soft_change(color);
    std::array::from_fn(|c| pure[c] + soft[c])
}

/// The same for two soft colours, picked by eye: the green of leaves in the
/// dark (50, 70, 45) and a bright pink (228, 171, 190).
fn soft_change(color: [f64; 3]) -> [f64; 3] {
    const LEAVES: [f64; 3] = [-1.0, 0.3, 0.6];
    const PINK: [f64; 3] = [-2.0, -3.0, -2.0];
    let high = largest(color);
    if high <= 0.0 {
        return [0.0; 3];
    }
    let [r, g, b] = color;
    let (strength, code) = ((high - smallest(color)) / high, high * 255.0);
    let leaves = smooth(ramp((g - r.max(b)) / high, 0.05, 0.25))
        * smooth(ramp(strength, 0.1, 0.35))
        * (1.0 - ramp(strength, 0.45, 0.65))
        * (code / 70.0).min(1.0)
        * (1.0 - ramp(code, 80.0, 150.0));
    let pink = smooth(ramp((r.min(b) - g) / high, 0.0, 0.08))
        * (1.0 - ramp(strength, 0.35, 0.65))
        * ramp(code, 180.0, 225.0);
    std::array::from_fn(|c| (leaves * LEAVES[c] + pink * PINK[c]) / 255.0)
}

/// A colour for the second video plane, which shows colours stronger than the
/// main one. Measured the same way.
fn weaker(color: [f64; 3]) -> [f64; 3] {
    let spread = largest(color) - smallest(color);
    let strength = 0.885 - 0.06 * smooth(ramp(spread, 0.28, 0.42));
    recolored(color, 1.0 + 0.012 * ramp(spread, 0.0, 0.15), strength)
}

/// The change of every colour, for the shader: SIZE points per axis, red
/// fastest, 10 bits per channel around 512.
#[derive(Clone, Debug, PartialEq)]
pub struct TvLook {
    pub size: u32,
    pub scale: f32,
    pub texels: Vec<u32>,
}

impl TvLook {
    /// None when the change is too small to see.
    pub fn new(gamut: &[Rgb], space: ColorSpace, video_gamma: f64) -> Option<Self> {
        let matching = Match::new(gamut, space, video_gamma);
        Self::from_colors(|color| matching.look(color))
    }

    /// For our pictures on the TV's second video plane. The TV applies the gamma
    /// and the contrast there, but no colour space, and shows colours stronger.
    pub fn for_second_plane(gamut: &[Rgb], space: ColorSpace) -> Option<Self> {
        const STEPS: usize = 1020;
        let matching = Match::new(gamut, space, TUNED_GAMMA);
        // The table's own brightness curve is the app layer's, so back through it.
        let greys: Vec<[f64; 3]> =
            (0..=STEPS).map(|n| matching.look([n as f64 / STEPS as f64; 3])).collect();
        let grey_of = |code: f64, c: usize| {
            let next = greys.partition_point(|grey| grey[c] < code);
            if next == 0 || next > STEPS {
                return if next == 0 { 0.0 } else { 1.0 };
            }
            let (from, to) = (greys[next - 1][c], greys[next][c]);
            ((next - 1) as f64 + (code - from) / (to - from)) / STEPS as f64
        };
        Self::from_colors(|color| {
            let code = matching.look(color);
            let out = weaker(std::array::from_fn(|c| grey_of(code[c], c)));
            let change = second_plane_change(color);
            std::array::from_fn(|c| (out[c] + change[c]).clamp(0.0, 1.0))
        })
    }

    /// The same with the TV's colour space unknown, or left alone.
    fn second_plane_only() -> Option<Self> {
        Self::from_colors(weaker)
    }

    fn from_colors(look: impl Fn([f64; 3]) -> [f64; 3]) -> Option<Self> {
        let last = (SIZE - 1) as f64;
        let mut changes = Vec::with_capacity(SIZE * SIZE * SIZE);
        for index in 0..SIZE * SIZE * SIZE {
            let color =
                [index % SIZE, index / SIZE % SIZE, index / SIZE / SIZE].map(|n| n as f64 / last);
            let out = look(color);
            changes.push([out[0] - color[0], out[1] - color[1], out[2] - color[2]]);
        }
        balance_around_greys(&mut changes);
        let largest = changes.iter().flatten().fold(0f64, |big, c| big.max(c.abs()));
        if largest < 1.0 / 2048.0 {
            return None;
        }
        let scale = largest * 1023.0 / 511.0;
        let texels = changes
            .iter()
            .map(|change| {
                let [r, g, b] = change.map(|c| ((c / scale * 1023.0).round() + 512.0) as u32);
                r | g << 10 | b << 20 | 3 << 30
            })
            .collect();
        Some(Self {
            size: SIZE as u32,
            scale: scale as f32,
            texels,
        })
    }
}

/// A grey between two of the table's greys is also mixed from the six colours
/// around them, and what those have too much of one channel would tint it.
/// Takes that off them, a fraction of an 8-bit step each.
fn balance_around_greys(changes: &mut [[f64; 3]]) {
    let tint = |change: [f64; 3]| {
        let mean = change.iter().sum::<f64>() / 3.0;
        change.map(|c| c - mean)
    };
    let at = |[r, g, b]: [usize; 3]| (b * SIZE + g) * SIZE + r;
    for n in 0..SIZE - 1 {
        let (from, to) = (tint(changes[at([n; 3])]), tint(changes[at([n + 1; 3])]));
        for channels_up in [1, 2] {
            // One channel above the darker grey, or one below the brighter.
            let three: [usize; 3] = std::array::from_fn(|channel| {
                at(std::array::from_fn(|c| n + usize::from((c == channel) == (channels_up == 1))))
            });
            let near = channels_up as f64 / 3.0;
            let sum = tint(std::array::from_fn(|c| three.iter().map(|&i| changes[i][c]).sum()));
            for i in three {
                for c in 0..3 {
                    changes[i][c] -= sum[c] / 3.0 - (from[c] + (to[c] - from[c]) * near);
                }
            }
        }
    }
}

static LOOK: Mutex<(u32, Option<Arc<TvLook>>)> = Mutex::new((0, None));

/// The same for the second video plane, see `TvLook::for_second_plane`.
static SECOND_PLANE: Mutex<(u32, Option<Arc<TvLook>>)> = Mutex::new((0, None));

pub fn offer_for_second_plane(look: Option<TvLook>) {
    let mut slot = SECOND_PLANE.lock().unwrap_or_else(PoisonError::into_inner);
    slot.0 += 1;
    slot.1 = look.map(Arc::new);
}

/// With `match_tv` off, or the TV's colour space unknown, only what the plane needs.
pub(crate) fn for_second_plane(match_tv: bool) -> (u32, Option<Arc<TvLook>>) {
    static ALONE: LazyLock<Option<Arc<TvLook>>> =
        LazyLock::new(|| TvLook::second_plane_only().map(Arc::new));
    if SECOND_PLANE_AS_IS.load(Ordering::Relaxed) {
        return (0, None);
    }
    let slot = SECOND_PLANE.lock().unwrap_or_else(PoisonError::into_inner);
    match &slot.1 {
        Some(look) if match_tv => (slot.0, Some(look.clone())),
        _ => (u32::MAX, ALONE.clone()),
    }
}

/// Colours to draw over the second plane, to compare the two by eye. A test, set
/// from the log page: position and size in the window's pixels, then 0..1.
pub(crate) type Patch = ([i32; 4], [f32; 3]);
static PATCHES: Mutex<(u32, Vec<Patch>)> = Mutex::new((0, Vec::new()));
static SECOND_PLANE_AS_IS: AtomicBool = AtomicBool::new(false);

/// `x,y,w,h,r,g,b;...` with colours 0..255. Returns how many were understood.
pub fn set_patches(text: &str) -> usize {
    let patches: Vec<Patch> = text
        .split(';')
        .filter_map(|patch| {
            let v: Vec<f32> = patch.split(',').filter_map(|n| n.trim().parse().ok()).collect();
            let [x, y, w, h, r, g, b] = v.try_into().ok()?;
            Some(([x, y, w, h].map(|n: f32| n as i32), [r, g, b].map(|c| c / 255.0)))
        })
        .collect();
    let count = patches.len();
    let mut slot = PATCHES.lock().unwrap_or_else(PoisonError::into_inner);
    *slot = (slot.0 + 1, patches);
    count
}

pub(crate) fn patches() -> (u32, Vec<Patch>) {
    PATCHES.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// A test: leaves our colour table for the second plane out.
pub fn leave_second_plane_as_is(as_is: bool) {
    SECOND_PLANE_AS_IS.store(as_is, Ordering::Relaxed);
}

/// Hands the table over; a running video takes it at its next picture.
pub fn offer(look: Option<TvLook>) {
    let mut slot = LOOK.lock().unwrap_or_else(PoisonError::into_inner);
    slot.0 += 1;
    slot.1 = look.map(Arc::new);
}

/// The table for the setting, with a key that differs whenever it does. HDR
/// video goes through other processing on the TV, so it gets none.
pub(crate) fn wanted(setting: Option<&str>, hdr: bool) -> (u32, Option<Arc<TvLook>>) {
    if setting != Some("on") || hdr {
        return (0, None);
    }
    let slot = LOOK.lock().unwrap_or_else(PoisonError::into_inner);
    match &slot.1 {
        Some(look) => (slot.0, Some(look.clone())),
        None => (0, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLORS: [Rgb; 6] = TUNED_COLORS;

    fn unchanged() -> Vec<Rgb> {
        (0..NODES * NODES * NODES)
            .map(|n| [GRID[n / 289], GRID[n / 17 % 17], GRID[n % 17]])
            .collect()
    }

    fn at(table: &[Rgb], point: Rgb) -> Rgb {
        let [r, g, b] = point.map(|v| GRID.iter().position(|g| *g == v).unwrap());
        table[r * 289 + g * 17 + b]
    }

    /// The shader's arithmetic, for one premultiplied 8-bit pixel.
    fn shade(look: &TvLook, pixel: [f64; 4]) -> [f64; 4] {
        let [r, g, b, a] = pixel;
        if a <= 0.0 {
            return pixel;
        }
        let color = [r, g, b].map(|c| (c / a).clamp(0.0, 1.0));
        let last = f64::from(look.size - 1);
        let size = look.size as usize;
        let place = color.map(|c| ((c * last) as usize).min(size - 2));
        let part: [f64; 3] = std::array::from_fn(|n| color[n] * last - place[n] as f64);
        let mut stored = [0.0; 3];
        for corner in 0..8 {
            let mut weight = 1.0;
            let mut node = place;
            for axis in 0..3 {
                let up = corner >> axis & 1;
                weight *= if up == 1 { part[axis] } else { 1.0 - part[axis] };
                node[axis] += up;
            }
            let texel = look.texels[(node[2] * size + node[1]) * size + node[0]];
            for (c, value) in stored.iter_mut().enumerate() {
                *value += weight * f64::from(texel >> (10 * c) & 1023) / 1023.0;
            }
        }
        let out: [f64; 3] = std::array::from_fn(|c| {
            let change = (stored[c] - 512.0 / 1023.0) * f64::from(look.scale);
            (color[c] + change).clamp(0.0, 1.0) * a
        });
        [out[0], out[1], out[2], a]
    }

    #[test]
    fn custom_colours_match_the_tv_library() {
        let table = tv_table(&unchanged(), ColorSpace::Custom(COLORS));
        for (point, wanted) in [
            ([512, 0, 0], [538, 13, 4]),
            ([0, 512, 0], [13, 525, 6]),
            ([0, 0, 512], [0, 4, 541]),
            ([384, 384, 0], [388, 396, 1]),
            ([256, 128, 64], [263, 133, 65]),
            ([320, 192, 160], [328, 198, 163]),
            ([32, 0, 160], [33, 1, 169]),
            ([448, 320, 256], [453, 325, 258]),
        ] {
            assert_eq!(at(&table, point), wanted, "{point:?}");
        }
    }

    /// Needs a copy of the TV's WCR729.Bin, which is Samsung's and not here.
    #[test]
    fn whole_look_matches_the_reference() {
        let Some(file) = std::env::var_os("FLUXA_WCR").and_then(|path| std::fs::read(path).ok())
        else {
            return;
        };
        let (from, length) = gamut_range(17);
        let from = from as usize;
        let gamut =
            gamut_table(17, &file[..GAMUT_HEADER], &file[from..from + length]).expect("a table");
        let table = tv_table(&gamut, ColorSpace::Custom(COLORS));
        assert_eq!(at(&gamut, [512, 0, 0]), [367, 50, 21]);
        assert_eq!(at(&table, [512, 0, 0]), [393, 63, 25]);
        assert_eq!(at(&table, [320, 192, 160]), [287, 200, 167]);
        // Computed separately with the same formula, in planes2/refs.py.
        let cases: [(ColorSpace, i32, &[(Rgb, Rgb)]); 8] = [
            (ColorSpace::Custom(TUNED_COLORS), -1, &TUNED),
            (ColorSpace::Custom(TUNED_COLORS), 2, &P2),
            (ColorSpace::Custom(TUNED_COLORS), -3, &M3),
            (ColorSpace::Custom(TUNED_COLORS), 0, &Z),
            (ColorSpace::Auto, -1, &AUTO),
            (ColorSpace::Auto, 2, &AUTO2),
            (ColorSpace::Native, 0, &NAT0),
            (ColorSpace::Native, -1, &NATM),
        ];
        for (space, step, colors) in cases {
            // The reference is the calculated curve, before the fine tuning.
            let mut matching = Match::new(&gamut, space, gamma(step));
            matching.fine = false;
            let look = TvLook::from_colors(|color| matching.look(color)).expect("a look");
            for (color, wanted) in colors {
                let [r, g, b] = color.map(|c| f64::from(c) / 255.0);
                let exact = matching.look([r, g, b]).map(|c| c * 255.0);
                let out = shade(&look, [r, g, b, 1.0]).map(|c| c * 255.0);
                for c in 0..3 {
                    let wanted = f64::from(wanted[c]);
                    assert!((exact[c] - wanted).abs() <= 0.6, "{space:?} {step}: {color:?} -> {exact:?}");
                    assert!((out[c] - wanted).abs() <= 1.5, "{space:?} {step}: {color:?} -> {out:?}");
                }
                // Half-transparent: the same colour, premultiplied.
                let half = shade(&look, [r / 2.0, g / 2.0, b / 2.0, 0.5]);
                for c in 0..3 {
                    assert!((half[c] / half[3] * 255.0 - out[c]).abs() <= 0.1, "{color:?} -> {half:?}");
                }
            }
            assert_eq!(shade(&look, [0.0; 4]), [0.0; 4]);
            assert_eq!(matching.look([0.0; 3]), [0.0; 3]);
            greys_follow_the_curve(&look, greys(step));
        }
        fine_tuning_follows_the_settings(&gamut);
    }

    /// At the tuned settings the fine tuning is exactly what was measured. At others
    /// it is that of the colour that looks the same, and never jumps.
    fn fine_tuning_follows_the_settings(gamut: &[Rgb]) {
        let steps = [0.0, 0.12, 0.235, 0.33, 0.43, 0.6, 0.75, 0.9, 1.0];
        let look = |space, step| {
            let with = Match::new(gamut, space, gamma(step));
            let mut without = Match::new(gamut, space, gamma(step));
            without.fine = false;
            (with, without)
        };
        let (with, without) = look(ColorSpace::Custom(TUNED_COLORS), -1);
        for n in 0..steps.len().pow(3) {
            let color = [n / 81, n / 9 % 9, n % 9].map(|n| steps[n]);
            let out = with.look(color);
            let (base, change) = (without.look(measured(color)), dark_change(color));
            for c in 0..3 {
                let wanted = (base[c] + change[c]).clamp(0.0, 1.0);
                assert!((out[c] - wanted).abs() < 0.02 / 255.0, "{color:?} -> {out:?}, {wanted}");
            }
        }
        for (space, step) in [(ColorSpace::Auto, 0), (ColorSpace::Native, -1), (ColorSpace::Native, 2), (ColorSpace::Custom(TUNED_COLORS), 3)] {
            let (with, without) = look(space, step);
            for grey in steps {
                assert_eq!(with.look([grey; 3]), without.look([grey; 3]));
            }
            for hue in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0, 0.0], [0.0, 1.0, 1.0], [1.0, 0.0, 1.0], [1.0, 0.7, 0.55]] {
                let fine = |n: i32| -> [f64; 3] {
                    let color = hue.map(|c| c * f64::from(n) / 255.0);
                    let (with, without) = (with.look(color), without.look(color));
                    std::array::from_fn(|c| (with[c] - without[c]) * 255.0)
                };
                let mut last = fine(0);
                // As far apart as the shader table's points.
                for n in (8..=255).step_by(8) {
                    let now = fine(n);
                    for c in 0..3 {
                        assert!(now[c].abs() < 14.0, "{space:?} {step}: {hue:?} at {n}: {now:?}");
                        assert!((now[c] - last[c]).abs() < 5.0, "{space:?} {step}: {hue:?} at {n}: {last:?} {now:?}");
                    }
                    last = now;
                }
            }
        }
    }

    /// Approved by eye on the TV.
    const TUNED: [(Rgb, Rgb); 30] = [
        ([200, 150, 125], [174, 135, 112]),
        ([180, 60, 60], [141, 70, 63]),
        ([60, 140, 70], [78, 115, 71]),
        ([90, 120, 60], [85, 99, 65]),
        ([110, 150, 200], [107, 131, 185]),
        ([60, 80, 160], [65, 73, 138]),
        ([255, 0, 0], [218, 71, 44]),
        ([0, 255, 0], [119, 235, 75]),
        ([0, 0, 255], [24, 50, 244]),
        ([255, 255, 0], [251, 253, 78]),
        ([0, 255, 255], [121, 238, 251]),
        ([255, 0, 255], [215, 80, 231]),
        ([196, 80, 80], [159, 82, 75]),
        ([196, 196, 80], [179, 180, 85]),
        ([80, 196, 80], [105, 173, 84]),
        ([80, 196, 196], [106, 175, 181]),
        ([80, 80, 196], [73, 76, 179]),
        ([196, 80, 196], [161, 85, 179]),
        ([173, 118, 118], [141, 103, 101]),
        ([173, 173, 118], [153, 153, 107]),
        ([118, 173, 118], [115, 150, 106]),
        ([118, 173, 173], [116, 151, 155]),
        ([118, 118, 173], [100, 101, 153]),
        ([173, 118, 173], [143, 106, 153]),
        ([255, 150, 50], [230, 139, 72]),
        ([250, 235, 200], [246, 228, 193]),
        ([255, 110, 100], [223, 110, 95]),
        ([255, 80, 160], [217, 95, 141]),
        ([150, 210, 255], [160, 195, 251]),
        ([20, 40, 30], [34, 40, 35]),
    ];
    /// Gamma +2.
    const P2: [(Rgb, Rgb); 30] = [
        ([200, 150, 125], [190, 152, 129]),
        ([180, 60, 60], [160, 82, 74]),
        ([60, 140, 70], [92, 131, 83]),
        ([90, 120, 60], [98, 114, 77]),
        ([110, 150, 200], [122, 148, 200]),
        ([60, 80, 160], [76, 85, 155]),
        ([255, 0, 0], [229, 80, 48]),
        ([0, 255, 0], [135, 240, 91]),
        ([0, 0, 255], [36, 63, 241]),
        ([255, 255, 0], [255, 255, 99]),
        ([0, 255, 255], [144, 254, 255]),
        ([255, 0, 255], [226, 96, 236]),
        ([196, 80, 80], [176, 95, 87]),
        ([196, 196, 80], [194, 195, 99]),
        ([80, 196, 80], [120, 189, 97]),
        ([80, 196, 196], [122, 192, 196]),
        ([80, 80, 196], [85, 89, 195]),
        ([196, 80, 196], [178, 98, 195]),
        ([173, 118, 118], [158, 120, 118]),
        ([173, 173, 118], [170, 170, 123]),
        ([118, 173, 118], [131, 167, 122]),
        ([118, 173, 173], [133, 168, 172]),
        ([118, 118, 173], [116, 117, 170]),
        ([173, 118, 173], [160, 122, 170]),
        ([255, 150, 50], [237, 155, 84]),
        ([250, 235, 200], [251, 237, 206]),
        ([255, 110, 100], [232, 125, 109]),
        ([255, 80, 160], [226, 109, 157]),
        ([150, 210, 255], [176, 208, 254]),
        ([20, 40, 30], [42, 50, 44]),
    ];
    /// Gamma -3.
    const M3: [(Rgb, Rgb); 30] = [
        ([200, 150, 125], [166, 126, 104]),
        ([180, 60, 60], [131, 67, 61]),
        ([60, 140, 70], [73, 106, 66]),
        ([90, 120, 60], [78, 91, 60]),
        ([110, 150, 200], [98, 123, 178]),
        ([60, 80, 160], [59, 67, 129]),
        ([255, 0, 0], [208, 64, 42]),
        ([0, 255, 0], [111, 229, 67]),
        ([0, 0, 255], [18, 43, 238]),
        ([255, 255, 0], [245, 236, 69]),
        ([0, 255, 255], [114, 232, 246]),
        ([255, 0, 255], [210, 72, 225]),
        ([196, 80, 80], [149, 78, 73]),
        ([196, 196, 80], [172, 172, 78]),
        ([80, 196, 80], [96, 165, 77]),
        ([80, 196, 196], [97, 168, 174]),
        ([80, 80, 196], [68, 71, 172]),
        ([196, 80, 196], [153, 78, 171]),
        ([173, 118, 118], [132, 97, 96]),
        ([173, 173, 118], [146, 146, 98]),
        ([118, 173, 118], [106, 142, 98]),
        ([118, 173, 173], [108, 144, 147]),
        ([118, 118, 173], [92, 93, 145]),
        ([173, 118, 173], [135, 98, 145]),
        ([255, 150, 50], [224, 131, 67]),
        ([250, 235, 200], [240, 222, 187]),
        ([255, 110, 100], [216, 103, 91]),
        ([255, 80, 160], [213, 88, 133]),
        ([150, 210, 255], [152, 189, 245]),
        ([20, 40, 30], [29, 36, 31]),
    ];
    /// Gamma 0, never matched by eye.
    const Z: [(Rgb, Rgb); 30] = [
        ([200, 150, 125], [179, 140, 118]),
        ([180, 60, 60], [147, 74, 67]),
        ([60, 140, 70], [82, 120, 75]),
        ([90, 120, 60], [89, 104, 69]),
        ([110, 150, 200], [112, 137, 190]),
        ([60, 80, 160], [68, 76, 143]),
        ([255, 0, 0], [223, 73, 44]),
        ([0, 255, 0], [124, 237, 80]),
        ([0, 0, 255], [26, 54, 243]),
        ([255, 255, 0], [253, 254, 85]),
        ([0, 255, 255], [129, 243, 252]),
        ([255, 0, 255], [219, 85, 233]),
        ([196, 80, 80], [165, 86, 79]),
        ([196, 196, 80], [184, 185, 89]),
        ([80, 196, 80], [109, 178, 88]),
        ([80, 196, 196], [111, 181, 186]),
        ([80, 80, 196], [77, 80, 184]),
        ([196, 80, 196], [167, 89, 184]),
        ([173, 118, 118], [147, 108, 106]),
        ([173, 173, 118], [158, 159, 111]),
        ([118, 173, 118], [120, 155, 111]),
        ([118, 173, 173], [122, 157, 160]),
        ([118, 118, 173], [105, 106, 158]),
        ([173, 118, 173], [148, 111, 159]),
        ([255, 150, 50], [232, 144, 76]),
        ([250, 235, 200], [248, 231, 197]),
        ([255, 110, 100], [226, 115, 100]),
        ([255, 80, 160], [220, 99, 146]),
        ([150, 210, 255], [165, 199, 252]),
        ([20, 40, 30], [36, 43, 38]),
    ];
    /// Colour space Auto.
    const AUTO: [(Rgb, Rgb); 30] = [
        ([200, 150, 125], [170, 132, 111]),
        ([180, 60, 60], [135, 66, 61]),
        ([60, 140, 70], [76, 113, 70]),
        ([90, 120, 60], [82, 96, 64]),
        ([110, 150, 200], [106, 131, 182]),
        ([60, 80, 160], [63, 72, 133]),
        ([255, 0, 0], [210, 61, 40]),
        ([0, 255, 0], [113, 231, 71]),
        ([0, 0, 255], [24, 46, 236]),
        ([255, 255, 0], [249, 247, 77]),
        ([0, 255, 255], [121, 238, 251]),
        ([255, 0, 255], [206, 75, 225]),
        ([196, 80, 80], [153, 79, 74]),
        ([196, 196, 80], [178, 177, 85]),
        ([80, 196, 80], [102, 170, 82]),
        ([80, 196, 196], [106, 175, 181]),
        ([80, 80, 196], [73, 75, 173]),
        ([196, 80, 196], [156, 83, 175]),
        ([173, 118, 118], [138, 102, 101]),
        ([173, 173, 118], [153, 152, 107]),
        ([118, 173, 118], [113, 148, 105]),
        ([118, 173, 173], [116, 151, 154]),
        ([118, 118, 173], [100, 101, 150]),
        ([173, 118, 173], [141, 105, 151]),
        ([255, 150, 50], [225, 133, 71]),
        ([250, 235, 200], [246, 228, 193]),
        ([255, 110, 100], [216, 104, 93]),
        ([255, 80, 160], [211, 91, 137]),
        ([150, 210, 255], [160, 195, 250]),
        ([20, 40, 30], [34, 40, 35]),
    ];
    /// Auto and gamma +2.
    const AUTO2: [(Rgb, Rgb); 30] = [
        ([200, 150, 125], [187, 149, 127]),
        ([180, 60, 60], [154, 78, 72]),
        ([60, 140, 70], [89, 129, 81]),
        ([90, 120, 60], [95, 111, 75]),
        ([110, 150, 200], [122, 148, 197]),
        ([60, 80, 160], [75, 84, 150]),
        ([255, 0, 0], [224, 69, 41]),
        ([0, 255, 0], [129, 237, 87]),
        ([0, 0, 255], [33, 59, 233]),
        ([255, 255, 0], [255, 253, 98]),
        ([0, 255, 255], [144, 254, 255]),
        ([255, 0, 255], [218, 91, 231]),
        ([196, 80, 80], [171, 92, 86]),
        ([196, 196, 80], [193, 192, 98]),
        ([80, 196, 80], [117, 187, 95]),
        ([80, 196, 196], [122, 192, 196]),
        ([80, 80, 196], [85, 87, 189]),
        ([196, 80, 196], [173, 97, 192]),
        ([173, 118, 118], [155, 118, 117]),
        ([173, 173, 118], [170, 169, 122]),
        ([118, 173, 118], [130, 165, 121]),
        ([118, 173, 173], [133, 168, 172]),
        ([118, 118, 173], [115, 116, 167]),
        ([173, 118, 173], [157, 121, 169]),
        ([255, 150, 50], [233, 149, 83]),
        ([250, 235, 200], [251, 237, 206]),
        ([255, 110, 100], [226, 119, 106]),
        ([255, 80, 160], [221, 104, 153]),
        ([150, 210, 255], [176, 208, 254]),
        ([20, 40, 30], [42, 50, 44]),
    ];
    /// Native, gamma 0.
    const NAT0: [(Rgb, Rgb); 30] = [
        ([200, 150, 125], [193, 137, 114]),
        ([180, 60, 60], [180, 60, 60]),
        ([60, 140, 70], [55, 125, 68]),
        ([90, 120, 60], [80, 105, 61]),
        ([110, 150, 200], [102, 141, 196]),
        ([60, 80, 160], [60, 78, 156]),
        ([255, 0, 0], [255, 0, 0]),
        ([0, 255, 0], [0, 255, 0]),
        ([0, 0, 255], [0, 0, 255]),
        ([255, 255, 0], [255, 255, 0]),
        ([0, 255, 255], [0, 255, 255]),
        ([255, 0, 255], [255, 0, 255]),
        ([196, 80, 80], [196, 80, 80]),
        ([196, 196, 80], [196, 196, 80]),
        ([80, 196, 80], [80, 196, 80]),
        ([80, 196, 196], [80, 196, 196]),
        ([80, 80, 196], [80, 80, 196]),
        ([196, 80, 196], [196, 80, 196]),
        ([173, 118, 118], [162, 106, 107]),
        ([173, 173, 118], [160, 161, 106]),
        ([118, 173, 118], [104, 160, 106]),
        ([118, 173, 173], [106, 161, 163]),
        ([118, 118, 173], [105, 105, 163]),
        ([173, 118, 173], [162, 106, 164]),
        ([255, 150, 50], [255, 150, 50]),
        ([250, 235, 200], [248, 232, 196]),
        ([255, 110, 100], [255, 110, 100]),
        ([255, 80, 160], [255, 80, 160]),
        ([150, 210, 255], [148, 209, 255]),
        ([20, 40, 30], [25, 44, 35]),
    ];
    /// Native.
    const NATM: [(Rgb, Rgb); 30] = [
        ([200, 150, 125], [188, 132, 109]),
        ([180, 60, 60], [167, 56, 58]),
        ([60, 140, 70], [51, 119, 65]),
        ([90, 120, 60], [76, 100, 57]),
        ([110, 150, 200], [94, 133, 189]),
        ([60, 80, 160], [57, 71, 143]),
        ([255, 0, 0], [253, 0, 0]),
        ([0, 255, 0], [0, 245, 0]),
        ([0, 0, 255], [0, 0, 250]),
        ([255, 255, 0], [250, 251, 0]),
        ([0, 255, 255], [0, 249, 255]),
        ([255, 0, 255], [255, 0, 243]),
        ([196, 80, 80], [185, 71, 73]),
        ([196, 196, 80], [181, 182, 71]),
        ([80, 196, 80], [64, 179, 72]),
        ([80, 196, 196], [63, 181, 184]),
        ([80, 80, 196], [71, 71, 185]),
        ([196, 80, 196], [185, 72, 184]),
        ([173, 118, 118], [157, 101, 101]),
        ([173, 173, 118], [155, 156, 101]),
        ([118, 173, 118], [100, 155, 101]),
        ([118, 173, 173], [101, 156, 157]),
        ([118, 118, 173], [100, 101, 158]),
        ([173, 118, 173], [157, 102, 158]),
        ([255, 150, 50], [248, 131, 47]),
        ([250, 235, 200], [246, 229, 191]),
        ([255, 110, 100], [247, 95, 89]),
        ([255, 80, 160], [246, 73, 144]),
        ([150, 210, 255], [135, 200, 253]),
        ([20, 40, 30], [23, 41, 32]),
    ];


    /// BT.1886 with a step of -1.
    const GAMMA: f64 = TUNED_GAMMA;

    fn gamma(step: i32) -> f64 {
        TUNED_GAMMA / 1.046
            * match step {
                -3 => 1.137,
                -1 => 1.046,
                0 => 1.0,
                _ => 0.909,
            }
    }

    /// The app's grey for 32, 64, 96, 128, 160, 192, 224, 240 and 255.
    fn greys(step: i32) -> [i32; 9] {
        match step {
            -3 => [30, 54, 76, 101, 135, 173, 212, 230, 249],
            -1 => [34, 59, 81, 109, 143, 180, 217, 237, 255],
            0 => [36, 63, 85, 114, 149, 186, 221, 239, 255],
            _ => [42, 70, 94, 126, 160, 196, 228, 244, 255],
        }
    }

    fn greys_follow_the_curve(look: &TvLook, wanted: [i32; 9]) {
        for (grey, wanted) in [32, 64, 96, 128, 160, 192, 224, 240, 255].into_iter().zip(wanted) {
            let c = f64::from(grey) / 255.0;
            let out = shade(look, [c, c, c, 1.0]).map(|c| c * 255.0);
            assert!((out[0] - f64::from(wanted)).abs() <= 1.5, "{grey} -> {out:?}");
            assert!((out[0] - out[1]).abs() < 1.0 && (out[0] - out[2]).abs() < 1.0);
        }
    }

    #[test]
    fn neutral_settings_change_only_the_brightness_curve() {
        let neutral = ColorSpace::Custom([[50; 3]; 6]);
        let look = TvLook::new(&unchanged(), neutral, GAMMA).expect("a look");
        assert_eq!(TvLook::new(&unchanged(), ColorSpace::Auto, GAMMA).as_ref(), Some(&look));
        greys_follow_the_curve(&look, greys(-1));
    }

    /// What was measured on photos of the TV: brown and brick a little brighter,
    /// strong colours hardly changed, and the second plane without a tint in greys.
    #[test]
    fn measured_corrections_leave_greys_alone() {
        let codes = |c: [f64; 3]| c.map(|c| c / 255.0);
        for grey in [0.0, 16.0, 128.0, 255.0] {
            for out in [measured(codes([grey; 3])), weaker(codes([grey; 3]))] {
                assert!(out.iter().all(|c| (c * 255.0 - grey).abs() < 1e-6), "{grey} -> {out:?}");
            }
        }
        for (color, wanted) in [
            ([109.0, 74.0, 47.0], 1.034),
            ([170.0, 91.0, 71.0], 1.026),
            ([224.0, 171.0, 138.0], 1.0),
            ([191.0, 0.0, 0.0], 0.993),
        ] {
            let change = level(measured(codes(color))) / level(codes(color));
            assert!((change - wanted).abs() < 0.004, "{color:?} -> {change}");
        }
        for (color, wanted) in [
            ([0.0, 191.0, 0.0], [0.0, 191.0, 0.0]),
            ([110.0, 163.0, 103.0], [112.3, 163.0, 105.6]),
            ([50.0, 70.0, 45.0], [50.2, 69.0, 45.6]),
            ([90.0, 121.0, 184.0], [92.3, 122.3, 183.6]),
            ([228.0, 171.0, 190.0], [226.4, 170.3, 189.0]),
            ([110.0, 80.0, 66.0], [113.5, 83.8, 67.7]),
            ([0.0, 0.0, 191.0], [0.0, 0.0, 184.0]),
            ([191.0, 0.0, 191.0], [186.0, 0.0, 191.0]),
            ([0.0, 191.0, 191.0], [47.8, 191.0, 191.0]),
            ([0.0, 0.0, 255.0], [0.0, 0.0, 255.0]),
            ([255.0, 0.0, 255.0], [255.0, 0.0, 255.0]),
            ([0.0, 255.0, 255.0], [20.4, 255.0, 255.0]),
            ([0.0, 0.0, 110.0], [0.0, 0.0, 106.0]),
            ([110.0, 0.0, 110.0], [106.2, 0.0, 110.0]),
            ([0.0, 110.0, 110.0], [0.0, 110.0, 110.0]),
            ([110.0, 0.0, 0.0], [110.0, 0.0, 0.0]),
        ] {
            let out = measured(codes(color)).map(|c| c * 255.0);
            let off = (0..3).map(|c| (out[c] - wanted[c]).abs()).fold(0.0, f64::max);
            assert!(off < 0.8, "{color:?} -> {out:?}");
        }
        assert_eq!(dark_change(codes([60.0; 3])), [0.0; 3]);
        assert_eq!(dark_change(codes([109.0, 74.0, 47.0])), [0.0; 3]);
        assert_eq!(dark_change(codes([0.0, 0.0, 191.0])), [0.0; 3]);
        assert!(dark_change(codes([60.0, 60.0, 0.0]))[2] * 255.0 < -9.0);
        assert_eq!(second_plane_change(codes([60.0; 3])), [0.0; 3]);
        assert_eq!(second_plane_change(codes([0.0, 191.0, 0.0])), [0.0; 3]);
        for (color, wanted) in [
            ([50.0, 70.0, 45.0], [-1.0, 0.3, 0.6]),
            ([228.0, 171.0, 190.0], [-2.0, -3.0, -2.0]),
            ([110.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([224.0, 171.0, 138.0], [0.0; 3]),
            ([110.0, 163.0, 103.0], [0.0; 3]),
            ([200.0; 3], [0.0; 3]),
        ] {
            let change = second_plane_change(codes(color)).map(|c| c * 255.0);
            let off = (0..3).map(|c| (change[c] - wanted[c]).abs()).fold(0.0, f64::max);
            assert!(off < 0.05, "{color:?} -> {change:?}");
        }
        let yellow = second_plane_change(codes([110.0, 110.0, 0.0])).map(|c| c * 255.0);
        assert!((yellow[2] - 5.2).abs() < 1e-9, "{yellow:?}");
        let look = TvLook::for_second_plane(&unchanged(), ColorSpace::Auto).expect("a look");
        for grey in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let out = shade(&look, [grey, grey, grey, 1.0]);
            assert!(out[..3].iter().all(|c| (c - grey).abs() < 0.002), "{grey} -> {out:?}");
        }
        // Between the table's own greys too: no channel may stand out there.
        for grey in (0..=255).map(|code| f64::from(code) / 255.0) {
            let [r, g, b, _] = shade(&look, [grey, grey, grey, 1.0]);
            let tint = (largest([r, g, b]) - smallest([r, g, b])) * 255.0;
            assert!(tint < 0.12, "{} -> {tint}", grey * 255.0);
        }
    }

    #[test]
    fn unknown_reports_give_no_correction() {
        assert_eq!(ColorSpace::reported(None, None), None);
        assert_eq!(ColorSpace::reported(Some(5), None), None);
        assert_eq!(ColorSpace::reported(Some(1), None), Some(ColorSpace::Native));
        assert_eq!(ColorSpace::reported(Some(4), None), None);
        let mut wrong = COLORS;
        wrong[2][1] = 101;
        assert_eq!(ColorSpace::reported(Some(4), Some(wrong)), None);
        assert_eq!(ColorSpace::reported(Some(0), None), Some(ColorSpace::Auto));
        assert_eq!(panel_of("QE65S95CATXXH"), Some(17));
        assert_eq!(panel_of("QN55S95CAFXZA"), Some(16));
        assert_eq!(panel_of("QE65S95DATXXH"), None);
        assert_eq!(panel_of("QE83S95CATXXH"), None);
        assert_eq!(gamut_table(17, &[0; GAMUT_HEADER], &[0; GAMUT_BLOCK]), None);
        assert_eq!(gamut_table(17, &[], &[]), None);
    }

    #[test]
    fn the_setting_picks_the_table() {
        offer(TvLook::new(&unchanged(), ColorSpace::Custom(COLORS), GAMMA));
        let (on, table) = wanted(Some("on"), false);
        assert!(on != 0 && table.is_some());
        for (setting, hdr) in [(Some("on"), true), (Some("off"), false), (None, false)] {
            assert_eq!(wanted(setting, hdr), (0, None));
        }
    }
}
