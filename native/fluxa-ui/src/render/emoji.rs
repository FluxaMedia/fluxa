use std::sync::Arc;

use crate::gfx::text::{LayoutJob, TextFormat};
use crate::gfx::{Color32, FontId, Galley, Painter, Pos2, Response, Sense, Ui, Vec2};

use crate::{ArtworkPriority, HomeAssets, full_uv, text_primary};

const TWEMOJI: &str = "https://cdn.jsdelivr.net/gh/jdecked/twemoji@15.1.0/assets/72x72";

fn is_base(c: char) -> bool {
    matches!(c as u32,
        0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2300..=0x23FF | 0x2B00..=0x2BFF
        | 0x2190..=0x21FF | 0x3030 | 0x303D | 0x3297 | 0x3299 | 0x203C | 0x2049
        | 0x2139)
}

fn is_joiner(c: char) -> bool {
    matches!(c as u32, 0xFE0F | 0x200D | 0x20E3 | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F)
}

fn is_flag(c: char) -> bool {
    matches!(c as u32, 0x1F1E6..=0x1F1FF)
}

pub(crate) fn contains(text: &str) -> bool {
    text.chars().any(is_base)
}

pub(crate) fn job(text: &str, font: FontId, color: Color32, width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let hidden = FontId::new(0.01, font.family.clone());
    let mut run = String::new();
    let mut run_kind = 0;
    let mut open_flag = false;
    let mut after_zwj = false;
    for c in text.chars() {
        let kind = if is_joiner(c) || (is_flag(c) && open_flag) {
            open_flag = false;
            2
        } else if is_base(c) {
            open_flag = is_flag(c);
            1
        } else {
            open_flag = false;
            0
        };
        let next_emoji = kind == 1 && run_kind != 0 && !after_zwj;
        after_zwj = c == '\u{200D}';
        if (kind != run_kind || next_emoji) && !run.is_empty() {
            push(&mut job, &run, run_kind, &font, &hidden, color);
            if run_kind != 0 && (kind == 0 || next_emoji) {
                let flag = run.chars().any(is_flag);
                let pad = (font.size * if flag { 0.45 } else { 0.5 } / (font.size * 0.19)).ceil();
                job.append(
                    &" ".repeat(pad as usize),
                    0.0,
                    TextFormat::simple(font.clone(), Color32::TRANSPARENT),
                );
            } else if kind == 1 && run_kind == 0 {
                job.append(
                    " ",
                    0.0,
                    TextFormat::simple(font.clone(), Color32::TRANSPARENT),
                );
            }
            run.clear();
        }
        run_kind = kind;
        run.push(c);
    }
    push(&mut job, &run, run_kind, &font, &hidden, color);
    job
}

fn push(job: &mut LayoutJob, run: &str, kind: u8, font: &FontId, hidden: &FontId, color: Color32) {
    if run.is_empty() {
        return;
    }
    let format = match kind {
        0 => TextFormat::simple(font.clone(), color),
        1 => TextFormat::simple(font.clone(), Color32::TRANSPARENT),
        _ => TextFormat::simple(hidden.clone(), Color32::TRANSPARENT),
    };
    job.append(run, 0.0, format);
}

pub(crate) fn paint(
    painter: &Painter,
    pos: Pos2,
    galley: Arc<Galley>,
    assets: &mut impl HomeAssets,
) {
    painter.galley(pos, galley.clone(), text_primary());
    overlay(painter, pos, &galley, assets);
}

pub(crate) fn overlay(painter: &Painter, pos: Pos2, galley: &Galley, assets: &mut impl HomeAssets) {
    let mut clusters = Vec::new();
    for placed in &galley.rows {
        let glyphs = &placed.row.glyphs;
        let mut i = 0;
        while i < glyphs.len() {
            let first = &glyphs[i];
            if !is_base(first.chr) {
                i += 1;
                continue;
            }
            let mut chars = vec![first.chr];
            let mut j = i + 1;
            if is_flag(first.chr) {
                if glyphs.get(j).is_some_and(|glyph| is_flag(glyph.chr)) {
                    chars.push(glyphs[j].chr);
                    j += 1;
                }
            } else {
                while let Some(glyph) = glyphs.get(j) {
                    let after_zwj = chars.last() == Some(&'\u{200D}');
                    if is_joiner(glyph.chr) || (after_zwj && is_base(glyph.chr)) {
                        chars.push(glyph.chr);
                        j += 1;
                    } else {
                        break;
                    }
                }
            }
            let size = first.font_height;
            let left = pos.x + placed.pos.x + first.pos.x;
            let top = pos.y + placed.pos.y + first.pos.y - first.font_ascent;
            clusters.push((
                chars,
                crate::gfx::rect_at(Pos2::new(left, top), Vec2::splat(size)),
            ));
            i = j;
        }
    }
    let native = assets.has_native_emoji();
    for (chars, rect) in clusters {
        let url = format!("{TWEMOJI}/{}.png", code(&chars));
        let (texture, size) = if native {
            (assets.emoji(&chars.iter().collect::<String>()), None)
        } else {
            let texture = assets.texture_for(Some(&url), [72, 72], ArtworkPriority::Visible);
            (texture, assets.texture_size(Some(&url)))
        };
        if let Some(texture) = texture {
            let rect = if native {
                crate::geometry::flex::scaled(rect, 1.12)
            } else {
                rect.shrink(rect.width() * 0.06)
            };
            let target = match size {
                Some([width, height]) if width > 0 && height > 0 => {
                    let scale = (rect.width() / width as f32).min(rect.height() / height as f32);
                    crate::geometry::flex::centered(
                        rect,
                        Vec2::new(width as f32, height as f32) * scale,
                    )
                }
                _ => rect,
            };
            painter.image(texture, target, full_uv(), Color32::WHITE);
        }
    }
}

fn code(chars: &[char]) -> String {
    let keep_fe0f = chars.contains(&'\u{200D}');
    chars
        .iter()
        .filter(|c| keep_fe0f || **c != '\u{FE0F}')
        .map(|c| format!("{:x}", *c as u32))
        .collect::<Vec<_>>()
        .join("-")
}

pub(crate) struct Label {
    pub wrap: bool,
    pub center: bool,
    pub line_height: Option<f32>,
    pub sense: Sense,
}

impl Default for Label {
    fn default() -> Self {
        Self {
            wrap: false,
            center: false,
            line_height: None,
            sense: Sense::hover(),
        }
    }
}

pub(crate) fn label(
    ui: &mut Ui,
    assets: &mut impl HomeAssets,
    text: &str,
    size: f32,
    color: Color32,
    options: Label,
) -> Response {
    let width = if options.wrap {
        ui.available_width()
    } else {
        f32::INFINITY
    };
    let mut layout = job(text, FontId::proportional(size), color, width);
    if let Some(height) = options.line_height {
        for section in &mut layout.sections {
            section.format.line_height = Some(height);
        }
    }
    let galley = ui.painter().layout_job(layout);
    let size = galley.size();
    let slot = if options.center {
        Vec2::new(ui.available_width().max(size.x), size.y)
    } else {
        size
    };
    let (rect, response) = ui.allocate_exact_size(slot, options.sense);
    let left = if options.center {
        rect.min.x + (slot.x - size.x) * 0.5
    } else {
        rect.min.x
    };
    paint(ui.painter(), Pos2::new(left, rect.min.y), galley, assets);
    response
}
