fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let p = (uv - vec2<f32>(param(1u), param(2u)) * 0.01) * size;
    let angle = atan2(p.x, select(-p.y, 1.0, all(p == vec2<f32>(0.0))));
    let direction = select(1.0, -1.0, param(4u) >= 0.5);
    let phase = fract(direction * (angle / 6.2831853 - param(0u) / 360.0));
    let width = param(3u) / 360.0;
    let edge = uniforms.progress * (1.0 + width) - phase;
    if edge <= 0.0 { return color; }
    if edge >= width { return sample_input(1u, uv); }
    let amount = smoothstep(0.0, width, edge);
    return mix(color, sample_input(1u, uv), amount);
}
