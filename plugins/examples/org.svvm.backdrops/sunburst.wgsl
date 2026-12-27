fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let p = (uv - vec2<f32>(param(0u), param(1u)) * 0.01) * size;
    let radius = length(p);
    let angle = atan2(p.y, select(p.x, 0.001, radius == 0.0));
    let count = round(param(2u));
    let sector = fract((angle / 6.2831853 - time * param(4u) / 360.0) * count);
    let d = (abs(sector - 0.5) - 0.25) * radius * 6.2831853 / count;
    let ray = smoothstep(-0.5, 0.5, d);
    let rgb = abs(fract(param(3u) / 360.0 + vec3<f32>(0.0, 0.666667, 0.333333)) * 6.0 - 3.0);
    let tint = clamp(rgb - 1.0, vec3<f32>(0.15), vec3<f32>(1.0));
    let glow = 1.0 - smoothstep(0.0, 0.45 * min(size.x, size.y), radius);
    return vec4<f32>(mix(tint, vec3<f32>(1.0), mix(ray * 0.55, 1.0, glow)), 1.0);
}
