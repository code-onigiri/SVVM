fn grain_at(p: vec2<f32>) -> f32 {
    let q = fract(vec3<f32>(p.xyx) * vec3<f32>(0.1031, 0.1137, 0.1379));
    let r = q + dot(q, q.yzx + 19.19);
    return fract((r.x + r.y) * r.z) - 0.5;
}

fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let pos = floor(uv * size);
    let offset = vec2<f32>(param(2u), param(3u));
    let shifted = sample_image(uv - offset / size);
    let grain = param(0u);
    let cool = 1.0 - dot(color.rgb, vec3<f32>(0.83, 0.17, 0.0));
    let warm = 1.0 - dot(shifted.rgb, vec3<f32>(0.0, 0.57, 0.43));
    let blue = clamp(cool * (1.1 + grain * grain_at(pos)), 0.0, 1.0);
    let red = clamp(warm * (1.1 + grain * grain_at(pos + 31.0 - offset)), 0.0, 1.0) * shifted.a;
    let paper = vec3<f32>(0.99, 0.95, 0.83);
    let cyan_ink = mix(vec3<f32>(1.0), vec3<f32>(0.065, 0.44, 0.79), blue);
    let red_ink = mix(vec3<f32>(1.0), vec3<f32>(1.0, 0.16, 0.27), red);
    return vec4<f32>(mix(color.rgb, paper * cyan_ink * red_ink, param(1u)), color.a);
}
