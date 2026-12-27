fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let center = vec2<f32>(param(1u), param(2u)) * 0.01;
    let p = (uv - center) * size;
    let radius = length(p);
    if (radius == 0.0) { return color; }
    let turn = radians(param(0u) + time * param(4u));
    let sector = 6.2831853 / round(param(3u));
    let angle = abs(fract((atan2(p.y, p.x) - turn) / sector + 0.5) - 0.5) * sector;
    let src = center + vec2<f32>(cos(angle), sin(angle)) * (radius / param(5u)) / size;
    // Mirror across image edges instead of stretching the last texel.
    return sample_image(1.0 - abs(fract(src * 0.5) * 2.0 - 1.0));
}
