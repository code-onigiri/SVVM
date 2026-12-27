fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let anchor = vec2<f32>(param(0u), param(1u)) * 0.01;
    let depth = min(i32(round(param(2u))), 16);
    let dim = 1.0 - param(3u) * 0.01;
    let zoom = 100.0 / param(4u);
    var src = uv;
    var gain = 1.0;
    for (var i = 0; i < depth; i++) {
        let inset = anchor + (src - anchor) * zoom;
        if (any(abs(inset - 0.5) > vec2<f32>(0.5))) {
            if (i == 0) { return color; }
            break;
        }
        src = inset;
        gain *= dim;
    }
    let inner = sample_image(src);
    return vec4<f32>(inner.rgb * gain, inner.a);
}
