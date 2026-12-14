pub(super) struct Glyph {
    pub id: usize,
    pub x: f32,
    pub y: f32,
    pub start: u64,
    pub end: u64,
    pub filter: String,
}
pub(super) fn opacity(
    local_frame: u64,
    duration: u64,
    fps: f64,
    fade_in: f32,
    fade_out: f32,
) -> f64 {
    let time = local_frame as f64 / fps;
    let length = duration as f64 / fps;
    let mut alpha: f64 = 1.;
    if fade_in > 0. {
        alpha = alpha.min(time / f64::from(fade_in));
    }
    if fade_out > 0. {
        alpha = alpha.min((length - time) / f64::from(fade_out));
    }
    alpha.clamp(0., 1.)
}

#[test]
fn delayed_glyph_fade_uses_each_glyph_local_clock() {
    let fps = 10.;
    assert!((opacity(3, 10, fps, 0.4, 0.) - 0.75).abs() < 1e-6);
    assert!((opacity(1, 10, fps, 0.4, 0.) - 0.25).abs() < 1e-6);
}
