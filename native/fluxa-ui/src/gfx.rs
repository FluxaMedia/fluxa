mod containers;
mod context;
mod painter;
mod rects;
mod response;
mod text_edit;
mod ui;
mod widgets;

pub use containers::{
    Area, CentralPanel, Frame, Popup, ScrollArea, ScrollBarVisibility, ScrollOutput, ScrollSource,
};
pub use context::{Context, Data, Fonts, InputState, Pointer, RunOutput, fade_shape};
pub use egui::epaint::ClippedShape;
pub use egui::layers::ShapeIdx;
pub use fluxa_geom::TSTransform;
pub use painter::Painter;
pub use rects::{rect_around, rect_at, square_around};
pub use response::{InnerResponse, Response};
pub use text_edit::{CursorRange, TextEdit, TextEditOutput, set_cursor, set_selection};
pub use ui::Ui;
pub use widgets::{Button, Image, Label, RichText};

pub use egui::{
    CornerRadius, CursorIcon, Event, FontData, FontDefinitions, FontFamily, FontId, Galley, Id,
    Key, LayerId, Layout, Margin, Mesh, Modifiers, Order, PaintCallback, PointerButton,
    PopupCloseBehavior, RawInput, Sense, Shadow, Shape, Stroke, StrokeKind, SurrenderFocusOn,
    TextBuffer, TextFormat, TextureHandle, TextureId, TouchDeviceId, TouchId, TouchPhase,
    UiBuilder, emath, epaint, layers, scroll_area, text,
};
pub use fluxa_geom::{Align, Align2, Color32, Pos2, Rect, Vec2, vec2};

macro_rules! transparent {
    ($outer:ident, $inner:ty) => {
        impl $outer {
            #[allow(dead_code)]
            pub(in crate::gfx) fn wrap(inner: &$inner) -> &Self {
                unsafe { &*(inner as *const $inner as *const Self) }
            }

            #[allow(dead_code)]
            pub(in crate::gfx) fn wrap_mut(inner: &mut $inner) -> &mut Self {
                unsafe { &mut *(inner as *mut $inner as *mut Self) }
            }

            #[allow(dead_code)]
            pub(in crate::gfx) fn raw(&self) -> &$inner {
                &self.0
            }

            #[allow(dead_code)]
            pub(in crate::gfx) fn raw_mut(&mut self) -> &mut $inner {
                &mut self.0
            }
        }
    };
}
pub(in crate::gfx) use transparent;
