use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(in super::super) struct ClickTarget {
    pub(in super::super) id: u64,
    pub(in super::super) rect: [f32; 4],
    pub(in super::super) label: String,
}

pub(in super::super) struct TextRun {
    pub(in super::super) text: String,
    pub(in super::super) rect: [f32; 4],
    pub(in super::super) size: f32,
}

pub(super) fn click_targets(
    update: Option<&egui::accesskit::TreeUpdate>,
    runs: &[TextRun],
) -> Vec<ClickTarget> {
    let Some(update) = update else {
        return Vec::new();
    };
    update
        .nodes
        .iter()
        .filter(|(_, node)| {
            node.supports_action(egui::accesskit::Action::Click) && !node.is_disabled()
        })
        .filter_map(|(id, node)| {
            let bounds = node.bounds()?;
            let rect = [
                bounds.x0 as f32,
                bounds.y0 as f32,
                (bounds.x1 - bounds.x0) as f32,
                (bounds.y1 - bounds.y0) as f32,
            ];
            let label = node.label().map(str::to_owned).unwrap_or_else(|| {
                runs.iter()
                    .filter(|run| {
                        let x = run.rect[0] + run.rect[2] / 2.0;
                        let y = run.rect[1] + run.rect[3] / 2.0;
                        x >= rect[0]
                            && x <= rect[0] + rect[2]
                            && y >= rect[1]
                            && y <= rect[1] + rect[3]
                    })
                    .map(|run| run.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            });
            Some(ClickTarget {
                id: id.0,
                rect,
                label,
            })
        })
        .collect()
}

pub(super) fn collect_text_runs(
    shapes: &[egui::epaint::ClippedShape],
    viewport: egui::Rect,
) -> Vec<TextRun> {
    fn visit(shape: &egui::epaint::Shape, clip: egui::Rect, out: &mut Vec<TextRun>) {
        match shape {
            egui::epaint::Shape::Vec(shapes) => {
                shapes.iter().for_each(|shape| visit(shape, clip, out))
            }
            egui::epaint::Shape::Text(text) => {
                let galley = &text.galley;
                let string = galley.text().trim();
                if string.is_empty() || text.opacity_factor < 0.05 {
                    return;
                }
                let hidden = text.override_text_color.is_none()
                    && galley
                        .job
                        .sections
                        .iter()
                        .all(|section| section.format.color.a() == 0);
                if hidden {
                    return;
                }
                let rect = galley.rect.translate(text.pos.to_vec2());
                let visible = rect.intersect(clip);
                if visible.width() < 2.0 || visible.height() < 2.0 {
                    return;
                }
                let size = galley
                    .job
                    .sections
                    .first()
                    .map_or(14.0, |section| section.format.font_id.size);
                out.push(TextRun {
                    text: string.to_owned(),
                    rect: [rect.min.x, rect.min.y, rect.width(), rect.height()],
                    size,
                });
            }
            _ => {}
        }
    }
    let mut runs = Vec::new();
    for clipped in shapes {
        visit(
            &clipped.shape,
            clipped.clip_rect.intersect(viewport),
            &mut runs,
        );
    }
    runs
}
