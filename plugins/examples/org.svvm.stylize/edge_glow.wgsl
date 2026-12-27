fn edge_delta(uv: vec2<f32>, center: vec4<f32>) -> f32 {
    let neighbor = sample_image(uv);
    let delta = neighbor.rgb * neighbor.a - center.rgb * center.a;
    return max(length(delta) * 0.57735, abs(neighbor.a - center.a));
}

fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let rgb = abs(fract(param(0u) / 360.0 + vec3<f32>(0.0, 0.666667, 0.333333)) * 6.0 - 3.0);
    let tint = clamp(rgb - 1.0, vec3<f32>(0.15), vec3<f32>(1.0));
    let step_px = param(1u) / vec2<f32>(textureDimensions(source_image));
    var edge = 0.0;
    for (var i = 0; i < 8; i++) {
        let angle = f32(i) * 0.78539816;
        let ray = vec2<f32>(cos(angle), sin(angle)) * step_px;
        edge += 0.35 * edge_delta(uv + ray, color) + 0.65 * edge_delta(uv + ray * 0.45, color);
    }
    let glow = clamp((edge / 8.0 - param(3u)) * param(2u), 0.0, 1.0);
    let alpha = color.a + (1.0 - color.a) * glow;
    let lit = 1.0 - (1.0 - color.rgb) * (1.0 - tint * glow);
    return vec4<f32>((lit * color.a + tint * (alpha - color.a)) / max(alpha, 0.000001), alpha);
}
