use crate::gfx::{Pos2, Rect, ScrollArea, Ui, UiBuilder};
use crate::gfx::{ScrollBarVisibility, ScrollOutput, ScrollSource};
use std::hash::Hash;

pub fn pan_area<R>(
    ui: &mut Ui,
    id: impl Hash + std::fmt::Debug,
    configure: impl FnOnce(ScrollArea) -> ScrollArea,
    add: impl FnOnce(&mut Ui) -> R,
) -> ScrollOutput<R> {
    let width = ui.available_width();
    let area = ScrollArea::both()
        .id_salt(id)
        .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
        .scroll_source(ScrollSource::ALL);
    configure(area).show(ui, |ui| {
        ui.set_max_width(width);
        add(ui)
    })
}

pub fn pan_row<R>(
    ui: &mut Ui,
    id: impl Hash + std::fmt::Debug,
    configure: impl FnOnce(ScrollArea) -> ScrollArea,
    add: impl FnOnce(&mut Ui) -> R,
) -> ScrollOutput<R> {
    let mut bounds = ui.available_rect_before_wrap();
    bounds.max.y = f32::INFINITY;
    let mut output = ui
        .scope_builder(UiBuilder::new().max_rect(bounds), |ui| {
            pan_area(ui, id, configure, add)
        })
        .inner;
    output.inner_rect.max.y = output
        .inner_rect
        .max
        .y
        .min(output.inner_rect.min.y + output.content_size.y);
    output
}

pub(crate) fn pan_scrolled<R>(
    ui: &mut Ui,
    id: crate::ScrollId,
    salt: impl Hash + std::fmt::Debug,
    target: f32,
    eased: bool,
    bleed: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> ScrollOutput<R> {
    let shown = crate::geometry::layout::resolve_scroll(ui.ctx(), id, target, eased);
    pan_shown(ui, id, salt, shown, bleed, add)
}

pub(crate) fn pan_shown<R>(
    ui: &mut Ui,
    id: crate::ScrollId,
    salt: impl Hash + std::fmt::Debug,
    shown: f32,
    bleed: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> ScrollOutput<R> {
    let column = ui.available_rect_before_wrap();
    let screen = ui.ctx().content_rect();
    let left = if bleed {
        (column.min.x - screen.min.x).max(0.0)
    } else {
        0.0
    };
    let right = if bleed {
        (screen.max.x - column.max.x).max(0.0)
    } else {
        0.0
    };
    let headroom = card_headroom();
    let bleed = Rect::from_min_max(
        Pos2::new(column.min.x - left, column.min.y - headroom),
        Pos2::new(column.max.x + right, f32::INFINITY),
    );
    let body_height = std::cell::Cell::new(0.0_f32);
    let mut row = ui.new_child(UiBuilder::new().max_rect(bleed).layout(*ui.layout()));
    let mut output = pan_row(
        &mut row,
        salt,
        |area| {
            area.horizontal_scroll_offset(shown)
                .scroll_source(ScrollSource::NONE)
        },
        |ui| {
            let body = Rect::from_min_max(
                Pos2::new(ui.max_rect().min.x + left, ui.max_rect().min.y + headroom),
                ui.max_rect().max,
            );
            let scope = ui.scope_builder(UiBuilder::new().max_rect(body), add);
            body_height.set(scope.response.rect.height());
            let inner = scope.inner;
            ui.expand_to_include_rect(crate::geometry::flex::trailing_point(ui.min_rect(), right));
            let floor = Pos2::new(ui.min_rect().min.x, ui.min_rect().bottom() + headroom);
            ui.expand_to_include_rect(Rect::from_min_size(floor, crate::gfx::Vec2::ZERO));
            inner
        },
    );
    ui.allocate_rect(
        crate::geometry::flex::with_height(column, body_height.get()),
        crate::gfx::Sense::hover(),
    );
    output.inner_rect = Rect::from_min_max(
        Pos2::new(
            output.inner_rect.min.x + left,
            output.inner_rect.min.y + headroom,
        ),
        Pos2::new(
            output.inner_rect.max.x - right,
            output.inner_rect.min.y + headroom + body_height.get(),
        ),
    );
    crate::report_scroll_region(
        ui.ctx(),
        crate::ScrollRegion {
            id,
            axis: crate::ScrollAxis::Horizontal,
            rect: output.inner_rect,
            max: (output.content_size.x - (output.inner_rect.width() + left + right)).max(0.0),
        },
    );
    output
}

pub fn pan_strip<R>(
    ui: &mut Ui,
    name: &'static str,
    add: impl FnOnce(&mut Ui) -> R,
) -> ScrollOutput<R> {
    let offset = crate::input::scroll_region::strip_offset(ui.ctx(), name);
    pan_scrolled(
        ui,
        crate::ScrollId::Strip(name),
        name,
        offset,
        true,
        true,
        add,
    )
}

pub fn pan_strip_within<R>(
    ui: &mut Ui,
    name: &'static str,
    add: impl FnOnce(&mut Ui) -> R,
) -> ScrollOutput<R> {
    let offset = crate::input::scroll_region::strip_offset(ui.ctx(), name);
    pan_scrolled(
        ui,
        crate::ScrollId::Strip(name),
        name,
        offset,
        true,
        false,
        add,
    )
}

pub fn pan_strip_shown<R>(
    ui: &mut Ui,
    name: &'static str,
    shown: f32,
    bleed: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> ScrollOutput<R> {
    pan_shown(ui, crate::ScrollId::Strip(name), name, shown, bleed, add)
}

pub fn resolve_strip(ui: &Ui, name: &'static str) -> f32 {
    let target = crate::input::scroll_region::strip_offset(ui.ctx(), name);
    crate::geometry::layout::resolve_scroll(ui.ctx(), crate::ScrollId::Strip(name), target, true)
}

fn card_headroom() -> f32 {
    let grow = (crate::vars::px("focused-scale") - 1.0).max(0.0)
        * crate::vars::px("poster-height-ratio")
        * crate::geometry::metrics::theme().poster_width
        * 0.5;
    crate::vars::px("card-lift") + grow
}
