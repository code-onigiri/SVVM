fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    return mix(color, sample_input(1u, uv), uniforms.progress);
}
