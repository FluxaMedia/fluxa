use crate::{Pos2, Rect, Vec2, pos2};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Min,
    Center,
    Max,
}

impl Align {
    fn factor(self) -> f32 {
        match self {
            Self::Min => 0.0,
            Self::Center => 0.5,
            Self::Max => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Align2(pub [Align; 2]);

impl Align2 {
    pub const LEFT_TOP: Self = Self([Align::Min, Align::Min]);
    pub const LEFT_CENTER: Self = Self([Align::Min, Align::Center]);
    pub const LEFT_BOTTOM: Self = Self([Align::Min, Align::Max]);
    pub const CENTER_TOP: Self = Self([Align::Center, Align::Min]);
    pub const CENTER_CENTER: Self = Self([Align::Center, Align::Center]);
    pub const CENTER_BOTTOM: Self = Self([Align::Center, Align::Max]);
    pub const RIGHT_TOP: Self = Self([Align::Max, Align::Min]);
    pub const RIGHT_CENTER: Self = Self([Align::Max, Align::Center]);
    pub const RIGHT_BOTTOM: Self = Self([Align::Max, Align::Max]);

    pub fn x(self) -> Align {
        self.0[0]
    }

    pub fn y(self) -> Align {
        self.0[1]
    }

    pub fn anchor_size(self, anchor: Pos2, size: Vec2) -> Rect {
        let min = pos2(
            anchor.x - size.x * self.x().factor(),
            anchor.y - size.y * self.y().factor(),
        );
        Rect::from_min_size(min, size)
    }

    pub fn align_size_within_rect(self, size: Vec2, frame: Rect) -> Rect {
        let min = pos2(
            frame.min.x + (frame.width() - size.x) * self.x().factor(),
            frame.min.y + (frame.height() - size.y) * self.y().factor(),
        );
        Rect::from_min_size(min, size)
    }
}
