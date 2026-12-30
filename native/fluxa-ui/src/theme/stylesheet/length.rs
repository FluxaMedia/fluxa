use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Length {
    Space(Space),
    Px(f32),
    /// Multiples of the root font size (`:root { font-size }`), written `1.5rem`.
    Rem(f32),
    /// Multiples of the element's own font size, or the parent's for `font-size`.
    Em(f32),
    Metric(Metric),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Metric {
    PosterWidth,
    PosterHeight,
    ContinueWidth,
    UprightWidth,
    UprightHeight,
    IconButton,
    ControlHeight,
    Gutter,
    GutterStart,
    SynopsisSize,
    LabelSize,
    ContinueHeight,
    WideWidth,
    WideHeight,
    SquareSize,
    CollectionWidth,
    CollectionHeight,
    CardTitle,
    CardSubtitle,
    CardPadding,
}

/// The root font size every `rem` is measured against. Skins set it once on
/// `:root` and change it per form factor in a media block.
pub(super) fn root_font_size() -> f32 {
    crate::vars::px("root-font-size").max(1.0)
}

/// The font size an element inherits, or the root size outside any scope.
pub(super) fn inherited_font_size() -> f32 {
    SCOPES
        .with(|stack| {
            stack
                .borrow()
                .iter()
                .rev()
                .find_map(|scope| scope.frame.font_size)
        })
        .unwrap_or_else(root_font_size)
}

impl Length {
    /// Resolve against `em`, the font size that `em` units refer to here.
    pub(super) fn at(self, em: f32) -> f32 {
        match self {
            Length::Space(space) => space.px(),
            Length::Px(px) => px,
            Length::Rem(rem) => rem * root_font_size(),
            Length::Em(factor) => factor * em,
            Length::Metric(metric) => match metric {
                Metric::PosterWidth => crate::geometry::metrics::theme().poster_width,
                Metric::PosterHeight => crate::geometry::metrics::theme().poster_height,
                Metric::ContinueWidth => crate::geometry::metrics::theme().continue_width,
                Metric::UprightWidth => crate::geometry::metrics::theme().upright_width,
                Metric::UprightHeight => crate::geometry::metrics::theme().upright_height,
                Metric::IconButton => crate::vars::px("icon-button-size"),
                Metric::ControlHeight => crate::vars::px("screen-control-height"),
                Metric::Gutter => crate::vars::px("gutter"),
                Metric::GutterStart => crate::geometry::metrics::gutter_start(),
                Metric::SynopsisSize => hero_synopsis_size(),
                Metric::LabelSize => {
                    crate::vars::px("nav-label-size") + crate::geometry::dp::Dp::D2.px()
                }
                Metric::ContinueHeight => crate::geometry::metrics::theme().continue_height,
                Metric::WideWidth => crate::vars::px("collection-wide-width"),
                Metric::WideHeight => crate::vars::px("collection-wide-height"),
                Metric::SquareSize => crate::vars::px("collection-square-size"),
                Metric::CollectionWidth => crate::vars::px("collection-poster-width"),
                Metric::CollectionHeight => crate::vars::px("collection-poster-height"),
                Metric::CardTitle => crate::vars::px("screen-card-title-size"),
                Metric::CardSubtitle => crate::vars::px("screen-card-subtitle-size"),
                Metric::CardPadding => crate::vars::px("card-content-padding"),
            },
        }
    }

    pub(super) fn parse(value: &Value) -> Option<Self> {
        match value {
            Value::Number(number) => number.as_f64().map(|px| Length::Px(px as f32)),
            Value::String(text) if relative(text).is_some() => relative(text),
            Value::String(text) => Some(Length::Space(match text.as_str() {
                "s2" => Space::S2,
                "s4" => Space::S4,
                "s6" => Space::S6,
                "s8" => Space::S8,
                "s10" => Space::S10,
                "s12" => Space::S12,
                "s14" => Space::S14,
                "s16" => Space::S16,
                "s20" => Space::S20,
                "s24" => Space::S24,
                "s32" => Space::S32,
                "s48" => Space::S48,
                "poster-width" => return Some(Length::Metric(Metric::PosterWidth)),
                "poster-height" => return Some(Length::Metric(Metric::PosterHeight)),
                "continue-width" => return Some(Length::Metric(Metric::ContinueWidth)),
                "upright-width" => return Some(Length::Metric(Metric::UprightWidth)),
                "upright-height" => return Some(Length::Metric(Metric::UprightHeight)),
                "icon-button" => return Some(Length::Metric(Metric::IconButton)),
                "control-height" => return Some(Length::Metric(Metric::ControlHeight)),
                "gutter" => return Some(Length::Metric(Metric::Gutter)),
                "gutter-start" => return Some(Length::Metric(Metric::GutterStart)),
                "synopsis-size" => return Some(Length::Metric(Metric::SynopsisSize)),
                "label-size" => return Some(Length::Metric(Metric::LabelSize)),
                "continue-height" => return Some(Length::Metric(Metric::ContinueHeight)),
                "wide-width" => return Some(Length::Metric(Metric::WideWidth)),
                "wide-height" => return Some(Length::Metric(Metric::WideHeight)),
                "square-size" => return Some(Length::Metric(Metric::SquareSize)),
                "collection-width" => return Some(Length::Metric(Metric::CollectionWidth)),
                "collection-height" => return Some(Length::Metric(Metric::CollectionHeight)),
                "card-title" => return Some(Length::Metric(Metric::CardTitle)),
                "card-subtitle" => return Some(Length::Metric(Metric::CardSubtitle)),
                "card-padding" => return Some(Length::Metric(Metric::CardPadding)),
                _ => return None,
            })),
            _ => None,
        }
    }
}

/// `1.5rem` / `.75em`: a relative length, or `None` for any other text.
pub(super) fn relative(text: &str) -> Option<Length> {
    let text = text.trim();
    if let Some(number) = text.strip_suffix("rem") {
        return number.trim().parse().ok().map(Length::Rem);
    }
    text.strip_suffix("em")?.trim().parse().ok().map(Length::Em)
}
