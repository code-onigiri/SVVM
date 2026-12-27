fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let angle = radians(param(0u));
    let normal = vec2<f32>(-sin(angle), cos(angle));
    let pos = dot((uv - 0.5) * size, normal) * 100.0 / min(size.x, size.y);
    let outside = abs(pos - param(3u)) - 0.5 * param(4u);
    let radius = param(1u) * smoothstep(0.0, param(2u), outside);
    if (radius == 0.0) { return color; }

    // Golden-angle spiral over a disk, accumulating premultiplied samples.
    var total = vec4<f32>(color.rgb * color.a, color.a);
    for (var i = 1; i <= 24; i++) {
        let a = f32(i) * 2.3999632;
        let offset = vec2<f32>(cos(a), sin(a)) * sqrt(f32(i) / 24.0);
        let texel = sample_image(uv + offset * radius / size);
        total += vec4<f32>(texel.rgb * texel.a, texel.a);
    }
    return vec4<f32>(total.rgb / max(total.a, 0.000001), total.a / 25.0);
}
