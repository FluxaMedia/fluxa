mod key;

pub use fluxa_geom::{Pos2, Vec2};
pub use key::Key;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub mac_cmd: bool,
    pub command: bool,
}

impl Modifiers {
    pub const NONE: Self = Self {
        alt: false,
        ctrl: false,
        shift: false,
        mac_cmd: false,
        command: false,
    };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorIcon {
    #[default]
    Default,
    PointingHand,
    Text,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    Start,
    Move,
    End,
    Cancel,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    PointerMoved(Pos2),
    PointerGone,
    PointerButton {
        pos: Pos2,
        button: PointerButton,
        pressed: bool,
        modifiers: Modifiers,
    },
    Wheel {
        delta: Vec2,
        phase: TouchPhase,
        modifiers: Modifiers,
    },
    Key {
        key: Key,
        pressed: bool,
        repeat: bool,
        modifiers: Modifiers,
    },
    Text(String),
    Paste(String),
    Copy,
    Cut,
    Activate(u64),
}

impl Event {
    pub fn is_pointer(&self) -> bool {
        matches!(
            self,
            Self::PointerMoved(_) | Self::PointerGone | Self::Wheel { .. }
        )
    }

    pub fn mirrored(self, mirror: impl Fn(Pos2) -> Pos2) -> Self {
        match self {
            Self::PointerMoved(pos) => Self::PointerMoved(mirror(pos)),
            Self::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            } => Self::PointerButton {
                pos: mirror(pos),
                button,
                pressed,
                modifiers,
            },
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_names_resolve_to_keys() {
        assert_eq!(Key::from_name("ArrowLeft"), Some(Key::ArrowLeft));
        assert_eq!(Key::from_name("a"), Some(Key::A));
        assert_eq!(Key::from_name(" "), Some(Key::Space));
        assert_eq!(Key::from_name("Unidentified"), None);
    }

    #[test]
    fn mirroring_moves_pointer_events_only() {
        let flip = |pos: Pos2| Pos2::new(100.0 - pos.x, pos.y);
        assert_eq!(
            Event::PointerMoved(Pos2::new(10.0, 5.0)).mirrored(flip),
            Event::PointerMoved(Pos2::new(90.0, 5.0))
        );
        assert_eq!(Event::Copy.mirrored(flip), Event::Copy);
    }
}
