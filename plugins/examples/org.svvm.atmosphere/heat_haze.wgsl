fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let rise = time * param(2u);
    let p = vec2<f32>(uv.x * size.x / size.y, uv.y + rise) / param(1u);
    let wave = sin(p.y * 54.0 + 2.0 * sin(p.x * 29.0 + rise * 8.0));
    let ripple = sin(p.y * 117.0 + p.x * 13.0 + 3.0 * wave - rise * 24.0);
    let offset = vec2<f32>(0.65 * wave + 0.35 * ripple, 0.25 * ripple);
    let height = smoothstep(0.0, 0.45, uv.y + param(0u) * 0.01 - 1.0);
    let shifted = sample_image(uv + offset * height * param(3u) / size);
    return vec4<f32>(mix(color.rgb, shifted.rgb, shifted.a), color.a);
}
