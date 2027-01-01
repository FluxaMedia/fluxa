use super::*;
use crate::theme::stylesheet::Fit;

const DRESSING_SLOT: u32 = 1 << 16;
const SHADOW_SLOT: u32 = 63;
const RESTING_DOT: f32 = 0.7;
const PLAIN_FOCUS_SCALE: f32 = 1.25;
const FULL_UV: fluxa_scene::Rect = fluxa_scene::Rect {
    x: 0.0,
    y: 0.0,
    w: 1.0,
    h: 1.0,
};

pub(super) struct Brush {
    pub(super) layer: i32,
    pub(super) clip: Rect,
    pub(super) rounded: Option<Shared<[Rounded]>>,
    pub(super) fade: f32,
    pub(super) parts: Vec<(u32, Node)>,
}

impl Brush {
    pub(super) fn push(&mut self, slot: u32, primitive: Primitive) {
        self.parts.push((
            slot,
            Node {
                layer: self.layer,
                clip: scene_rect(self.clip),
                rounded: self.rounded.clone(),
                primitive: primitive.faded(self.fade),
            },
        ));
    }

    fn quad(&mut self, slot: u32, rect: fluxa_scene::Rect, radius: f32, color: Rgba) {
        self.push(
            slot,
            Primitive::Quad {
                rect,
                radii: [radius; 4],
                fill: Fill::Solid(color),
                border: None,
                picture: None,
                backdrop: 0.0,
            },
        );
    }

    fn picture(
        &mut self,
        slot: u32,
        rect: fluxa_scene::Rect,
        radius: f32,
        tint: Rgba,
        texture: TextureKey,
        uv: fluxa_scene::Rect,
    ) {
        self.push(
            slot,
            Primitive::Quad {
                rect,
                radii: [radius; 4],
                fill: Fill::Solid(tint),
                border: None,
                picture: Some(Picture { texture, uv }),
                backdrop: 0.0,
            },
        );
    }

    pub(super) fn shadow(&mut self, rect: Rect, radius: f32, look: &Style) {
        let [second, third] = look.more_shadows;
        let glows = [look.shadow, second, third];
        for (slot, glow) in (0..).zip(glows) {
            let Some(glow) = glow.filter(|glow| !glow.inset && glow.color.a() > 0) else {
                continue;
            };
            let cast = rect.translate(Vec2::new(glow.x, glow.y)).expand(glow.spread);
            self.push(
                SHADOW_SLOT - slot,
                Primitive::Shadow {
                    rect: scene_rect(cast),
                    radius: radius + glow.spread,
                    blur: glow.blur,
                    color: rgba(glow.color),
                },
            );
            if let Some((_, node)) = self.parts.last_mut() {
                node.layer -= 1;
            }
        }
    }

    pub(super) fn inset_shadow(&mut self, rect: Rect, radii: [f32; 4], look: &Style) {
        let [second, third] = look.more_shadows;
        for glow in [third, second, look.shadow].into_iter().flatten() {
            if glow.inset && glow.color.a() > 0 {
                self.push(
                    1,
                    Primitive::Inset {
                        rect: scene_rect(rect),
                        radii,
                        offset: [glow.x, glow.y],
                        spread: glow.spread,
                        blur: glow.blur,
                        color: rgba(glow.color),
                    },
                );
            }
        }
    }

    pub(super) fn search_glyph(&mut self, rect: Rect) {
        let ink = rgba(crate::geometry::metrics::ink(crate::theme::style::tone::muted()));
        let stroke = crate::theme::style::stroke::icon();
        let anchor = Pos2::new(rect.left() + rect.height() * 0.5, rect.center().y);
        let ring = 6.0;
        let center = anchor - Vec2::splat(crate::vars::px("control-search-ring-offset"));
        self.push(
            4,
            Primitive::Quad {
                rect: fluxa_scene::Rect::new(center.x - ring, center.y - ring, ring * 2.0, ring * 2.0),
                radii: [ring; 4],
                fill: Fill::NONE,
                border: Some(Border {
                    width: stroke,
                    color: ink,
                }),
                picture: None,
                backdrop: 0.0,
            },
        );
        for step in 0..4 {
            let at = anchor + Vec2::splat(3.0 + step as f32);
            let dot = fluxa_scene::Rect::new(at.x - stroke * 0.5, at.y - stroke * 0.5, stroke, stroke);
            self.quad(5 + step, dot, stroke * 0.5, ink);
        }
    }

    pub(super) fn qr(&mut self, node: &Resolved, rect: Rect) {
        self.quad(4, scene_rect(rect), 16.0, Rgba::WHITE);
        let modules = prop(node, "modules");
        let count: usize = prop(node, "count").parse().unwrap_or(0);
        let Some(total) = count
            .checked_mul(count)
            .filter(|total| *total != 0 && *total <= modules.chars().count())
        else {
            return;
        };
        let inner = rect.shrink(rect.width() * 0.06);
        let cell = inner.width() / count as f32;
        for (index, _) in modules.chars().enumerate().take(total).filter(|(_, module)| *module == '1') {
            let module = fluxa_scene::Rect::new(
                inner.min.x + (index % count) as f32 * cell,
                inner.min.y + (index / count) as f32 * cell,
                cell.ceil(),
                cell.ceil(),
            );
            self.quad(16 + index as u32, module, 0.0, Rgba([0, 0, 0, 255]));
        }
    }

    pub(super) fn motion(&mut self, frame: &crate::AnimatedTexture, rect: Rect, radius: f32) {
        let dest = crate::widgets::kit::fit_inside(rect, frame.image_size);
        let corner = capped(radius, rect);
        let well = rgba(crate::theme::stylesheet::color("well"));
        self.quad(2, scene_rect(rect), corner, well);
        self.picture(
            3,
            scene_rect(dest),
            if inset(rect, dest) { 0.0 } else { corner },
            Rgba::WHITE,
            texture_key(frame.texture),
            scene_rect(frame.uv),
        );
    }
}

fn capped(radius: f32, rect: Rect) -> f32 {
    radius.min(rect.width().min(rect.height()) * 0.5)
}

fn inset(rect: Rect, dest: Rect) -> bool {
    rect.width() - dest.width() > 1.0 || rect.height() - dest.height() > 1.0
}

pub(super) fn contains(node: &Resolved) -> bool {
    matches!(prop(node, "fit").as_ref(), "contain" | "intrinsic")
}

impl Brush {
    pub(super) fn edges(
        &mut self,
        rect: Rect,
        radii: [f32; 4],
        sides: [(f32, Color32); 4],
        dash: Option<f32>,
    ) {
        let widths = sides.map(|(width, _)| width.max(0.0));
        let dash = dash.unwrap_or(0.0) * widths.into_iter().fold(0.0, f32::max);
        let mut colors: Vec<(Color32, u8)> = Vec::with_capacity(4);
        for (side, (width, color)) in sides.into_iter().enumerate() {
            if width <= 0.0 || color.a() == 0 {
                continue;
            }
            match colors.iter_mut().find(|(known, _)| *known == color) {
                Some((_, mask)) => *mask |= 1 << side,
                None => colors.push((color, 1 << side)),
            }
        }
        for (slot, (color, mask)) in (10..).zip(colors) {
            self.push(
                slot,
                Primitive::Ring {
                    rect: scene_rect(rect),
                    radii,
                    widths,
                    sides: mask,
                    dash,
                    color: rgba(color),
                },
            );
        }
    }
}

pub(super) struct Subject<'a> {
    pub(super) node: &'a Resolved,
    pub(super) look: &'a Style,
    pub(super) rect: Rect,
    pub(super) radius: f32,
    pub(super) context: &'a crate::gfx::Context,
    pub(super) shaper: &'a SharedShaper,
    pub(super) scale: f32,
}

pub(super) struct Field {
    pub(super) search: bool,
    pub(super) secret: bool,
    pub(super) focused: bool,
    pub(super) edit: Option<EditView>,
}

impl Subject<'_> {
    pub(super) fn text(&self, brush: &mut Brush, mut text_style: TextStyle, padding: [f32; 4], field: Option<Field>) {
        let (node, rect) = (self.node, self.rect);
        let value = prop(node, "value");
        let empty = value.is_empty();
        let content = match &field {
            Some(_) if empty => prop(node, "placeholder").into_owned(),
            Some(field) if field.secret => "•".repeat(value.chars().count()),
            Some(_) => value.to_string(),
            None => {
                let text = node.text.clone().unwrap_or_default();
                match self.look.letter.casing {
                    Some(casing) => casing.apply(text),
                    None => text,
                }
            }
        };
        let area = match &field {
            Some(field) if field.search => {
                let lead = rect.height() * 0.5 + crate::geometry::dp::Dp::D16.px();
                let trail = rect.height() * 0.5 * crate::vars::px("control-search-trail-ratio");
                Rect::from_min_max(
                    Pos2::new(rect.left() + lead, rect.top()),
                    Pos2::new((rect.right() - trail).max(rect.left() + lead), rect.bottom()),
                )
            }
            Some(_) => rect.shrink2(Vec2::new(crate::vars::px("space-4"), 0.0)),
            None => {
                let [top, right, bottom, left] = padding;
                Rect::from_min_max(rect.min + Vec2::new(left, top), rect.max - Vec2::new(right, bottom))
            }
        };
        if prop(node, "center") == "true" {
            text_style.align = Align::Center;
        }
        let unwrapped = self.look.letter.nowrap == Some(true) && text_style.lines == 0;
        let shaped = self.shaper.lock().unwrap().shape(
            &content,
            text_style,
            (field.is_none() && !unwrapped).then(|| area.width().max(1.0)),
        );
        let left = match text_style.align {
            Align::Center if unwrapped => area.center().x - shaped.width * 0.5,
            _ => area.left(),
        };
        let origin = [left, area.center().y - shaped.height * 0.5];
        let ink = if field.is_some() && empty {
            crate::geometry::metrics::theme().text_muted
        } else if self.look.text_declared || field.is_some() {
            self.look.text
        } else {
            crate::skin::typography::text_style(node.style.as_deref()).1.color()
        };
        if let Some(field) = field.filter(|field| field.focused) {
            let chars = value.chars().count();
            let measure = |count: usize| {
                if empty || count == 0 {
                    return 0.0;
                }
                let head: String = content.chars().take(count).collect();
                self.shaper.lock().unwrap().shape(&head, text_style, None).width
            };
            self.caret(brush, field.edit, chars, origin, shaped.height, measure);
        }
        let thick = (text_style.size / 14.0).max(self.scale.recip());
        let letter = self.look.letter;
        let marks = [(letter.underline, 0.12), (letter.strike, -0.3)];
        for (slot, (_, drop)) in (3..).zip(marks.iter().filter(|(on, _)| *on == Some(true))) {
            for [x, baseline, width] in &shaped.rules {
                let y = origin[1] + baseline + text_style.size * drop;
                let rule = fluxa_scene::Rect::new(origin[0] + x, y, *width, thick);
                brush.quad(slot, rule, 0.0, rgba(ink));
            }
        }
        brush.push(
            2,
            Primitive::Text {
                origin,
                shaped,
                color: rgba(ink),
                scale: 1.0,
            },
        );
    }

    fn caret(
        &self,
        brush: &mut Brush,
        edit: Option<EditView>,
        chars: usize,
        [x, y]: [f32; 2],
        height: f32,
        measure: impl Fn(usize) -> f32,
    ) {
        let ink = rgba(self.look.text);
        let line = self.scale.recip();
        let [low, high] = edit.map_or([chars, chars], |edit| {
            let [a, b] = edit.selection.map(|at| at.min(chars));
            [a.min(b), a.max(b)]
        });
        if low != high {
            let from = x + measure(low);
            let to = x + measure(high);
            let selection = fluxa_scene::Rect::new(from, y, to - from, height);
            brush.quad(7, selection, 0.0, Rgba([110, 150, 255, 100]));
        }
        if let Some([a, b]) = edit.and_then(|edit| edit.composing)
            && a != b
        {
            let from = x + measure(a.min(b).min(chars));
            let to = x + measure(a.max(b).min(chars));
            let underline = fluxa_scene::Rect::new(from, y + height - line * 2.0, to - from, line * 2.0);
            brush.quad(8, underline, 0.0, ink);
        }
        brush.quad(1, fluxa_scene::Rect::new(x + measure(high), y, line, height), 0.0, ink);
    }

    pub(super) fn logo(&self, brush: &mut Brush, texture: TextureKey) {
        brush.picture(3, scene_rect(self.rect), 0.0, Rgba::WHITE, texture, FULL_UV);
    }

    pub(super) fn icon(&self, brush: &mut Brush, assets: &impl HomeAssets, filled: f32, grown: bool) {
        let name = prop(self.node, "name");
        let solid = (filled > 0.0)
            .then(|| assets.icon(&format!("{name}Fill")))
            .flatten();
        let rect = if grown {
            Rect::from_center_size(self.rect.center(), self.rect.size() * PLAIN_FOCUS_SCALE)
        } else {
            self.rect
        };
        let tint = if self.look.text_declared {
            self.look.text
        } else {
            crate::geometry::metrics::theme().text_primary
        };
        let outline = if solid.is_some() { 1.0 - filled } else { 1.0 };
        if outline > 0.0
            && let Some(texture) = assets.icon(&name)
        {
            let faint = tint.gamma_multiply(outline);
            brush.picture(3, scene_rect(rect), 0.0, rgba(faint), texture_key(texture), FULL_UV);
        }
        let Some(solid) = solid else {
            return;
        };
        let outer = brush.rounded.clone();
        if filled < 1.0 {
            let radius = rect.width() * 0.72 * filled;
            let mut shapes = outer.as_deref().map_or_else(Vec::new, <[_]>::to_vec);
            shapes.push(Rounded {
                rect: scene_rect(rect.expand(radius - rect.width() / 2.0)),
                radii: [radius; 4],
            });
            brush.rounded = Some(Shared::from(shapes));
        }
        brush.picture(4, scene_rect(rect), 0.0, rgba(tint), texture_key(solid), FULL_UV);
        brush.rounded = outer;
    }

    pub(super) fn image(
        &self,
        brush: &mut Brush,
        assets: &impl HomeAssets,
        slot: u32,
        texture: TextureId,
        source: Option<&str>,
        target: [u32; 2],
    ) {
        let (node, rect) = (self.node, self.rect);
        let size = assets.texture_size(source).unwrap_or(target);
        let fit = self.look.fit;
        let contain = fit.map_or_else(|| contains(node), |fit| fit == Fit::Contain);
        let cover = fit.map_or_else(|| prop(node, "fit") == "cover", |fit| fit == Fit::Cover);
        let (dest, uv) = if fit == Some(Fit::Fill) {
            (rect, crate::render::paint::full_uv())
        } else if contain {
            let mut fitted = crate::widgets::kit::fit_inside(rect, size);
            if prop(node, "position") == "start" {
                fitted = fitted.translate(Vec2::new(
                    rect.left() - fitted.left(),
                    rect.bottom() - fitted.bottom(),
                ));
            }
            (fitted, crate::render::paint::full_uv())
        } else if cover {
            let profile = assets.artwork_focus(source);
            let mut focus = crate::render::paint::framed_focus(size, rect, profile.as_deref());
            if profile.is_none() {
                focus[1] = prop(node, "focus").parse().unwrap_or(0.5);
            }
            (rect, crate::render::paint::cover_uv_focus(size, rect, focus))
        } else {
            (rect, crate::render::paint::cover_uv(size, rect))
        };
        let radius = if contain && inset(rect, dest) {
            0.0
        } else {
            capped(self.radius, dest)
        };
        brush.picture(slot, scene_rect(dest), radius, Rgba::WHITE, texture_key(texture), scene_rect(uv));
    }

    pub(super) fn tiled(
        &self,
        brush: &mut Brush,
        assets: &impl HomeAssets,
        radii: [f32; 4],
        texture: TextureId,
        source: Option<&str>,
    ) {
        let Some(natural) = assets.texture_size(source) else {
            return;
        };
        let natural = Vec2::new(natural[0] as f32, natural[1] as f32);
        let outer = brush.rounded.clone();
        let mut shapes = outer.as_deref().map_or_else(Vec::new, <[_]>::to_vec);
        shapes.push(Rounded {
            rect: scene_rect(self.rect),
            radii,
        });
        brush.rounded = Some(Shared::from(shapes));
        let tiles = tiles::tiles(
            self.rect,
            natural,
            self.look.picture_size,
            self.look.picture_at,
            self.look.picture_repeat,
        );
        for (slot, tile) in (DRESSING_SLOT / 2..).zip(tiles) {
            brush.picture(slot, scene_rect(tile), 0.0, Rgba::WHITE, texture_key(texture), FULL_UV);
        }
        brush.rounded = outer;
    }

    pub(super) fn plane(&self, brush: &mut Brush, url: String) {
        let anchor = if prop(self.node, "position") == "start" {
            [0.0, 1.0]
        } else {
            [0.5, 0.5]
        };
        brush.push(
            3,
            Primitive::Hole {
                rect: scene_rect(self.rect),
                radius: capped(self.radius, self.rect),
                plane: Shared::new(Plane {
                    url,
                    contain: contains(self.node),
                    anchor,
                    video: false,
                }),
            },
        );
    }

    pub(super) fn dressing(
        &self,
        brush: &mut Brush,
        assets: &mut impl HomeAssets,
        card: Option<&crate::model::HomeCard>,
        rank: Option<usize>,
    ) {
        let rect = self.rect;
        let mut beside = Canvas::new(self.context, self.shaper, self.scale);
        let mut inside = Canvas::new(self.context, self.shaper, self.scale);
        if let Some(rank) = rank {
            crate::widgets::poster_overlay::number_beside(&mut beside, rect, rank);
        }
        if let Some(card) = card {
            crate::widgets::poster_overlay::dress(&mut inside, assets, rect, card);
        }
        if let Some(rank) = rank {
            crate::widgets::poster_overlay::number_over(&mut inside, rect, rank);
        }
        let mut slot = DRESSING_SLOT;
        for primitive in beside.parts {
            brush.push(slot, primitive);
            slot += 1;
        }
        let mut shapes = brush.rounded.as_deref().map_or_else(Vec::new, <[_]>::to_vec);
        shapes.push(Rounded {
            rect: scene_rect(rect),
            radii: [capped(self.radius, rect); 4],
        });
        let (clip, rounded) = (brush.clip, brush.rounded.replace(Shared::from(shapes)));
        brush.clip = clip.intersect(rect);
        for primitive in inside.parts {
            brush.push(slot, primitive);
            slot += 1;
        }
        brush.clip = clip;
        brush.rounded = rounded;
    }

    pub(super) fn video(&self, brush: &mut Brush, texture: TextureId, viewport: Viewport, clip: Rect) {
        let (node, rect) = (self.node, self.rect);
        let number = |name: &str| node.props.get(name).and_then(Value::as_f64);
        let radius = number("radius").unwrap_or(0.0) as f32;
        let (dest, uv) = match prop(node, "source").as_ref() {
            "player" => (rect, FULL_UV),
            "expanded" => {
                brush.quad(5, scene_rect(rect), 0.0, Rgba([0, 0, 0, 255]));
                let target = expanded_target(self.context, rect);
                (target, scene_rect(crate::render::paint::cover_uv([1920, 1080], target)))
            }
            _ => {
                if expanded_trailer(self.context).is_none() {
                    let part = |point: Pos2| {
                        Pos2::new(point.x / viewport.width.max(1.0), point.y / viewport.height.max(1.0))
                    };
                    self.context.data_mut(|data| {
                        data.insert_temp(Id::new("skin-video-area"), rect.intersect(clip));
                        data.insert_temp(
                            Id::new("skin-video-origin"),
                            Rect::from_min_max(part(rect.min), part(rect.max)),
                        );
                    });
                }
                let focus = number("focus").map_or(0.5, |value| value.clamp(0.0, 1.0) as f32);
                let uv = crate::render::paint::cover_uv_focus([1920, 1080], rect, [0.5, focus]);
                (rect, scene_rect(uv))
            }
        };
        if texture == crate::DOM_TRAILER {
            brush.push(
                6,
                Primitive::Hole {
                    rect: scene_rect(dest),
                    radius,
                    plane: Shared::new(Plane::video()),
                },
            );
        } else {
            brush.picture(6, scene_rect(dest), radius, Rgba::WHITE, texture_key(texture), uv);
        }
    }

    pub(super) fn seek(&self, brush: &mut Brush, marks: SeekMarks) {
        let rect = self.rect;
        let ink = rgba(crate::geometry::metrics::theme().text_primary);
        if let Some(x) = marks.dot {
            let rest = if marks.grown { 1.0 } else { RESTING_DOT };
            let radius = rect.height() * crate::vars::px("seek-dot-ratio") * rest;
            let mut dot = |slot: u32, radius: f32, color: Rgba| {
                let y = rect.center().y;
                let bounds = fluxa_scene::Rect::new(x - radius, y - radius, radius * 2.0, radius * 2.0);
                brush.quad(slot, bounds, radius, color);
            };
            dot(20, radius + crate::vars::px("seek-dot-halo"), Rgba([0, 0, 0, 90]));
            dot(21, radius, ink);
        }
        if let Some((x, time)) = marks.hover {
            self.seek_tip(brush, x, time, marks.duration, ink);
        }
    }

    fn seek_tip(&self, brush: &mut Brush, x: f32, time: f64, duration: f64, ink: Rgba) {
        let rect = self.rect;
        let preview = seek_preview(self.context);
        let clock = crate::format_time(time);
        let label = preview
            .chapter_at(time)
            .map_or_else(|| clock.clone(), |title| format!("{clock}  ·  {title}"));
        let shaped = self.shaper.lock().unwrap().shape(
            &label,
            TextStyle {
                size: crate::vars::px("control-text-sm"),
                weight: 500.0,
                line_height: None,
                italic: false,
                tracking: 0.0,
                family: None,
                align: Align::Start,
                lines: 1,
            },
            None,
        );
        let pad = crate::vars::px("seek-tip-pad");
        let still = preview.thumbnail_near(time, duration).map(|(_, texture)| {
            let aspect = self
                .context
                .texture_size(texture)
                .filter(|size| size[1] > 0)
                .map_or(16.0 / 9.0, |size| size[0] as f32 / size[1] as f32);
            let width = crate::vars::px("seek-preview-width");
            (texture, Vec2::new(width, width / aspect))
        });
        let body = still.map_or(Vec2::ZERO, |(_, size)| size);
        let width = shaped.width.max(body.x) + pad * 2.0;
        let lift = still.map_or(0.0, |_| body.y + pad);
        let height = shaped.height + pad + lift;
        let left = (x - width * 0.5).clamp(rect.left(), (rect.right() - width).max(rect.left()));
        let top = rect.top() - crate::vars::px("seek-tip-gap") - height;
        let radius = crate::vars::px("player-thumb-radius");
        let backdrop = Rgba([0, 0, 0, crate::vars::byte("player-thumb-backdrop")]);
        brush.quad(22, fluxa_scene::Rect::new(left, top, width, height), radius, backdrop);
        if let Some((texture, size)) = still {
            let bounds = fluxa_scene::Rect::new(left + (width - size.x) * 0.5, top + pad, size.x, size.y);
            brush.picture(23, bounds, radius, Rgba::WHITE, texture_key(texture), FULL_UV);
        }
        brush.push(
            24,
            Primitive::Text {
                origin: [left + (width - shaped.width) * 0.5, top + pad * 0.5 + lift],
                shaped,
                color: ink,
                scale: 1.0,
            },
        );
    }
}

#[derive(Clone, Copy)]
pub(super) struct SeekMarks {
    pub(super) hover: Option<(f32, f64)>,
    pub(super) dot: Option<f32>,
    pub(super) grown: bool,
    pub(super) duration: f64,
}

pub(super) fn seek_marks(node: &Resolved, rect: Rect, pointer: Option<Pos2>, focused: bool) -> Option<SeekMarks> {
    let drag = prop(node, "drag");
    let duration = prop(node, "max").parse::<f64>().ok().filter(|max| *max > 0.0)?;
    let scrub = prop(node, "scrub").parse::<f64>().ok();
    let position = prop(node, "position").parse::<f64>().ok();
    let x_of = |time: f64| rect.left() + rect.width() * (time / duration).clamp(0.0, 1.0) as f32;
    let grown = focused || pointer.is_some_and(|at| rect.contains(at));
    if drag == "volume" {
        return Some(SeekMarks { hover: None, dot: position.map(x_of), grown, duration });
    }
    let hover = pointer
        .filter(|at| rect.contains(*at))
        .map(|at| {
            let fraction = ((at.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
            (at.x, duration * f64::from(fraction))
        })
        .or_else(|| {
            let time = scrub.filter(|_| focused)?.clamp(0.0, duration);
            Some((x_of(time), time))
        });
    let dot = scrub.filter(|_| focused).or(position).map(x_of);
    Some(SeekMarks { hover, dot, grown, duration })
}
