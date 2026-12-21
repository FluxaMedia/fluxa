use crate::*;

mod dialog;
mod image;
mod items;
mod page;
pub(crate) use image::fit_inside;
pub(crate) use items::{
    Item, item, lay,
    probing, widget};
pub(crate) mod layout_items {
    pub(crate) use super::items::{column, gap, row};
}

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
            Type::Headline => crate::vars::px("text-xl") * 1.6,
            Type::Title => crate::vars::px("text-xl"),
            Type::Subtitle => crate::vars::px("text-lg"),
            Type::Body => crate::vars::px("text-md"),
            Type::Meta => crate::vars::px("text-sm"),
            Type::Label => crate::vars::px("text-xs"),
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
