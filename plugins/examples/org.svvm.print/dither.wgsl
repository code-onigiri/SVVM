fn bayer2(p: vec2<u32>) -> u32 {
    return ((p.x ^ p.y) & 1u) * 2u + (p.y & 1u);
}

fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let pixel = round(param(2u));
    let origin = floor(uv * size / pixel);
    let p = vec2<u32>(origin);
    let rank = 4u * bayer2(p) + bayer2(p / 2u);
    let threshold = mix(0.5, (f32(rank) + 0.5) / 16.0, param(3u));
    let center = (origin + 0.5) * pixel;
    let src = sample_image(center / size);
    let steps = round(param(0u)) - 1.0;
    let rgb = floor(src.rgb * steps + threshold) / steps;
    return mix(color, vec4<f32>(rgb, src.a), param(1u));
}
