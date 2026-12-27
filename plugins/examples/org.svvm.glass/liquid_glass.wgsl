fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let center = vec2<f32>(param(1u), param(2u)) * 0.01;
    let p = (uv - center) * size;
    let extent = size * vec2<f32>(param(7u), param(4u)) * 0.005;
    let limit = min(extent.x, extent.y);
    let corner = limit * param(3u) * 0.01;
    let q = abs(p) - extent + corner;
    let arc = max(q, vec2<f32>(0.0));
    let d = length(arc) + min(max(q.x, q.y), 0.0) - corner;
    if (d >= 0.5) { return color; }

    // Outward gradient of the rounded rectangle, including its straight sides.
    let side = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), q.x > q.y);
    let normal = sign(p) * select(side, arc / max(length(arc), 0.0001), any(q > vec2<f32>(0.0)));
    let bevel = min(limit, min(size.x, size.y) * param(0u) * 0.01);
    let slope = smoothstep(-bevel, 0.0, d);
    let src = uv - normal * (bevel * slope * param(6u)) / size;
    let glass = sample_image(1.0 - abs(fract(src * 0.5) * 2.0 - 1.0));
    let shine = abs(dot(normal, vec2<f32>(0.6, 0.8)));
    let highlight = param(5u) * (0.05 + 0.95 * shine * pow(slope, 4.0));
    let lit = mix(glass.rgb, vec3<f32>(1.0), highlight);
    return mix(color, vec4<f32>(lit, glass.a), 1.0 - smoothstep(-0.5, 0.5, d));
}
