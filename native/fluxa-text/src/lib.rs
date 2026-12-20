mod atlas;
mod shaper;

pub use atlas::{GlyphAtlas, Slot, Upload};

pub use shaper::{Align, Glyph, Shaped, Shaper, Style};

#[cfg(test)]
mod tests {
    use super::*;

    const STYLE: Style = Style {
        size: 16.0,
        weight: 400.0,
        line_height: 1.2,
        align: Align::Start,
        lines: 0,
    };

    #[test]
    fn arabic_runs_come_out_in_visual_order() {
        let mut shaper = Shaper::new();
        let shaped = shaper.shape("مرحبا", STYLE, None);
        assert!(!shaped.glyphs.is_empty());
        assert!(shaped.width > 0.0);
        assert!(shaped.glyphs.windows(2).all(|pair| pair[0].x <= pair[1].x));
    }

    #[test]
    fn wraps_at_max_width() {
        let mut shaper = Shaper::new();
        let wide = shaper.shape("one two three four five six", STYLE, None);
        let narrow = shaper.shape("one two three four five six", STYLE, Some(60.0));
        assert!(!wide.glyphs.is_empty());
        assert!(narrow.height > wide.height);
    }
}
