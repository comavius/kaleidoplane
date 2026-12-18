struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@group(0) @binding(0)
var preview: texture_2d<f32>;

override output_is_srgb: bool = false;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> VertexOutput {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return VertexOutput(vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), uv);
}

@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(input.uv * vec2<f32>(textureDimensions(preview)));
    let color = textureLoad(preview, pixel, 0);
    if output_is_srgb {
        // The RGBA8 preview already carries display values. The attachment encodes sRGB on write.
        let linear = select(
            pow((color.rgb + vec3(0.055)) / 1.055, vec3(2.4)),
            color.rgb / 12.92,
            color.rgb <= vec3(0.04045),
        );
        return vec4(linear, color.a);
    }
    return color;
}
