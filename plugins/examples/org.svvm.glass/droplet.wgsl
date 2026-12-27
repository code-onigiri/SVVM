fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let center = vec2<f32>(param(0u), param(1u)) * 0.01;
    let radius = min(size.x, size.y) * param(4u) * 0.01;
    let p = (uv - center) * size / radius;
    let r2 = dot(p, p);
    if (r2 >= 1.0) { return color; }

    // Trace a perpendicular view ray through the hemisphere to its base plane.
    let normal = vec3<f32>(p, sqrt(1.0 - r2));
    let ray = refract(vec3<f32>(0.0, 0.0, -1.0), normal, 1.0 / param(2u));
    let src = uv + ray.xy * (radius * normal.z / max(-ray.z, 0.0001)) / size;
    let water = sample_image(1.0 - abs(fract(src * 0.5) * 2.0 - 1.0));
    let specular = pow(max(dot(normal, normalize(vec3<f32>(-0.4, -0.5, 1.0))), 0.0), 80.0);
    let rim = pow(1.0 - normal.z, 3.0);
    let lit = mix(water.rgb, vec3<f32>(1.0), param(3u) * max(specular, rim));
    return mix(color, vec4<f32>(lit, water.a), clamp(radius * (1.0 - sqrt(r2)), 0.0, 1.0));
}
