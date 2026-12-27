fn flakes(p: vec2<f32>, travel: f32, pixel: f32) -> f32 {
    let y = (p.y - travel) * 12.0;
    let sway = 0.35 * sin(travel * 13.0 + floor(y) * 2.4);
    let grid = vec2<f32>(p.x * 12.0 + sway, y);
    let cell = floor(grid);
    let seed = fract(cell.xyx * vec3<f32>(0.193, 0.379, 0.617) + vec3<f32>(0.41, 0.13, 0.77));
    let h = seed + dot(seed, seed.yzx + 13.7);
    let jitter = fract((h.xxy + h.yzz) * h.zyx);
    let offset = fract(grid) - 0.5 - (jitter.xy - 0.5) * 0.55;
    let radius = param(1u) * 0.06 * (0.55 + 0.45 * fract(jitter.z * 17.0));
    let blur = max(radius * 0.4, pixel * 6.0);
    let flake = 1.0 - smoothstep(radius - blur, radius + blur, length(offset));
    return select(0.0, flake, jitter.z < param(0u));
}

fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let travel = time * param(2u);
    let p = vec2<f32>(uv.x * size.x / size.y - travel * param(4u), uv.y);
    let near = flakes(p, travel, 1.0 / size.y);
    let far = flakes(p * 1.8 + 4.2, travel, 1.8 / size.y);
    let amount = max(near, 0.6 * far) * param(3u);
    return vec4<f32>(mix(color.rgb, vec3<f32>(1.0), amount), color.a);
}
