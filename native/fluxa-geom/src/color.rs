#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color32([u8; 4]);

impl Color32 {
    pub const TRANSPARENT: Self = Self([0, 0, 0, 0]);
    pub const BLACK: Self = Self::from_rgb(0, 0, 0);
    pub const WHITE: Self = Self::from_rgb(255, 255, 255);
    pub const MAGENTA: Self = Self::from_rgb(255, 0, 255);

    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self([r, g, b, 255])
    }

    pub const fn from_rgba_premultiplied(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self([r, g, b, a])
    }

    pub const fn from_rgba_unmultiplied(r: u8, g: u8, b: u8, a: u8) -> Self {
        match a {
            0 => Self::TRANSPARENT,
            255 => Self::from_rgb(r, g, b),
            a => Self([scale(r, a), scale(g, a), scale(b, a), a]),
        }
    }

    pub const fn from_black_alpha(a: u8) -> Self {
        Self([0, 0, 0, a])
    }

    pub const fn from_white_alpha(a: u8) -> Self {
        Self([a, a, a, a])
    }

    pub const fn r(&self) -> u8 {
        self.0[0]
    }

    pub const fn g(&self) -> u8 {
        self.0[1]
    }

    pub const fn b(&self) -> u8 {
        self.0[2]
    }

    pub const fn a(&self) -> u8 {
        self.0[3]
    }

    pub const fn to_array(&self) -> [u8; 4] {
        self.0
    }

    pub fn to_srgba_unmultiplied(&self) -> [u8; 4] {
        let [r, g, b, a] = self.0;
        match a {
            0 | 255 => self.0,
            a => {
                let factor = 255.0 / a as f32;
                [
                    round(factor * r as f32),
                    round(factor * g as f32),
                    round(factor * b as f32),
                    a,
                ]
            }
        }
    }

    pub fn to_normalized_gamma_f32(self) -> [f32; 4] {
        self.0.map(|channel| channel as f32 / 255.0)
    }

    pub fn to_linear_f32(self) -> [f32; 4] {
        let [r, g, b, a] = self.0;
        if a == 0 {
            let linear = |value: u8| linear_from_gamma(value as f32 / 255.0);
            return [linear(r), linear(g), linear(b), 0.0];
        }
        let alpha = a as f32 / 255.0;
        let linear = |value: u8| linear_from_gamma(value as f32 / (255.0 * alpha)) * alpha;
        [linear(r), linear(g), linear(b), alpha]
    }

    pub fn gamma_multiply(self, factor: f32) -> Self {
        Self(self.0.map(|channel| round(channel as f32 * factor)))
    }

    pub fn lerp_to_gamma(&self, other: Self, t: f32) -> Self {
        Self(std::array::from_fn(|channel| {
            let from = self.0[channel] as f32;
            let to = other.0[channel] as f32;
            round((1.0 - t) * from + t * to)
        }))
    }
}

const fn scale(value: u8, alpha: u8) -> u8 {
    let product = value as u16 * alpha as u16 + 128;
    ((product + (product >> 8)) >> 8) as u8
}

fn round(value: f32) -> u8 {
    (value + 0.5) as u8
}

fn linear_from_gamma(gamma: f32) -> f32 {
    if gamma <= 0.04045 {
        gamma / 12.92
    } else {
        ((gamma + 0.055) / 1.055).powf(2.4)
    }
}
