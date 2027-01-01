struct Globals {
    size: vec2<f32>,
    srgb: f32,
    pad: f32,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;
@group(2) @binding(0) var ramps: texture_2d<f32>;
@group(2) @binding(1) var emoji: texture_2d<f32>;
@group(2) @binding(2) var gradients: texture_2d<f32>;

struct Instance {
    @location(0) rect: vec4<f32>,
    @location(1) clip: vec4<f32>,
    @location(2) radii: vec4<f32>,
    @location(3) color: vec4<f32>,
    @location(4) border: vec4<f32>,
    @location(5) params: vec4<f32>,
    @location(6) uv: vec4<f32>,
    @location(7) angle: f32,
};

struct Varying {
    @builtin(position) position: vec4<f32>,
    @location(0) pixel: vec2<f32>,
    @location(1) @interpolate(flat) index: u32,
    @location(2) @interpolate(flat, either) rect: vec4<f32>,
    @location(3) @interpolate(flat, either) clip: vec4<f32>,
    @location(4) @interpolate(flat, either) radii: vec4<f32>,
    @location(5) @interpolate(flat, either) color: vec4<f32>,
    @location(6) @interpolate(flat, either) border: vec4<f32>,
    @location(7) @interpolate(flat, either) params: vec4<f32>,
    @location(8) @interpolate(flat, either) uv: vec4<f32>,
    @location(9) screen: vec2<f32>,
    @location(10) ramp_at: vec2<f32>,
    @location(11) @interpolate(flat, either) sweep: vec3<f32>,
};

override GLYPH: bool = true;
override IMAGE: bool = true;
override RAMP: bool = true;
override ROUNDED: bool = true;
override SHADOW: bool = true;
override EDGES: bool = true;
override TURNED: bool = true;

const MARGIN: f32 = 1.0;

@vertex
fn vs(@builtin(vertex_index) vertex: u32, instance: Instance) -> Varying {
    let corner = vec2<f32>(f32(vertex & 1u), f32((vertex >> 1u) & 1u));
    var reach = 0.0;
    if (EDGES) {
        reach = MARGIN + select(0.0, instance.params.x, instance.params.y > 3.5 && instance.params.y < 4.5);
    }
    var min_xy = instance.rect.xy - vec2<f32>(reach);
    var max_xy = instance.rect.xy + instance.rect.zw + vec2<f32>(reach);
    if (!TURNED) {
        min_xy = max(min_xy, instance.clip.xy);
        max_xy = max(min(max_xy, instance.clip.zw), min_xy);
    }
    let pixel = mix(min_xy, max_xy, corner);
    let center = instance.rect.xy + instance.rect.zw * 0.5;
    let arm = pixel - center;
    var screen = pixel;
    if (TURNED && instance.angle != 0.0) {
        let turn = vec2<f32>(cos(instance.angle), sin(instance.angle));
        screen = center + vec2<f32>(arm.x * turn.x - arm.y * turn.y, arm.x * turn.y + arm.y * turn.x);
    }
    let ndc = vec2<f32>(screen.x / globals.size.x * 2.0 - 1.0, 1.0 - screen.y / globals.size.y * 2.0);
    var out: Varying;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.pixel = pixel;
    out.screen = screen;
    out.index = 0u;
    out.rect = instance.rect;
    out.clip = instance.clip;
    out.radii = instance.radii;
    out.color = instance.color;
    out.border = instance.border;
    out.params = instance.params;
    out.uv = instance.uv;
    out.ramp_at = vec2<f32>(0.0);
    out.sweep = vec3<f32>(0.0);
    if (RAMP && instance.params.z > 0.5) {
        let row = i32(instance.params.z) - 1;
        let axis = textureLoad(ramps, vec2<i32>(10, row), 0);
        let dir = axis.xy;
        let line = max(abs(instance.rect.z * dir.x) + abs(instance.rect.w * dir.y), 1.0);
        let unit = (pixel - instance.rect.xy) / max(instance.rect.zw, vec2<f32>(1.0));
        let t = dot((unit - vec2<f32>(0.5)) * instance.rect.zw, dir) / line + 0.5;
        let size = vec2<f32>(textureDimensions(gradients));
        out.ramp_at = vec2<f32>((t * (size.x - 1.0) + 0.5) / size.x, (f32(row) + 0.5) / size.y);
        if (axis.z > 0.5) {
            out.sweep = vec3<f32>(axis.z, axis.w, f32(row));
            out.ramp_at = pixel - center;
        }
    }
    return out;
}

fn to_linear(color: vec4<f32>) -> vec4<f32> {
    if (globals.srgb < 0.5 || color.a <= 0.0) {
        return color;
    }
    let straight = color.rgb / color.a;
    let low = straight / 12.92;
    let high = pow((straight + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    let linear = select(high, low, straight <= vec3<f32>(0.04045));
    return vec4<f32>(linear * color.a, color.a);
}

fn corner_radius(local: vec2<f32>, radii: vec4<f32>) -> f32 {
    if (local.y < 0.0) {
        return select(radii.y, radii.x, local.x < 0.0);
    }
    return select(radii.z, radii.w, local.x < 0.0);
}

fn coverage_of(pixel: vec2<f32>, rect: vec4<f32>, radii: vec4<f32>) -> vec2<f32> {
    let half_size = rect.zw * 0.5;
    let local = pixel - rect.xy - half_size;
    let radius = min(corner_radius(local, radii), min(half_size.x, half_size.y));
    let corner = abs(local) - half_size + vec2<f32>(radius);
    let distance = length(max(corner, vec2<f32>(0.0))) + min(max(corner.x, corner.y), 0.0) - radius;
    return vec2<f32>(clamp(0.5 - distance, 0.0, 1.0), distance);
}

fn swept(arm: vec2<f32>, rect: vec4<f32>, sweep: vec3<f32>) -> vec2<f32> {
    let half_size = max(rect.zw * 0.5, vec2<f32>(0.5));
    var t = length(arm / half_size) / sqrt(2.0);
    if (sweep.x > 1.5) {
        t = length(arm) / length(half_size);
    }
    if (sweep.x > 2.5) {
        t = fract((atan2(arm.x, -arm.y) - sweep.y) / 6.28318530718);
    }
    let size = vec2<f32>(textureDimensions(gradients));
    return vec2<f32>((clamp(t, 0.0, 1.0) * (size.x - 1.0) + 0.5) / size.x, (sweep.z + 0.5) / size.y);
}

fn inner_coverage(pixel: vec2<f32>, rect: vec4<f32>, radii: vec4<f32>, widths: vec4<f32>) -> f32 {
    let low = rect.xy + widths.wx;
    let high = rect.xy + rect.zw - widths.yz;
    let local = pixel - (low + high) * 0.5;
    let outer = corner_radius(pixel - rect.xy - rect.zw * 0.5, radii);
    let near = vec2<f32>(select(widths.y, widths.w, local.x < 0.0), select(widths.z, widths.x, local.y < 0.0));
    let curve = max(vec2<f32>(outer) - near, vec2<f32>(0.0));
    let past = abs(local) - (high - low) * 0.5;
    let corner = past + curve;
    var distance = max(past.x, past.y);
    if (corner.x > 0.0 && corner.y > 0.0 && curve.x > 0.0 && curve.y > 0.0) {
        distance = (length(corner / curve) - 1.0) * min(curve.x, curve.y);
    }
    return clamp(0.5 - distance, 0.0, 1.0);
}

fn ring_side(local: vec2<f32>, size: vec2<f32>, widths: vec4<f32>) -> i32 {
    let reach = vec4<f32>(local.y, size.x - local.x, size.y - local.y, local.x);
    var side = 0;
    var best = 1.0e9;
    for (var k = 0; k < 4; k++) {
        if (widths[k] > 0.0 && reach[k] / widths[k] < best) {
            best = reach[k] / widths[k];
            side = k;
        }
    }
    return side;
}

fn dashed(along: f32, length: f32, dash: f32) -> f32 {
    let count = max(round((length / dash + 1.0) * 0.5), 1.0);
    let step = length / (count * 2.0 - 1.0);
    return select(0.0, 1.0, i32(floor(along / step)) % 2 == 0);
}

fn rounded_clip(pixel: vec2<f32>, row: i32) -> f32 {
    if (row < 0) {
        return 1.0;
    }
    let count = i32(textureLoad(ramps, vec2<i32>(8, row), 0).x);
    var coverage = 1.0;
    for (var k = 0; k < count; k++) {
        let rect = textureLoad(ramps, vec2<i32>(k * 2, row), 0);
        let radii = textureLoad(ramps, vec2<i32>(k * 2 + 1, row), 0);
        coverage *= coverage_of(pixel, rect, radii).x;
    }
    return coverage;
}

fn toned(color: vec4<f32>, row: i32) -> vec4<f32> {
    if (row < 0 || color.a <= 0.0) {
        return color;
    }
    let flags = textureLoad(ramps, vec2<i32>(8, row), 0);
    if (flags.y < 0.5) {
        return color;
    }
    var straight = color.rgb / color.a;
    if (globals.srgb > 0.5) {
        let bright = 1.055 * pow(straight, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
        straight = select(bright, straight * 12.92, straight <= vec3<f32>(0.0031308));
    }
    let source = vec4<f32>(straight, 1.0);
    let mapped = clamp(
        vec3<f32>(
            dot(textureLoad(ramps, vec2<i32>(11, row), 0), source),
            dot(textureLoad(ramps, vec2<i32>(12, row), 0), source),
            dot(textureLoad(ramps, vec2<i32>(13, row), 0), source),
        ),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
    let alpha = color.a * flags.z;
    return to_linear(vec4<f32>(mapped * alpha, alpha));
}

fn noise(pixel: vec2<f32>) -> f32 {
    return (fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715)))) - 0.5) / 255.0;
}

// A long fade has fewer 8-bit steps than pixels and shows as bands. Half a step of
// fixed noise hides them. The opacity alone does nothing over a dark picture, so the
// color gets its own noise. Colors are premultiplied and stay below the opacity.
fn dithered(color: vec4<f32>, pixel: vec2<f32>) -> vec4<f32> {
    if (color.a < 0.002) {
        return color;
    }
    let alpha = select(clamp(color.a + noise(pixel), 0.0, 1.0), color.a, color.a > 0.998);
    let rgb = color.rgb * (alpha / color.a) + noise(pixel.yx + vec2<f32>(47.0, 17.0));
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(alpha)), alpha);
}

@fragment
fn fs(in: Varying) -> @location(0) vec4<f32> {
    let color = paint(in);
    if (!ROUNDED) {
        return color;
    }
    return toned(color, i32(in.params.w) - 1);
}

fn paint(in: Varying) -> vec4<f32> {
    var at = in.pixel;
    if (TURNED) {
        at = in.screen;
        if (at.x < in.clip.x || at.y < in.clip.y || at.x >= in.clip.z || at.y >= in.clip.w) {
            discard;
        }
    }
    let mode = in.params.y;
    var shape = vec2<f32>(1.0, -1.0e4);
    if (EDGES) {
        shape = coverage_of(in.pixel, in.rect, in.radii);
    }
    let distance = shape.y;
    var clipped = 1.0;
    if (ROUNDED) {
        clipped = rounded_clip(at, i32(in.params.w) - 1);
    }
    let coverage = shape.x * clipped;

    let unit = (in.pixel - in.rect.xy) / max(in.rect.zw, vec2<f32>(1.0));
    let quad_uv = mix(in.uv.xy, in.uv.zw, clamp(unit, vec2<f32>(0.0), vec2<f32>(1.0)));
    let sample_uv = select(quad_uv, at / globals.size, mode > 2.5 && mode < 3.5);
    var sampled = vec4<f32>(0.0);
    if (IMAGE || GLYPH) {
        sampled = textureSample(tex, samp, sample_uv);
    }
    if (EDGES && mode > 5.5 && mode < 6.5) {
        let local = in.pixel - in.rect.xy;
        let side = ring_side(local, in.rect.zw, in.uv);
        var on = f32((i32(in.params.x) >> u32(side)) & 1);
        if (in.border.x > 0.0) {
            let level = side == 0 || side == 2;
            on *= dashed(select(local.y, local.x, level), select(in.rect.w, in.rect.z, level), in.border.x);
        }
        let ring = clamp(shape.x - inner_coverage(in.pixel, in.rect, in.radii, in.uv), 0.0, 1.0);
        return to_linear(in.color) * (ring * on * clipped);
    }
    if (SHADOW && EDGES && mode > 6.5) {
        let hollow = vec4<f32>(in.rect.xy + in.uv.xy + vec2<f32>(in.uv.z), max(in.rect.zw - vec2<f32>(in.uv.z * 2.0), vec2<f32>(0.0)));
        let depth = coverage_of(in.pixel, hollow, max(in.radii - vec4<f32>(in.uv.z), vec4<f32>(0.0))).y;
        let soft = max(in.uv.w * 0.5, 0.5);
        return to_linear(in.color) * (smoothstep(-soft, soft, depth) * coverage);
    }
    if (GLYPH && mode > 4.5 && mode < 5.5) {
        let glyph_color = textureSampleLevel(emoji, samp, quad_uv, 0.0);
        var inside = 1.0;
        if (EDGES) {
            inside = step(in.rect.x, in.pixel.x) * step(in.pixel.x, in.rect.x + in.rect.z)
                * step(in.rect.y, in.pixel.y) * step(in.pixel.y, in.rect.y + in.rect.w);
        }
        return to_linear(glyph_color) * (in.color.a * inside * clipped);
    }
    if (SHADOW && mode > 3.5 && mode < 4.5) {
        let soft = max(in.params.x * 0.5, 0.5);
        return to_linear(in.color) * ((1.0 - smoothstep(-soft, soft, distance)) * clipped);
    }
    if (GLYPH && mode > 1.5 && mode < 2.5) {
        var inside = 1.0;
        if (EDGES) {
            inside = step(in.rect.x, in.pixel.x) * step(in.pixel.x, in.rect.x + in.rect.z)
                * step(in.rect.y, in.pixel.y) * step(in.pixel.y, in.rect.y + in.rect.w);
        }
        return to_linear(in.color) * (sampled.r * inside * clipped);
    }
    var color = in.color;
    if (RAMP && in.params.z > 0.5) {
        var at_ramp = in.ramp_at;
        if (in.sweep.x > 0.5) {
            at_ramp = swept(in.ramp_at, in.rect, in.sweep);
        }
        color = dithered(textureSampleLevel(gradients, samp, at_ramp, 0.0), in.position.xy);
    }
    if (IMAGE && mode > 0.5 && mode < 1.5) {
        color = vec4<f32>(sampled.rgb * color.rgb, sampled.a * color.a);
    }
    color = to_linear(color);
    let width = in.params.x;
    if (width > 0.0) {
        let inner = clamp(0.5 - (distance + width), 0.0, 1.0);
        color = to_linear(in.border) * (1.0 - inner) + color * inner;
    }
    if (IMAGE && mode > 2.5) {
        color = color + sampled * (1.0 - color.a);
    }
    return color * coverage;
}
