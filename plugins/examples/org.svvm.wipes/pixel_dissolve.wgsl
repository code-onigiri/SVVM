fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_image));
    let cell = vec2<u32>(uv * size / round(param(0u)));
    // Hash the cell, not the frame, so each block changes exactly once.
    var h = cell.x + cell.y * 4096u + u32(round(param(2u))) * 0x9e3779b9u;
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    let phase = (f32(h >> 9u) + 0.5) / 8388608.0;
    let fade = param(1u) * 0.01;
    let start = phase * (1.0 - fade);
    let t = uniforms.progress;
    if t <= start { return color; }
    let next = sample_input(1u, uv);
    if t >= start + fade { return next; }
    return mix(color, next, smoothstep(start, start + fade, t));
}
