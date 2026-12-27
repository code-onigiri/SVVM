fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let center = vec2<f32>(param(1u), param(2u)) * 0.01;
    let p = (uv - center) * size;
    let radius = length(p);
    let phase = (radius - time * param(3u)) * 6.2831853 / param(4u);
    let displacement = param(0u) * sin(phase) * smoothstep(0.0, param(4u) * 0.25, radius);
    return sample_image(uv + p / max(radius, 0.0001) * displacement / size);
}
