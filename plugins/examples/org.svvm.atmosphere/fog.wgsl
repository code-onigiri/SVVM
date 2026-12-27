fn mist(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = smoothstep(vec2<f32>(0.0), vec2<f32>(1.0), fract(p));
    let x = fract((cell.x + vec4<f32>(0.0, 1.0, 0.0, 1.0)) * 0.618034);
    let y = fract((cell.y + vec4<f32>(0.0, 0.0, 1.0, 1.0)) * 0.414214);
    let values = fract((x + 1.7) * (y + 3.1) * 17.3);
    let rows = mix(values.xz, values.yw, f.x);
    return mix(rows.x, rows.y, f.y);
}

fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let drift = time * param(2u);
    let p = vec2<f32>(uv.x * size.x / size.y - drift, uv.y) * vec2<f32>(3.0, 6.0) / param(1u);
    let cloud = 0.55 * mist(p) + 0.3 * mist(p * 2.1 + drift) + 0.15 * mist(p * 4.7 - drift * 2.0);
    let height = smoothstep(0.0, 0.5, uv.y + param(0u) * 0.01 - 1.0);
    let amount = param(3u) * height * smoothstep(0.05, 0.95, cloud);
    return vec4<f32>(mix(color.rgb, vec3<f32>(0.81, 0.87, 0.91), amount), color.a);
}
