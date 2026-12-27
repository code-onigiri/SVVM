fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let start = radians(param(0u));
    let center = vec2<f32>(param(1u), param(2u)) * 0.01;
    let radius = min(size.x, size.y) * param(3u) * 0.01;
    if (param(4u) >= 0.5) {
        let angle = uv.x * 6.2831853 + start;
        let src = center + vec2<f32>(sin(angle), -cos(angle)) * (uv.y * radius) / size;
        if (any(abs(src - 0.5) > vec2<f32>(0.5))) { return vec4<f32>(0.0); }
        return sample_image(src);
    }
    let p = (uv - center) * size;
    let r = length(p);
    if (r > radius + 0.5) { return vec4<f32>(0.0); }
    var angle = 0.0;
    if (r > 0.0) { angle = atan2(p.x, -p.y) - start; }
    let texel = sample_image(vec2<f32>(fract(angle / 6.2831853), r / radius));
    return vec4<f32>(texel.rgb, texel.a * clamp(radius + 0.5 - r, 0.0, 1.0));
}
