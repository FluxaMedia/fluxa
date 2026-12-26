use std::sync::{Arc, OnceLock};

use unicode_segmentation::UnicodeSegmentation;

pub type Rasterizer = fn(&str, u32) -> Option<(u32, u32, Vec<u8>)>;

static SYSTEM: OnceLock<Rasterizer> = OnceLock::new();

pub fn set_system_emoji(rasterizer: Rasterizer) {
    let _ = SYSTEM.set(rasterizer);
}

pub(crate) fn system() -> Option<Rasterizer> {
    SYSTEM.get().copied()
}

fn pictographic(c: char) -> bool {
    matches!(u32::from(c),
        0x1F004 | 0x1F0CF | 0x1F18E | 0x1F191..=0x1F19A | 0x1F1E6..=0x1F1FF | 0x1F300..=0x1FAFF
        | 0x231A | 0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD | 0x25FE | 0x2614 | 0x2615
        | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA | 0x26AB | 0x26BD | 0x26BE | 0x26C4
        | 0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2 | 0x26F3 | 0x26F5 | 0x26FA | 0x26FD | 0x2705
        | 0x270A | 0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797
        | 0x27B0 | 0x27BF | 0x2B1B | 0x2B1C | 0x2B50 | 0x2B55)
}

fn is_emoji(cluster: &str) -> bool {
    !cluster.contains('\u{FE0E}')
        && (cluster.contains(['\u{FE0F}', '\u{20E3}'])
            || cluster.chars().next().is_some_and(pictographic))
}

pub(crate) fn split(text: &str) -> (String, Vec<(usize, Arc<str>)>) {
    let mut plain = String::with_capacity(text.len());
    let mut emoji = Vec::new();
    for cluster in text.graphemes(true) {
        if is_emoji(cluster) {
            emoji.push((plain.len(), Arc::from(cluster)));
            plain.push('\u{FFFC}');
        } else {
            plain.push_str(cluster);
        }
    }
    (plain, emoji)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_leave_the_text_as_one_emoji_each() {
        let (plain, emoji) = split("5.1 \u{1F1F9}\u{1F1F7} / \u{1F1EC}\u{1F1E7}");
        assert_eq!(plain, "5.1 \u{FFFC} / \u{FFFC}");
        assert_eq!(emoji.iter().map(|(at, _)| *at).collect::<Vec<_>>(), [4, 10]);
    }
}
