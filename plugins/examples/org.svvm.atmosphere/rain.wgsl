fn rain_layer(p: vec2<f32>, travel: f32, pixel: f32) -> f32 {
    let column = floor(p.x * 48.0);
    let phase = fract(column * 0.618034);
    let grid = vec2<f32>(p.x * 48.0, (p.y - travel) * 7.0 + phase);
    let cell = floor(grid);
    let seed = fract(cell.xyx * vec3<f32>(0.193, 0.379, 0.617) + vec3<f32>(0.41, 0.13, 0.77));
    let h = seed + dot(seed, seed.yzx + 13.7);
    let jitter = fract((h.xxy + h.yzz) * h.zyx);
    let offset = (fract(grid) - 0.5 - (jitter.xy - 0.5) * vec2<f32>(0.75, 0.25)) / vec2<f32>(48.0, 7.0);
    let width = max(0.00085, pixel * 0.65);
    let line = 1.0 - smoothstep(0.0, width * 1.5, abs(offset.x));
    let along = offset.y / (param(2u) * 0.01);
    let tail = smoothstep(-0.5, 0.38, along) * (1.0 - smoothstep(0.38, 0.5, along));
    return select(0.0, line * tail, jitter.z < param(1u));
}

fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let p = vec2<f32>(uv.x * size.x / size.y - uv.y * tan(radians(param(0u))), uv.y);
    let travel = time * param(3u);
    let near = rain_layer(p, travel, 1.0 / size.y);
    let far = rain_layer(p * 1.6 + 7.3, travel * 1.1, 1.6 / size.y);
    let amount = min(1.0, near + 0.55 * far) * param(4u);
    return vec4<f32>(mix(color.rgb, vec3<f32>(0.78, 0.9, 1.0), amount), color.a);
}
