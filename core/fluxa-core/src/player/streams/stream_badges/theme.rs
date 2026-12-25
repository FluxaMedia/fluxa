use super::{BadgeKind, BadgeLook};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Glass,
    Soft,
    Neon,
    Gold,
    Sunset,
    Cinema,
}

impl Theme {
    pub fn from_name(name: &str) -> Self {
        match name {
            "soft" => Self::Soft,
            "neon" => Self::Neon,
            "gold" => Self::Gold,
            "sunset" => Self::Sunset,
            "cinema" => Self::Cinema,
            _ => Self::Glass,
        }
    }

    pub fn look(self, kind: BadgeKind) -> BadgeLook {
        let index = match kind {
            BadgeKind::Resolution => 0,
            BadgeKind::Source => 1,
            BadgeKind::Hdr => 2,
            BadgeKind::Codec => 3,
            BadgeKind::Audio => 4,
            BadgeKind::Size => 5,
            BadgeKind::Seeders | BadgeKind::Custom => 6,
        };
        let filled = |fill: u32| BadgeLook {
            fill: Some(fill),
            ..BadgeLook::default()
        };
        let outline = |color: u32| BadgeLook {
            fill: Some(color),
            text: Some(color),
            outline: true,
            ..BadgeLook::default()
        };
        match self {
            Self::Glass => BadgeLook {
                glass: true,
                ..BadgeLook::default()
            },
            Self::Soft => BadgeLook {
                text: Some(0x1A1A1AFF),
                ..filled(
                    [
                        0xBBD3FFFF, 0xFFD3B0FF, 0xFFEBA6FF, 0xDCC8FFFF, 0xBDECD3FF, 0xDADDE3FF,
                        0xB5E9EEFF,
                    ][index],
                )
            },
            Self::Neon => outline(
                [
                    0x4DA3FFFF, 0xFF8A3DFF, 0xFFD400FF, 0xB57BFFFF, 0x2DFFA0FF, 0xC8CCD4FF,
                    0x3DF2FFFF,
                ][index],
            ),
            Self::Gold if index == 0 => BadgeLook {
                text: Some(0x111111FF),
                ..filled(0xF2C14EFF)
            },
            Self::Gold => BadgeLook {
                border: Some(0xF2C14E99),
                ..outline(0xF2C14EFF)
            },
            Self::Cinema if index == 0 => BadgeLook {
                text: Some(0x0B0B0CFF),
                ..filled(0xF2F2F2FF)
            },
            Self::Cinema => outline(0xE6E6E6FF),
            Self::Sunset => filled(
                [
                    0xE5484DFF, 0xF76B15FF, 0xF5A524FF, 0xD6409FFF, 0xB4415BFF, 0x5B3A4AFF,
                    0xE07A5FFF,
                ][index],
            ),
        }
    }
}
