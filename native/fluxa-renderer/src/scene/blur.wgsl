struct Params {
    texel: vec2<f32>,
    offset: f32,
    pad: f32,
    shift: vec2<f32>,
    unused: vec2<f32>,
    color: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(1) @binding(0) var src: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: Out;
    out.position = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn down(in: Out) -> @location(0) vec4<f32> {
    let h = params.texel * params.offset;
    var c = textureSample(src, samp, in.uv) * 4.0;
    c += textureSample(src, samp, in.uv - h);
    c += textureSample(src, samp, in.uv + h);
    c += textureSample(src, samp, in.uv + vec2<f32>(h.x, -h.y));
    c += textureSample(src, samp, in.uv - vec2<f32>(h.x, -h.y));
    return c / 8.0;
}

@fragment
fn up(in: Out) -> @location(0) vec4<f32> {
    let h = params.texel * params.offset;
    var c = textureSample(src, samp, in.uv + vec2<f32>(-2.0 * h.x, 0.0));
    c += textureSample(src, samp, in.uv + vec2<f32>(2.0 * h.x, 0.0));
    c += textureSample(src, samp, in.uv + vec2<f32>(0.0, -2.0 * h.y));
    c += textureSample(src, samp, in.uv + vec2<f32>(0.0, 2.0 * h.y));
    c += textureSample(src, samp, in.uv + vec2<f32>(-h.x, h.y)) * 2.0;
    c += textureSample(src, samp, in.uv + h) * 2.0;
    c += textureSample(src, samp, in.uv + vec2<f32>(h.x, -h.y)) * 2.0;
    c += textureSample(src, samp, in.uv - h) * 2.0;
    return c / 12.0;
}

@fragment
fn blit(in: Out) -> @location(0) vec4<f32> {
    return textureSample(src, samp, in.uv);
}

@fragment
fn tint(in: Out) -> @location(0) vec4<f32> {
    return params.color * textureSample(src, samp, in.uv - params.shift).a;
}
