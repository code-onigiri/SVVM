fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let px = uv * vec2<f32>(textureDimensions(source_image)) - time * vec2<f32>(param(3u), param(4u));
    let pitch = param(2u);
    let d = abs(fract(px / pitch + 0.5) - 0.5) * pitch;
    let line = clamp(0.5 * param(5u) + 0.5 - min(d.x, d.y), 0.0, 1.0);
    let rgb = abs(fract(param(1u) / 360.0 + vec3<f32>(0.0, 0.666667, 0.333333)) * 6.0 - 3.0);
    let tint = clamp(rgb - 1.0, vec3<f32>(0.15), vec3<f32>(1.0));
    let alpha = mix(param(0u), 1.0, line);
    let brightness = mix(0.25, 1.0, line / max(alpha, 0.000001));
    return vec4<f32>(tint * brightness, alpha);
}
