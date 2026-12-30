use std::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pos2 {
    pub x: f32,
    pub y: f32,
}

pub const fn vec2(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

pub const fn pos2(x: f32, y: f32) -> Pos2 {
    Pos2 { x, y }
}

impl Vec2 {
    pub const ZERO: Self = vec2(0.0, 0.0);

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub const fn splat(value: f32) -> Self {
        Self { x: value, y: value }
    }

    pub fn angled(angle: f32) -> Self {
        vec2(angle.cos(), angle.sin())
    }

    pub const fn to_pos2(self) -> Pos2 {
        pos2(self.x, self.y)
    }

    pub fn length(self) -> f32 {
        self.x.hypot(self.y)
    }

    pub fn abs(self) -> Self {
        vec2(self.x.abs(), self.y.abs())
    }

    pub fn floor(self) -> Self {
        vec2(self.x.floor(), self.y.floor())
    }

    pub fn ceil(self) -> Self {
        vec2(self.x.ceil(), self.y.ceil())
    }

    pub fn round(self) -> Self {
        vec2(self.x.round(), self.y.round())
    }

    pub fn min(self, other: Self) -> Self {
        vec2(self.x.min(other.x), self.y.min(other.y))
    }

    pub fn max(self, other: Self) -> Self {
        vec2(self.x.max(other.x), self.y.max(other.y))
    }

    pub fn clamp(self, min: Self, max: Self) -> Self {
        vec2(self.x.clamp(min.x, max.x), self.y.clamp(min.y, max.y))
    }
}

impl Pos2 {
    pub const ZERO: Self = pos2(0.0, 0.0);

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub const fn to_vec2(self) -> Vec2 {
        vec2(self.x, self.y)
    }

    pub fn distance(self, other: Self) -> f32 {
        (self - other).length()
    }

    pub fn round(self) -> Self {
        pos2(self.x.round(), self.y.round())
    }

    pub fn floor(self) -> Self {
        pos2(self.x.floor(), self.y.floor())
    }

    pub fn min(self, other: Self) -> Self {
        pos2(self.x.min(other.x), self.y.min(other.y))
    }

    pub fn max(self, other: Self) -> Self {
        pos2(self.x.max(other.x), self.y.max(other.y))
    }

    pub fn clamp(self, min: Self, max: Self) -> Self {
        pos2(self.x.clamp(min.x, max.x), self.y.clamp(min.y, max.y))
    }
}

impl Add for Vec2 {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        vec2(self.x + other.x, self.y + other.y)
    }
}

impl Sub for Vec2 {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        vec2(self.x - other.x, self.y - other.y)
    }
}

impl Mul for Vec2 {
    type Output = Self;
    fn mul(self, other: Self) -> Self {
        vec2(self.x * other.x, self.y * other.y)
    }
}

impl Div for Vec2 {
    type Output = Self;
    fn div(self, other: Self) -> Self {
        vec2(self.x / other.x, self.y / other.y)
    }
}

impl Mul<f32> for Vec2 {
    type Output = Self;
    fn mul(self, factor: f32) -> Self {
        vec2(self.x * factor, self.y * factor)
    }
}

impl Mul<Vec2> for f32 {
    type Output = Vec2;
    fn mul(self, vector: Vec2) -> Vec2 {
        vector * self
    }
}

impl Div<f32> for Vec2 {
    type Output = Self;
    fn div(self, factor: f32) -> Self {
        vec2(self.x / factor, self.y / factor)
    }
}

impl Neg for Vec2 {
    type Output = Self;
    fn neg(self) -> Self {
        vec2(-self.x, -self.y)
    }
}

impl AddAssign for Vec2 {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

impl SubAssign for Vec2 {
    fn sub_assign(&mut self, other: Self) {
        *self = *self - other;
    }
}

impl MulAssign<f32> for Vec2 {
    fn mul_assign(&mut self, factor: f32) {
        *self = *self * factor;
    }
}

impl DivAssign<f32> for Vec2 {
    fn div_assign(&mut self, factor: f32) {
        *self = *self / factor;
    }
}

impl Add<Vec2> for Pos2 {
    type Output = Self;
    fn add(self, vector: Vec2) -> Self {
        pos2(self.x + vector.x, self.y + vector.y)
    }
}

impl Sub<Vec2> for Pos2 {
    type Output = Self;
    fn sub(self, vector: Vec2) -> Self {
        pos2(self.x - vector.x, self.y - vector.y)
    }
}

impl Sub for Pos2 {
    type Output = Vec2;
    fn sub(self, other: Self) -> Vec2 {
        vec2(self.x - other.x, self.y - other.y)
    }
}

impl AddAssign<Vec2> for Pos2 {
    fn add_assign(&mut self, vector: Vec2) {
        *self = *self + vector;
    }
}

impl SubAssign<Vec2> for Pos2 {
    fn sub_assign(&mut self, vector: Vec2) {
        *self = *self - vector;
    }
}

impl Mul<f32> for Pos2 {
    type Output = Self;
    fn mul(self, factor: f32) -> Self {
        pos2(self.x * factor, self.y * factor)
    }
}
