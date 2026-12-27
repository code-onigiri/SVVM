fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let side = min(size.x, size.y) * param(3u) * 0.01;
    let angle = radians(param(0u));
    let axis = vec2<f32>(cos(angle), sin(angle));
    let p = (uv - 0.5) * size / side;
    // Split each 60-degree lattice cell into two equilateral triangles.
    let y = dot(p, vec2<f32>(-axis.y, axis.x)) / 0.8660254;
    let grid = vec2<f32>(dot(p, axis) - 0.5 * y, y);
    let local = fract(grid);
    let cell = floor(grid) + select(0.0, 0.5, local.x + local.y > 1.0);
    // A constant tilt per facet shifts both the image and the reflected light.
    let seed = fract(cell.xyx * vec3<f32>(0.1031, 0.1030, 0.0973));
    let h = seed + dot(seed, seed.yzx + 33.33);
    let tilt = fract((h.xx + h.yz) * h.zy) - 0.5;
    let src = uv + tilt * (side * param(1u)) / size;
    let glass = sample_image(1.0 - abs(fract(src * 0.5) * 2.0 - 1.0));
    return vec4<f32>(glass.rgb * (1.0 - param(2u) * (tilt.x + tilt.y)), glass.a);
}
