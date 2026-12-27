fn layer(rgb: vec3<f32>, count: f32) -> f32 {
    let tone = dot(rgb, vec3<f32>(0.299, 0.587, 0.114));
    return min(floor(tone * count), count - 1.0);
}

fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let angle = radians(param(0u));
    let size = vec2<f32>(textureDimensions(source_image));
    let direction = vec2<f32>(cos(angle), sin(angle)) / size;
    let depth = param(1u);
    let count = round(param(2u));
    let sheet = layer(color.rgb, count);
    let t = sheet / (count - 1.0);
    var paper = mix(vec3<f32>(0.055, 0.11, 0.23), vec3<f32>(0.07, 0.60, 0.62), smoothstep(0.0, 0.55, t));
    paper = mix(paper, vec3<f32>(0.99, 0.59, 0.33), smoothstep(0.4, 0.78, t));
    paper = mix(paper, vec3<f32>(1.0, 0.97, 0.82), smoothstep(0.7, 1.0, t));
    // A brighter sheet sits higher and casts a shadow onto darker sheets.
    let near = sample_image(uv - direction * min(1.0, depth));
    let far = sample_image(uv - direction * depth);
    let contact = layer(near.rgb, count) - sheet;
    let shadow = 0.4 * step(1.0, contact) * near.a + 0.6 * step(sheet + 1.0, layer(far.rgb, count)) * far.a;
    let rim = 0.45 * step(1.0, -contact);
    let shaded = mix(paper * (1.0 - shadow * param(4u)), vec3<f32>(1.0), rim);
    return vec4<f32>(mix(color.rgb, shaded, param(3u)), color.a);
}
