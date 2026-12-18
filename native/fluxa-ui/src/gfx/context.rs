use super::{
    CursorIcon, FontDefinitions, FontId, Galley, Id, LayerId, Painter, Pos2, RawInput, Rect, Ui,
    Vec2, transparent,
};
use egui::emath::TSTransform;
use egui::epaint::text::LayoutJob;
use egui::layers::ShapeIdx;
use std::any::Any;
use std::sync::Arc;
use std::time::Duration;

pub struct MultiTouch {
    pub zoom_delta: f32,
    pub center_pos: Pos2,
    pub num_touches: usize,
}

#[derive(Clone, Default)]
#[repr(transparent)]
pub struct Context(egui::Context);

transparent!(Context, egui::Context);

#[repr(transparent)]
pub struct Data(egui::util::IdTypeMap);

transparent!(Data, egui::util::IdTypeMap);

impl Data {
    pub fn get_temp<T: 'static + Clone>(&self, id: Id) -> Option<T> {
        self.0.get_temp(id)
    }

    pub fn insert_temp<T: 'static + Any + Clone + Send + Sync>(&mut self, id: Id, value: T) {
        self.0.insert_temp(id, value);
    }

    pub fn remove<T: 'static>(&mut self, id: Id) {
        self.0.remove::<T>(id);
    }

    pub fn remove_temp<T: 'static + Default>(&mut self, id: Id) -> Option<T> {
        self.0.remove_temp(id)
    }

    pub fn get_temp_mut_or_default<T: 'static + Any + Clone + Send + Sync + Default>(
        &mut self,
        id: Id,
    ) -> &mut T {
        self.0.get_temp_mut_or_default(id)
    }
}

#[repr(transparent)]
pub struct Pointer(egui::PointerState);

transparent!(Pointer, egui::PointerState);

impl Pointer {
    pub fn hover_pos(&self) -> Option<Pos2> {
        self.0.hover_pos()
    }

    pub fn latest_pos(&self) -> Option<Pos2> {
        self.0.latest_pos()
    }

    pub fn interact_pos(&self) -> Option<Pos2> {
        self.0.interact_pos()
    }

    pub fn press_origin(&self) -> Option<Pos2> {
        self.0.press_origin()
    }

    pub fn delta(&self) -> Vec2 {
        self.0.delta()
    }

    pub fn press_start_time(&self) -> Option<f64> {
        self.0.press_start_time()
    }

    pub fn is_decidedly_dragging(&self) -> bool {
        self.0.is_decidedly_dragging()
    }

    pub fn primary_down(&self) -> bool {
        self.0.primary_down()
    }

    pub fn primary_pressed(&self) -> bool {
        self.0.primary_pressed()
    }

    pub fn primary_released(&self) -> bool {
        self.0.primary_released()
    }

    pub fn primary_clicked(&self) -> bool {
        self.0.primary_clicked()
    }

    pub fn any_click(&self) -> bool {
        self.0.any_click()
    }
}

#[repr(transparent)]
pub struct InputState(egui::InputState);

transparent!(InputState, egui::InputState);

impl InputState {
    pub fn modifiers(&self) -> super::Modifiers {
        self.0.modifiers
    }

    pub fn time(&self) -> f64 {
        self.0.time
    }

    pub fn stable_dt(&self) -> f32 {
        self.0.stable_dt
    }

    pub fn smooth_scroll_delta(&self) -> Vec2 {
        self.0.smooth_scroll_delta()
    }

    pub fn pointer(&self) -> &Pointer {
        Pointer::wrap(&self.0.pointer)
    }

    pub fn key_pressed(&self, key: super::Key) -> bool {
        self.0.key_pressed(key)
    }
}

#[repr(transparent)]
pub struct Fonts<'a>(egui::epaint::text::FontsView<'a>);

impl<'a> Fonts<'a> {
    pub fn layout_job(&mut self, job: LayoutJob) -> Arc<Galley> {
        self.0.layout_job(job)
    }

    pub fn row_height(&mut self, font: &FontId) -> f32 {
        self.0.row_height(font)
    }

    pub fn has_glyph(&mut self, font: &FontId, c: char) -> bool {
        self.0.has_glyph(font, c)
    }

    pub fn layout_no_wrap(
        &mut self,
        text: String,
        font: FontId,
        color: super::Color32,
    ) -> Arc<Galley> {
        self.0.layout_no_wrap(text, font, color)
    }

    pub fn layout(
        &mut self,
        text: String,
        font: FontId,
        color: super::Color32,
        wrap_width: f32,
    ) -> Arc<Galley> {
        self.0.layout(text, font, color, wrap_width)
    }
}

pub struct RunOutput(egui::FullOutput);

impl RunOutput {
    #[cfg(test)]
    pub(crate) fn same_paint(&self, other: &Self) -> bool {
        self.0.shapes == other.0.shapes
            && self.0.platform_output.cursor_icon == other.0.platform_output.cursor_icon
    }

    pub fn shape_count(&self) -> usize {
        self.0.shapes.len()
    }

    pub fn drop_without_applying_deltas(self) {
        self.0.drop_without_applying_deltas();
    }

    pub fn text_rows(&self, needle: &str) -> Option<usize> {
        fn find(shape: &egui::epaint::Shape, needle: &str) -> Option<usize> {
            match shape {
                egui::epaint::Shape::Text(text) if text.galley.text().contains(needle) => {
                    Some(text.galley.rows.len())
                }
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().find_map(|inner| find(inner, needle))
                }
                _ => None,
            }
        }
        self.0
            .shapes
            .iter()
            .find_map(|clipped| find(&clipped.shape, needle))
    }

    pub fn text_bounds(&self) -> Option<Rect> {
        fn collect(shape: &egui::epaint::Shape, clip: Rect, bounds: &mut Option<Rect>) {
            match shape {
                egui::epaint::Shape::Text(_) => {
                    let rect = shape.visual_bounding_rect().intersect(clip);
                    if rect.is_positive() {
                        *bounds = Some(bounds.map_or(rect, |known| known.union(rect)));
                    }
                }
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().for_each(|inner| collect(inner, clip, bounds));
                }
                _ => {}
            }
        }
        let mut bounds = None;
        for clipped in &self.0.shapes {
            collect(&clipped.shape, clipped.clip_rect, &mut bounds);
        }
        bounds
    }

    pub fn paints_text(&self, needle: &str) -> bool {
        self.0.shapes.iter().any(|clipped| {
            fn has(shape: &egui::epaint::Shape, needle: &str) -> bool {
                match shape {
                    egui::epaint::Shape::Text(text) => text.galley.text().contains(needle),
                    egui::epaint::Shape::Vec(shapes) => {
                        shapes.iter().any(|inner| has(inner, needle))
                    }
                    _ => false,
                }
            }
            has(&clipped.shape, needle)
        })
    }

    pub fn repaint_delay(&self) -> Duration {
        self.0
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::MAX, |viewport| viewport.repaint_delay)
    }
}

impl Context {
    pub fn silence_layout_debug(&self) {
        #[cfg(debug_assertions)]
        self.0
            .options_mut(|options| options.warn_on_id_clash = false);
        #[cfg(debug_assertions)]
        self.0.all_styles_mut(|style| {
            style.debug.warn_if_rect_changes_id = false;
            style.debug.show_unaligned = false;
        });
    }

    pub fn from_backend(inner: &egui::Context) -> &Self {
        Self::wrap(inner)
    }

    pub fn data<R>(&self, reader: impl FnOnce(&Data) -> R) -> R {
        self.0.data(|data| reader(Data::wrap(data)))
    }

    pub fn data_mut<R>(&self, writer: impl FnOnce(&mut Data) -> R) -> R {
        self.0.data_mut(|data| writer(Data::wrap_mut(data)))
    }

    pub fn input<R>(&self, reader: impl FnOnce(&InputState) -> R) -> R {
        self.0.input(|input| reader(InputState::wrap(input)))
    }

    pub fn fonts_mut<R>(&self, writer: impl FnOnce(&mut Fonts<'_>) -> R) -> R {
        self.0.fonts_mut(|fonts| {
            let fonts: &mut egui::epaint::text::FontsView<'_> = fonts;
            let wrapped = unsafe {
                &mut *(fonts as *mut egui::epaint::text::FontsView<'_> as *mut Fonts<'_>)
            };
            writer(wrapped)
        })
    }

    pub fn pixels_per_point(&self) -> f32 {
        self.0.pixels_per_point()
    }

    #[track_caller]
    pub fn request_repaint(&self) {
        crate::util::capture::mark_strict();
        self.0.request_repaint();
    }

    #[track_caller]
    pub fn request_repaint_after(&self, duration: Duration) {
        crate::util::capture::mark_strict();
        self.0.request_repaint_after(duration);
    }

    pub fn set_fonts(&self, fonts: FontDefinitions) {
        self.0.set_fonts(fonts);
    }

    pub fn layer_painter(&self, layer: LayerId) -> Painter {
        Painter::from_egui(self.0.layer_painter(layer))
    }

    pub fn cumulative_frame_nr(&self) -> u64 {
        self.0.cumulative_frame_nr()
    }

    pub fn cumulative_pass_nr(&self) -> u64 {
        self.0.cumulative_pass_nr()
    }

    #[cfg(test)]
    pub(crate) fn set_ppp_for_test(&self, ppp: f32) {
        self.0.set_pixels_per_point(ppp);
    }

    pub(crate) fn input_is_quiet(&self) -> bool {
        self.0.input(|input| {
            input.raw.events.is_empty()
                && input.raw.dropped_files.is_empty()
                && input.keys_down.is_empty()
                && !input.pointer.any_down()
                && !input.pointer.any_pressed()
                && !input.pointer.any_released()
                && input.pointer.delta() == Vec2::ZERO
                && input.smooth_scroll_delta() == Vec2::ZERO
                && input.zoom_delta() == 1.0
                && input.multi_touch().is_none()
        })
    }

    pub fn pointer_hover_pos(&self) -> Option<Pos2> {
        self.0.pointer_hover_pos()
    }

    pub fn pointer_latest_pos(&self) -> Option<Pos2> {
        self.0.pointer_latest_pos()
    }

    pub fn content_rect(&self) -> Rect {
        self.0.content_rect()
    }

    pub(crate) fn replay_cursor(&self, icon: CursorIcon) {
        self.0.set_cursor_icon(icon);
    }

    pub fn keyboard_focus(&self) -> Option<super::Id> {
        self.0.memory(|memory| memory.focused())
    }

    pub fn set_cursor_icon(&self, icon: CursorIcon) {
        crate::util::capture::note_cursor(icon);
        self.0.set_cursor_icon(icon);
    }

    pub fn move_to_top(&self, layer: LayerId) {
        self.0.move_to_top(layer);
    }

    pub fn set_transform_layer(&self, layer: LayerId, transform: TSTransform) {
        self.0.set_transform_layer(layer, transform);
    }

    pub fn layer_rect_to_global(&self, layer: LayerId, rect: Rect) -> Rect {
        self.0
            .layer_transform_to_global(layer)
            .map_or(rect, |transform| transform.mul_rect(rect))
    }

    pub fn layer_fade_since(&self, layer: LayerId, from: ShapeIdx, factor: f32) {
        self.0.graphics_mut(|graphics| {
            let list = graphics.entry(layer);
            let faded: Vec<_> = list.all_entries().skip(from.0).cloned().collect();
            for (offset, mut clipped) in faded.into_iter().enumerate() {
                fade_shape(&mut clipped.shape, factor);
                list.set(ShapeIdx(from.0 + offset), clipped.clip_rect, clipped.shape);
            }
        });
    }

    pub fn layer_cursor(&self, layer: LayerId) -> ShapeIdx {
        self.0
            .graphics_mut(|graphics| graphics.entry(layer).next_idx())
    }

    pub fn layer_shapes_since(
        &self,
        layer: LayerId,
        from: ShapeIdx,
    ) -> Vec<egui::epaint::ClippedShape> {
        self.0.graphics_mut(|graphics| {
            graphics
                .entry(layer)
                .all_entries()
                .skip(from.0)
                .cloned()
                .collect()
        })
    }

    pub fn layer_add_shapes(
        &self,
        layer: LayerId,
        shapes: impl IntoIterator<Item = egui::epaint::ClippedShape>,
    ) {
        self.0.graphics_mut(|graphics| {
            let list = graphics.entry(layer);
            for shape in shapes {
                list.add(shape.clip_rect, shape.shape);
            }
        });
    }

    pub fn transform_layer_since(&self, layer: LayerId, from: ShapeIdx, transform: TSTransform) {
        self.0.graphics_mut(|graphics| {
            let list = graphics.entry(layer);
            let end = list.next_idx();
            list.transform_range(from, end, transform);
        });
    }

    pub fn fade_and_shift_layers(&self, keep: &[Id], alpha: f32, shift: TSTransform) {
        let layers: Vec<LayerId> = self.0.memory(|memory| memory.layer_ids().collect());
        self.0.graphics_mut(|graphics| {
            for layer in layers {
                if layer.order == egui::Order::Background || keep.contains(&layer.id) {
                    continue;
                }
                let Some(list) = graphics.get_mut(layer) else {
                    continue;
                };
                let end = list.next_idx();
                list.transform_range(ShapeIdx(0), end, shift);
                for index in 0..end.0 {
                    list.mutate_shape(ShapeIdx(index), |clipped| {
                        egui::epaint::shape_transform::adjust_colors(
                            &mut clipped.shape,
                            move |color| *color = color.gamma_multiply(alpha),
                        );
                    });
                }
            }
        });
    }

    pub fn layer_id_at(&self, pos: Pos2) -> Option<LayerId> {
        self.0.layer_id_at(pos)
    }

    pub fn multi_touch(&self) -> Option<MultiTouch> {
        self.0.multi_touch().map(|touch| MultiTouch {
            zoom_delta: touch.zoom_delta,
            center_pos: touch.center_pos,
            num_touches: touch.num_touches,
        })
    }

    pub fn texture_size(&self, texture: super::TextureId) -> Option<[usize; 2]> {
        self.0
            .tex_manager()
            .read()
            .meta(texture)
            .map(|meta| meta.size)
    }

    pub(crate) fn load_repeating_texture(
        &self,
        name: &str,
        size: [usize; 2],
        pixels: Vec<super::Color32>,
    ) -> super::TextureHandle {
        self.0.load_texture(
            name,
            egui::ColorImage::new(size, pixels),
            egui::TextureOptions {
                wrap_mode: egui::TextureWrapMode::Repeat,
                ..egui::TextureOptions::NEAREST
            },
        )
    }

    pub fn keep_focus_on_click(&self, keep: bool) {
        self.0.options_mut(|options| {
            options.input_options.surrender_focus_on = if keep {
                egui::SurrenderFocusOn::Never
            } else {
                egui::SurrenderFocusOn::Clicks
            }
        });
    }

    pub fn has_focus(&self, id: Id) -> bool {
        self.0.memory(|memory| memory.has_focus(id))
    }

    pub fn request_focus(&self, id: Id) {
        self.0.memory_mut(|memory| memory.request_focus(id));
    }

    pub fn run_ui(&self, input: RawInput, mut run: impl FnMut(&mut Ui)) -> RunOutput {
        RunOutput(self.0.run_ui(input, |ui| run(Ui::wrap_mut(ui))))
    }

    pub fn run_pass(&self, input: RawInput, mut run: impl FnMut(&Context)) -> RunOutput {
        RunOutput(self.0.run_pass(input, |ctx| run(Context::wrap(ctx))))
    }
}

pub fn fade_shape(shape: &mut egui::epaint::Shape, factor: f32) {
    use egui::epaint::{Color32, Shape};
    match shape {
        Shape::Text(text) => {
            text.opacity_factor *= factor;
            if text.underline.color != Color32::PLACEHOLDER {
                text.underline.color = text.underline.color.gamma_multiply(factor);
            }
        }
        Shape::Vec(shapes) => {
            for shape in shapes {
                fade_shape(shape, factor);
            }
        }
        _ => egui::epaint::shape_transform::adjust_colors(shape, move |color| {
            if *color != Color32::PLACEHOLDER {
                *color = color.gamma_multiply(factor);
            }
        }),
    }
}
