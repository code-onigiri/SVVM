// Camera at (0,0,f). A Y-rotated plane satisfies z = depth - x*tan(angle).
struct Hit { rgba: vec4<f32>, distance: f32 }
fn intersect_plane(slot: u32, ray: vec2<f32>, f: f32, angle: f32, depth: f32) -> Hit {
    let c = cos(angle);
    let denominator = f*c - ray.x*sin(angle);
    if denominator <= 0.00001 { return Hit(vec4<f32>(0.0), 1e6); }
    let t = (f-depth)*c/denominator;
    let p = ray * t / vec2<f32>(c, 1.0);
    if any(abs(p) > vec2<f32>(0.5)) { return Hit(vec4<f32>(0.0), 1e6); }
    return Hit(sample_input(slot, p+0.5), t);
}
fn over(front: vec4<f32>, back: vec4<f32>) -> vec4<f32> {
    let weight = back.a*(1.0-front.a);
    let a = front.a+weight;
    return vec4<f32>((front.rgb*front.a+back.rgb*weight)/max(a,0.000001), a);
}
fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    // Uniforms are sorted by ID: depth, focal, yaw_a, yaw_b.
    let a = intersect_plane(0u, uv-0.5, param(1u), radians(param(2u)), 0.0);
    let b = intersect_plane(1u, uv-0.5, param(1u), radians(param(3u)), param(0u));
    if a.distance < b.distance { return over(a.rgba,b.rgba); }
    return over(b.rgba,a.rgba);
}
