fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let angle = radians(param(0u));
    let axis = vec2<f32>(cos(angle), sin(angle));
    let p = uv * size / param(3u);
    let grid = vec2<f32>(dot(p, axis), dot(p, vec2<f32>(-axis.y, axis.x)));
    let wave = cos(grid * 6.2831853);
    // The dots meet at mid-gray and leave white holes in the shadows.
    let screen = 0.5 + 0.25 * (wave.x + wave.y);
    let tone = dot(color.rgb, vec3<f32>(0.299, 0.587, 0.114));
    let aa = 0.65 / param(3u);
    let paper = smoothstep(screen - aa, screen + aa, mix(-aa, 1.0 + aa, tone));
    let dx = vec2<f32>(1.0 / size.x, 0.0);
    let dy = vec2<f32>(0.0, 1.0 / size.y);
    let gx = sample_image(uv + dx).rgb - sample_image(uv - dx).rgb;
    let gy = sample_image(uv + dy).rgb - sample_image(uv - dy).rgb;
    let edge = smoothstep(0.015, 0.24, dot(gx, gx) + dot(gy, gy));
    let gray = paper * (1.0 - param(2u) * edge);
    return vec4<f32>(mix(color.rgb, vec3<f32>(gray), param(1u)), color.a);
}
