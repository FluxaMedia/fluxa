use super::*;

pub(super) struct Ancestor {
    pub(super) serial: u64,
    pub(super) classes: Vec<std::sync::Arc<str>>,
    pub(super) key: String,
    pub(super) state_id: Id,
    pub(super) inherited: crate::theme::stylesheet::Style,
}

pub(super) fn class_name(class: &str) -> std::sync::Arc<str> {
    thread_local! {
        static NAMES: RefCell<HashMap<String, std::sync::Arc<str>, crate::util::fast::Build>> =
            RefCell::new(HashMap::default());
    }
    NAMES.with(|names| {
        let mut names = names.borrow_mut();
        if let Some(found) = names.get(class) {
            return found.clone();
        }
        let name: std::sync::Arc<str> = std::sync::Arc::from(class);
        names.insert(class.to_owned(), name.clone());
        name
    })
}

pub(super) fn index_positions(nodes: &[Resolved], into: &mut Positions) {
    for (index, node) in nodes.iter().enumerate() {
        into.insert(node.key.clone(), (index, nodes.len()));
        index_positions(&node.children, into);
    }
}

pub(super) type Positions = HashMap<String, (usize, usize), crate::util::fast::Build>;

thread_local! {
    static POSITIONS: RefCell<Vec<(Arc<Vec<Resolved>>, Arc<Positions>)>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn positions_of(tree: &Arc<Vec<Resolved>>) -> Arc<Positions> {
    if !crate::theme::stylesheet::uses_position() {
        return Arc::default();
    }
    POSITIONS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((_, found)) = cache.iter().find(|(known, _)| Arc::ptr_eq(known, tree)) {
            return found.clone();
        }
        let mut positions = Positions::default();
        index_positions(tree, &mut positions);
        let positions = Arc::new(positions);
        if cache.len() >= PREFETCH_PLANS {
            cache.remove(0);
        }
        cache.push((tree.clone(), positions.clone()));
        positions
    })
}

pub(super) type ClassParts = (&'static str, &'static [&'static str]);

pub(super) fn class_parts(node: &Resolved, position: Option<(usize, usize)>) -> Option<ClassParts> {
    struct Entry {
        class: Box<str>,
        kind: Box<str>,
        position: Option<(usize, usize)>,
        parts: Option<ClassParts>,
    }
    #[derive(Default)]
    struct Cache {
        generation: u64,
        entries: HashMap<u64, Vec<Entry>, crate::util::fast::Build>,
    }
    thread_local! {
        static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
    }
    let class = node.class.as_deref()?;
    let generation = crate::theme::stylesheet::generation();
    let key = crate::util::fast::hash((class, &node.kind, position));
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.generation != generation {
            cache.entries.clear();
            cache.generation = generation;
        }
        let bucket = cache.entries.entry(key).or_default();
        if let Some(found) = bucket.iter().find(|entry| {
            *entry.class == *class && *entry.kind == *node.kind && entry.position == position
        }) {
            return found.parts;
        }
        crate::util::stats::count(&crate::util::stats::CLASS_MISSES);
        let parts = compute_class_parts(class, &node.kind, position);
        bucket.push(Entry {
            class: class.into(),
            kind: node.kind.as_str().into(),
            position,
            parts,
        });
        parts
    })
}

pub(super) fn compute_class_parts(
    class: &str,
    kind: &str,
    position: Option<(usize, usize)>,
) -> Option<ClassParts> {
    let classes: Vec<&str> = class.split_whitespace().collect();
    let index = classes
        .iter()
        .position(|class| crate::theme::stylesheet::has_rule(class))?;
    let mut modifiers: Vec<String> = classes
        .iter()
        .enumerate()
        .filter(|(at, _)| *at != index)
        .map(|(_, class)| (*class).to_owned())
        .collect();
    let default = format!("<{kind}>");
    if crate::theme::stylesheet::has_rule(&default) {
        modifiers.push(default);
    }
    if let Some((at, count)) = position {
        if at == 0 {
            modifiers.push("first-child".to_owned());
        }
        if at + 1 == count {
            modifiers.push("last-child".to_owned());
        }
        if count == 1 {
            modifiers.push("only-child".to_owned());
        }
        modifiers.push(format!("nth-child({})", at + 1));
        modifiers.push(format!(
            "nth-child({})",
            if at % 2 == 0 { "odd" } else { "even" }
        ));
    }
    let leaked: Vec<&'static str> = modifiers
        .into_iter()
        .map(|modifier| &*Box::leak(modifier.into_boxed_str()))
        .collect();
    Some((
        Box::leak(classes[index].to_owned().into_boxed_str()),
        Box::leak(leaked.into_boxed_slice()),
    ))
}

/// The ancestor chain as style scopes without interaction state, for layout
/// styles: descendant selectors (`.rows li`) then size and space their nodes too.
pub(super) fn plain_frames(
    chain: &[std::rc::Rc<Ancestor>],
) -> Vec<crate::theme::stylesheet::Frame> {
    chain
        .iter()
        .flat_map(|ancestor| {
            ancestor.classes.iter().enumerate().map(|(at, class)| {
                let frame = crate::theme::stylesheet::Frame::plain(std::sync::Arc::clone(class), 0);
                if at == 0 {
                    frame.inheriting(&ancestor.inherited)
                } else {
                    frame
                }
            })
        })
        .collect()
}

pub(super) fn next_serial() -> u64 {
    thread_local! {
        static NEXT: Cell<u64> = const { Cell::new(1) };
    }
    NEXT.with(|next| {
        let serial = next.get();
        next.set(serial + 1);
        serial
    })
}

pub(super) fn shared_ancestor_states(
    context: &crate::gfx::Context,
    chain: &[std::rc::Rc<Ancestor>],
) -> std::rc::Rc<Vec<crate::theme::stylesheet::Frame>> {
    type Frames = std::rc::Rc<Vec<crate::theme::stylesheet::Frame>>;
    thread_local! {
        static STATES: RefCell<(u64, HashMap<u64, Frames, crate::util::fast::Build>)> =
            RefCell::new((0, HashMap::default()));
    }
    let frame = context.cumulative_frame_nr();
    let key = chain.last().map_or(0, |last| last.serial);
    STATES.with(|states| {
        let mut states = states.borrow_mut();
        if states.0 != frame {
            states.0 = frame;
            states.1.clear();
        }
        if let Some(found) = states.1.get(&key) {
            return found.clone();
        }
        let found = std::rc::Rc::new(ancestor_states(context, chain));
        states.1.insert(key, found.clone());
        found
    })
}

pub(super) fn ancestor_states(
    context: &crate::gfx::Context,
    chain: &[std::rc::Rc<Ancestor>],
) -> Vec<crate::theme::stylesheet::Frame> {
    let pointer = hover_pos(context);
    let mut found = Vec::new();
    for ancestor in chain {
        let recorded = context.data(|data| data.get_temp::<(Rect, u8)>(ancestor.state_id));
        let mut states = recorded.map_or(0, |(_, flags)| flags);
        if let Some((rect, _)) = recorded
            && pointer.is_some_and(|pos| rect.contains(pos))
        {
            states |= crate::theme::stylesheet::HOVERED;
        }
        for (at, class) in ancestor.classes.iter().enumerate() {
            let frame =
                crate::theme::stylesheet::Frame::plain(std::sync::Arc::clone(class), states);
            found.push(if at == 0 {
                frame.inheriting(&ancestor.inherited)
            } else {
                frame
            });
        }
    }
    found
}

pub(super) fn paint_box(
    painter: &crate::gfx::Painter,
    rect: Rect,
    radius: f32,
    style: &crate::theme::stylesheet::Style,
) {
    if let Some(glow) = style.shadow
        && glow.color.a() > 0
    {
        painter.add(
            crate::gfx::Shadow {
                offset: [glow.x.round() as i8, glow.y.round() as i8],
                blur: glow.blur.clamp(0.0, 255.0) as u8,
                spread: glow.spread.clamp(0.0, 255.0) as u8,
                color: glow.color.gamma_multiply(style.opacity),
            }
            .as_shape(rect, radius),
        );
    }
    if style.backdrop > 0.0 {
        painter.add(crate::gfx::Shape::Callback(crate::gfx::PaintCallback {
            rect,
            callback: std::sync::Arc::new(crate::Glass {
                radius: radius.min(rect.height() * 0.5).min(rect.width() * 0.5),
                tint: Color32::TRANSPARENT,
                refraction: 0.0,
                bevel: 1.0,
                rim: 0.0,
                frost: (style.backdrop / 16.0).clamp(0.0, 1.0),
            }),
        }));
    }
    match style.gradient {
        Some(gradient) => gradient_fill(painter, rect, radius, gradient, style),
        None => {
            painter.rect_filled(rect, radius, style.fill.gamma_multiply(style.opacity));
        }
    }
}

pub(super) fn shaped(style: &crate::theme::stylesheet::Style) -> bool {
    style.rotate != 0.0 || style.clip.is_some()
}

pub(super) fn outline(rect: Rect, style: &crate::theme::stylesheet::Style) -> Vec<Pos2> {
    let corner = |(x, y): (f32, f32)| {
        Pos2::new(
            rect.left() + rect.width() * x,
            rect.top() + rect.height() * y,
        )
    };
    let mut points: Vec<Pos2> = match &style.clip {
        Some(clip) => clip.points[..clip.len]
            .iter()
            .map(|at| corner(*at))
            .collect(),
        None => [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
            .map(corner)
            .to_vec(),
    };
    let angle = style.rotate.to_radians();
    if angle != 0.0 {
        let center = rect.center();
        let (sin, cos) = angle.sin_cos();
        for point in &mut points {
            let offset = *point - center;
            *point = center
                + Vec2::new(
                    offset.x * cos - offset.y * sin,
                    offset.x * sin + offset.y * cos,
                );
        }
    }
    points
}

fn cross(a: Pos2, b: Pos2, c: Pos2) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

pub(super) fn triangulate(points: &[Pos2]) -> Vec<u32> {
    let area: f32 = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a.x * b.y - b.x * a.y)
        .sum();
    let sign = if area >= 0.0 { 1.0 } else { -1.0 };
    let mut rest: Vec<u32> = (0..points.len() as u32).collect();
    let mut out = Vec::new();
    while rest.len() > 3 {
        let count = rest.len();
        let ear = (0..count).find(|&at| {
            let (a, b, c) = (
                rest[(at + count - 1) % count],
                rest[at],
                rest[(at + 1) % count],
            );
            let (pa, pb, pc) = (points[a as usize], points[b as usize], points[c as usize]);
            if cross(pa, pb, pc) * sign <= 0.0 {
                return false;
            }
            !rest.iter().any(|&other| {
                if other == a || other == b || other == c {
                    return false;
                }
                let p = points[other as usize];
                cross(pa, pb, p) * sign >= 0.0
                    && cross(pb, pc, p) * sign >= 0.0
                    && cross(pc, pa, p) * sign >= 0.0
            })
        });
        let at = ear.unwrap_or(0);
        out.extend([
            rest[(at + count - 1) % count],
            rest[at],
            rest[(at + 1) % count],
        ]);
        rest.remove(at);
    }
    out.extend(rest);
    out
}

pub(super) fn paint_shape(
    painter: &crate::gfx::Painter,
    rect: Rect,
    style: &crate::theme::stylesheet::Style,
) {
    let points = outline(rect, style);
    let mut mesh = crate::gfx::epaint::Mesh::default();
    let color = style.fill.gamma_multiply(style.opacity);
    for point in &points {
        mesh.colored_vertex(*point, color);
    }
    mesh.indices = triangulate(&points);
    painter.add(crate::gfx::Shape::mesh(mesh));
    if style.stroke > 0.0 && style.border.a() > 0 {
        painter.add(crate::gfx::Shape::closed_line(
            points,
            crate::gfx::Stroke::new(style.stroke, style.border.gamma_multiply(style.opacity)),
        ));
    }
}

fn clip_band(polygon: &[Pos2], along: &impl Fn(Pos2) -> f32, low: f32, high: f32) -> Vec<Pos2> {
    let clip = |points: Vec<Pos2>, keep: &dyn Fn(f32) -> f32| {
        let mut out = Vec::with_capacity(points.len() + 2);
        for (index, current) in points.iter().enumerate() {
            let next = points[(index + 1) % points.len()];
            let (a, b) = (keep(along(*current)), keep(along(next)));
            if a >= 0.0 {
                out.push(*current);
            }
            if (a >= 0.0) != (b >= 0.0) {
                out.push(current.lerp(next, a / (a - b)));
            }
        }
        out
    };
    let points = clip(polygon.to_vec(), &|t| t - low);
    if points.len() < 3 {
        return points;
    }
    clip(points, &|t| high - t)
}

#[derive(Clone)]
struct DitheredGradient {
    gradient: crate::theme::stylesheet::Gradient,
    perceptual: bool,
    width: usize,
    texture: crate::gfx::TextureHandle,
}

fn paint_dithered_gradient(
    painter: &crate::gfx::Painter,
    rect: Rect,
    gradient: crate::theme::stylesheet::Gradient,
    opacity: f32,
    perceptual: bool,
) {
    const NOISE_ROWS: usize = 32;
    let context = painter.ctx();
    let pixel_size = rect.size() * context.pixels_per_point();
    let vertical = gradient.angle == 180.0;
    let (length, cross) = if vertical {
        (pixel_size.y, pixel_size.x)
    } else {
        (pixel_size.x, pixel_size.y)
    };
    let width = (length.ceil() as usize).clamp(1, 2048);
    let key = Id::new("skin-dithered-gradients");
    let mut cache = context
        .data(|data| data.get_temp::<Vec<DitheredGradient>>(key))
        .unwrap_or_default();
    let texture = if let Some(entry) = cache.iter().find(|entry| {
        entry.width == width && entry.gradient == gradient && entry.perceptual == perceptual
    }) {
        entry.texture.id()
    } else {
        let stops = &gradient.stops[..gradient.len];
        let mut pixels = vec![Color32::TRANSPARENT; width * NOISE_ROWS];
        for x in 0..width {
            let position = (x as f32 + 0.5) / width as f32;
            let upper = stops.partition_point(|(at, _)| *at <= position);
            let (start, from) = stops[upper.saturating_sub(1)];
            let (end, to) = stops[upper.min(stops.len() - 1)];
            let fraction = if start == end {
                0.0
            } else {
                (position - start) / (end - start)
            };
            let fraction = if perceptual {
                let reverse = from.a() < to.a();
                let t = if reverse { 1.0 - fraction } else { fraction }.clamp(0.0, 1.0);
                // Ease the brightness ramp before converting it to linear-light coverage.
                let coverage = (t * t * (3.0 - 2.0 * t)).powf(2.2);
                if reverse { 1.0 - coverage } else { coverage }
            } else {
                fraction
            };
            let from = from.to_array();
            let to = to.to_array();
            let color = std::array::from_fn::<_, 4, _>(|index| {
                from[index] as f32 + (to[index] as f32 - from[index] as f32) * fraction
            });
            // Dither alpha before blending to break up near-black bands over bright artwork.
            for y in 0..NOISE_ROWS {
                let seed = (x as f32 * 0.067_110_56 + y as f32 * 0.005_837_15).fract();
                let threshold = (52.982_918 * seed).fract();
                let [r, g, b, a] = color.map(|value| (value + threshold).floor() as u8);
                pixels[y * width + x] = Color32::from_rgba_premultiplied(r, g, b, a);
            }
        }
        let texture =
            context.load_repeating_texture("skin-dithered-gradient", [width, NOISE_ROWS], pixels);
        let id = texture.id();
        if cache.len() >= 4 {
            cache.remove(0);
        }
        cache.push(DitheredGradient {
            gradient,
            perceptual,
            width,
            texture,
        });
        context.data_mut(|data| data.insert_temp(key, cache));
        id
    };
    let repeat = cross / NOISE_ROWS as f32;
    let tint = Color32::WHITE.gamma_multiply(opacity);
    if vertical {
        let mut mesh = crate::gfx::Mesh::with_texture(texture);
        for (pos, uv) in [
            (rect.left_top(), Pos2::ZERO),
            (rect.right_top(), Pos2::new(0.0, repeat)),
            (rect.right_bottom(), Pos2::new(1.0, repeat)),
            (rect.left_bottom(), Pos2::new(1.0, 0.0)),
        ] {
            mesh.vertices.push(crate::gfx::epaint::Vertex {
                pos,
                uv,
                color: tint,
            });
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3]);
        painter.add(crate::gfx::Shape::mesh(mesh));
    } else {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, repeat));
        painter.image(texture, rect, uv, tint);
    }
}

fn gradient_fill(
    painter: &crate::gfx::Painter,
    rect: Rect,
    radius: f32,
    gradient: crate::theme::stylesheet::Gradient,
    style: &crate::theme::stylesheet::Style,
) {
    let opacity = style.opacity;
    if radius <= 0.5 && gradient.len > 1 {
        let perceptual = gradient.len == 2 && style.perceptual_gradient();
        if gradient.angle == 90.0 || (perceptual && gradient.angle == 180.0) {
            paint_dithered_gradient(painter, rect, gradient, opacity, perceptual);
            return;
        }
    }
    let radius = radius
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0)
        .max(0.0);
    let mut outline = Vec::new();
    let corners = [
        (
            Pos2::new(rect.right() - radius, rect.top() + radius),
            -std::f32::consts::FRAC_PI_2,
        ),
        (
            Pos2::new(rect.right() - radius, rect.bottom() - radius),
            0.0,
        ),
        (
            Pos2::new(rect.left() + radius, rect.bottom() - radius),
            std::f32::consts::FRAC_PI_2,
        ),
        (
            Pos2::new(rect.left() + radius, rect.top() + radius),
            std::f32::consts::PI,
        ),
    ];
    let steps = if radius > 0.5 { 10 } else { 1 };
    for (center, start) in corners {
        for step in 0..=steps {
            let angle = start + std::f32::consts::FRAC_PI_2 * step as f32 / steps as f32;
            let normal = Vec2::new(angle.cos(), angle.sin());
            outline.push((center + normal * radius, normal));
        }
    }
    let angle = gradient.angle.to_radians();
    let direction = Vec2::new(angle.sin(), -angle.cos());
    let length = (rect.width() * angle.sin()).abs() + (rect.height() * angle.cos()).abs();
    let color_at = |point: Pos2| {
        let t = ((point - rect.center()).dot(direction) / length.max(0.001) + 0.5).clamp(0.0, 1.0);
        let stops = &gradient.stops[..gradient.len.max(1)];
        let mut color = stops[0].1;
        if t >= stops[stops.len() - 1].0 {
            color = stops[stops.len() - 1].1;
        } else {
            for pair in stops.windows(2) {
                if t >= pair[0].0 && t <= pair[1].0 {
                    let span = (pair[1].0 - pair[0].0).max(0.0001);
                    color = pair[0].1.lerp_to_gamma(pair[1].1, (t - pair[0].0) / span);
                    break;
                }
            }
        }
        color.gamma_multiply(opacity)
    };
    let feather = if radius > 0.5 { 0.5 } else { 0.0 };
    let mut mesh = crate::gfx::epaint::Mesh::default();
    let vertex = |pos: Pos2, color: Color32| crate::gfx::epaint::Vertex {
        pos,
        uv: Pos2::ZERO,
        color,
    };
    let edge: Vec<Pos2> = outline
        .iter()
        .map(|(point, normal)| *point - *normal * feather)
        .collect();
    let along = |point: Pos2| (point - rect.center()).dot(direction) / length.max(0.001) + 0.5;
    let stops = &gradient.stops[..gradient.len.max(1)];
    let mut cuts: Vec<f32> = stops.iter().map(|stop| stop.0.clamp(0.0, 1.0)).collect();
    cuts.extend([0.0, 1.0]);
    cuts.sort_by(f32::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 0.0001);
    for band in cuts.windows(2) {
        let slice = clip_band(&edge, &along, band[0], band[1]);
        if slice.len() < 3 {
            continue;
        }
        let base = mesh.vertices.len() as u32;
        for point in &slice {
            mesh.vertices.push(vertex(*point, color_at(*point)));
        }
        for index in 1..slice.len() as u32 - 1 {
            mesh.indices.extend([base, base + index, base + index + 1]);
        }
    }
    let count = outline.len() as u32;
    let base = mesh.vertices.len() as u32;
    for point in &edge {
        mesh.vertices.push(vertex(*point, color_at(*point)));
    }
    for (point, normal) in &outline {
        mesh.vertices
            .push(vertex(*point + *normal * feather, Color32::TRANSPARENT));
    }
    for index in 0..count {
        let next = (index + 1) % count;
        let (inner, inner_next) = (base + index, base + next);
        let (outer, outer_next) = (base + count + index, base + count + next);
        mesh.indices
            .extend([inner, outer, outer_next, inner, outer_next, inner_next]);
    }
    painter.add(crate::gfx::Shape::mesh(mesh));
}
