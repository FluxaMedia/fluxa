use crate::{Pos2, Vec2, pos2, vec2};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub min: Pos2,
    pub max: Pos2,
}

impl Rect {
    pub const ZERO: Self = Self::from_min_max(Pos2::ZERO, Pos2::ZERO);
    pub const NOTHING: Self = Self::from_min_max(
        pos2(f32::INFINITY, f32::INFINITY),
        pos2(f32::NEG_INFINITY, f32::NEG_INFINITY),
    );

    pub const fn from_min_max(min: Pos2, max: Pos2) -> Self {
        Self { min, max }
    }

    pub fn from_min_size(min: Pos2, size: Vec2) -> Self {
        Self::from_min_max(min, min + size)
    }

    pub fn from_center_size(center: Pos2, size: Vec2) -> Self {
        Self::from_min_max(center - size * 0.5, center + size * 0.5)
    }

    pub fn new(min: Pos2, max: Pos2) -> Self {
        Self::from_min_max(min, max)
    }

    pub fn left(&self) -> f32 {
        self.min.x
    }

    pub fn right(&self) -> f32 {
        self.max.x
    }

    pub fn top(&self) -> f32 {
        self.min.y
    }

    pub fn bottom(&self) -> f32 {
        self.max.y
    }

    pub fn width(&self) -> f32 {
        self.max.x - self.min.x
    }

    pub fn height(&self) -> f32 {
        self.max.y - self.min.y
    }

    pub fn size(&self) -> Vec2 {
        self.max - self.min
    }

    pub fn area(&self) -> f32 {
        self.width() * self.height()
    }

    pub fn center(&self) -> Pos2 {
        pos2(
            (self.min.x + self.max.x) / 2.0,
            (self.min.y + self.max.y) / 2.0,
        )
    }

    pub fn left_top(&self) -> Pos2 {
        self.min
    }

    pub fn right_top(&self) -> Pos2 {
        pos2(self.max.x, self.min.y)
    }

    pub fn left_bottom(&self) -> Pos2 {
        pos2(self.min.x, self.max.y)
    }

    pub fn right_bottom(&self) -> Pos2 {
        self.max
    }

    pub fn left_center(&self) -> Pos2 {
        pos2(self.min.x, self.center().y)
    }

    pub fn right_center(&self) -> Pos2 {
        pos2(self.max.x, self.center().y)
    }

    pub fn center_top(&self) -> Pos2 {
        pos2(self.center().x, self.min.y)
    }

    pub fn center_bottom(&self) -> Pos2 {
        pos2(self.center().x, self.max.y)
    }

    pub fn set_width(&mut self, width: f32) {
        self.max.x = self.min.x + width;
    }

    pub fn set_height(&mut self, height: f32) {
        self.max.y = self.min.y + height;
    }

    pub fn translate(self, by: Vec2) -> Self {
        Self::from_min_max(self.min + by, self.max + by)
    }

    pub fn expand(self, by: f32) -> Self {
        self.expand2(Vec2::splat(by))
    }

    pub fn expand2(self, by: Vec2) -> Self {
        Self::from_min_max(self.min - by, self.max + by)
    }

    pub fn shrink(self, by: f32) -> Self {
        self.expand2(Vec2::splat(-by))
    }

    pub fn shrink2(self, by: Vec2) -> Self {
        self.expand2(vec2(-by.x, -by.y))
    }

    pub fn contains(&self, point: Pos2) -> bool {
        self.min.x <= point.x
            && point.x <= self.max.x
            && self.min.y <= point.y
            && point.y <= self.max.y
    }

    pub fn contains_rect(&self, other: Self) -> bool {
        self.contains(other.min) && self.contains(other.max)
    }

    pub fn intersects(&self, other: Self) -> bool {
        self.min.x <= other.max.x
            && other.min.x <= self.max.x
            && self.min.y <= other.max.y
            && other.min.y <= self.max.y
    }

    pub fn intersect(self, other: Self) -> Self {
        Self::from_min_max(self.min.max(other.min), self.max.min(other.max))
    }

    pub fn union(self, other: Self) -> Self {
        Self::from_min_max(self.min.min(other.min), self.max.max(other.max))
    }

    pub fn is_positive(&self) -> bool {
        self.min.x < self.max.x && self.min.y < self.max.y
    }

    pub fn is_negative(&self) -> bool {
        self.max.x < self.min.x || self.max.y < self.min.y
    }

    pub fn is_finite(&self) -> bool {
        [self.min.x, self.min.y, self.max.x, self.max.y]
            .iter()
            .all(|value| value.is_finite())
    }

    pub fn split_left_right_at_x(&self, x: f32) -> (Self, Self) {
        let left = Self::from_min_max(self.min, pos2(x, self.max.y));
        let right = Self::from_min_max(pos2(x, self.min.y), self.max);
        (left, right)
    }
}
