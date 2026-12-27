fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let center = vec2<f32>(param(0u), param(1u)) * 0.01;
    let p = (uv - center) * size * (100.0 / min(size.x, size.y));
    let core = param(2u);
    let radius = param(3u);
    // Softened point mass: deflection falls as 1/r outside the core.
    let src = uv - (uv - center) * (radius * radius / (dot(p, p) + core * core));
    return sample_image(1.0 - abs(fract(src * 0.5) * 2.0 - 1.0));
}
