use super::*;

fn bled(mask: u8, safe: Insets) -> Insets {
    let side = |bit: u8, inset: f32| if mask & bit != 0 { inset } else { 0.0 };
    Insets {
        top: side(0b0001, safe.top),
        right: side(0b0010, safe.right),
        bottom: side(0b0100, safe.bottom),
        left: side(0b1000, safe.left),
    }
}

pub(super) fn margins(text: &str) -> [f32; 4] {
    let values: Vec<f32> = text
        .split_whitespace()
        .filter_map(|part| part.parse().ok())
        .collect();
    match values.as_slice() {
        [all] => [*all; 4],
        [top, right, bottom, left] => [*top, *right, *bottom, *left],
        _ => [24.0; 4],
    }
}

pub(super) fn corner(name: &str) -> usize {
    match name {
        "top-left" => 0,
        "top-right" => 1,
        "bottom-left" => 2,
        _ => 3,
    }
}

pub(super) fn items(align: Alignment) -> AlignItems {
    match align {
        Alignment::Start => AlignItems::START,
        Alignment::Center => AlignItems::CENTER,
        Alignment::End => AlignItems::END,
        Alignment::Stretch => AlignItems::STRETCH,
    }
}

fn rank_lead(skin: &Resolved, width: f32) -> f32 {
    if skin.kind == "image" {
        return 0.0;
    }
    prop(skin, "rank").parse().map_or(0.0, |rank| {
        crate::widgets::poster_overlay::lead_width(width * 1.5, rank)
    })
}

impl Widget {
    pub(super) fn layout(
        &self,
        view: Vec2,
        shaper: &SharedShaper,
        scale: f32,
        wordmark_aspect: f32,
        safe: Insets,
    ) -> Option<Spec> {
        let frame = [view.x, view.y, safe.top, safe.right, safe.bottom, safe.left].map(f32::to_bits);
        if let Some((kept, spec)) = self.spec.borrow().as_ref()
            && *kept == frame
        {
            return spec.clone();
        }
        let spec = self.lay(view, shaper, scale, wordmark_aspect, safe, None);
        *self.spec.borrow_mut() = Some((frame, spec.clone()));
        spec
    }

    pub(super) fn lay(
        &self,
        view: Vec2,
        shaper: &SharedShaper,
        scale: f32,
        wordmark_aspect: f32,
        safe: Insets,
        float_width: Option<f32>,
    ) -> Option<Spec> {
        let style = &self.style;
        let skin = &self.skin;
        if style.hidden
            || skin.kind == "fixed"
            || (style.opacity <= 0.0
                && !self.reveals
                && self.tween.is_none()
                && !skin.props.get("selected").is_some_and(truthy))
            || style.max_width.is_some_and(|width| width <= 0.0)
            || prop(skin, "expandedOnly") == "true"
            || (prop(skin, "float") == "true" && float_width.is_none())
        {
            return None;
        }
        let size = match skin.kind.as_str() {
            "input" => Vec2::new(
                0.0,
                crate::vars::px("screen-control-height")
                    + if prop(skin, "kind") == "search" { 4.0 } else { 0.0 },
            ),
            "image" => match skin.width.or(style.width).zip(skin.height.or(style.height)) {
                Some((width, height)) => Vec2::new(width, height),
                None if skin.width.or(style.width).is_some()
                    && style.aspect.is_some_and(|ratio| ratio > 0.0) =>
                {
                    let width = skin.width.or(style.width).unwrap_or_default();
                    Vec2::new(width, width / style.aspect.unwrap_or(1.0))
                }
                None if skin.fill || style.fill_space || prop(skin, "fit") == "cover" => Vec2::ZERO,
                None => {
                    let width = skin
                        .width
                        .or(style.width)
                        .unwrap_or(crate::geometry::metrics::theme().poster_width);
                    let ratio = style.aspect.filter(|ratio| *ratio > 0.0).unwrap_or(2.0 / 3.0);
                    Vec2::new(width, skin.height.or(style.height).unwrap_or(width / ratio))
                }
            },
            "icon" if !prop(skin, "logo").is_empty() && prop(skin, "logo") != "wordmark" => {
                let height: f32 = prop(skin, "size")
                    .parse()
                    .unwrap_or_else(|_| crate::vars::px("icon-button-size") * 0.5);
                LOGOS
                    .with(|logos| logos.borrow().get(prop(skin, "logo").as_ref()).copied())
                    .unwrap_or(Vec2::ZERO)
                    * height
            }
            "icon" | "qr" => Vec2::splat(prop(skin, "size").parse().unwrap_or_else(|_| {
                let full = crate::vars::px("icon-button-size");
                if skin.kind == "icon" {
                    full * 0.5
                } else {
                    full
                }
            })),
            _ => Vec2::ZERO,
        };
        let size = if prop(skin, "logo") == "wordmark" {
            Vec2::new(size.x * wordmark_aspect, size.y)
        } else {
            size
        };
        let shown = if skin.kind == "pager" {
            self.children
                .get(self.page.get().min(self.children.len().saturating_sub(1)))
        } else {
            None
        };
        let children = self
            .children
            .iter()
            .filter(|child| shown.is_none_or(|page| std::ptr::eq(*child, page)))
            .filter_map(|child| child.layout(view, shaper, scale, wordmark_aspect, safe));
        let mut layout = match skin.kind.as_str() {
            "pager" => Spec::column(children),
            "row" | "column" | "page" => {
                let row = style.direction.map_or(skin.kind == "row", |direction| {
                    direction == crate::theme::stylesheet::Direction::Row
                });
                if row && prop(skin, "wrap") == "true" {
                    Spec::row(children).wrap()
                } else if row {
                    Spec::row(children)
                } else {
                    Spec::column(children)
                }
            }
            "grid" => {
                let (cell, gap, ..) = grid_cells(skin, style, view, self.room);
                Spec::row(self.children.iter().filter_map(|child| {
                    let spec = child.layout(view, shaper, scale, wordmark_aspect, safe)?;
                    Some(if child.skin.props.contains_key("spacer") {
                        spec.width_pct(1.0)
                    } else {
                        spec.width(cell)
                    })
                }))
                .wrap()
                .gap(gap)
            }
            "spacer" => match skin.width.or(skin.height) {
                Some(px) if skin.grow.is_none() => Spec::leaf(Vec2::splat(px)),
                _ => Spec::leaf(Vec2::ZERO).grow(1.0),
            },
            "scroll" => {
                let kept = children.map(|child| child.shrink(0.0));
                if prop(skin, "axis") == "y" {
                    Spec::column(kept).min_height(0.0)
                } else {
                    Spec::row(kept).min_width(0.0)
                }
            }
            "stack" => {
                let nodes: Vec<_> = self
                    .children
                    .iter()
                    .filter(|child| shown.is_none_or(|page| std::ptr::eq(*child, page)))
                    .filter_map(|child| {
                        let node = child.layout(view, shaper, scale, wordmark_aspect, safe)?;
                        let cover = child.skin.kind == "image"
                            && prop(&child.skin, "fit") == "cover"
                            && child.skin.width.or(child.style.width).is_none();
                        let video = child.skin.kind == "video"
                            && child.skin.width.or(child.style.width).is_none();
                        let stretch = child.style.fill_space || child.skin.fill || cover || video;
                        Some(if stretch && child.style.bleed != 0 {
                            node.grow(1.0)
                        } else if stretch {
                            node.width_pct(1.0).height_pct(1.0)
                        } else {
                            node
                        })
                    })
                    .collect();
                Spec::stack(nodes)
            }
            "text" => {
                let shaper = shaper.clone();
                let text = skin.text.clone().unwrap_or_default();
                let text_style = self.text_style(&self.style);
                let wordmark = wordmark_aspect;
                let logo = prop(skin, "logo") == "wordmark";
                let key = {
                    use std::hash::{Hash, Hasher};
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    text.hash(&mut hasher);
                    text_style.size.to_bits().hash(&mut hasher);
                    text_style.weight.to_bits().hash(&mut hasher);
                    text_style.line_height.to_bits().hash(&mut hasher);
                    (text_style.align as u8).hash(&mut hasher);
                    text_style.lines.hash(&mut hasher);
                    logo.hash(&mut hasher);
                    wordmark.to_bits().hash(&mut hasher);
                    hasher.finish()
                };
                let clamped = text_style.lines > 0;
                let spec = Spec::measured(key, move |width| {
                    let (shaped_width, shaped_height) = shaper.lock().unwrap().measure(
                        &text,
                        text_style,
                        width.filter(|w| w.is_finite()),
                    );
                    let size = Vec2::new(shaped_width.ceil(), shaped_height);
                    if logo {
                        Vec2::new(size.x * wordmark, size.y)
                    } else {
                        size
                    }
                });
                if clamped { spec.min_width(0.0) } else { spec }
            }
            "image" if proportional(skin, style) => {
                let ratio = style.aspect.unwrap_or(1.0);
                Spec::measured(u64::from(ratio.to_bits()), move |width| {
                    let width = width.filter(|width| width.is_finite()).unwrap_or(size.x);
                    Vec2::new(width, width / ratio)
                })
            }
            _ => Spec::leaf(size),
        }
        .id(self.id);
        let fluid = float_width.or(skin.width).or(style.width).is_none()
            && calc_size(style.width_calc, view, None).is_none()
            && style.width_vw.is_none();
        if fluid && matches!(skin.kind.as_str(), "column" | "page") {
            layout = layout.min_width(0.0);
        }
        let bleed = bled(style.bleed, safe);
        let spread = bleed.left + bleed.right;
        let rise = bleed.top + bleed.bottom;
        let fixed = float_width
            .or(skin.width)
            .or(style.width)
            .or_else(|| calc_size(style.width_calc, view, None))
            .or_else(|| style.width_vw.map(|share| share * view.x));
        let lead = fixed.map_or(0.0, |width| rank_lead(skin, width));
        if let Some(width) = float_width
            .or(skin.width)
            .or(style.width)
            .or_else(|| calc_size(style.width_calc, view, None))
        {
            layout = layout.width(width + spread + lead);
            if let Some(ratio) = style.aspect.filter(|_| skin.height.or(style.height).is_none()) {
                layout = layout.aspect(ratio);
            }
        } else if let Some(share) = style.width_vw {
            layout = layout.width(share * view.x + spread + lead);
            if let Some(ratio) = style.aspect.filter(|_| skin.height.or(style.height).is_none()) {
                layout = layout.aspect(ratio);
            }
        } else if let Some(width) = style.width_pct.filter(|width| spread == 0.0 || *width < 1.0) {
            layout = layout.width_pct(width);
            if let Some(ratio) = style.aspect.filter(|_| skin.height.or(style.height).is_none()) {
                layout = layout.aspect(ratio);
            }
        } else if skin.kind == "input" {
            layout = layout.width_pct(1.0);
        }
        if let Some(height) = skin
            .height
            .or(style.height)
            .or_else(|| calc_size(style.height_calc, view, None))
        {
            layout = layout.height(height + rise);
        } else if let Some(height) = style.height_pct.filter(|height| rise == 0.0 || *height < 1.0) {
            layout = layout.height_pct(height);
        } else if let Some(share) = style.height_vh {
            layout = layout.height(share * view.y + rise);
        }
        if let Some(width) = style.min_width {
            layout = layout.min_width(width);
        }
        if let Some(width) = style.max_width {
            layout = layout.max_width(width);
        }
        let padding = skin
            .padding
            .or(style.padding_box)
            .unwrap_or([style.padding; 4]);
        let gutter = match skin.kind.as_str() {
            "page" => crate::vars::px("gutter"),
            "grid" => grid_cells(skin, style, view, self.room).2,
            _ => 0.0,
        };
        let inset = bled(style.inset, safe);
        layout = layout
            .padding(Insets {
                top: padding[0] + inset.top,
                right: padding[1] + inset.right + gutter,
                bottom: padding[2] + inset.bottom,
                left: padding[3] + inset.left + gutter + lead,
            })
            .gap(if skin.kind == "grid" {
                grid_cells(skin, style, view, self.room).1
            } else {
                skin.gap.unwrap_or(style.gap)
            });
        if matches!(skin.kind.as_str(), "page" | "grid") && skin.width.or(style.width).is_none() {
            layout = layout.align_self(AlignSelf::STRETCH);
        }
        if let Some(place) = style.place {
            let map = |align: Alignment| match align {
                Alignment::Start => AlignSelf::START,
                Alignment::Center => AlignSelf::CENTER,
                Alignment::End => AlignSelf::END,
                Alignment::Stretch => AlignSelf::STRETCH,
            };
            layout = layout.placed(place.horizontal.map(map), place.vertical.map(map));
        }
        let overlap = style.overlap_vh.max(0.0) * view.y;
        if overlap > 0.0 || bleed != Insets::default() {
            layout = layout.margin(Insets {
                left: -bleed.left,
                right: -bleed.right,
                top: -bleed.top - overlap,
                bottom: -bleed.bottom,
            });
        }
        if matches!(skin.kind.as_str(), "icon" | "qr") {
            layout = layout.align_self(AlignSelf::CENTER);
        }
        if let Some(grow) = skin.grow.or(style.grow) {
            layout = layout.grow(grow);
        }
        let bleeds_whole = bleed != Insets::default()
            && style.width_pct.is_some_and(|width| width >= 1.0)
            && style.height_pct.is_some_and(|height| height >= 1.0);
        if skin.fill || style.fill_space || bleeds_whole {
            layout = layout.grow(1.0).align_self(AlignSelf::STRETCH);
        } else if let Some(tween) = self.tween.as_ref()
            && (self.target.opacity <= 0.0 || tween.from.opacity <= 0.0)
            && self.natural.get() > 0.0
        {
            layout = layout.height(self.natural.get() * style.opacity.clamp(0.0, 1.0));
        }
        if let Some(place) = style.place {
            let row = skin.kind == "row";
            let (cross, main) = if row {
                (place.vertical, place.horizontal)
            } else {
                (place.horizontal, place.vertical)
            };
            if style.align.is_none()
                && let Some(cross) = cross
            {
                layout = layout.align(items(cross));
            }
            if style.justify.is_none()
                && let Some(main) = main
            {
                layout = layout.justify(match main {
                    Alignment::Center => JustifyContent::CENTER,
                    Alignment::End => JustifyContent::END,
                    _ => JustifyContent::START,
                });
            }
        }
        if let Some(align) = style.align {
            layout = layout.align(items(align));
        }
        if let Some(justify) = style.justify {
            layout = layout.justify(match justify {
                StyleJustify::Start => JustifyContent::START,
                StyleJustify::Center => JustifyContent::CENTER,
                StyleJustify::End => JustifyContent::END,
                StyleJustify::SpaceBetween => JustifyContent::SPACE_BETWEEN,
                StyleJustify::SpaceAround => JustifyContent::SPACE_AROUND,
                StyleJustify::SpaceEvenly => JustifyContent::SPACE_EVENLY,
            });
        }
        if prop(skin, "lift") == "true" {
            layout = Spec::column([layout]).padding(Insets {
                left: 0.0,
                top: crate::vars::px("card-lift"),
                right: 0.0,
                bottom: 0.0,
            });
        }
        Some(layout)
    }

    pub(super) fn text_style(&self, style: &Style) -> TextStyle {
        let (kind, _) = crate::skin::typography::text_style(self.skin.style.as_deref());
        let section = self
            .skin
            .style
            .as_deref()
            .is_some_and(|style| style.split_whitespace().any(|word| word == "section"));
        TextStyle {
            size: style.font_size.unwrap_or_else(|| {
                if section {
                    crate::vars::px("screen-section-title-size")
                } else {
                    kind.size()
                }
            }),
            weight: style.weight.unwrap_or(
                if section || matches!(kind, Type::Headline | Type::Title | Type::Label) {
                    700.0
                } else {
                    400.0
                },
            ),
            line_height: 1.2,
            align: Align::Start,
            lines: prop(&self.skin, "lines").parse().unwrap_or(0),
        }
    }
}
