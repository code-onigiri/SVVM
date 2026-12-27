// Inputs: rendered RGBA, packed distance, and an ordinary image or video.
// Params in sorted ID order: distance (px), focal (px), yaw (degrees).
fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let dims = vec2<f32>(textureDimensions(source_image));
    let p = (uv-0.5)*dims;
    let f = param(1u);
    let angle = radians(param(2u));
    let c = cos(angle);
    let denominator = f*c - p.x*sin(angle);
    if denominator <= 0.00001 { return color; }
    let t = param(0u)*c/denominator;
    let q = (uv-0.5)*t/vec2<f32>(c, 1.0);
    if any(abs(q) > vec2<f32>(0.5)) { return color; }
    let plane = sample_input(2u, q+0.5);
    let z = dot(sample_input(1u, uv).rg, vec2<f32>(255.0,1.0))*25.0;
    let closer = length(vec3<f32>(p,f))*t <= z;
    let front = select(color,plane,closer);
    let back = select(plane,color,closer);
    let weight = back.a*(1.0-front.a);
    let a = front.a+weight;
    return vec4<f32>((front.rgb*front.a+back.rgb*weight)/max(a,0.000001), a);
}
