mod atlas;
mod colr;
mod emoji;
mod shaper;

pub use atlas::{COLOR_SIDE, GlyphAtlas, MASK_SIDE, SUBPIXELS, Slot, Upload};

pub use emoji::{Rasterizer, set_system_emoji};

pub use shaper::{Align, Glyph, Ink, Shaped, Shaper, Style};

#[cfg(test)]
mod tests {
    use super::*;

    const STYLE: Style = Style {
        size: 16.0,
        weight: 400.0,
        line_height: None,
        italic: false,
        tracking: 0.0,
        family: None,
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

    #[test]
    fn measured_size_matches_shaped_size_when_clipped() {
        let style = Style { lines: 2, ..STYLE };
        let text = "one two three four five six seven eight nine ten eleven twelve";
        let mut shaper = Shaper::new();
        for width in [None, Some(0.0), Some(90.0), Some(200.0)] {
            let shaped = shaper.shape(text, style, width);
            let (measured_width, measured_height) = shaper.measure(text, style, width);
            assert_eq!(measured_height, shaped.height);
            assert!((measured_width - shaped.width).abs() < 0.01);
        }
    }

    #[test]
    fn label_opening_up_looks_the_same_as_one_shaped_at_each_width() {
        let style = Style { lines: 1, ..STYLE };
        let mut kept = Shaper::new();
        for width in (1..30).chain((1..30).rev()).map(|step| step as f32 * 6.0 + 0.5) {
            let drawn = kept.shape("Recently watched", style, Some(width));
            let fresh = Shaper::new().shape("Recently watched", style, Some(width));
            let spots = |shaped: &Shaped| shaped.glyphs.iter().map(|glyph| (glyph.x, glyph.y)).collect::<Vec<_>>();
            assert_eq!((drawn.width, drawn.height), (fresh.width, fresh.height));
            assert_eq!(spots(&drawn), spots(&fresh));
        }
    }
}
