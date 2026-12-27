fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let tiles = round(vec2<f32>(param(0u), param(3u)));
    let shift = vec2<f32>(param(1u), param(2u)) * 0.01;
    let src = uv * tiles - shift;
    return sample_image(1.0 - abs(fract(src * 0.5) * 2.0 - 1.0));
}
