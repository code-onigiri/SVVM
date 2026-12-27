//! Iyahon camera path and 3D center point (pivot) effects.
//!
//! `D3DCameraPathVideoEffect` evaluates keyframes in YMM saved camera space
//! (X right, Y down, Z away), including straight/Catmull-Rom/Bezier paths,
//! timing controls, easing, Bezier time curves and look-at, then bakes the
//! resulting view into the supplied draws' native transforms and focal.
//!
//! `D3DCenterPointVideoEffect` shifts the draws' native transforms around a
//! pivot computed from their local mesh bounds. It is an item-level effect:
//! route it to the target item's draws before the scene camera path.

use super::*;

const BASE_DISTANCE: f64 = 1000.0;
const DEFAULT_FOV: f64 = 56.7380926;
const MIN_FOV: f64 = 0.1;
const MAX_FOV: f64 = 179.9;
const DEFAULT_TANGENT: f64 = 100.0;
const DEFAULT_TARGET_Z: f64 = 1000.0;

type V3 = [f64; 3];
type M3 = [[f32; 3]; 3];

pub(super) fn apply(
    draws: &mut [Draw],
    kind: &str,
    effect: &Value,
    local: u64,
    duration: u64,
    fps: f32,
) -> Result<(), String> {
    let _ = fps;
    if !effect.is_object() {
        return Err("Invalid camera effect".into());
    }
    if !bool_field(effect, "IsEnabled", true) {
        return Ok(());
    }
    let base = kind
        .rsplit(|c| c == '.' || c == ':' || c == '/')
        .next()
        .unwrap_or(kind);
    let norm: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match norm.as_str() {
        "d3dcamerapathvideoeffect" | "camerapathvideoeffect" | "camerapath" | "camera" => {
            apply_camera_path(draws, effect, local, duration)
        }
        "d3dcenterpointvideoeffect" | "centerpointvideoeffect" | "centerpoint" | "center" => {
            apply_center_point(draws, effect, local, duration)
        }
        _ => Err(format!("Unknown camera effect: {kind}")),
    }
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let obj = value.as_object()?;
    if let Some(v) = obj.get(key) {
        return Some(v);
    }
    let wanted: String = key
        .chars()
        .filter(|c| !matches!(c, '_' | '-' | ' '))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    obj.iter()
        .find(|(name, _)| {
            name.chars()
                .filter(|c| !matches!(c, '_' | '-' | ' '))
                .map(|c| c.to_ascii_lowercase())
                .eq(wanted.chars())
        })
        .map(|(_, v)| v)
}

fn bool_field(value: &Value, key: &str, default: bool) -> bool {
    match field(value, key) {
        Some(Value::Bool(v)) => *v,
        Some(Value::Number(v)) => v.as_f64().is_some_and(|v| v != 0.0),
        Some(Value::String(text)) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => true,
            "false" | "0" | "no" | "off" | "" => false,
            _ => default,
        },
        _ => default,
    }
}

fn normalize_name(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn enum_code(value: Option<&Value>, default: i32, names: &[(i32, &str)]) -> i32 {
    match value {
        Some(Value::Number(n)) => {
            let v = n.as_f64().map(|v| v.round() as i32).unwrap_or(default);
            if names.iter().any(|(code, _)| *code == v) {
                v
            } else {
                default
            }
        }
        Some(Value::String(text)) => {
            let t = normalize_name(text);
            if let Ok(v) = t.parse::<i32>()
                && names.iter().any(|(code, _)| *code == v)
            {
                return v;
            }
            names
                .iter()
                .find(|(_, name)| normalize_name(name) == t)
                .map(|(code, _)| *code)
                .unwrap_or(default)
        }
        _ => default,
    }
}

fn value_at(obj: &Value, key: &str, default: f64, local: u64, duration: u64) -> f64 {
    primitive::value(obj, key, default as f32, local, duration) as f64
}

// ---------------------------------------------------------------------------
// Camera path solver (YMM saved camera space: X right, Y down, Z away).

#[derive(Clone, Default)]
struct BezierPoint {
    point: [f64; 2],
    c1: [f64; 2],
    c2: [f64; 2],
}

#[derive(Clone)]
struct BezierCurve {
    points: Vec<BezierPoint>,
    quadratic: bool,
}

fn vec2(value: Option<&Value>) -> [f64; 2] {
    let Some(value) = value else {
        return [0.0; 2];
    };
    let num = |key: &str| -> f64 {
        field(value, key)
            .and_then(|v| match v {
                Value::Number(n) => n.as_f64(),
                Value::String(s) => s.trim().parse::<f64>().ok(),
                _ => None,
            })
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
    };
    [num("X"), num("Y")]
}

fn parse_curve(value: Option<&Value>) -> Option<BezierCurve> {
    let value = value?;
    let points = field(value, "Points")?.as_array()?;
    let mut parsed = Vec::with_capacity(points.len());
    for p in points {
        if !p.is_object() {
            continue;
        }
        parsed.push(BezierPoint {
            point: vec2(field(p, "Point")),
            c1: vec2(field(p, "ControlPoint1")),
            c2: vec2(field(p, "ControlPoint2")),
        });
    }
    Some(BezierCurve {
        points: parsed,
        quadratic: bool_field(value, "IsQuadratic", false),
    })
}

fn cubic(a: f64, b: f64, c: f64, d: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
}

fn bezier_time(curve: Option<&BezierCurve>, t: f64) -> f64 {
    let Some(curve) = curve else {
        return t;
    };
    let points = &curve.points;
    if points.len() < 2 || t <= 0.0 || t >= 1.0 {
        return t;
    }
    if curve.quadratic && points.len() == 2 {
        return t;
    }
    if curve.quadratic {
        let mut anchors = Vec::with_capacity(points.len() - 1);
        anchors.push(points[0].point);
        for pair in points[1..points.len() - 1].windows(2) {
            anchors.push([
                (pair[0].point[0] + pair[1].point[0]) * 0.5,
                (pair[0].point[1] + pair[1].point[1]) * 0.5,
            ]);
        }
        anchors.push(points[points.len() - 1].point);
        let mut index = anchors.len() - 2;
        for i in 0..anchors.len() - 1 {
            if anchors[i + 1][0] >= t {
                index = i;
                break;
            }
        }
        let eval = |axis: usize, x: f64| {
            let a = anchors[index][axis];
            let ctrl = points[index + 1].point[axis];
            let b = anchors[index + 1][axis];
            (1.0 - x) * (1.0 - x) * a + 2.0 * x * (1.0 - x) * ctrl + x * x * b
        };
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..22 {
            let x = (lo + hi) * 0.5;
            if eval(0, x) < t {
                lo = x;
            } else {
                hi = x;
            }
        }
        return eval(1, (lo + hi) * 0.5);
    }
    let mut index = points.len() - 2;
    for i in 1..points.len() {
        if points[i].point[0] >= t {
            index = i - 1;
            break;
        }
    }
    let a = &points[index];
    let b = &points[index + 1];
    let eval = |axis: usize, x: f64| {
        cubic(
            a.point[axis],
            a.point[axis] + a.c2[axis],
            b.point[axis] + b.c1[axis],
            b.point[axis],
            x,
        )
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..22 {
        let x = (lo + hi) * 0.5;
        if eval(0, x) < t {
            lo = x;
        } else {
            hi = x;
        }
    }
    eval(1, (lo + hi) * 0.5)
}

fn ease_base(x: f64, kind: i32) -> f64 {
    match kind {
        1 => x,
        2 => 1.0 - (std::f64::consts::PI * x * 0.5).cos(),
        3 => x * x,
        4 => x * x * x,
        5 => x * x * x * x,
        6 => x * x * x * x * x,
        7 => {
            if x == 0.0 {
                0.0
            } else {
                2f64.powf(10.0 * x - 10.0)
            }
        }
        8 => 1.0 - (1.0 - x * x).max(0.0).sqrt(),
        9 => 2.70158 * x * x * x - 1.70158 * x * x,
        10 => {
            if x == 0.0 || x == 1.0 {
                x
            } else {
                -2f64.powf(10.0 * x - 10.0)
                    * ((10.0 * x - 10.75) * 2.0 * std::f64::consts::PI / 3.0).sin()
            }
        }
        11 => {
            let y = 1.0 - x;
            for (end, offset, base) in [
                (1.0, 0.0, 0.0),
                (2.0, 1.5, 0.75),
                (2.5, 2.25, 0.9375),
                (3.0, 2.625, 0.984375),
            ] {
                if y * 2.75 < end {
                    let v = y * 2.75 - offset;
                    return 1.0 - v * v - base;
                }
            }
            1.0
        }
        _ => x * x * x,
    }
}

fn ease(t: f64, kind: i32, mode: i32) -> f64 {
    match mode {
        1 => ease_base(t, kind),
        2 => 1.0 - ease_base(1.0 - t, kind),
        3 => {
            if t < 0.5 {
                ease_base(2.0 * t, kind) * 0.5
            } else {
                1.0 - ease_base(2.0 - 2.0 * t, kind) * 0.5
            }
        }
        4 => {
            if t < 0.5 {
                (1.0 - ease_base(1.0 - 2.0 * t, kind)) * 0.5
            } else {
                (1.0 + ease_base(2.0 * t - 1.0, kind)) * 0.5
            }
        }
        _ => t,
    }
}

fn smooth(t: f64, smoothness: f64) -> f64 {
    if smoothness <= 0.0 {
        return t;
    }
    let factor = smoothness.clamp(0.0, 10.0) / 10.0;
    let s = t * t * (3.0 - 2.0 * t);
    t + (s - t) * factor
}

#[derive(Clone)]
struct Keyframe {
    frame: f64,
    pos: V3,
    rot: V3,
    fov: f64,
    az: f64,
    el: f64,
    len_in: f64,
    len_out: f64,
    target: V3,
    segment_curve: Option<BezierCurve>,
}

#[derive(Clone, Copy)]
struct CameraState {
    pos: V3,
    rot: V3,
    fov: f64,
}

impl CameraState {
    fn default_state() -> Self {
        Self {
            pos: [0.0; 3],
            rot: [0.0; 3],
            fov: DEFAULT_FOV,
        }
    }
}

fn parse_keyframes(effect: &Value, local: u64, duration: u64) -> Vec<Keyframe> {
    let Some(list) = field(effect, "Keyframes").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut keys = Vec::with_capacity(list.len());
    for kf in list {
        if !kf.is_object() {
            continue;
        }
        let v = |key: &str, default: f64| value_at(kf, key, default, local, duration);
        keys.push(Keyframe {
            frame: v("Frame", 0.0),
            pos: [v("X", 0.0), v("Y", 0.0), v("Z", 0.0)],
            rot: [
                v("RotationX", 0.0),
                v("RotationY", 0.0),
                v("RotationZ", 0.0),
            ],
            fov: v("Fov", DEFAULT_FOV),
            az: v("TangentAngleH", 0.0),
            el: v("TangentAngleV", 0.0),
            len_in: v("TangentLengthIn", DEFAULT_TANGENT),
            len_out: v("TangentLengthOut", DEFAULT_TANGENT),
            target: [
                v("TargetX", 0.0),
                v("TargetY", 0.0),
                v("TargetZ", DEFAULT_TARGET_Z),
            ],
            segment_curve: parse_curve(field(kf, "SegmentTimeBezier")),
        });
    }
    keys
}

fn tangent_dir(az_deg: f64, el_deg: f64) -> V3 {
    let az = az_deg.to_radians();
    let el = el_deg.to_radians();
    let cos_el = el.cos();
    [cos_el * az.cos(), -el.sin(), cos_el * az.sin()]
}

fn bezier_position(
    keys: &[Keyframe],
    order: &[usize],
    segment: usize,
    t: f64,
    curve_type: i32,
) -> V3 {
    let count = order.len();
    let first = &keys[order[segment]];
    let second = &keys[order[(segment + 1).min(count - 1)]];
    let start = first.pos;
    let end = second.pos;
    let d_out = tangent_dir(first.az, first.el);
    let d_in = tangent_dir(second.az, second.el);
    let out_ctrl = [
        start[0] + d_out[0] * first.len_out,
        start[1] + d_out[1] * first.len_out,
        start[2] + d_out[2] * first.len_out,
    ];
    let in_ctrl = [
        end[0] - d_in[0] * second.len_in,
        end[1] - d_in[1] * second.len_in,
        end[2] - d_in[2] * second.len_in,
    ];
    let u = 1.0 - t;
    let mut out = [0.0; 3];
    if curve_type == 3 {
        let ctrl = [
            (out_ctrl[0] + in_ctrl[0]) * 0.5,
            (out_ctrl[1] + in_ctrl[1]) * 0.5,
            (out_ctrl[2] + in_ctrl[2]) * 0.5,
        ];
        for i in 0..3 {
            out[i] = start[i] * (u * u) + ctrl[i] * (2.0 * u * t) + end[i] * (t * t);
        }
    } else {
        for i in 0..3 {
            out[i] = start[i] * (u * u * u)
                + out_ctrl[i] * (3.0 * u * u * t)
                + in_ctrl[i] * (3.0 * u * t * t)
                + end[i] * (t * t * t);
        }
    }
    out
}

struct Track {
    values: Vec<f64>,
    tangents: Vec<f64>,
    linear: bool,
}

fn limit_tangent(prev: f64, current: f64, next: f64, tangent: f64) -> f64 {
    let before = current - prev;
    let after = next - current;
    if before * after <= 0.0 {
        return 0.0;
    }
    let limit = 3.0 * before.abs().min(after.abs());
    if after > 0.0 {
        tangent.clamp(0.0, limit)
    } else {
        tangent.clamp(-limit, 0.0)
    }
}

fn hermite(from: f64, to: f64, m0: f64, m1: f64, t: f64) -> f64 {
    let t2 = t * t;
    let t3 = t2 * t;
    (2.0 * t3 - 3.0 * t2 + 1.0) * from
        + (t3 - 2.0 * t2 + t) * m0
        + (-2.0 * t3 + 3.0 * t2) * to
        + (t3 - t2) * m1
}

fn quadratic_roots(a: f64, b: f64, c: f64) -> [Option<f64>; 2] {
    if a.abs() < 1e-12 {
        if b.abs() > 1e-12 {
            return [Some(-c / b), None];
        }
        return [None, None];
    }
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return [None, None];
    }
    let sqrt = disc.sqrt();
    [Some((-b + sqrt) / (2.0 * a)), Some((-b - sqrt) / (2.0 * a))]
}

fn curve_range(from: f64, to: f64, m0: f64, m1: f64) -> (f64, f64) {
    let mut low = from.min(to);
    let mut high = from.max(to);
    let delta = to - from;
    let c2 = 3.0 * delta - 2.0 * m0 - m1;
    let c3 = -2.0 * delta + m0 + m1;
    for root in quadratic_roots(3.0 * c3, 2.0 * c2, m0)
        .into_iter()
        .flatten()
    {
        if root > 0.0 && root < 1.0 {
            let value = hermite(from, to, m0, m1, root);
            if value.is_finite() {
                low = low.min(value);
                high = high.max(value);
            }
        }
    }
    (low, high)
}

fn within_overshoot(
    values: &[f64],
    natural: &[f64],
    limited: &[f64],
    weight: f64,
    overshoot: f64,
) -> bool {
    for i in 0..values.len().saturating_sub(1) {
        let m0 = limited[i] + (natural[i] - limited[i]) * weight;
        let m1 = limited[i + 1] + (natural[i + 1] - limited[i + 1]) * weight;
        let (low, high) = curve_range(values[i], values[i + 1], m0, m1);
        let min = values[i].min(values[i + 1]);
        let max = values[i].max(values[i + 1]);
        if high > max + overshoot + 1e-9 || low < min - overshoot - 1e-9 {
            return false;
        }
    }
    true
}

fn build_track(values: Vec<f64>, roundness: f64, overshoot: f64) -> Track {
    let count = values.len();
    if roundness <= 0.0 || count < 2 {
        return Track {
            values,
            tangents: Vec::new(),
            linear: true,
        };
    }
    let mut natural = vec![0.0; count];
    let mut limited = vec![0.0; count];
    for i in 0..count {
        let prev = if i > 0 {
            values[i - 1]
        } else {
            2.0 * values[i] - values[i + 1]
        };
        let next = if i + 1 < count {
            values[i + 1]
        } else {
            2.0 * values[i] - values[i - 1]
        };
        natural[i] = roundness * (next - prev) * 0.5;
        limited[i] = limit_tangent(prev, values[i], next, natural[i]);
    }
    if !overshoot.is_finite() {
        return Track {
            values,
            tangents: natural,
            linear: false,
        };
    }
    let mut weight = 0.0;
    if within_overshoot(&values, &natural, &limited, 1.0, overshoot) {
        weight = 1.0;
    } else if overshoot > 0.0 {
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..20 {
            let middle = (low + high) * 0.5;
            if within_overshoot(&values, &natural, &limited, middle, overshoot) {
                low = middle;
            } else {
                high = middle;
            }
        }
        weight = low;
    }
    if weight >= 1.0 {
        return Track {
            values,
            tangents: natural,
            linear: false,
        };
    }
    let tangents = (0..count)
        .map(|i| limited[i] + (natural[i] - limited[i]) * weight)
        .collect();
    Track {
        values,
        tangents,
        linear: false,
    }
}

fn channel(track: &Track, segment: usize, t: f64) -> f64 {
    let count = track.values.len();
    let index2 = (segment + 1).min(count - 1);
    let from = track.values[segment];
    let to = track.values[index2];
    if track.linear || track.tangents.len() != count {
        return from + (to - from) * t;
    }
    hermite(from, to, track.tangents[segment], track.tangents[index2], t)
}

fn track_channel(
    keys: &[Keyframe],
    order: &[usize],
    roundness: f64,
    overshoot: f64,
    select: impl Fn(&Keyframe) -> f64,
    segment: usize,
    t: f64,
) -> f64 {
    let values: Vec<f64> = order.iter().map(|&i| select(&keys[i])).collect();
    let track = build_track(values, roundness, overshoot);
    channel(&track, segment, t)
}

fn try_look_angles(pos: V3, target: V3) -> Option<(f64, f64)> {
    let dx = target[0] - pos[0];
    let dy = target[1] - pos[1];
    let dz = pos[2] - target[2] - BASE_DISTANCE;
    let squared = dx * dx + dy * dy + dz * dz;
    if !(squared > 1e-9) || !squared.is_finite() {
        return None;
    }
    let len = squared.sqrt();
    let ndy = (dy / len).clamp(-1.0, 1.0);
    let ndz = dz / len;
    let pitch = -ndy.asin().to_degrees();
    let yaw = (dx / len).atan2(-ndz).to_degrees();
    (pitch.is_finite() && yaw.is_finite()).then_some((pitch, yaw))
}

fn apply_look_at(state: CameraState, target: V3) -> CameraState {
    match try_look_angles(state.pos, target) {
        Some((pitch, yaw)) => CameraState {
            rot: [pitch, yaw, state.rot[2]],
            ..state
        },
        None => state,
    }
}

fn sanitize(mut state: CameraState) -> CameraState {
    let fix = |v: f64| if v.is_finite() { v } else { 0.0 };
    for v in state.pos.iter_mut().chain(state.rot.iter_mut()) {
        *v = fix(*v);
    }
    state.fov = fix(state.fov);
    if state.fov < MIN_FOV || state.fov > MAX_FOV {
        state.fov = DEFAULT_FOV;
    }
    state
}

pub(crate) fn camera_key(effect: &Value, local: u64, duration: u64) -> Value {
    let CameraState {
        pos: [x, y, z],
        rot: [rx, ry, rz],
        fov,
    } = evaluate_camera(effect, local, duration);
    serde_json::json!({"Frame":local,"X":x,"Y":y,"Z":z,"RotationX":rx,"RotationY":ry,"RotationZ":rz,"Fov":fov,"TargetX":0.0,"TargetY":0.0,"TargetZ":DEFAULT_TARGET_Z,"TangentAngleH":0.0,"TangentAngleV":0.0,"TangentLengthIn":DEFAULT_TANGENT,"TangentLengthOut":DEFAULT_TANGENT})
}

fn evaluate_camera(effect: &Value, local: u64, duration: u64) -> CameraState {
    let keys = parse_keyframes(effect, local, duration);
    if keys.is_empty() {
        return CameraState::default_state();
    }
    let look_at = bool_field(effect, "LookAt", false);
    if keys.len() == 1 {
        let key = &keys[0];
        let mut state = CameraState {
            pos: key.pos,
            rot: key.rot,
            fov: key.fov,
        };
        if look_at {
            state = apply_look_at(state, key.target);
        }
        return sanitize(state);
    }

    let curve_type = enum_code(
        field(effect, "CurveType"),
        1,
        &[
            (1, "Straight"),
            (2, "Bezier"),
            (3, "QuadraticBezier"),
            (4, "CubicBezier"),
        ],
    );
    let curve_roundness = value_at(effect, "CurveRoundness", 5.0, local, duration).clamp(0.0, 10.0);
    let angle_overshoot = value_at(effect, "AngleOvershoot", 180.0, local, duration).max(0.0);
    let time_control = enum_code(
        field(effect, "TimeControl"),
        1,
        &[
            (1, "KeyframeTime"),
            (2, "Easing"),
            (4, "TimeBezier"),
            (8, "SegmentBezier"),
        ],
    );
    let time_smoothness = value_at(effect, "TimeSmoothness", 5.0, local, duration).clamp(0.0, 10.0);
    let easing_type = enum_code(
        field(effect, "EasingType"),
        4,
        &[
            (1, "Linear"),
            (2, "Sine"),
            (3, "Quad"),
            (4, "Cubic"),
            (5, "Quart"),
            (6, "Quint"),
            (7, "Expo"),
            (8, "Circ"),
            (9, "Back"),
            (10, "Elastic"),
            (11, "Bounce"),
        ],
    );
    let easing_mode = enum_code(
        field(effect, "EasingMode"),
        3,
        &[(1, "In"), (2, "Out"), (3, "InOut"), (4, "OutIn")],
    );
    let reverse = bool_field(effect, "Reverse", false);
    let time_bezier = parse_curve(field(effect, "TimeBezier"));

    let count = keys.len();
    let mut order: Vec<usize> = (0..count).collect();
    let timed = time_control == 1 || time_control == 8;
    if timed {
        order.sort_by(|&a, &b| keys[a].frame.total_cmp(&keys[b].frame));
    }
    let frame = local as f64;
    let (segment, t) = if timed {
        let first = keys[order[0]].frame;
        let last = keys[order[count - 1]].frame;
        if last - first <= 0.0 {
            (0usize, if frame >= first { 1.0 } else { 0.0 })
        } else if frame <= first {
            (0usize, 0.0)
        } else if frame >= last {
            (count - 2, 1.0)
        } else {
            let mut found = (count - 2, 1.0);
            for i in 0..count - 1 {
                let from = keys[order[i]].frame;
                let to = keys[order[i + 1]].frame;
                if frame < from || frame > to {
                    continue;
                }
                let local_t = if to - from <= 0.0 {
                    1.0
                } else {
                    (frame - from) / (to - from)
                };
                let progress = if time_control == 8 {
                    let p = bezier_time(keys[order[i]].segment_curve.as_ref(), local_t);
                    if p.is_finite() {
                        p.clamp(0.0, 1.0)
                    } else {
                        local_t.clamp(0.0, 1.0)
                    }
                } else {
                    smooth(local_t, time_smoothness)
                };
                found = (i, progress);
                break;
            }
            found
        }
    } else {
        let total = (duration as f64 - 1.0).max(1.0);
        let mut rate = (frame / total).clamp(0.0, 1.0);
        if reverse {
            rate = 1.0 - rate;
        }
        let mut progress = if time_control == 2 {
            ease(rate, easing_type, easing_mode)
        } else {
            bezier_time(time_bezier.as_ref(), rate)
        };
        if !progress.is_finite() {
            progress = rate;
        }
        progress = progress.clamp(0.0, 1.0);
        let position = progress * (count - 1) as f64;
        let index = (position.floor() as isize).clamp(0, count as isize - 2) as usize;
        (index, (position - index as f64).clamp(0.0, 1.0))
    };

    let roundness = if curve_type == 2 {
        curve_roundness / 5.0
    } else {
        0.0
    };
    let is_bezier_path = curve_type == 3 || curve_type == 4;
    let pos = if is_bezier_path {
        bezier_position(&keys, &order, segment, t, curve_type)
    } else {
        let channel = |select: fn(&Keyframe) -> f64| {
            track_channel(&keys, &order, roundness, f64::INFINITY, select, segment, t)
        };
        [
            channel(|k| k.pos[0]),
            channel(|k| k.pos[1]),
            channel(|k| k.pos[2]),
        ]
    };
    let scalar_roundness = if is_bezier_path { 1.0 } else { roundness };
    let scalar = |select: fn(&Keyframe) -> f64| {
        track_channel(
            &keys,
            &order,
            scalar_roundness,
            angle_overshoot,
            select,
            segment,
            t,
        )
    };
    let mut state = CameraState {
        pos,
        rot: [
            scalar(|k| k.rot[0]),
            scalar(|k| k.rot[1]),
            scalar(|k| k.rot[2]),
        ],
        fov: scalar(|k| k.fov),
    };
    if look_at {
        let target = [
            track_channel(
                &keys,
                &order,
                scalar_roundness,
                f64::INFINITY,
                |k| k.target[0],
                segment,
                t,
            ),
            track_channel(
                &keys,
                &order,
                scalar_roundness,
                f64::INFINITY,
                |k| k.target[1],
                segment,
                t,
            ),
            track_channel(
                &keys,
                &order,
                scalar_roundness,
                f64::INFINITY,
                |k| k.target[2],
                segment,
                t,
            ),
        ];
        state = apply_look_at(state, target);
    }
    sanitize(state)
}

// ---------------------------------------------------------------------------
// Native transform helpers.

fn rot_x(a: f32) -> M3 {
    let (s, c) = a.sin_cos();
    [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]]
}

fn rot_y(a: f32) -> M3 {
    let (s, c) = a.sin_cos();
    [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
}

fn rot_z(a: f32) -> M3 {
    let (s, c) = a.sin_cos();
    [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
}

fn mat_mul(a: M3, b: M3) -> M3 {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

fn mat_vec(m: M3, v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// Matches `gpu::rotation`: rows of `Rz * Ry * Rx`.
fn draw_rotation(rx: f32, ry: f32, rz: f32) -> M3 {
    let (sx, cx) = rx.sin_cos();
    let (sy, cy) = ry.sin_cos();
    let (sz, cz) = rz.sin_cos();
    [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ]
}

pub(super) fn decompose_rotation(m: M3) -> [f32; 3] {
    let sy = (-m[2][0]).clamp(-1.0, 1.0);
    let cy = (1.0 - sy * sy).max(0.0).sqrt();
    if cy > 1e-6 {
        [m[2][1].atan2(m[2][2]), sy.asin(), m[1][0].atan2(m[0][0])]
    } else {
        [(-m[1][2]).atan2(m[1][1]), sy.asin(), 0.0]
    }
}

fn perspective_distance(fov_deg: f64, screen_h: f32) -> f32 {
    let mut fov = if fov_deg.is_finite() {
        fov_deg
    } else {
        DEFAULT_FOV
    };
    fov = fov.clamp(0.0, MAX_FOV);
    if fov < MIN_FOV {
        return BASE_DISTANCE as f32;
    }
    let screen_h = if screen_h.is_finite() && screen_h > 0.0 {
        screen_h.max(64.0) as f64
    } else {
        1080.0
    };
    let distance = screen_h * 0.5 / (fov * std::f64::consts::PI / 360.0).tan();
    if !distance.is_finite() || distance <= 0.0 || distance > f32::MAX as f64 {
        BASE_DISTANCE as f32
    } else {
        distance as f32
    }
}

#[derive(Clone, Copy)]
pub(super) struct CameraView {
    pub view: M3,
    pub eye: [f32; 3],
    pub focal: f32,
}

pub(super) fn camera_view(effect: &Value, screen_h: f32, local: u64, duration: u64) -> CameraView {
    let state = evaluate_camera(effect, local, duration);
    let focal = perspective_distance(state.fov, screen_h);
    // Saved YMM camera space (X right, Y down, Z away) -> native world
    // (X right, Y up, Z toward camera). Upstream BuildCameraMatrix puts the
    // default eye at view-space (0, 0, 1000) and subtracts saved Z from it:
    // saved Z=+100 moves the eye to z=900 (closer), matching the upstream
    // viewport bridge and iy_world.py location (1000 - Z) / 100.
    let eye = [
        state.pos[0] as f32,
        (-state.pos[1]) as f32,
        (BASE_DISTANCE - state.pos[2]) as f32,
    ];
    let (rx, ry, rz) = (
        state.rot[0] as f32,
        state.rot[1] as f32,
        state.rot[2] as f32,
    );
    // View rotation = inverse of native camera-to-world Rz(rz) Rx(rx) Ry(-ry).
    let view = mat_mul(
        mat_mul(rot_y(ry.to_radians()), rot_x((-rx).to_radians())),
        rot_z((-rz).to_radians()),
    );
    CameraView { view, eye, focal }
}

fn apply_view_draws(draws: &mut [Draw], camera: &CameraView) -> Result<(), String> {
    for draw in draws {
        let p = &mut draw.params;
        let pos = [p[0][0], p[0][1], p[0][2]];
        let rel = [
            pos[0] - camera.eye[0],
            pos[1] - camera.eye[1],
            pos[2] - camera.eye[2],
        ];
        let moved = mat_vec(camera.view, rel);
        let new_pos = [moved[0], moved[1], moved[2] + camera.focal];
        let old_rot = draw_rotation(p[2][0], p[2][1], p[2][2]);
        let new_rot = decompose_rotation(mat_mul(camera.view, old_rot));
        if new_pos
            .iter()
            .chain(new_rot.iter())
            .chain(std::iter::once(&camera.focal))
            .any(|v| !v.is_finite())
        {
            return Err("Invalid camera transform".into());
        }
        p[0][0] = new_pos[0];
        p[0][1] = new_pos[1];
        p[0][2] = new_pos[2];
        p[0][3] = camera.focal;
        p[2][0] = new_rot[0];
        p[2][1] = new_rot[1];
        p[2][2] = new_rot[2];
    }
    Ok(())
}

fn apply_view_lights(lights: &mut [[[f32; 4]; 4]], camera: &CameraView) -> Result<(), String> {
    for light in lights.iter_mut() {
        let pos = [light[0][0], light[0][1], light[0][2]];
        let rel = [
            pos[0] - camera.eye[0],
            pos[1] - camera.eye[1],
            pos[2] - camera.eye[2],
        ];
        let moved = mat_vec(camera.view, rel);
        let new_pos = [moved[0], moved[1], moved[2] + camera.focal];
        let dir = [light[1][0], light[1][1], light[1][2]];
        let new_dir = mat_vec(camera.view, dir);
        if new_pos.iter().chain(new_dir.iter()).any(|v| !v.is_finite()) {
            return Err("Invalid camera lighting transform".into());
        }
        light[0][0] = new_pos[0];
        light[0][1] = new_pos[1];
        light[0][2] = new_pos[2];
        light[1][0] = new_dir[0];
        light[1][1] = new_dir[1];
        light[1][2] = new_dir[2];
    }
    Ok(())
}

fn apply_camera_path(
    draws: &mut [Draw],
    effect: &Value,
    local: u64,
    duration: u64,
) -> Result<(), String> {
    if draws.is_empty() {
        return Ok(());
    }
    let camera = camera_view(effect, draws[0].params[4][1], local, duration);
    apply_view_draws(draws, &camera)
}

/// Applies the camera path view to both the scene draws and the lights so
/// geometry and lighting share one camera-space frame.
#[cfg(test)]
pub(super) fn scene(
    draws: &mut [Draw],
    lighting: &mut super::Lighting,
    effect: &Value,
    local: u64,
    duration: u64,
    fps: f32,
) -> Result<(), String> {
    let _ = fps;
    if !effect.is_object() {
        return Err("Invalid camera effect".into());
    }
    if !bool_field(effect, "IsEnabled", true) {
        return Ok(());
    }
    if let Some(kind) = field(effect, "$type").and_then(Value::as_str) {
        let norm = normalize_name(kind.rsplit('.').next().unwrap_or(kind));
        if norm.contains("centerpoint") {
            return apply_center_point(draws, effect, local, duration);
        }
    }
    let screen_h = draws.first().map(|d| d.params[4][1]).unwrap_or(1080.0);
    apply_scene(
        draws,
        lighting,
        &camera_view(effect, screen_h, local, duration),
    )
}

pub(super) fn apply_scene(
    draws: &mut [Draw],
    lighting: &mut super::Lighting,
    camera: &CameraView,
) -> Result<(), String> {
    apply_view_draws(draws, camera)?;
    apply_view_lights(&mut lighting.lights, camera)
}

fn apply_center_point(
    draws: &mut [Draw],
    effect: &Value,
    local: u64,
    duration: u64,
) -> Result<(), String> {
    let horizontal = enum_code(
        field(effect, "Horizontal"),
        4,
        &[
            (0, "Origin"),
            (1, "Left"),
            (2, "Center"),
            (3, "Right"),
            (4, "Custom"),
        ],
    );
    let vertical = enum_code(
        field(effect, "Vertical"),
        4,
        &[
            (0, "Origin"),
            (1, "Top"),
            (2, "Center"),
            (3, "Bottom"),
            (4, "Custom"),
        ],
    );
    let depth = enum_code(
        field(effect, "Depth"),
        4,
        &[
            (0, "Origin"),
            (1, "Front"),
            (2, "Center"),
            (3, "Back"),
            (4, "Custom"),
        ],
    );
    let offset = [
        value_at(effect, "X", 0.0, local, duration),
        -value_at(effect, "Y", 0.0, local, duration),
        value_at(effect, "Z", 0.0, local, duration),
    ];
    let keep_position = bool_field(effect, "IsKeepPosition", false);

    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    let mut any = false;
    for draw in draws.iter() {
        for v in draw.mesh.iter() {
            if v[..3].iter().all(|x| x.is_finite()) {
                any = true;
                for i in 0..3 {
                    min[i] = min[i].min(v[i] as f64);
                    max[i] = max[i].max(v[i] as f64);
                }
            }
        }
    }
    if !any {
        return Ok(());
    }
    let bx = match horizontal {
        1 => min[0],
        2 => (min[0] + max[0]) * 0.5,
        3 => max[0],
        _ => 0.0,
    };
    let by = match vertical {
        // Native mesh local space is Y-up: Top is the largest Y.
        1 => max[1],
        2 => (min[1] + max[1]) * 0.5,
        3 => min[1],
        _ => 0.0,
    };
    let bz = match depth {
        1 => max[2],
        2 => (min[2] + max[2]) * 0.5,
        3 => min[2],
        _ => 0.0,
    };
    let pivot = [
        (bx + offset[0]) as f32,
        (by + offset[1]) as f32,
        (bz + offset[2]) as f32,
    ];
    if pivot.iter().any(|v| !v.is_finite()) {
        return Err("Invalid center point".into());
    }
    // Shifting the mesh by -pivot before the draw's linear transform is
    // identical to translating its position by -R*S*pivot. Keeping the
    // position compensates that shift, leaving the current frame unchanged.
    if keep_position {
        return Ok(());
    }
    for draw in draws.iter_mut() {
        let p = &mut draw.params;
        let r = draw_rotation(p[2][0], p[2][1], p[2][2]);
        let scaled = [p[1][0] * pivot[0], p[1][1] * pivot[1], p[1][2] * pivot[2]];
        let shift = mat_vec(r, scaled);
        let pos = [p[0][0] - shift[0], p[0][1] - shift[1], p[0][2] - shift[2]];
        if pos.iter().any(|v| !v.is_finite()) {
            return Err("Invalid center point transform".into());
        }
        p[0][0] = pos[0];
        p[0][1] = pos[1];
        p[0][2] = pos[2];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn anim(value: f32) -> Value {
        json!({"AnimationType": "なし", "Values": [{"Value": value}], "Span": 0})
    }

    fn base_params() -> [[f32; 4]; 5] {
        [
            [0.0, 0.0, 0.0, 1000.0],
            [1.0, 1.0, 1.0, 1.0],
            [0.0, 0.0, 0.0, 0.0],
            [1.0; 4],
            [1920.0, 1080.0, 0.0, 0.0],
        ]
    }

    fn draw(mesh: Vec<[f32; 10]>, params: [[f32; 4]; 5]) -> Draw {
        Draw {
            mesh: Arc::new(mesh),
            uv: Arc::new(Vec::new()),
            texture: None,
            material: [0.0; 4],
            params,
            ..Default::default()
        }
    }

    fn vert(x: f32, y: f32, z: f32) -> [f32; 10] {
        [x, y, z, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]
    }

    fn close(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps * b.abs().max(1.0)
    }

    #[test]
    fn camera_look_at_centers_target_and_sets_focal() {
        let effect = json!({
            "$type": "Iyahon_D3D11Renderer_Core.CameraPath.D3DCameraPathVideoEffect, Iyahon_D3D11Renderer_Core",
            "LookAt": true,
            "Keyframes": [{
                "Frame": 0, "X": 0, "Y": 0, "Z": 0,
                "Fov": 90.0,
                "TargetX": 100, "TargetY": 0, "TargetZ": 1000
            }]
        });
        let mut params = base_params();
        // Native target is (100, 0, -1000).
        params[0] = [100.0, 0.0, -1000.0, 1000.0];
        let mut draws = vec![draw(vec![vert(0.0, 0.0, 0.0)], params)];
        apply(&mut draws, "D3DCameraPathVideoEffect", &effect, 0, 1, 30.0).unwrap();
        let p = draws[0].params;
        // H=1080, fov=90 -> focal=540.
        assert!(close(p[0][3], 540.0, 1e-4));
        assert!(close(p[0][0], 0.0, 1e-4));
        assert!(close(p[0][1], 0.0, 1e-4));
        assert!(close(
            p[0][2],
            540.0 - (100.0f32 * 100.0 + 2000.0 * 2000.0).sqrt(),
            1e-4
        ));
    }

    #[test]
    fn camera_easing_reverse_uses_expected_eye_and_fov() {
        let effect = json!({
            "TimeControl": 2, "EasingType": 1, "EasingMode": 3, "Reverse": true,
            "Keyframes": [
                {"Frame": 0, "X": 0, "Y": 0, "Z": 0, "Fov": 56.7380926},
                {"Frame": 10, "X": 200, "Y": -100, "Z": 100,
                 "RotationX": 10, "RotationY": 20, "RotationZ": 0, "Fov": 45.0}
            ]
        });
        let mut params = base_params();
        // local=2, duration=11 -> rate=.2, reversed=.8 -> eye saved (160,-80,80).
        // Native eye = (160, 80, 920).
        params[0] = [160.0, 80.0, 920.0, 1000.0];
        let mut draws = vec![draw(vec![vert(0.0, 0.0, 0.0)], params)];
        apply(&mut draws, "D3DCameraPathVideoEffect", &effect, 2, 11, 30.0).unwrap();
        let p = draws[0].params;
        assert!(close(p[0][0], 0.0, 1e-4));
        assert!(close(p[0][1], 0.0, 1e-4));
        let fov: f64 = 56.7380926 + (45.0 - 56.7380926) * 0.8;
        let focal = (540.0 / (fov.to_radians() * 0.5).tan()) as f32;
        assert!(close(p[0][2], focal, 1e-4));
        assert!(close(p[0][3], focal, 1e-4));
    }

    #[test]
    fn camera_cubic_bezier_uses_tangent_controls() {
        let effect = json!({
            "CurveType": 4,
            "TimeSmoothness": 0.0,
            "Keyframes": [
                {"Frame": 0, "X": 0, "Y": 0, "Z": 0,
                 "TangentAngleH": 0, "TangentAngleV": 90, "TangentLengthOut": 100, "Fov": 90},
                {"Frame": 10, "X": 0, "Y": 0, "Z": 0,
                 "TangentAngleH": 0, "TangentAngleV": 0, "TangentLengthIn": 100, "Fov": 90}
            ]
        });
        // At t=.5 the saved position is (-37.5, -37.5, 0); native eye is
        // (-37.5, 37.5, 1000). Put the draw at that eye to observe centering.
        let mut params = base_params();
        params[0] = [-37.5, 37.5, 1000.0, 1000.0];
        let mut draws = vec![draw(vec![vert(0.0, 0.0, 0.0)], params)];
        apply(&mut draws, "D3DCameraPathVideoEffect", &effect, 5, 11, 30.0).unwrap();
        let p = draws[0].params;
        assert!(close(p[0][0], 0.0, 1e-4));
        assert!(close(p[0][1], 0.0, 1e-4));
        assert!(close(p[0][2], p[0][3], 1e-4));
    }

    #[test]
    fn camera_rejects_bad_fov_and_handles_empty_keyframes() {
        let effect = json!({
            "Keyframes": [{"Frame": 0, "Fov": 0.0}]
        });
        let mut draws = vec![draw(vec![vert(0.0, 0.0, 0.0)], base_params())];
        apply(&mut draws, "D3DCameraPathVideoEffect", &effect, 0, 1, 30.0).unwrap();
        let expected = (540.0 / (DEFAULT_FOV.to_radians() * 0.5).tan()) as f32;
        assert!(close(draws[0].params[0][3], expected, 1e-4));

        let empty = json!({"Keyframes": []});
        let mut draws = vec![draw(vec![vert(0.0, 0.0, 0.0)], base_params())];
        apply(&mut draws, "D3DCameraPathVideoEffect", &empty, 0, 1, 30.0).unwrap();
        assert!(close(draws[0].params[0][3], expected, 1e-4));
    }

    #[test]
    fn center_point_aligns_bounds_and_applies_rotation_scale() {
        let mesh = vec![vert(-150.0, -100.0, -50.0), vert(150.0, 100.0, 50.0)];
        let effect = json!({
            "Horizontal": 1, "Vertical": 1, "Depth": 3,
            "X": 0.0, "Y": 0.0, "Z": 0.0, "IsKeepPosition": false
        });
        let mut draws = vec![draw(mesh.clone(), base_params())];
        apply(&mut draws, "D3DCenterPointVideoEffect", &effect, 0, 1, 30.0).unwrap();
        // Y-up: Left=-150, Top=+100, Back=-50 -> pivot=(-150,100,-50); pos=-pivot.
        let p = draws[0].params[0];
        assert!(close(p[0], 150.0, 1e-5) && close(p[1], -100.0, 1e-5) && close(p[2], 50.0, 1e-5));

        let custom = json!({
            "Horizontal": 4, "Vertical": 4, "Depth": 4,
            "X": anim(100.0), "Y": anim(50.0), "Z": anim(25.0),
            "IsKeepPosition": false
        });
        let mut params = base_params();
        params[1] = [2.0, 3.0, 4.0, 1.0];
        params[2] = [0.0, 0.0, std::f32::consts::FRAC_PI_2, 0.0];
        let mut draws = vec![draw(mesh.clone(), params)];
        apply(&mut draws, "D3DCenterPointVideoEffect", &custom, 0, 1, 30.0).unwrap();
        let p = draws[0].params[0];
        // pivot=(100,-50,25); S*pivot=(200,-150,100); Rz(90)=[150,200,100].
        assert!(close(p[0], -150.0, 1e-4));
        assert!(close(p[1], -200.0, 1e-4));
        assert!(close(p[2], -100.0, 1e-4));

        let keep = json!({
            "Horizontal": 4, "Vertical": 4, "Depth": 4,
            "X": 100.0, "Y": 50.0, "Z": 25.0,
            "IsKeepPosition": true
        });
        let mut draws = vec![draw(mesh, params)];
        apply(&mut draws, "D3DCenterPointVideoEffect", &keep, 0, 1, 30.0).unwrap();
        assert_eq!(draws[0].params[0], [0.0, 0.0, 0.0, 1000.0]);
    }

    #[test]
    fn camera_saved_z_moves_default_eye_closer() {
        let effect = json!({
            "Keyframes": [{"Frame": 0, "Z": 100.0, "Fov": 90.0}]
        });
        let mut draws = vec![draw(vec![vert(0.0, 0.0, 0.0)], base_params())];
        apply(&mut draws, "D3DCameraPathVideoEffect", &effect, 0, 1, 30.0).unwrap();
        let p = draws[0].params[0];
        // Eye z=900, focal=540 -> origin maps to z=540-900=-360 (w=900).
        assert!(close(p[2], -360.0, 1e-4));
        assert!(close(p[3], 540.0, 1e-4));
    }

    #[test]
    fn scene_transforms_lights_with_the_same_view() {
        let effect = json!({
            "Keyframes": [{
                "Frame": 0, "RotationY": 90.0, "Fov": 90.0
            }]
        });
        let mut params = base_params();
        params[0] = [0.0, 0.0, 0.0, 1000.0];
        let mut draws = vec![draw(vec![vert(0.0, 0.0, 0.0)], params)];
        let mut lighting = super::super::Lighting::default();
        lighting.lights.push([
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0, 5000.0],
            [1.0, 1.0, 1.0, 1.0],
            [0.5, 0.2, 200.0, 100.0],
        ]);
        scene(&mut draws, &mut lighting, &effect, 0, 1, 30.0).unwrap();
        // Ry(90) maps (0,0,-1000) to (-1000,0,0); focal=540.
        let p = draws[0].params[0];
        assert!(close(p[0], -1000.0, 1e-4));
        assert!(close(p[2], 540.0, 1e-4));
        let light = lighting.lights[0];
        assert!(close(light[0][0], p[0], 1e-4));
        assert!(close(light[0][2], p[2], 1e-4));
        assert!(close(light[1][0], -1.0, 1e-4));
        assert!(close(light[1][2], 0.0, 1e-4));
    }

    #[test]
    fn unknown_effect_kind_is_an_error() {
        let effect = json!({});
        let mut draws = Vec::new();
        assert!(apply(&mut draws, "D3DOtherVideoEffect", &effect, 0, 1, 30.0).is_err());
    }
}
