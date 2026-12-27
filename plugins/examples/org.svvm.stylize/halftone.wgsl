fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let angle = radians(param(0u));
    let axis = vec2<f32>(cos(angle), sin(angle));
    let px = (uv - 0.5) * vec2<f32>(textureDimensions(source_image));
    let screen = vec2<f32>(dot(px, axis), dot(px, vec2<f32>(-axis.y, axis.x))) / param(2u);
    let luma = dot(color.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let light = clamp((luma - 0.5) * param(1u) + 0.5, 0.0, 1.0);
    // Grow black dots into a connected mesh, then shrink the white holes.
    let wave = cos(screen * 6.2831853);
    let threshold = 0.5 + 0.25 * (wave.x + wave.y);
    let aa = max(0.5 * fwidth(threshold), 0.001);
    let tone = smoothstep(threshold - aa, threshold + aa, mix(-aa, 1.0 + aa, light));
    return vec4<f32>(mix(color.rgb, vec3<f32>(tone), param(3u)), color.a);
}
