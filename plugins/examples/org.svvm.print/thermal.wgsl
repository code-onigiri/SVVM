fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let light = dot(color.rgb, vec3<f32>(0.299, 0.587, 0.114));
    let level = 0.5 + (light * 100.0 - param(0u)) / param(3u);
    let heat = mix(level, 1.0 - level, param(1u));
    var rgb = mix(vec3<f32>(0.015, 0.0, 0.08), vec3<f32>(0.16, 0.04, 0.83), smoothstep(0.0, 0.24, heat));
    rgb = mix(rgb, vec3<f32>(0.78, 0.02, 0.56), smoothstep(0.16, 0.48, heat));
    rgb = mix(rgb, vec3<f32>(1.0, 0.23, 0.02), smoothstep(0.39, 0.68, heat));
    rgb = mix(rgb, vec3<f32>(1.0, 0.91, 0.08), smoothstep(0.59, 0.89, heat));
    rgb = mix(rgb, vec3<f32>(1.0), smoothstep(0.83, 1.0, heat));
    return vec4<f32>(mix(color.rgb, rgb, param(2u)), color.a);
}
