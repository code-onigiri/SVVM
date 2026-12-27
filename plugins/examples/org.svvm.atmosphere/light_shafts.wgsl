fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let source = vec2<f32>(param(0u), param(1u)) * 0.01;
    let p = (uv - source) * size / size.y;
    let radius = length(p);
    let direction = p / max(radius, 0.0001);
    let t = time * param(3u);
    let rays = direction / param(5u);
    let broad = sin(dot(rays, vec2<f32>(32.0, 19.0)) + 1.5 * sin(t * 0.53));
    let fine = sin(dot(rays, vec2<f32>(77.0, -43.0)) + 2.0 * sin(t * 0.82));
    let shafts = smoothstep(-0.55, 1.0, 0.7 * broad + 0.3 * fine);

    // Integrate scattered light back towards the source, stopping at the image edge.
    let delta = source - uv;
    let edge = select(uv, 1.0 - uv, delta > vec2<f32>(0.0));
    let limit = edge / max(abs(delta), vec2<f32>(0.00001));
    let stride = delta * min(1.0, min(limit.x, limit.y)) / 8.0;
    var light = 1.0;
    if (param(2u) > 0.0) {
        var sum = 0.0;
        for (var i = 0u; i < 8u; i++) {
            let tap = sample_image(uv + (f32(i) + 0.5) * stride);
            sum += tap.a * dot(tap.rgb, vec3<f32>(0.213, 0.715, 0.072));
        }
        light = mix(1.0, sum / 8.0, param(2u));
    }
    let glow = mix(1.0, 0.1 + 0.9 * shafts, smoothstep(0.0, 0.25, radius));
    let amount = min(1.0, param(4u) * light * glow / (1.0 + radius * radius));
    let rgb = color.rgb + (1.0 - color.rgb) * vec3<f32>(1.0, 0.87, 0.58) * amount;
    return vec4<f32>(rgb, color.a);
}
