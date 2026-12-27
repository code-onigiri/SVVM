fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let direction = u32(round(param(0u)));
    let axis = select(vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0), direction >= 2u);
    let shift = axis * select(1.0, -1.0, direction % 2u == 1u);
    let t = mix(uniforms.progress, smoothstep(0.0, 1.0, uniforms.progress), param(1u));
    let next_uv = uv - shift * (1.0 - t);
    if all(next_uv >= vec2<f32>(0.0)) && all(next_uv <= vec2<f32>(1.0)) {
        return sample_input(1u, next_uv);
    }
    if param(2u) == 0.0 { return color; }
    return sample_image(uv + shift * t * param(2u));
}
