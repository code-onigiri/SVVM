fn stroke(pos: f32, pitch: f32, width: f32) -> f32 {
    let d = abs(fract(pos / pitch) - 0.5) * pitch;
    return clamp(width * 0.5 + 0.5 - d, 0.0, 1.0) * min(width, 1.0);
}

fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let angle = radians(param(0u));
    let axis = vec2<f32>(cos(angle), sin(angle));
    let p = uv * vec2<f32>(textureDimensions(source_image));
    let x = dot(p, axis);
    let y = dot(p, vec2<f32>(-axis.y, axis.x));
    let pitch = param(2u);
    let dark = 1.0 - dot(color.rgb, vec3<f32>(0.299, 0.587, 0.114));
    let weight = pitch * param(3u);
    let a = stroke(y + 0.45 * sin(x * 0.09), pitch, weight * dark * 0.67);
    let b = stroke(x + 0.35 * sin(y * 0.13), pitch, weight * max(0.0, dark - 0.23) * 0.73);
    let c = stroke((x + y) * 0.7071, pitch, weight * max(0.0, dark - 0.51));
    let d = stroke(y + 0.5 * pitch, pitch, weight * max(0.0, dark - 0.72));
    let ink = vec3<f32>(0.085, 0.07, 0.065);
    let paper = vec3<f32>(1.0, 0.96, 0.87);
    let print_color = mix(paper, ink, max(max(a, b), max(c, d)));
    return vec4<f32>(mix(color.rgb, print_color, param(1u)), color.a);
}
