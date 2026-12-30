use crate::*;

mod dialog;
mod image;
mod page;
pub(crate) use image::fit_inside;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Type {
    Headline,
    Title,
    Subtitle,
    Body,
    Meta,
    Label,
}

impl Type {
    pub(crate) fn size(self) -> f32 {
        match self {
            Type::Headline => crate::vars::px("control-text-xl") * 1.6,
            Type::Title => crate::vars::px("control-text-xl"),
            Type::Subtitle => crate::vars::px("control-text-lg"),
            Type::Body => crate::vars::px("control-text-md"),
            Type::Meta => crate::vars::px("control-text-sm"),
            Type::Label => crate::vars::px("control-text-xs"),
        }
    }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Primary,
    Secondary,
    Muted,
}

impl Role {
    pub(crate) fn color(self) -> Color32 {
        match self {
            Role::Primary => crate::geometry::metrics::theme().text_primary,
            Role::Secondary => crate::geometry::metrics::theme().text_secondary,
            Role::Muted => crate::geometry::metrics::theme().text_muted,
        }
    }
}
