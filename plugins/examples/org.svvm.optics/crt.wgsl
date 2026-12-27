fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let p = uv * 2.0 - 1.0;
    let src = uv + 0.5 * param(0u) * p * p.yx * p.yx;
    let edge = (0.5 - abs(src - 0.5)) * size;
    let coverage = clamp(min(edge.x, edge.y) + 0.5, 0.0, 1.0);
    let px = uv * size;
    let stripe = u32(px.x) % 3u;
    var phosphor = vec3<f32>(1.0 - param(1u));
    phosphor[stripe] = 1.0;
    let line = 0.5 - 0.5 * cos((px.y - 0.5) * 6.2831853 / param(2u));
    let light = (1.0 - param(3u) * line) * (1.0 - 0.5 * param(4u) * dot(p, p));
    let texel = sample_image(src);
    return vec4<f32>(texel.rgb * phosphor * light, texel.a * coverage);
}
