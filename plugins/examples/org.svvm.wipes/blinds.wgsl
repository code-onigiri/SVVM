fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let coordinate = select(uv.y, uv.x, param(3u) >= 0.5);
    let phase = fract(select(coordinate, 1.0 - coordinate, param(2u) >= 0.5) * round(param(0u)));
    let width = param(1u) * 0.01;
    let edge = uniforms.progress * (1.0 + width) - phase;
    if edge <= 0.0 { return color; }
    if edge >= width { return sample_input(1u, uv); }
    let amount = smoothstep(0.0, width, edge);
    return mix(color, sample_input(1u, uv), amount);
}
