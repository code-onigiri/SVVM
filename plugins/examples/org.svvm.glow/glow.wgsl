fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let strength = clamp(param(0u), 0.0, 1.0);
    let pulse = 0.5 + 0.5 * sin(time * 3.0 + uv.x * 6.2831853);
    let glow = vec3<f32>(0.12, 0.48, 1.0);
    return vec4<f32>(mix(color.rgb, glow, strength * (0.55 + pulse * 0.45)), color.a);
}
