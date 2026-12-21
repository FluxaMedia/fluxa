use super::*;

pub(super) struct Presentation {
    pub(super) layout: HomeLayout,
    pub(super) logical_size: [u32; 2],
    pub(super) screen_size: [u32; 2],
    pub(super) side_inset: f32,
    pub(super) passthrough: bool,
    pub(super) pipelined: bool,
    pub(super) hides_cursor: bool,
}

impl Gpu {
    pub(super) fn present_frame(
        &mut self,
        mut output: egui::FullOutput,
        frame: Presentation,
        pre_present: Option<&PrePresent>,
        timer: &mut FrameTimer,
    ) -> Result<FrameOutput, String> {
        let Presentation {
            layout,
            logical_size,
            screen_size,
            side_inset,
            passthrough,
            pipelined,
            hides_cursor,
        } = frame;
        timer.mark("draw");
        crate::render::frame::note_passes(output.platform_output.num_completed_passes);
        if side_inset > 0.0 {
            let delta = egui::vec2(side_inset, 0.0);
            for clipped in &mut output.shapes {
                clipped.clip_rect = clipped.clip_rect.translate(delta);
                clipped.shape.translate(delta);
            }
        }
        if self.mirror {
            fluxa_renderer::mirror::mirror_shapes(&mut output.shapes, logical_size[0] as f32);
        }
        let hdr_video_rect = self
            .hdr
            .is_some()
            .then(|| crate::playback::hdr::lift_video(&mut output.shapes, output.pixels_per_point))
            .flatten();
        if crate::images::dom_images::enabled() {
            crate::images::dom_images::lift(&mut output.shapes);
        } else if crate::images::dom_images::plane() {
            crate::images::dom_images::lift_plane(&mut output.shapes, output.pixels_per_point);
        }
        let text_runs = if self.collect_text {
            collect_text_runs(
                &output.shapes,
                egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(logical_size[0] as f32, logical_size[1] as f32),
                ),
            )
        } else {
            Vec::new()
        };
        let click_targets = if self.collect_text {
            click_targets(output.platform_output.accesskit_update.as_ref(), &text_runs)
        } else {
            Vec::new()
        };
        let backdrop = (!passthrough && self.hdr.is_none())
            .then(|| {
                let screen = egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(screen_size[0] as f32, screen_size[1] as f32)
                        / output.pixels_per_point,
                );
                fluxa_renderer::flatten::flatten(&mut output.shapes, screen)
            })
            .flatten();
        let clear = if passthrough {
            wgpu::Color::TRANSPARENT
        } else {
            backdrop.map_or(self.clear_color, |color| {
                clear_value(color, self.config.format.is_srgb())
            })
        };
        let screen_descriptor = ScreenDescriptor {
            size_in_pixels: screen_size,
            pixels_per_point: output.pixels_per_point,
        };
        let mut deltas = std::mem::take(&mut output.textures_delta);
        if pipelined {
            let presenter = self.presenter.get_or_insert_with(|| {
                Presenter::spawn(
                    self.device.clone(),
                    self.queue.clone(),
                    self.egui_renderer.clone(),
                    glass_style,
                )
            });
            presenter.submit(Frame {
                deltas,
                mesher: Mesher::of(&self.egui_context),
                shapes: output.shapes,
                passthrough,
                backdrop,
                descriptor: screen_descriptor,
                clear,
                surface: self.surface.clone(),
                picture: crate::render::refresh::taken_picture(),
            });
            timer.mark("queue");
        } else {
            let paint_jobs = self
                .egui_context
                .tessellate(output.shapes, output.pixels_per_point);
            timer.mark("tessellate");
            if crate::render::frame::stats_enabled() {
                crate::render::frame::note_paint(&paint_jobs);
            }
            self.egui_renderer
                .lock()
                .apply_texture_deltas(&self.device, &self.queue, &deltas);
            timer.mark("upload");
            let drawn =
                fingerprint(&paint_jobs, glass_style).map(|print| (print, passthrough, backdrop));
            timer.mark("fingerprint");
            let fresh = !deltas.set.is_empty();
            let freed: Vec<_> = deltas.free.iter().copied().collect();
            deltas.clear();
            let hdr_dirty = self.hdr.as_mut().is_some_and(|hdr| {
                hdr.set_video_rect(hdr_video_rect);
                hdr.report_first_video(&self.adapter.get_info());
                std::mem::take(&mut hdr.dirty)
            });
            if fresh || hdr_dirty || drawn.is_none() || drawn != self.presented {
                self.presented = None;
                let Some(surface) = self.surface.as_ref() else {
                    return Err("surface detached".to_owned());
                };
                let frame = match surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(frame)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
                    wgpu::CurrentSurfaceTexture::Timeout => {
                        return Err("surface timeout".to_owned());
                    }
                    wgpu::CurrentSurfaceTexture::Occluded => {
                        return Err("surface occluded".to_owned());
                    }
                    wgpu::CurrentSurfaceTexture::Outdated => {
                        return Err("surface outdated".to_owned());
                    }
                    wgpu::CurrentSurfaceTexture::Lost => return Err("surface lost".to_owned()),
                    wgpu::CurrentSurfaceTexture::Validation => {
                        return Err("surface validation error".to_owned());
                    }
                };
                timer.mark("acquire");
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let target = match self.hdr.as_mut() {
                    Some(hdr) => hdr.ui_target(&self.device, screen_size),
                    None => view.clone(),
                };
                let commands = self.egui_renderer.lock().render_frame(
                    &self.device,
                    &self.queue,
                    &target,
                    clear,
                    &paint_jobs,
                    &screen_descriptor,
                    glass_style,
                );
                timer.mark("encode");
                let composed = self
                    .hdr
                    .as_ref()
                    .and_then(|hdr| hdr.compose(&self.device, &self.queue, &view));
                {
                    let _queue = fluxa_renderer::queue_gate::guard();
                    self.queue.submit(std::iter::once(commands).chain(composed));
                }
                timer.mark("submit");
                if let Some(pre_present) = pre_present {
                    pre_present();
                }
                {
                    let _queue = fluxa_renderer::queue_gate::guard();
                    self.queue.present(frame);
                }
                timer.mark("present");
                self.presented = drawn;
            }
            self.egui_renderer.lock().free_textures(&freed);
        }
        Ok(FrameOutput {
            layout,
            cursor: if hides_cursor {
                egui::CursorIcon::None
            } else {
                output.platform_output.cursor_icon
            },
            copied: output.platform_output.commands.iter().rev().find_map(
                |command| match command {
                    egui::OutputCommand::CopyText(text) => Some(text.clone()),
                    _ => None,
                },
            ),
            wants_keyboard: self.egui_context.egui_wants_keyboard_input(),
            text_runs,
            click_targets,
            field: fluxa_ui::focused_field(fluxa_ui::gfx::Context::from_backend(
                &self.egui_context,
            )),
            caret: fluxa_ui::caret_rect(fluxa_ui::gfx::Context::from_backend(&self.egui_context))
                .map(|rect| [rect.min.x, rect.min.y, rect.width(), rect.height()]),
            repaint_delay: output
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .map_or(Duration::ZERO, |viewport| viewport.repaint_delay),
        })
    }
}
