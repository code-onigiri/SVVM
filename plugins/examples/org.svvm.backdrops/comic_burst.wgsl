fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let p = (uv - 0.5) * size / vec2<f32>(param(0u), 1.0);
    let angle = atan2(p.y, select(p.x, 0.001, all(p == vec2<f32>(0.0))));
    let point = abs(2.0 * fract(angle * round(param(1u)) / 6.2831853) - 1.0);
    let pulse = 0.96 + 0.04 * cos(time * param(5u) * 6.2831853);
    let radius = min(size.x, size.y) * param(6u) * 0.01 * pulse;
    let edge = radius * (1.0 - param(2u) * point) - length(p);
    let distance_px = edge / max(length(vec2<f32>(dpdx(edge), dpdy(edge))), 0.001);
    let rgb = abs(fract(param(3u) / 360.0 + vec3<f32>(0.0, 0.666667, 0.333333)) * 6.0 - 3.0);
    let tint = clamp(rgb - 1.0, vec3<f32>(0.15), vec3<f32>(1.0));
    let alpha = smoothstep(-0.5, 0.5, distance_px);
    let fill = smoothstep(-0.5, 0.5, distance_px - param(4u));
    return vec4<f32>(tint * fill / max(alpha, 0.000001), alpha);
}
