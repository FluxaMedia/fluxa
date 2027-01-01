@group(0) @binding(0) var source: texture_2d<f32>;

override flipped: bool = false;
override gain: f32 = 1.0;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    var texel = vec2<i32>(position.xy);
    if flipped {
        texel.y = i32(textureDimensions(source).y) - 1 - texel.y;
    }
    let color = textureLoad(source, texel, 0);
    return vec4<f32>(color.rgb * gain, color.a);
}
