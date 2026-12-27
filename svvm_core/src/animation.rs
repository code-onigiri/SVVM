use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FadeMode {
    In, Out, InOut, OutIn,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterpolationMode {
    #[default]
    Linear,
    Velocity,
    Repeat(f64), // one cycle in frames, zero alternates each frame
    Random(f64, u32), // interval in frames, stable per-channel seed
    Bezier([f32; 4]),
    // YMM4 stores a single timing curve independent of the value markers.
    // Its segments occupy the key prefix; controls are native relative offsets.
    InterpolationBezier { x: f32, y: f32, controls: [f32; 4] },
    Spline,
    Step,
    Smoothstep,
    SineIn,
    SineOut,
    SineInOut,
    SineOutIn,
    Acceleration,
    Power(Degree, FadeMode),
    Circ(FadeMode),
    Expo(FadeMode),
    Back(FadeMode),
    Elastic(FadeMode),
    Bounce(FadeMode),
    Jump(FadeMode), // EasingType only; YMM4 has no corresponding AnimationType.
    GlobalEasing(u16), // Native *_Int: ease time once, then interpolate the full array of values.
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Degree { Quad = 2, Cubic, Quart, Quint }

#[derive(Clone, Copy)]
pub enum Motion { Velocity, Repeat, Random }

pub fn random_seed(clip_id: u64, channel: usize) -> u32 {
    1 + ((clip_id % 65535 * 7919 + channel as u64 % 65535 * 104729) % 65535) as u32
}

fn random_ratio(offset: u64, period: f64, seed: u32) -> f32 {
    // Stateless so seeking, preview and FFmpeg renders agree regardless of render order.
    let point = |i: f64| {
        let n = ((i + f64::from(seed)) * 12.9898).sin() * 43758.5453;
        n - n.floor()
    };
    if period == 0. { return point(offset as f64) as f32; }
    let position = offset as f64 / period;
    let i = position.floor();
    let t = position - i;
    let (a, b, c, d) = (point(i - 1.), point(i), point(i + 1.), point(i + 2.));
    (b + 0.5 * t * (c - a + t * (2.*a - 5.*b + 4.*c - d + t * (3.*(b - c) + d - a)))) as f32
}

impl InterpolationMode {
    pub fn is_transition_easing(self) -> bool {
        matches!(self, Self::Linear | Self::Jump(_)) || Self::EASINGS.iter().any(|entry| entry.0 == self && entry.1 >= 10001)
    }

    pub fn global_curve(self) -> Option<Self> {
        let Self::GlobalEasing(id) = self else { return None };
        Self::EASINGS.iter().find(|entry| entry.1 >= 10001 && entry.1 + 4 == u64::from(id)).map(|entry| entry.0)
    }

    pub fn item_wide(self) -> bool {
        matches!(self, Self::Velocity | Self::Repeat(_) | Self::Random(..) | Self::InterpolationBezier { .. } | Self::GlobalEasing(_))
    }

    pub fn ignores_markers(self) -> bool {
        self.item_wide() && !matches!(self, Self::GlobalEasing(_))
    }

    pub fn valid(self) -> bool {
        match self {
            Self::Jump(_) => false,
            Self::GlobalEasing(_) => self.global_curve().is_some(),
            Self::Random(period, seed) => (1..=65535).contains(&seed) && period.is_finite()
                && (period == 0. || period >= 1e-9),
            Self::Repeat(period) => period.is_finite() && period >= 0.,
            Self::InterpolationBezier { x, y, controls } => x > 0. && x <= 1. && y.is_finite()
                && controls.into_iter().all(f32::is_finite),
            Self::Bezier([x1, y1, x2, y2]) => [x1, x2].iter().all(|x| (0.0..=1.0).contains(x))
                && [y1, y2].iter().all(|y| (-10.0..=10.0).contains(y)),
            _ => true,
        }
    }

    pub fn value_at(self, x: f32) -> f32 {
        if x == 0.0 || x == 1.0 { return x; }
        match self {
            Self::Linear | Self::Velocity | Self::InterpolationBezier { .. } => x,
            Self::GlobalEasing(_) => self.global_curve().unwrap().value_at(x),
            Self::Step | Self::Repeat(_) | Self::Random(..) | Self::Spline => unreachable!("motion needs the surrounding keys"),
            Self::Bezier([x1, y1, x2, y2]) => {
                let (x1, y1, x2, y2) = (f64::from(x1), f64::from(y1), f64::from(x2), f64::from(y2));
                let (a, b, c) = (1. + 3. * (x1 - x2), 3. * (x2 - 2. * x1), 3. * x1);
                let mut t = f64::from(x);
                for _ in 0..5 {
                    let slope = (3. * a * t + 2. * b) * t + c;
                    if slope.abs() < 1e-6 { break; }
                    let error = ((a * t + b) * t + c) * t - f64::from(x);
                    t = (t - error / slope).clamp(0., 1.);
                }
                let s = 1. - t;
                (t * (3. * s * (s * y1 + t * y2) + t * t)) as f32
            }
            Self::Smoothstep => x * x * (3.0 - 2.0 * x),
            Self::SineIn => (1.0 - (std::f64::consts::FRAC_PI_2 * f64::from(x)).cos()) as f32,
            Self::SineOut => (std::f64::consts::FRAC_PI_2 * f64::from(x)).sin() as f32,
            Self::SineInOut | Self::Acceleration =>
                ((1.0 - (std::f64::consts::PI * f64::from(x)).cos()) * 0.5) as f32,
            Self::SineOutIn => {
                let half = ((std::f64::consts::PI * f64::from(x)).sin() * 0.5) as f32;
                if x < 0.5 { half } else { 1.0 - half }
            }
            Self::Power(degree, mode) => apply_fade_mode(x, mode, |x| x.powi(degree as i32)),
            Self::Circ(mode) => apply_fade_mode(x, mode, |x| 1.0 - (1.0 - x * x).sqrt()),
            Self::Expo(mode) => apply_fade_mode(x, mode, |x| {
                if x == 0.0 { 0.0 } else { 2.0_f32.powf(10.0 * x - 10.0) }
            }),
            Self::Back(mode) => apply_fade_mode(x, mode, |x| {
                let c = 1.70158;
                (c + 1.0) * x * x * x - c * x * x
            }),
            Self::Elastic(mode) => apply_fade_mode(x, mode, |x| {
                let x = f64::from(x);
                (x * x * (((56.0 * x - 105.0) * x + 60.0) * x - 10.0)) as f32
            }),
            Self::Bounce(mode) => apply_fade_mode(x, mode, |x| 1.0 - bounce_out(1.0 - x)),
            Self::Jump(mode) => match mode {
                FadeMode::In => 0.,
                FadeMode::Out => 1.,
                FadeMode::InOut => if x < 0.5 { 0. } else { 1. },
                FadeMode::OutIn => 0.5,
            },
        }
    }

    pub fn uses_neighbors(self) -> bool {
        matches!(self, Self::Spline | Self::Acceleration)
    }

    pub fn spline_timing(self, i: usize, len: usize) -> Self {
        if self == Self::Spline { return Self::Linear; }
        match (i == 0, i + 2 == len) {
            (true, true) => Self::SineInOut,
            (true, false) => Self::SineIn,
            (false, true) => Self::SineOut,
            (false, false) => Self::Linear,
        }
    }

    pub const EASINGS: &'static [(Self, u64, &'static str, &'static str, &'static str)] = &[
        (Self::Acceleration, 103, "加減速移動", "acceleration", "加減速移動"),
        (Self::SineIn, 10401, "Sine_In", "sine-in", "サイン（加速）"),
        (Self::SineOut, 10402, "Sine_Out", "sine-out", "サイン（減速）"),
        (Self::SineInOut, 10403, "Sine_InOut", "sine-in-out", "サイン（加速 → 減速）"),
        (Self::SineOutIn, 10404, "Sine_OutIn", "sine-out-in", "サイン（減速 → 加速）"),
        (Self::Power(Degree::Quad, FadeMode::In), 10001, "Quad_In", "quad-in", "2次（加速）"),
        (Self::Power(Degree::Quad, FadeMode::Out), 10002, "Quad_Out", "quad-out", "2次（減速）"),
        (Self::Power(Degree::Quad, FadeMode::InOut), 10003, "Quad_InOut", "quad-in-out", "2次（加速 → 減速）"),
        (Self::Power(Degree::Quad, FadeMode::OutIn), 10004, "Quad_OutIn", "quad-out-in", "2次（減速 → 加速）"),
        (Self::Power(Degree::Cubic, FadeMode::In), 10101, "Cubic_In", "cubic-in", "3次（加速）"),
        (Self::Power(Degree::Cubic, FadeMode::Out), 10102, "Cubic_Out", "cubic-out", "3次（減速）"),
        (Self::Power(Degree::Cubic, FadeMode::InOut), 10103, "Cubic_InOut", "cubic-in-out", "3次（加速 → 減速）"),
        (Self::Power(Degree::Cubic, FadeMode::OutIn), 10104, "Cubic_OutIn", "cubic-out-in", "3次（減速 → 加速）"),
        (Self::Power(Degree::Quart, FadeMode::In), 10201, "Quart_In", "quart-in", "4次（加速）"),
        (Self::Power(Degree::Quart, FadeMode::Out), 10202, "Quart_Out", "quart-out", "4次（減速）"),
        (Self::Power(Degree::Quart, FadeMode::InOut), 10203, "Quart_InOut", "quart-in-out", "4次（加速 → 減速）"),
        (Self::Power(Degree::Quart, FadeMode::OutIn), 10204, "Quart_OutIn", "quart-out-in", "4次（減速 → 加速）"),
        (Self::Power(Degree::Quint, FadeMode::In), 10301, "Quint_In", "quint-in", "5次（加速）"),
        (Self::Power(Degree::Quint, FadeMode::Out), 10302, "Quint_Out", "quint-out", "5次（減速）"),
        (Self::Power(Degree::Quint, FadeMode::InOut), 10303, "Quint_InOut", "quint-in-out", "5次（加速 → 減速）"),
        (Self::Power(Degree::Quint, FadeMode::OutIn), 10304, "Quint_OutIn", "quint-out-in", "5次（減速 → 加速）"),
        (Self::Circ(FadeMode::In), 10501, "Circ_In", "circ-in", "円（加速）"),
        (Self::Circ(FadeMode::Out), 10502, "Circ_Out", "circ-out", "円（減速）"),
        (Self::Circ(FadeMode::InOut), 10503, "Circ_InOut", "circ-in-out", "円（加速 → 減速）"),
        (Self::Circ(FadeMode::OutIn), 10504, "Circ_OutIn", "circ-out-in", "円（減速 → 加速）"),
        (Self::Expo(FadeMode::In), 10601, "Expo_In", "expo-in", "指数（加速）"),
        (Self::Expo(FadeMode::Out), 10602, "Expo_Out", "expo-out", "指数（減速）"),
        (Self::Expo(FadeMode::InOut), 10603, "Expo_InOut", "expo-in-out", "指数（加速 → 減速）"),
        (Self::Expo(FadeMode::OutIn), 10604, "Expo_OutIn", "expo-out-in", "指数（減速 → 加速）"),
        (Self::Back(FadeMode::In), 10701, "Back_In", "back-in", "バック（加速）"),
        (Self::Back(FadeMode::Out), 10702, "Back_Out", "back-out", "バック（減速）"),
        (Self::Back(FadeMode::InOut), 10703, "Back_InOut", "back-in-out", "バック（加速 → 減速）"),
        (Self::Back(FadeMode::OutIn), 10704, "Back_OutIn", "back-out-in", "バック（減速 → 加速）"),
        (Self::Elastic(FadeMode::In), 10801, "Elastic_In", "elastic-in", "弾性（加速）"),
        (Self::Elastic(FadeMode::Out), 10802, "Elastic_Out", "elastic-out", "弾性（減速）"),
        (Self::Elastic(FadeMode::InOut), 10803, "Elastic_InOut", "elastic-in-out", "弾性（加速 → 減速）"),
        (Self::Elastic(FadeMode::OutIn), 10804, "Elastic_OutIn", "elastic-out-in", "弾性（減速 → 加速）"),
        (Self::Bounce(FadeMode::In), 10901, "Bounce_In", "bounce-in", "バウンス（加速）"),
        (Self::Bounce(FadeMode::Out), 10902, "Bounce_Out", "bounce-out", "バウンス（減速）"),
        (Self::Bounce(FadeMode::InOut), 10903, "Bounce_InOut", "bounce-in-out", "バウンス（加速 → 減速）"),
        (Self::Bounce(FadeMode::OutIn), 10904, "Bounce_OutIn", "bounce-out-in", "バウンス（減速 → 加速）"),
    ];
}

fn apply_fade_mode(x: f32, mode: FadeMode, ease_in: impl Fn(f32) -> f32) -> f32 {
    match mode {
        FadeMode::In => ease_in(x),
        FadeMode::Out => 1.0 - ease_in(1.0 - x),
        FadeMode::InOut if x < 0.5 => 0.5 * ease_in(2.0 * x),
        FadeMode::InOut => 1.0 - 0.5 * ease_in(2.0 - 2.0 * x),
        FadeMode::OutIn if x < 0.5 => 0.5 - 0.5 * ease_in(1.0 - 2.0 * x),
        FadeMode::OutIn => 0.5 + 0.5 * ease_in(2.0 * x - 1.0),
    }
}

fn bounce_out(mut x: f32) -> f32 {
    const N: f32 = 7.5625;
    const D: f32 = 2.75;
    if x < 1.0 / D {
        N * x * x
    } else if x < 2.0 / D {
        x -= 1.5 / D;
        N * x * x + 0.75
    } else if x < 2.5 / D {
        x -= 2.25 / D;
        N * x * x + 0.9375
    } else {
        x -= 2.625 / D;
        N * x * x + 0.984375
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    pub frame: u64,
    pub value: f32,
    #[serde(default)]
    pub interpolation: InterpolationMode,
}

// YMM4 補間移動: the missing leading tap is omitted and the trailing tap
// repeats the final value. The scalar sampler and FFmpeg share the polynomial.
pub fn spline_coefficients(keys: &[Keyframe], i: usize) -> [f32; 4] {
    let a = if i == 0 { 0. } else { keys[i - 1].value };
    let b = keys[i].value;
    let c = keys[i + 1].value;
    let d = keys.get(i + 2).map_or(c, |key| key.value);
    catmull_rom(a, b, c, d)
}

fn catmull_rom(a: f32, b: f32, c: f32, d: f32) -> [f32; 4] {
    [b, (c - a) / 2., a - 2.5*b + 2.*c - d/2., (d - a)/2. + 1.5*(b - c)]
}

// Unlike 補間移動, Interpolation_Bezier clamps every tap, including the
// missing leading tap and those reached by a timing curve overshoot.
pub fn clamped_spline_coefficients(keys: &[Keyframe], i: isize) -> [f32; 4] {
    let at = |j: isize| keys[j.clamp(0, keys.len() as isize - 1) as usize].value;
    catmull_rom(at(i - 1), at(i), at(i + 1), at(i + 2))
}

pub fn interpolation_bezier_segments(keys: &[Keyframe]) -> Option<&[Keyframe]> {
    if keys.len() < 2 { return None; }
    let (mut x0, mut y0) = (0., 0.);
    for (i, key) in keys.iter().enumerate() {
        let InterpolationMode::InterpolationBezier { x, y, controls: [a, b, c, d] } = key.interpolation else { return None };
        if !key.interpolation.valid() || x <= x0 || a < 0. || c > 0.
            || !(y0 + b).is_finite() || !(y + d).is_finite() {
            return None;
        }
        if x == 1. {
            return (y == 1. && keys[i+1..].iter().all(|k| k.interpolation == InterpolationMode::Linear))
                .then_some(&keys[..=i]);
        }
        (x0, y0) = (x, y);
    }
    None
}

// Inserting or deleting a single key changes the global value scale and can
// discard a timing segment. A whole-channel replacement remains undoable.
pub fn check_bezier_edit(keys: &[Keyframe], frame: u64, mode: Option<InterpolationMode>) -> Result<(), String> {
    if interpolation_bezier_segments(keys).is_some()
        && !keys.iter().any(|key| key.frame == frame && Some(key.interpolation) == mode)
    {
        return Err("補間ベジェのキー構成は個別に変更できません。先にアニメーションを解除してください。".into());
    }
    Ok(())
}

pub fn valid_channel_modes(keys: &[Keyframe]) -> bool {
    for key in keys {
        match key.interpolation {
            InterpolationMode::GlobalEasing(_) => return keys.len() >= 2 && keys.iter().all(|k| k.interpolation == key.interpolation),
            InterpolationMode::InterpolationBezier { .. } => return interpolation_bezier_segments(keys).is_some(),
            _ => {}
        }
    }
    true
}

pub fn global_timing(keys: &[Keyframe]) -> bool {
    keys.first().is_some_and(|k| matches!(k.interpolation,
        InterpolationMode::InterpolationBezier { .. } | InterpolationMode::GlobalEasing(_)))
}

// BezierAnimation.GetAnimation builds these coefficients in Vector2 (float)
// before solving X in double precision. Keep the same one-sided handle clamps.
pub fn interpolation_bezier_polynomial(
    [x0, y0]: [f32; 2], [x3, y3]: [f32; 2], [a, b, c, d]: [f32; 4],
) -> ([f32; 3], [f32; 4]) {
    let x1 = (x0 + a).min(x3);
    let x2 = (x3 + c).max(x0);
    ([-x0 + 3.*x1 - 3.*x2 + x3, 3.*x0 - 6.*x1 + 3.*x2, -3.*x0 + 3.*x1],
        [y0, y0 + b, y3 + d, y3])
}

fn sample_interpolation_bezier(keys: &[Keyframe], segments: &[Keyframe], frame: u64) -> f32 {
    let first = keys[0];
    let last = keys[keys.len() - 1];
    if frame <= first.frame { return first.value; }
    if frame >= last.frame { return last.value; }
    let rate = (frame - first.frame) as f64 / (last.frame - first.frame) as f64;
    let mut start = [0., 0.];
    for key in segments {
        let InterpolationMode::InterpolationBezier { x, y, controls } = key.interpolation else { unreachable!() };
        if rate > f64::from(x) { start = [x, y]; continue; }
        let (coeffs, points) = interpolation_bezier_polynomial(start, [x, y], controls);
        let [a, b, c] = coeffs.map(f64::from);
        let [y0, y1, y2, y3] = points.map(f64::from);
        let dx = rate - f64::from(start[0]);
        let mut t = (dx / f64::from(x - start[0])).clamp(0., 1.);
        for _ in 0..5 {
            let slope = (3. * a * t + 2. * b) * t + c;
            if slope.abs() < 1e-6 { break; }
            t = (t - (((a*t + b)*t + c)*t - dx) / slope).clamp(0., 1.);
        }
        let s = 1. - t;
        let pos = (s*s*s*y0 + 3.*s*s*t*y1 + 3.*s*t*t*y2 + t*t*t*y3) * (keys.len() - 1) as f64;
        return sample_clamped_spline(keys, pos);
    }
    unreachable!()
}

fn sample_clamped_spline(keys: &[Keyframe], pos: f64) -> f32 {
    if pos <= -1. { return keys[0].value; }
    if pos >= keys.len() as f64 { return keys[keys.len() - 1].value; }
    let [a, b, c, d] = clamped_spline_coefficients(keys, pos.floor() as isize);
    let u = (pos - pos.floor()) as f32;
    a + u * (b + u * (c + u * d))
}

/// Sample a non-empty, frame-sorted channel.
pub fn sample_keys(keys: &[Keyframe], frame: u64) -> f32 {
    if let Some(curve) = keys[0].interpolation.global_curve() {
        let last = keys[keys.len() - 1];
        if frame <= keys[0].frame { return keys[0].value; }
        if frame >= last.frame { return last.value; }
        let rate = (frame - keys[0].frame) as f32 / (last.frame - keys[0].frame) as f32;
        return sample_clamped_spline(keys, f64::from(curve.value_at(rate)) * (keys.len() - 1) as f64);
    }
    if let Some(segments) = interpolation_bezier_segments(keys) {
        return sample_interpolation_bezier(keys, segments, frame);
    }
    let index = keys.partition_point(|key| key.frame <= frame);
    if index == 0 { return keys[0].value; }
    let left = keys[index - 1];
    let Some(right) = keys.get(index) else { return left.value };
    let offset = frame - left.frame;
    let ratio = match left.interpolation {
        InterpolationMode::Random(period, seed) => random_ratio(offset, period, seed),
        InterpolationMode::Repeat(0.0) => return if offset % 2 == 0 { right.value } else { left.value },
        InterpolationMode::Repeat(period) => {
            let phase = (offset as f64 % period) / period;
            ((1.0 - (std::f64::consts::TAU * phase).cos()) * 0.5) as f32
        }
        InterpolationMode::Step => return left.value,
        InterpolationMode::Spline | InterpolationMode::Acceleration => {
            let timing = left.interpolation.spline_timing(index - 1, keys.len());
            let t = timing.value_at(offset as f32 / (right.frame - left.frame) as f32);
            let [a, b, c, d] = spline_coefficients(keys, index - 1);
            let value = a + t * (b + t * (c + t * d));
            return if index == 1 { value / (1. + 0.5 * t * (1. - t).powi(2)) } else { value };
        }
        mode => mode.value_at(offset as f32 / (right.frame - left.frame) as f32),
    };
    left.value + (right.value - left.value) * ratio
}

pub fn segment(keys: &[Keyframe], frame: u64) -> Option<&[Keyframe]> {
    if keys.len() < 2 { return None; }
    let i = keys.partition_point(|key| key.frame <= frame).saturating_sub(1).min(keys.len() - 2);
    Some(&keys[i..i+2])
}

pub fn insert_sampled(keys: &mut Vec<Keyframe>, frame: u64) {
    let index = keys.partition_point(|key| key.frame < frame);
    if keys.get(index).is_some_and(|key| key.frame == frame)
        || index == 0
        || index == keys.len()
        || keys[index - 1].interpolation.ignores_markers()
    {
        return;
    }
    let left = keys[index - 1];
    let value = sample_keys(keys, frame);
    keys.insert(
        index,
        Keyframe {
            frame,
            value,
            interpolation: left.interpolation,
        },
    );
}

/// Set or remove a key after property-specific range checks, returning its previous value.
pub fn set_keyframe_value(keyframes: &mut Vec<Keyframe>, frame: u64, value: Option<f32>) -> Result<Option<f32>, String> {
    let at = keyframes.partition_point(|key| key.frame < frame);
    let index = keyframes.get(at).filter(|key| key.frame == frame).map(|_| at);
    check_bezier_edit(keyframes, frame, value.and(index).map(|i| keyframes[i].interpolation))?;
    let global = keyframes.first().map(|key| key.interpolation)
        .filter(|mode| matches!(mode, InterpolationMode::GlobalEasing(_)));
    if global.is_some() && value.is_none() && index.is_some() && keyframes.len() == 2 {
        return Err("補間イージングには始点と終点が必要です。".into());
    }
    let old = index.map(|index| keyframes[index].value);
    match (index, value) {
        (Some(index), Some(value)) => keyframes[index].value = value,
        (Some(index), None) => {
            keyframes.remove(index);
        }
        (None, Some(value)) => {
            keyframes.insert(at, Keyframe {
                frame,
                value,
                interpolation: global.unwrap_or_default(),
            });
        }
        (None, None) => {}
    }
    Ok(old)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_curves_preserve_endpoints_and_overshoot() {
        let close = |actual: f32, expected: f32| assert!((actual - expected).abs() < 0.0001, "{actual} != {expected}");
        close(InterpolationMode::Back(FadeMode::In).value_at(0.0), 0.0);
        close(InterpolationMode::Back(FadeMode::In).value_at(1.0), 1.0);
        close(InterpolationMode::Back(FadeMode::In).value_at(0.5), -0.0876975);
        close(InterpolationMode::Bounce(FadeMode::Out).value_at(1.0), 1.0);
        close(InterpolationMode::Bounce(FadeMode::Out).value_at(0.5), 0.765625);
        close(InterpolationMode::Elastic(FadeMode::Out).value_at(0.0), 0.0);
        close(InterpolationMode::Elastic(FadeMode::Out).value_at(1.0), 1.0);
        close(InterpolationMode::Elastic(FadeMode::In).value_at(0.5), 0.1875);
        close(InterpolationMode::Expo(FadeMode::In).value_at(0.0), 0.0);
        close(InterpolationMode::Expo(FadeMode::Out).value_at(1.0), 1.0);
    }

    #[test]
    fn legacy_channel_edit_preserves_order_and_boundaries() {
        let mut keys: Vec<Keyframe> = serde_json::from_str(r#"[{"frame":10,"value":0},{"frame":30,"value":20}]"#).unwrap();
        insert_sampled(&mut keys, 20);
        assert_eq!(sample_keys(&keys, 15), 5.);
        assert_eq!(segment(&keys, 20).unwrap()[0].frame, 20);
        assert_eq!(set_keyframe_value(&mut keys, 20, Some(12.)).unwrap(), Some(10.));
        assert_eq!(set_keyframe_value(&mut keys, 15, Some(3.)).unwrap(), None);
        assert_eq!(sample_keys(&keys, 15), 3.);
        assert_eq!(set_keyframe_value(&mut keys, 15, None).unwrap(), Some(3.));
        assert_eq!(sample_keys(&keys, 15), 6.);
        assert_eq!(sample_keys(&keys, 31), 20.);
    }

    #[test]
    fn random_seek_uses_stable_channel_seed() {
        let keys = [Keyframe { frame: 20, value: 0., interpolation: InterpolationMode::Random(5., 123) },
            Keyframe { frame: 60, value: 100., interpolation: InterpolationMode::Linear }];
        assert_eq!(sample_keys(&keys, 25), random_ratio(1, 0., 123) * 100.);
        assert_ne!(random_ratio(1, 0., 123), random_ratio(2, 0., 123));
    }
}
