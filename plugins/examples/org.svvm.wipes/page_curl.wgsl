fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let t = uniforms.progress;
    if t <= 0.0 { return color; }
    if t >= 1.0 { return sample_input(1u, uv); }

    let size = vec2<f32>(textureDimensions(source_image));
    let angle = radians(param(0u));
    let axis = vec2<f32>(cos(angle), sin(angle));
    let span = dot(size, abs(axis));
    let radius = min(size.x, size.y) * param(2u) * 0.01;
    let travel = t * (span + radius);
    let r = min(radius, travel * 0.4);
    // Signed distance from the tangent where flat paper starts to curl.
    let d = dot((uv - 0.5) * size, axis) - span * 0.5 + travel;
    if d > r {
        let next = sample_input(1u, uv);
        let shadow = param(3u) * (1.0 - smoothstep(r, 3.0 * r, d)) * (1.0 - t * t);
        return vec4<f32>(next.rgb * (1.0 - shadow), next.a);
    }

    // Unroll the two intersections of the view ray with the cylinder.
    let bend = max(d / r, 0.0);
    let arc = r * asin(bend);
    let back_uv = uv + axis * (3.14159265 * r - arc - min(d, 0.0) - d) / size;
    let light = sqrt(max(0.0, 1.0 - bend * bend));
    if all(back_uv >= vec2<f32>(0.0)) && all(back_uv <= vec2<f32>(1.0)) {
        let back = sample_image(back_uv);
        let paper = mix(back.rgb, vec3<f32>(1.0), param(1u));
        return vec4<f32>(paper * (0.55 + 0.45 * light), back.a);
    }
    if d <= 0.0 { return color; }
    let front_uv = uv + axis * (arc - d) / size;
    if any(front_uv < vec2<f32>(0.0)) || any(front_uv > vec2<f32>(1.0)) {
        return sample_input(1u, uv);
    }
    let front = sample_image(front_uv);
    return vec4<f32>(front.rgb * (0.55 + 0.45 * light), front.a);
}
