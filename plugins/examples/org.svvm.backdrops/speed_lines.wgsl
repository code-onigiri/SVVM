fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let p = (uv - vec2<f32>(param(1u), param(2u)) * 0.01) * size;
    let radius = length(p);
    if (radius < 0.5) { return vec4<f32>(0.0); }
    let count = round(param(3u));
    let sector = fract(atan2(p.y, p.x) / 6.2831853) * count;
    // Each sector gets a new offset and tip at the requested animation rate.
    let seed = u32(floor(sector)) + 513u * u32(floor(time * param(6u)));
    var hash = (seed ^ 2747636419u) * 2654435769u;
    hash = (hash ^ (hash >> 16u)) * 2654435769u;
    let jitter = f32(hash & 65535u) / 65535.0;
    let tip = param(4u) * 0.01 + 0.32 * f32(hash >> 16u) / 65535.0;
    let taper = smoothstep(tip, tip + 0.35, radius / min(size.x, size.y));
    let arc = radius * 6.2831853 / count;
    let distance_px = abs(fract(sector) - (0.3 + 0.4 * jitter)) * arc;
    let half_width = 0.28 * arc * param(7u) * taper;
    let coverage = clamp(half_width + 0.5 - distance_px, 0.0, min(1.0, 2.0 * half_width));
    return vec4<f32>(vec3<f32>(param(0u)), coverage * param(5u));
}
