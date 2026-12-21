struct Globals {
    size: vec2<f32>,
    srgb: f32,
    pad: f32,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct Instance {
    @location(0) rect: vec4<f32>,
    @location(1) clip: vec4<f32>,
    @location(2) radii: vec4<f32>,
    @location(3) color0: vec4<f32>,
    @location(4) color1: vec4<f32>,
    @location(5) color2: vec4<f32>,
    @location(6) color3: vec4<f32>,
    @location(7) stops: vec4<f32>,
    @location(8) border: vec4<f32>,
    @location(9) params: vec4<f32>,
    @location(10) uv: vec4<f32>,
};

struct Varying {
    @builtin(position) position: vec4<f32>,
    @location(0) pixel: vec2<f32>,
    @location(1) @interpolate(flat) index: u32,
    @location(2) rect: vec4<f32>,
    @location(3) clip: vec4<f32>,
    @location(4) radii: vec4<f32>,
    @location(5) color0: vec4<f32>,
    @location(6) color1: vec4<f32>,
    @location(7) border: vec4<f32>,
    @location(8) params: vec4<f32>,
    @location(9) uv: vec4<f32>,
    @location(10) color2: vec4<f32>,
    @location(11) color3: vec4<f32>,
    @location(12) stops: vec4<f32>,
};

const MARGIN: f32 = 1.0;

@vertex
fn vs(@builtin(vertex_index) vertex: u32, instance: Instance) -> Varying {
    let corner = vec2<f32>(f32(vertex & 1u), f32((vertex >> 1u) & 1u));
    let min_xy = instance.rect.xy - vec2<f32>(MARGIN);
    let max_xy = instance.rect.xy + instance.rect.zw + vec2<f32>(MARGIN);
    let pixel = mix(min_xy, max_xy, corner);
    let ndc = vec2<f32>(pixel.x / globals.size.x * 2.0 - 1.0, 1.0 - pixel.y / globals.size.y * 2.0);
    var out: Varying;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.pixel = pixel;
    out.index = 0u;
    out.rect = instance.rect;
    out.clip = instance.clip;
    out.radii = instance.radii;
    out.color0 = instance.color0;
    out.color1 = instance.color1;
    out.color2 = instance.color2;
    out.color3 = instance.color3;
    out.stops = instance.stops;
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

@fragment
fn fs(in: Varying) -> @location(0) vec4<f32> {
    if (in.pixel.x < in.clip.x || in.pixel.y < in.clip.y || in.pixel.x >= in.clip.z || in.pixel.y >= in.clip.w) {
        discard;
    }
    let mode = in.params.w;
    let half_size = in.rect.zw * 0.5;
    let local = in.pixel - in.rect.xy - half_size;
    let radius = min(corner_radius(local, in.radii), min(half_size.x, half_size.y));
    let corner = abs(local) - half_size + vec2<f32>(radius);
    let distance = length(max(corner, vec2<f32>(0.0))) + min(max(corner.x, corner.y), 0.0) - radius;
    let coverage = clamp(0.5 - distance, 0.0, 1.0);

    let unit = (in.pixel - in.rect.xy) / max(in.rect.zw, vec2<f32>(1.0));
    let sample_uv = mix(in.uv.xy, in.uv.zw, clamp(unit, vec2<f32>(0.0), vec2<f32>(1.0)));
    let sampled = textureSample(tex, samp, sample_uv);
    if (mode > 1.5) {
        let inside = step(in.rect.x, in.pixel.x) * step(in.pixel.x, in.rect.x + in.rect.z)
            * step(in.rect.y, in.pixel.y) * step(in.pixel.y, in.rect.y + in.rect.w);
        return to_linear(in.color0) * (sampled.r * inside);
    }
    let dir = in.params.yz;
    let line = max(abs(in.rect.z * dir.x) + abs(in.rect.w * dir.y), 1.0);
    let t = dot((unit - vec2<f32>(0.5)) * in.rect.zw, dir) / line + 0.5;
    var color = mix(in.color0, in.color1, clamp((t - in.stops.x) / max(in.stops.y - in.stops.x, 0.00001), 0.0, 1.0));
    color = mix(color, in.color2, clamp((t - in.stops.y) / max(in.stops.z - in.stops.y, 0.00001), 0.0, 1.0));
    color = mix(color, in.color3, clamp((t - in.stops.z) / max(in.stops.w - in.stops.z, 0.00001), 0.0, 1.0));
    if (mode > 0.5) {
        color = vec4<f32>(sampled.rgb * color.rgb, sampled.a * color.a);
    }
    color = to_linear(color);
    let width = in.params.x;
    if (width > 0.0) {
        let inner = clamp(0.5 - (distance + width), 0.0, 1.0);
        color = to_linear(in.border) * (1.0 - inner) + color * inner;
    }
    return color * coverage;
}
