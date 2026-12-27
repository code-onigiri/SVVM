fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let px = (uv - 0.5) * vec2<f32>(textureDimensions(source_image)) - time * vec2<f32>(param(4u), param(5u));
    let angle = radians(param(0u));
    let axis = vec2<f32>(cos(angle), sin(angle));
    let cell = vec2<f32>(dot(px, axis), dot(px, vec2<f32>(-axis.y, axis.x))) / param(3u);
    let d = (abs(fract(cell * 0.5) - 0.5) - 0.25) * (2.0 * param(3u));
    let wave = clamp(d * 2.0, vec2<f32>(-1.0), vec2<f32>(1.0));
    let check = 0.5 + 0.5 * wave.x * wave.y;
    let rgb = abs(fract(param(2u) / 360.0 + vec3<f32>(0.0, 0.666667, 0.333333)) * 6.0 - 3.0);
    let tint = clamp(rgb - 1.0, vec3<f32>(0.15), vec3<f32>(1.0));
    return vec4<f32>(mix(tint, vec3<f32>(1.0), check * param(1u)), 1.0);
}
