fn bayer2(p: vec2<u32>) -> u32 {
    return 2u * ((p.x ^ p.y) & 1u) + (p.y & 1u);
}

fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let steps = round(param(0u)) - 1.0;
    let cell = vec2<u32>(uv * vec2<f32>(textureDimensions(source_image)) / round(param(1u)));
    let rank = 4u * bayer2(cell) + bayer2(cell / vec2<u32>(2u));
    let bias = mix(0.5, (f32(rank) + 0.5) / 16.0, param(2u));
    return vec4<f32>(floor(color.rgb * steps + bias) / steps, color.a);
}
