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
            sweep: spec.sweep,
            stops,
            len: count,
        });
    }
    if let Some(spec) = &patch.shadow {
        let glow = |spec: &GlowSpec| Glow {
            inset: spec.inset,
            x: spec.x,
            y: spec.y,
            blur: spec.blur,
            spread: spec.spread,
            color: resolve_paint(&spec.color),
        };
        style.shadow = Some(glow(spec));
        style.more_shadows = std::array::from_fn(|at| patch.more_shadows[at].as_ref().map(glow));
    }
    for (side, length) in patch.margin_sides.iter().enumerate() {
        if let Some(length) = length {
            style.margin[side] = length.at(em);
        }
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
    if let Some(basis) = patch.basis {
        style.basis = Some(basis.at(em));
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
        style.side_colors = [None; 4];
    }
    for (side, paint) in patch.side_colors.iter().enumerate() {
        if let Some(paint) = paint {
            style.side_colors[side] = Some(resolve_paint(paint));
        }
    }
    if let Some(scale) = patch.scale {
        style.scale = scale;
    }
    if let Some(radius) = patch.radius {
        style.radius = radius;
        style.corners = [None; 4];
    }
    for (corner, length) in patch.corners.iter().enumerate() {
        if let Some(length) = length {
            style.corners[corner] = Some(length.at(em));
        }
    }
    if let Some(stroke) = patch.stroke {
        style.stroke = stroke;
        style.side_widths = [None; 4];
    }
    for (side, length) in patch.side_widths.iter().enumerate() {
        if let Some(length) = length {
            style.side_widths[side] = Some(length.at(em));
        }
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
        style.row_gap = None;
        style.column_gap = None;
    }
    if let Some(opacity) = patch.opacity {
        style.opacity = opacity;
    }
    let bounds = [
        (patch.min_width, &mut style.min_width),
        (patch.max_width, &mut style.max_width),
        (patch.min_height, &mut style.min_height),
        (patch.max_height, &mut style.max_height),
    ];
    for (index, (length, slot)) in bounds.into_iter().enumerate() {
        if let Some(length) = length {
            *slot = Some(length.at(em));
            style.bound_calc[index] = 0;
        } else if patch.bound_calc[index] != 0 {
            *slot = None;
            style.bound_calc[index] = patch.bound_calc[index];
        }
    }
    style.letter = patch.letter.or(style.letter);
    if let Some(tracking) = patch.tracking {
        style.letter.tracking = Some(tracking.at(em));
    }
    if let Some(value) = patch.ellipsis {
        style.ellipsis = Some(value);
    }
    if let Some(value) = patch.fit {
        style.fit = Some(value);
    }
    if let Some(value) = patch.absolute {
        style.absolute = Some(value);
    }
    if let Some(value) = patch.content {
        style.content = Some(value);
    }
    if let Some(value) = patch.container {
        style.container = Some(value);
    }
    if let Some(value) = patch.picture {
        style.picture = (!value.is_empty()).then_some(value);
    }
    style.picture_size = patch.picture_size.or(style.picture_size);
    style.picture_at = patch.picture_at.or(style.picture_at);
    style.picture_repeat = patch.picture_repeat.or(style.picture_repeat);
    style.container_name = patch.container_name.or(style.container_name);
    style.grid = patch.grid.over(style.grid);
    if let Some(layers) = &patch.layers {
        style.layers = std::array::from_fn(|at| {
            let spec = layers[at].as_ref()?;
            Some(match &spec.shadow {
                Some(paint) => fluxa_scene::Filter::Shadow {
                    offset: spec.offset,
                    blur: spec.blur,
                    color: crate::skin::rgba(resolve_paint(paint)),
                },
                None => fluxa_scene::Filter::Blur(spec.blur),
            })
        });
    }
    if let Some(value) = patch.dash {
        style.dash = (value > 0.0).then_some(value);
    }
    if let Some(value) = patch.z {
        style.z = Some(value);
    }
    for (side, length) in patch.offsets.iter().enumerate() {
        if let Some(length) = length {
            style.offsets[side] = Some(length.at(em));
        }
    }
    if let Some(value) = patch.lines {
        style.lines = Some(value);
    }
    if let Some(value) = patch.align_self {
        style.align_self = Some(value);
    }
    if let Some(value) = patch.shrink {
        style.shrink = Some(value);
    }
    if let Some(value) = patch.wrap {
        style.wrap = Some(value);
    }
    if let Some(gap) = patch.row_gap {
        style.row_gap = Some(gap.at(em));
    }
    if let Some(gap) = patch.column_gap {
        style.column_gap = Some(gap.at(em));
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
