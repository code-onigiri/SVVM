fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let hue = param(0u);
    let speed = param(1u);
    let wave = 0.5 + 0.5 * sin((uv.x * 8.0 + uv.y * 5.0) - time * speed * 3.0);
    let glow = 0.35 + wave * 0.65;
    let rgb = vec3<f32>(
        0.15 + hue * 0.45,
        0.25 + (1.0 - hue) * 0.4,
        0.55 + wave * 0.4,
    );
    return vec4<f32>(rgb * glow, 1.0);
}
