use super::*;

fn settled(name: &str, raw: &str) -> Option<std::rc::Rc<Patch>> {
    type Known = std::collections::HashMap<
        (String, String),
        Option<std::rc::Rc<Patch>>,
        crate::util::fast::Build,
    >;
    thread_local! {
        static KNOWN: std::cell::RefCell<Known> = Default::default();
    }
    let lookup = |name: &str| scoped::lookup(name).or_else(|| crate::vars::raw(name));
    let key = (name.to_owned(), css::substitute(raw, &lookup).ok()?);
    KNOWN.with(|known| {
        if let Some(found) = known.borrow().get(&key) {
            return found.clone();
        }
        let patch = css::late(name, &key.1)
            .and_then(|props| parse::parse_patch(name, &Value::Object(props)))
            .ok()
            .map(std::rc::Rc::new);
        let mut known = known.borrow_mut();
        if known.len() > 4096 {
            known.clear();
        }
        known.insert(key, patch.clone());
        patch
    })
}

pub(super) fn apply(style: &mut Style, patch: &Patch) {
    for (name, raw) in &patch.deferred {
        if name == "font-size"
            && let Some(patch) = settled(name, raw)
        {
            apply(style, &patch);
        }
    }
    apply_known(style, patch);
    for (name, raw) in &patch.deferred {
        if name != "font-size"
            && let Some(patch) = settled(name, raw)
        {
            apply(style, &patch);
        }
    }
}

fn apply_known(style: &mut Style, patch: &Patch) {
    if let Some(size) = patch.font_size {
        style.font_size = Some(size.at(inherited_font_size()));
    }
    let em = style.font_size.unwrap_or_else(inherited_font_size);
    if let Some(paint) = &patch.fill {
        style.fill = resolve_paint(paint);
        style.gradient = None;
    }
    if let Some(spec) = &patch.gradient {
        let mut stops = [(0.0, Color32::TRANSPARENT); MAX_GRADIENT_STOPS];
        let count = spec.stops.len().min(MAX_GRADIENT_STOPS);
        for (index, (at, paint)) in spec.stops.iter().take(MAX_GRADIENT_STOPS).enumerate() {
            let fallback = if count > 1 {
                index as f32 / (count - 1) as f32
            } else {
                0.0
            };
            stops[index] = (at.unwrap_or(fallback), resolve_paint(paint));
        }
        style.gradient = Some(Gradient {
            angle: spec.angle,
            stops,
            len: count,
        });
    }
    if let Some(spec) = &patch.shadow {
        style.shadow = Some(Glow {
            x: spec.x,
            y: spec.y,
            blur: spec.blur,
            spread: spec.spread,
            color: resolve_paint(&spec.color),
        });
    }
    if let Some(margin) = patch.margin {
        style.margin = margin.at(em);
    }
    if let Some(blur) = patch.backdrop {
        style.backdrop = blur;
    }
    if patch.width.is_some()
        || patch.width_vw.is_some()
        || patch.width_pct.is_some()
        || patch.width_calc != 0
    {
        style.width = None;
        style.width_vw = None;
        style.width_pct = None;
        style.width_calc = 0;
    }
    if patch.height.is_some()
        || patch.height_vh.is_some()
        || patch.height_pct.is_some()
        || patch.height_calc != 0
    {
        style.height = None;
        style.height_vh = None;
        style.height_pct = None;
        style.height_calc = 0;
    }
    if let Some(width) = patch.width {
        style.width = Some(width.at(em));
    }
    if let Some(height) = patch.height {
        style.height = Some(height.at(em));
    }
    if patch.width_calc != 0 {
        style.width_calc = patch.width_calc;
    }
    if patch.height_calc != 0 {
        style.height_calc = patch.height_calc;
    }
    if let Some(width) = patch.column_width {
        style.column_width = Some(width.at(em));
    }
    if let Some(columns) = patch.columns {
        style.columns = Some(columns);
    }
    if let Some(share) = patch.width_vw {
        style.width_vw = Some(share);
    }
    if let Some(share) = patch.width_pct {
        style.width_pct = Some(share);
    }
    if let Some(share) = patch.height_pct {
        style.height_pct = Some(share);
    }
    if let Some(share) = patch.height_vh {
        style.height_vh = Some(share);
    }
    if let Some(aspect) = patch.aspect {
        style.aspect = Some(aspect);
    }
    if let Some(weight) = patch.weight {
        style.weight = Some(weight);
    }
    if let Some(value) = patch.stretch {
        style.stretch = value;
    }
    if let Some(value) = patch.squash {
        style.squash = value;
    }
    if let Some(value) = patch.magnify {
        style.magnify = value;
    }
    if let Some(value) = patch.reach {
        style.reach = value;
    }
    if let Some(paint) = &patch.text {
        style.text = resolve_paint(paint);
        style.text_declared = true;
    }
    if let Some(paint) = &patch.border {
        style.border = resolve_paint(paint);
    }
    if let Some(scale) = patch.scale {
        style.scale = scale;
    }
    if let Some(radius) = patch.radius {
        style.radius = radius;
    }
    if let Some(stroke) = patch.stroke {
        style.stroke = stroke;
    }
    if let Some(padding) = patch.padding {
        style.padding = padding.at(em);
        style.padding_box = Some([style.padding; 4]);
    }
    if let Some(sides) = patch.padding_box {
        style.padding_box = Some(sides.map(|length| length.at(em)));
    }
    for (side, length) in patch.padding_sides.iter().enumerate() {
        if let Some(length) = length {
            style.padding_box.get_or_insert([style.padding; 4])[side] = length.at(em);
        }
    }
    if let Some(gap) = patch.gap {
        style.gap = gap.at(em);
        style.gap_set = Some(style.gap);
    }
    if let Some(opacity) = patch.opacity {
        style.opacity = opacity;
    }
    if let Some(width) = patch.min_width {
        style.min_width = Some(width.at(em));
    }
    if let Some(width) = patch.max_width {
        style.max_width = Some(width.at(em));
    }
    if let Some(direction) = patch.direction {
        style.direction = Some(direction);
    }
    if let Some(align) = patch.align {
        style.align = Some(align);
    }
    if let Some(center) = patch.text_center {
        style.text_center = center;
    }
    if let Some(justify) = patch.justify {
        style.justify = Some(justify);
    }
    if let Some(place) = patch.place {
        style.place = Some(place);
    }
    if let Some(grow) = patch.grow {
        style.grow = Some(grow);
    }
    if let Some(hidden) = patch.hidden {
        style.hidden = hidden;
    }
    if let Some(overlap) = patch.overlap_vh {
        style.overlap_vh = overlap;
    }
    if let Some(bleed) = patch.bleed {
        style.bleed = bleed;
    }
    if let Some(ringless) = patch.ringless {
        style.ringless = ringless;
    }
    if let Some(inset) = patch.inset {
        style.inset = inset;
    }
    if let Some(fill_space) = patch.fill_space {
        style.fill_space = fill_space;
    }
    if let Some(order) = patch.order {
        style.order = order;
    }
    if let Some(rotate) = patch.rotate {
        style.rotate = rotate;
    }
    if let Some(offset) = patch.translate {
        style.translate = offset;
    }
    if let Some(clip) = patch.clip {
        style.clip = Some(clip);
    }
    if let Some(clips) = patch.clips_children {
        style.clips_children = clips;
    }
}
