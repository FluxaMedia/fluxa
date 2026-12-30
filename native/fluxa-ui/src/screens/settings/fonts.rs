use std::sync::RwLock;

pub const SUBTITLE_FONT_KEY: &str = "subtitleFont";
pub const SUBTITLE_FONT_DEFAULT: &str = "default";
pub const SUBTITLE_FONT_ADD: &str = "+add";
pub const SUBTITLE_FONT_REMOVE: &str = "+remove";

#[derive(Clone, Copy)]
struct Fonts {
    names: &'static [&'static str],
    choices: &'static [&'static str],
    can_add: bool,
}

static FONTS: RwLock<Fonts> = RwLock::new(Fonts {
    names: &[],
    choices: &[SUBTITLE_FONT_DEFAULT],
    can_add: false,
});

fn current() -> Fonts {
    *FONTS
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn set_subtitle_fonts<'a>(names: impl Iterator<Item = &'a str>, can_add: bool) {
    let names: Vec<&'static str> = names.map(|name| &*Box::leak(Box::from(name))).collect();
    let mut choices = vec![SUBTITLE_FONT_DEFAULT];
    choices.extend(&names);
    if can_add {
        choices.push(SUBTITLE_FONT_ADD);
    }
    if !names.is_empty() {
        choices.push(SUBTITLE_FONT_REMOVE);
    }
    *FONTS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Fonts {
        names: names.leak(),
        choices: choices.leak(),
        can_add,
    };
}

pub fn subtitle_font_names() -> &'static [&'static str] {
    current().names
}

pub fn can_add_subtitle_font() -> bool {
    current().can_add
}

pub fn subtitle_fonts_available() -> bool {
    let fonts = current();
    fonts.can_add || !fonts.names.is_empty()
}

pub(super) fn choices() -> &'static [&'static str] {
    current().choices
}
