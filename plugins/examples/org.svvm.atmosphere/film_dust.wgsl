fn grain(cell: vec2<f32>, frame: f32) -> vec3<f32> {
    let seed = fract(vec3<f32>(cell, frame) * vec3<f32>(0.193, 0.379, 0.617) + vec3<f32>(0.41, 0.13, 0.77));
    let h = seed + dot(seed, seed.yzx + 13.7);
    return fract((h.xxy + h.yzz) * h.zyx);
}

fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let frame = floor(time * param(2u));
    let p = uv * size / size.y;
    let grid = p * 25.0;
    let dust = grain(floor(grid), frame);
    let offset = fract(grid) - 0.5 - (dust.xy - 0.5) * 0.7;
    let radius = 0.024 + 0.075 * fract(dust.x * 19.0);
    let edge = max(0.015, 12.5 / size.y);
    let spot = 1.0 - smoothstep(radius - edge, radius + edge, length(offset * vec2<f32>(1.3, 0.9)));
    let speck = select(0.0, spot, dust.z < 0.13 * param(0u));

    // A scratch survives several film frames; its edge and opacity flicker independently.
    let strip = p.x * 5.0;
    let column = floor(strip);
    let damage = grain(vec2<f32>(column, 17.0), floor((frame + column * 3.0) / 11.0));
    let wear = grain(vec2<f32>(column, floor(uv.y * 38.0)), frame);
    let wobble = 0.009 * sin(frame * 0.48 + column + uv.y * 3.0) + 0.003 * (wear.x - 0.5);
    let distance = abs(fract(strip) - 0.1 - 0.8 * damage.x - wobble);
    let line = 1.0 - smoothstep(0.0, max(0.006, 5.0 / size.y), distance);
    let scratch = select(0.0, line * (0.25 + 0.65 * wear.y), damage.y < param(1u));
    let faded = mix(color.rgb, vec3<f32>(0.97, 0.92, 0.79), scratch * param(3u));
    let dirt = select(0.05, 1.0, dust.y > 0.5);
    return vec4<f32>(mix(faded, vec3<f32>(dirt), speck * param(3u)), color.a);
}
