fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let center = vec2<f32>(param(0u), param(1u)) * 0.01;
    let extent = param(2u) * 0.01;
    let strength = param(3u);
    if (extent == 0.0 || strength == 0.0) { return color; }
    let step_uv = (center - uv) * (extent / 24.0);
    let original = vec4<f32>(color.rgb * color.a, color.a);
    var total = original;
    for (var i = 1; i <= 24; i++) {
        let texel = sample_image(uv + step_uv * f32(i));
        total += vec4<f32>(texel.rgb * texel.a, texel.a);
    }
    let result = mix(original, total / 25.0, strength);
    return vec4<f32>(result.rgb / max(result.a, 0.000001), result.a);
}
