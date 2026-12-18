use std::borrow::Cow;

use crate::gfx::{FontId, Ui};

fn plain(c: char) -> Option<char> {
    let code = c as u32;
    match code {
        0x1D400..=0x1D6A3 => {
            let index = (code - 0x1D400) % 52;
            Some(if index < 26 {
                (b'A' + index as u8) as char
            } else {
                (b'a' + (index - 26) as u8) as char
            })
        }
        0x1D7CE..=0x1D7FF => Some((b'0' + ((code - 0x1D7CE) % 10) as u8) as char),
        0xFF01..=0xFF5E => char::from_u32(code - 0xFEE0),
        _ => None,
    }
}

pub(crate) fn missing_as_plain<'a>(ui: &Ui, text: &'a str) -> Cow<'a, str> {
    if !text.chars().any(|c| plain(c).is_some()) {
        return Cow::Borrowed(text);
    }
    let font = FontId::proportional(14.0);
    ui.ctx().fonts_mut(|fonts| {
        Cow::Owned(
            text.chars()
                .map(|c| match plain(c) {
                    Some(base) if !fonts.has_glyph(&font, c) => base,
                    _ => c,
                })
                .collect(),
        )
    })
}
