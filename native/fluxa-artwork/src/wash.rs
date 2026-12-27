use crate::FROST_SIZE;

pub const WASH_SIZE: [usize; 2] = [48, 27];

const SPREAD: f32 = 0.15;
const DEEPEST: f32 = 17.0;
const LIGHTEST: f32 = 46.0;
const RICHNESS: f32 = 1.2;
const NEUTRAL: [f32; 2] = [38.0, 20.0];

fn weights(out: usize, from: usize) -> Vec<Vec<f32>> {
    let center = |index: usize, count: usize| (index as f32 + 0.5) / count as f32;
    (0..out)
        .map(|at| {
            let row: Vec<f32> = (0..from)
                .map(|source| {
                    let away = (center(at, out) - center(source, from)) / SPREAD;
                    (-0.5 * away * away).exp()
                })
                .collect();
            let total: f32 = row.iter().sum();
            row.into_iter().map(|weight| weight / total).collect()
        })
        .collect()
}

fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.299 * r + 0.587 * g + 0.114 * b
}

pub fn wash(frost: &[u8]) -> Vec<u8> {
    let [columns, rows] = FROST_SIZE.map(|side| side as usize);
    let [width, height] = WASH_SIZE;
    let across = weights(width, columns);
    let down = weights(height, rows);
    let mut stretched = vec![[0.0f32; 3]; width * rows];
    for y in 0..rows {
        for x in 0..width {
            for (source, weight) in across[x].iter().enumerate() {
                let at = (y * columns + source) * 4;
                for channel in 0..3 {
                    stretched[y * width + x][channel] += f32::from(frost[at + channel]) * weight;
                }
            }
        }
    }
    let mut soft = vec![[0.0f32; 3]; width * height];
    for y in 0..height {
        for x in 0..width {
            for (source, weight) in down[y].iter().enumerate() {
                for channel in 0..3 {
                    soft[y * width + x][channel] += stretched[source * width + x][channel] * weight;
                }
            }
        }
    }
    let brightest = soft.iter().copied().map(luma).fold(1.0, f32::max);
    let ceiling = LIGHTEST * (brightest / 110.0).sqrt().clamp(0.6, 1.0);
    soft.into_iter()
        .flat_map(|color| {
            let light = luma(color);
            let wanted = DEEPEST + (ceiling - DEEPEST) * light / brightest;
            let gain = (wanted / light.max(8.0)).min(2.0) * RICHNESS;
            let [r, g, b] = color.map(|channel| {
                (wanted + (channel - light) * gain)
                    .round()
                    .clamp(0.0, 255.0) as u8
            });
            [r, g, b, 255]
        })
        .collect()
}

pub fn neutral_wash() -> Vec<u8> {
    let [width, height] = WASH_SIZE;
    let [top, bottom] = NEUTRAL;
    (0..height)
        .flat_map(|y| {
            let shade = top + (bottom - top) * y as f32 / (height - 1) as f32;
            [shade.round() as u8; 3]
                .into_iter()
                .chain([255])
                .cycle()
                .take(width * 4)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(color: [u8; 3]) -> Vec<u8> {
        let [r, g, b] = color;
        [r, g, b, 255].repeat((FROST_SIZE[0] * FROST_SIZE[1]) as usize)
    }

    #[test]
    fn white_and_yellow_artwork_stays_dark_enough_for_text() {
        for color in [[255, 255, 255], [255, 230, 0], [255, 120, 120]] {
            for pixel in wash(&flat(color)).chunks_exact(4) {
                let light = luma([pixel[0], pixel[1], pixel[2]].map(f32::from));
                assert!(light < 55.0, "{color:?} became {pixel:?}");
            }
        }
    }

    #[test]
    fn hue_survives_the_darkening() {
        let pixel = &wash(&flat([90, 40, 140]))[..3];
        assert!(pixel[2] > pixel[0] && pixel[0] > pixel[1], "{pixel:?}");
    }

    #[test]
    fn black_artwork_is_not_black() {
        assert!(
            wash(&flat([0; 3]))
                .chunks_exact(4)
                .all(|pixel| pixel[0] > 12)
        );
    }
}
