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

use std::sync::{Arc, Mutex, PoisonError};

/// Points per axis of the TV's tables.
const NODES: usize = 17;
const GRID: [i32; NODES] = [
    0, 16, 32, 48, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512,
];
/// Points per axis of the table the shader reads.
const SIZE: usize = 17;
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

/// Below about 88 % the TV's video is this much dimmer than its gamma says; up to
/// white the difference goes away. Matched by eye, like the next one.
const VIDEO_LEVEL: f64 = 0.95;
/// Light that pure magenta and pure blue still need; next to nothing in pinks,
/// purples and muted blues.
const PURE_MAGENTA: [f64; 3] = [0.09, 0.0, -0.05];
const PURE_BLUE: [f64; 3] = [-0.008, 0.0, 0.0];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColorSpace {
    Auto,
    /// Red, green and blue (0..=100, neutral 50) for red, green, blue, yellow,
    /// cyan and magenta.
    Custom([Rgb; 6]),
}

impl ColorSpace {
    /// From the TV's settings service. None for the modes whose processing is
    /// absent (Native) or unknown.
    pub fn reported(mode: Option<i32>, custom: Option<[Rgb; 6]>) -> Option<Self> {
        match mode? {
            0 => Some(Self::Auto),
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

/// What the app must draw for a picture colour (0..1) to look as it does on
/// the TV's video plane.
fn look(table: &[Rgb], gamma: f64, color: [f64; 3]) -> [f64; 3] {
    let mut out = color;
    if color[0] != color[1] || color[0] != color[2] {
        out = through(table, color.map(|c| c.powf(EXPONENT)))
            .map(|c| c.clamp(0.0, 1.0).powf(1.0 / EXPONENT));
    }
    let mut light = out.map(|c| {
        let near_white = ((c - 0.88) / 0.12).clamp(0.0, 1.0);
        let near_white = near_white * near_white * (3.0 - 2.0 * near_white);
        (VIDEO_LEVEL + (1.0 - VIDEO_LEVEL) * near_white) * c.powf(gamma)
    });
    let magenta = (color[0].min(color[2]) - color[1]).max(0.0);
    let blue = (color[2] - color[0].max(color[1])).max(0.0);
    for (c, light) in light.iter_mut().enumerate() {
        *light += PURE_MAGENTA[c] * magenta * magenta + PURE_BLUE[c] * blue * blue;
    }
    light.map(|l| before_ui_curve(l.max(0.0).powf(1.0 / UI_GAMMA)))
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
        let table = tv_table(gamut, space);
        let last = (SIZE - 1) as f64;
        let mut changes = Vec::with_capacity(SIZE * SIZE * SIZE);
        for index in 0..SIZE * SIZE * SIZE {
            let color =
                [index % SIZE, index / SIZE % SIZE, index / SIZE / SIZE].map(|n| n as f64 / last);
            let out = look(&table, video_gamma, color);
            changes.push([out[0] - color[0], out[1] - color[1], out[2] - color[2]]);
        }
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

static LOOK: Mutex<(u32, Option<Arc<TvLook>>)> = Mutex::new((0, None));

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

    const COLORS: [Rgb; 6] = [
        [81, 65, 55],
        [65, 65, 58],
        [50, 54, 84],
        [57, 68, 52],
        [50, 50, 50],
        [76, 58, 70],
    ];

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
        let look = TvLook::new(&gamut, ColorSpace::Custom(COLORS), GAMMA).expect("a look");
        // Computed separately with the same formula. By eye on the TV, the
        // best match was mostly within 10 of 255.
        for (color, wanted) in [
            ([200, 150, 125], [175, 137, 111]),
            ([180, 60, 60], [142, 70, 62]),
            ([60, 140, 70], [79, 117, 71]),
            ([90, 120, 60], [86, 101, 65]),
            ([110, 150, 200], [106, 131, 185]),
            ([60, 80, 160], [64, 73, 138]),
            ([255, 0, 0], [212, 71, 48]),
            ([0, 255, 0], [120, 243, 74]),
            ([255, 255, 0], [254, 255, 86]),
            ([0, 255, 255], [142, 241, 251]),
            ([255, 0, 255], [217, 86, 233]),
            ([0, 0, 255], [20, 54, 248]),
            ([230, 130, 190], [203, 122, 173]),
            ([255, 80, 160], [220, 91, 137]),
            ([140, 70, 170], [112, 73, 147]),
            ([255, 255, 255], [255, 255, 255]),
            ([0, 0, 0], [0, 0, 0]),
        ] {
            let [r, g, b] = color.map(|c: i32| f64::from(c) / 255.0);
            let out = shade(&look, [r, g, b, 1.0]).map(|c| (c * 255.0).round() as i32);
            for c in 0..3 {
                assert!((out[c] - wanted[c]).abs() <= 2, "{color:?} -> {out:?}");
            }
            // Half-transparent: the same colour, premultiplied.
            let half = shade(&look, [r / 2.0, g / 2.0, b / 2.0, 0.5]);
            for c in 0..3 {
                let full = (half[c] / half[3] * 255.0).round() as i32;
                assert!((full - out[c]).abs() <= 1, "{color:?} -> {half:?}");
            }
        }
        assert_eq!(shade(&look, [0.0; 4]), [0.0; 4]);
        greys_follow_the_curve(&look);
    }

    /// BT.1886 with a step of -1.
    const GAMMA: f64 = 2.3 * 1.046;

    fn greys_follow_the_curve(look: &TvLook) {
        for (grey, wanted) in [
            (16, 20),
            (32, 35),
            (64, 60),
            (96, 82),
            (128, 110),
            (160, 144),
            (192, 180),
            (224, 216),
            (240, 236),
            (255, 255),
        ] {
            let c = f64::from(grey) / 255.0;
            let out = shade(look, [c, c, c, 1.0]).map(|c| c * 255.0);
            assert!((out[0] - f64::from(wanted)).abs() <= 2.5, "{grey} -> {out:?}");
            assert!((out[0] - out[1]).abs() < 1.0 && (out[0] - out[2]).abs() < 1.0);
        }
    }

    #[test]
    fn neutral_settings_change_only_the_brightness_curve() {
        let neutral = ColorSpace::Custom([[50; 3]; 6]);
        let look = TvLook::new(&unchanged(), neutral, GAMMA).expect("a look");
        assert_eq!(TvLook::new(&unchanged(), ColorSpace::Auto, GAMMA).as_ref(), Some(&look));
        greys_follow_the_curve(&look);
    }

    #[test]
    fn unknown_reports_give_no_correction() {
        assert_eq!(ColorSpace::reported(None, None), None);
        assert_eq!(ColorSpace::reported(Some(1), None), None);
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
