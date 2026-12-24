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

fn ramp_color(row: i32, t: f32) -> vec4<f32> {
    let first = textureLoad(ramps, vec2<i32>(8, row), 0);
    let second = textureLoad(ramps, vec2<i32>(9, row), 0);
    var segment = 0;
    var span = first.xy;
    if (t >= first.y) { segment = 1; span = first.yz; }
    if (t >= first.z) { segment = 2; span = first.zw; }
    if (t >= first.w) { segment = 3; span = vec2<f32>(first.w, second.x); }
    if (t >= second.x) { segment = 4; span = second.xy; }
    if (t >= second.y) { segment = 5; span = second.yz; }
    if (t >= second.z) { segment = 6; span = second.zw; }
    let fraction = clamp((t - span.x) / max(span.y - span.x, 0.00001), 0.0, 1.0);
    let low = textureLoad(ramps, vec2<i32>(segment, row), 0);
    let high = textureLoad(ramps, vec2<i32>(segment + 1, row), 0);
    return mix(low, high, fraction);
}

@fragment
fn fs(in: Varying) -> @location(0) vec4<f32> {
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
    if (GLYPH && mode > 4.5) {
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
    let ramp = i32(in.params.z) - 1;
    if (RAMP && ramp >= 0) {
        let dir = textureLoad(ramps, vec2<i32>(10, ramp), 0).xy;
        let line = max(abs(in.rect.z * dir.x) + abs(in.rect.w * dir.y), 1.0);
        let t = dot((unit - vec2<f32>(0.5)) * in.rect.zw, dir) / line + 0.5;
        color = ramp_color(ramp, t);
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
