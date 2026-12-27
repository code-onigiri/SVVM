//! Iyahon `D3DPrimitiveShapeParameter` geometry.
//!
//! Returns white, triangle-list meshes in logical pixels (X right, Y up, Z
//! toward the viewer). The host applies `ModelScale`, `ScaleX/Y/Z`,
//! `GroundToOrigin`, `LocalRotX/Y/Z` and the clip transform; this module only
//! applies the primitive's intrinsic dimensions:
//!
//! * `cube` (10), `uv_sphere` (11), `ico_sphere` (12), `circle` (13),
//!   `cylinder` (14), `cone` (15), `torus` (16), `noise3d` (18): Blender's
//!   unit primitive scaled by `base = 3.0` Blender units * 100 px = 300 px.
//!   `noise3d` uses the cube geometry from `iy_models.py` (the noise pattern is
//!   a material, not geometry).
//! * `bezier` (17): point coordinates, handle offsets and point sizes are
//!   already pixels (`base = 0.01` * 100 px/unit = 1 px/unit). Supports `tube`
//!   and `ribbon` line styles; `round` caps fall back to flat because
//!   `iy_models.py` only exposes Blender's flat cap fill.
//!
//! String aliases and Japanese names follow `_iym_shape_kind` in
//! `plugins/examples/org.svvm.studio3d/iy_models.py`. Shapes with a non-empty
//! `EmbeddedMeshData` are models and must go through the model loader.

use serde_json::Value;

const BASE_PX: f32 = 300.0;

const GEOMETRY_KEYS: &[&str] = &[
    "ShapeKind",
    "Segments",
    "Rings",
    "Subdivisions",
    "TubeRadius",
    "SmoothShading",
    "BezierInterpolation",
    "BezierLineStyle",
    "BezierSides",
    "BezierResolution",
    "BezierClosed",
    "BezierStartCap",
    "BezierEndCap",
    "BezierCurveData",
];

type V3 = [f32; 3];

fn norm_key(key: &str) -> String {
    key.chars()
        .filter(|c| !matches!(c, '_' | '-' | ' '))
        .flat_map(char::to_lowercase)
        .collect()
}

fn find_key<'a>(
    obj: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Option<(&'a str, &'a Value)> {
    if let Some((name, value)) = obj.get_key_value(key) {
        return Some((name.as_str(), value));
    }
    let normalized = |c: &char| !matches!(*c, '_' | '-' | ' ');
    obj.iter()
        .find(|(name, _)| {
            name.chars()
                .filter(normalized)
                .flat_map(char::to_lowercase)
                .eq(key.chars().filter(normalized).flat_map(char::to_lowercase))
        })
        .map(|(name, value)| (name.as_str(), value))
}

fn unwrap_params(shape: &Value) -> &Value {
    let Some(obj) = shape.as_object() else {
        return shape;
    };
    const TOP_MARKERS: &[&str] = &[
        "FilePath",
        "EmbeddedMeshData",
        "ShapeKind",
        "ModelScale",
        "Segments",
        "BaseColor",
        "NormalizeSize",
    ];
    if TOP_MARKERS
        .iter()
        .any(|marker| find_key(obj, marker).is_some())
    {
        return shape;
    }
    for wrapper in [
        "parameters",
        "params",
        "parameter",
        "shape",
        "value",
        "data",
    ] {
        if let Some((_, inner)) = find_key(obj, wrapper)
            && inner.is_object()
        {
            return inner;
        }
    }
    shape
}

fn raw_value<'a>(shape: &'a Value, key: &str) -> Option<&'a Value> {
    unwrap_params(shape)
        .as_object()
        .and_then(|obj| find_key(obj, key))
        .map(|(_, value)| value)
        .filter(|value| !value.is_null())
}

fn number_to_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64().filter(|v| v.is_finite()),
        Value::String(text) => text.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

fn value_to_f32(value: &Value) -> Option<f32> {
    match value {
        Value::Number(number) => number.as_f64().filter(|v| v.is_finite()).map(|v| v as f32),
        Value::String(text) => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v as f32),
        _ => None,
    }
}

fn mode_is(mode: &Value, number: i64, text: &str) -> bool {
    match mode {
        Value::Number(value) => value
            .as_f64()
            .is_some_and(|value| (value - number as f64).abs() < 1e-9),
        Value::String(value) => value == text,
        _ => false,
    }
}

fn mode_int(mode: &Value) -> Option<i64> {
    match mode {
        Value::Number(value) => value
            .as_f64()
            .filter(|v| v.is_finite())
            .map(|v| v.round() as i64),
        _ => None,
    }
}

fn sample_raw(
    shape: &Value,
    key: &str,
    default: &Value,
    frame: u64,
    duration: u64,
) -> Result<Value, String> {
    let Some(raw) = raw_value(shape, key) else {
        return Ok(default.clone());
    };
    let Some(obj) = raw.as_object() else {
        return Ok(raw.clone());
    };
    let Some(values) = obj.get("Values") else {
        return Ok(raw.clone());
    };
    let values = values
        .as_array()
        .ok_or_else(|| format!("{key}: Values must be an array"))?;
    if values.is_empty() {
        return Err(format!("{key}: Values is empty"));
    }
    let mode = obj.get("AnimationType").cloned().unwrap_or(Value::from(0));
    let first = values[0]
        .get("Value")
        .ok_or_else(|| format!("{key}: Values entry has no Value"))?;
    if mode_is(&mode, 0, "なし") || values.len() == 1 {
        return Ok(first.clone());
    }
    if mode_is(&mode, 5, "移動量指定") {
        let delta = values
            .get(1)
            .and_then(|entry| entry.get("Value"))
            .ok_or_else(|| format!("{key}: 移動量指定 requires two values"))?;
        let a = number_to_f64(first).ok_or_else(|| format!("{key}: non-numeric value"))?;
        let b = number_to_f64(delta).ok_or_else(|| format!("{key}: non-numeric value"))?;
        let result = a + frame as f64 * b;
        return serde_json::Number::from_f64(result)
            .map(Value::Number)
            .ok_or_else(|| format!("{key}: non-finite value"));
    }

    let explicit_frames = values.iter().all(|entry| entry.get("Frame").is_some());
    let ticks: Vec<f64> = if explicit_frames {
        values
            .iter()
            .map(|entry| {
                entry
                    .get("Frame")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| format!("{key}: invalid Frame"))
            })
            .collect::<Result<_, _>>()?
    } else {
        vec![0.0, duration as f64]
    };
    if ticks.len() != values.len() || ticks.windows(2).any(|pair| pair[1] <= pair[0]) {
        return Err(format!("{key}: invalid keyframe count or order"));
    }
    let frame_f = frame as f64;
    if frame_f >= *ticks.last().unwrap() {
        return Ok(values
            .last()
            .unwrap()
            .get("Value")
            .cloned()
            .unwrap_or(Value::Null));
    }
    let index = ticks
        .partition_point(|tick| *tick <= frame_f)
        .saturating_sub(1);
    let start = values[index]
        .get("Value")
        .ok_or_else(|| format!("{key}: Values entry has no Value"))?;
    let end = values[index + 1]
        .get("Value")
        .ok_or_else(|| format!("{key}: Values entry has no Value"))?;
    let span = ticks[index + 1] - ticks[index];
    let mut t = ((frame_f - ticks[index]).max(0.0) / span).clamp(0.0, 1.0);
    if mode_is(&mode, 3, "瞬間移動") {
        return Ok(start.clone());
    }
    if mode_is(&mode, 103, "加減速移動") || mode_is(&mode, 10403, "Sine_InOut") {
        t = (1.0 - (std::f64::consts::PI * t).cos()) / 2.0;
    } else if mode_is(&mode, 10401, "Sine_In") {
        t = 1.0 - (std::f64::consts::FRAC_PI_2 * t).cos();
    } else if mode_is(&mode, 10402, "Sine_Out") {
        t = (std::f64::consts::FRAC_PI_2 * t).sin();
    } else if mode_is(&mode, 100000, "Linear_Bezier") {
        let curve = obj
            .get("Bezier")
            .ok_or_else(|| format!("{key}: Linear_Bezier requires Bezier"))?;
        t = iy_bezier(curve, t);
    } else if let Some(number) = mode_int(&mode)
        && (10001..=10404).contains(&number)
        && (1..=4).contains(&(number % 100))
    {
        let kinds = [3, 4, 5, 6, 2];
        let kind = kinds[((number - 10000) / 100) as usize];
        t = iy_ease(t, kind, number % 100)?;
    } else if !mode_is(&mode, 1, "直線移動") {
        return Err(format!("{key}: unsupported animation type"));
    }
    let a = number_to_f64(start).ok_or_else(|| format!("{key}: non-numeric value"))?;
    let b = number_to_f64(end).ok_or_else(|| format!("{key}: non-numeric value"))?;
    serde_json::Number::from_f64(a + (b - a) * t)
        .map(Value::Number)
        .ok_or_else(|| format!("{key}: non-finite value"))
}

fn cubic(a: f64, b: f64, c: f64, d: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
}

fn iy_bezier(curve: &Value, t: f64) -> f64 {
    let points = curve
        .get("Points")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if points.len() < 2 || t <= 0.0 || t >= 1.0 {
        return t;
    }
    let quadratic = curve
        .get("IsQuadratic")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let point_xy = |entry: &Value| -> Option<(f64, f64)> {
        let p = entry.get("Point")?;
        Some((p.get("X")?.as_f64()?, p.get("Y")?.as_f64()?))
    };
    let mut lo = 0.0;
    let mut hi = 1.0;
    if quadratic {
        if points.len() == 2 {
            return t;
        }
        let knots: Vec<(f64, f64)> = points.iter().filter_map(point_xy).collect();
        if knots.len() != points.len() {
            return t;
        }
        let midpoint = |a: (f64, f64), b: (f64, f64)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let mut anchors = vec![knots[0]];
        for i in 1..knots.len() - 2 {
            anchors.push(midpoint(knots[i], knots[i + 1]));
        }
        anchors.push(*knots.last().unwrap());
        let evaluate = |axis: usize, x: f64| -> f64 {
            let i = anchors[1..]
                .iter()
                .position(|p| (if axis == 0 { p.0 } else { p.1 }) >= t)
                .unwrap_or(anchors.len() - 2);
            let a = anchors[i];
            let b = anchors[i + 1];
            let c = knots[i + 1];
            let (a, c, b) = if axis == 0 {
                (a.0, c.0, b.0)
            } else {
                (a.1, c.1, b.1)
            };
            (1.0 - x) * (1.0 - x) * a + 2.0 * x * (1.0 - x) * c + x * x * b
        };
        for _ in 0..22 {
            let x = (lo + hi) / 2.0;
            if evaluate(0, x) < t {
                lo = x;
            } else {
                hi = x;
            }
        }
        return evaluate(1, (lo + hi) / 2.0);
    }
    let parsed: Vec<(f64, f64, f64, f64, f64, f64)> = points
        .iter()
        .filter_map(|entry| {
            let p = entry.get("Point")?;
            let c1 = entry.get("ControlPoint1")?;
            let c2 = entry.get("ControlPoint2")?;
            Some((
                p.get("X")?.as_f64()?,
                p.get("Y")?.as_f64()?,
                c1.get("X")?.as_f64()?,
                c1.get("Y")?.as_f64()?,
                c2.get("X")?.as_f64()?,
                c2.get("Y")?.as_f64()?,
            ))
        })
        .collect();
    if parsed.len() != points.len() {
        return t;
    }
    let segment = parsed[1..]
        .iter()
        .position(|p| p.0 >= t)
        .unwrap_or(parsed.len() - 2);
    let a = parsed[segment];
    let b = parsed[segment + 1];
    let evaluate = |axis: usize, x: f64| -> f64 {
        let (start, c1, c2, end) = if axis == 0 {
            (a.0, a.0 + a.4, b.0 + b.2, b.0)
        } else {
            (a.1, a.1 + a.5, b.1 + b.3, b.1)
        };
        cubic(start, c1, c2, end, x)
    };
    for _ in 0..22 {
        let x = (lo + hi) / 2.0;
        if evaluate(0, x) < t {
            lo = x;
        } else {
            hi = x;
        }
    }
    evaluate(1, (lo + hi) / 2.0)
}

fn iy_ease(t: f64, kind: i64, direction: i64) -> Result<f64, String> {
    fn ease(x: f64, kind: i64) -> Result<f64, String> {
        if kind == 1 {
            return Ok(x);
        }
        if kind == 2 {
            return Ok(1.0 - (std::f64::consts::FRAC_PI_2 * x).cos());
        }
        if (3..=6).contains(&kind) {
            return Ok(x.powi((kind - 1) as i32));
        }
        if kind == 7 {
            return Ok(if x == 0.0 {
                0.0
            } else {
                2f64.powf(10.0 * x - 10.0)
            });
        }
        if kind == 8 {
            return Ok(1.0 - (1.0 - x * x).max(0.0).sqrt());
        }
        if kind == 9 {
            return Ok(2.70158 * x * x * x - 1.70158 * x * x);
        }
        if kind == 10 {
            if x == 0.0 || x == 1.0 {
                return Ok(x);
            }
            return Ok(-2f64.powf(10.0 * x - 10.0)
                * ((10.0 * x - 10.75) * 2.0 * std::f64::consts::PI / 3.0).sin());
        }
        if kind == 11 {
            let y = 1.0 - x;
            for (end, offset, base) in [
                (1.0, 0.0, 0.0),
                (2.0, 1.5, 0.75),
                (2.5, 2.25, 0.9375),
                (3.0, 2.625, 0.984375),
            ] {
                if y * 2.75 < end {
                    return Ok(1.0 - (y * 2.75 - offset).powi(2) - base);
                }
            }
            return Ok(1.0);
        }
        Err(format!("unsupported easing kind {kind}"))
    }
    if direction == 1 {
        ease(t, kind)
    } else if direction == 2 {
        ease(1.0 - t, kind).map(|v| 1.0 - v)
    } else if direction == 3 {
        if t < 0.5 {
            ease(2.0 * t, kind).map(|v| v / 2.0)
        } else {
            ease(2.0 - 2.0 * t, kind).map(|v| 1.0 - v / 2.0)
        }
    } else if t < 0.5 {
        ease(1.0 - 2.0 * t, kind).map(|v| (1.0 - v) / 2.0)
    } else {
        ease(2.0 * t - 1.0, kind).map(|v| (1.0 + v) / 2.0)
    }
}

pub(crate) fn sample_f32(
    shape: &Value,
    key: &str,
    default: f32,
    frame: u64,
    duration: u64,
) -> Result<f32, String> {
    let sampled = sample_raw(shape, key, &Value::Null, frame, duration)?;
    if sampled.is_null() {
        return Ok(default);
    }
    Ok(value_to_f32(&sampled).unwrap_or(default))
}

fn sample_bool(
    shape: &Value,
    key: &str,
    default: bool,
    frame: u64,
    duration: u64,
) -> Result<bool, String> {
    let sampled = sample_raw(shape, key, &Value::Null, frame, duration)?;
    Ok(match sampled {
        Value::Null => default,
        Value::Bool(value) => value,
        Value::Number(number) => number.as_f64().is_some_and(|v| v != 0.0),
        Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => true,
            "false" | "0" | "no" | "off" | "" => false,
            _ => default,
        },
        _ => default,
    })
}

fn sample_int(
    shape: &Value,
    key: &str,
    default: i32,
    low: i32,
    high: i32,
    frame: u64,
    duration: u64,
) -> Result<i32, String> {
    let number = sample_f32(shape, key, default as f32, frame, duration)?;
    let rounded = if number.is_finite() {
        number.round() as i32
    } else {
        default
    };
    Ok(rounded.clamp(low, high))
}

/// Samples a scalar parameter the way `iy_value` in `iyahon.py` does.
///
/// Supports numeric fields and numeric strings, normalized key names
/// (`ModelScale`, `model_scale`, `Model-Scale`), a common parameter wrapper,
/// and animated `{ "AnimationType", "Values": [{ "Frame"?, "Value" }] }`
/// objects (static, linear, step, sine, ease, move-amount and curve modes).
/// Missing or malformed values fall back to `default`.
pub(super) fn value(shape: &Value, key: &str, default: f32, frame: u64, duration: u64) -> f32 {
    sample_f32(shape, key, default, frame, duration).unwrap_or(default)
}

/// True when a geometry-affecting parameter is animated and therefore needs
/// per-frame rebuilding. Transform-only parameters (`ModelScale`, `ScaleX/Y/Z`,
/// `LocalRot*`, `GroundToOrigin`) and material colors are left to the host.
pub(super) fn animated(shape: &Value) -> bool {
    GEOMETRY_KEYS.iter().any(|key| {
        let Some(raw) = raw_value(shape, key) else {
            return false;
        };
        let Some(obj) = raw.as_object() else {
            return false;
        };
        let Some(values) = obj.get("Values").and_then(Value::as_array) else {
            return false;
        };
        if values.len() < 2 {
            return false;
        }
        let mode = obj.get("AnimationType").cloned().unwrap_or(Value::from(0));
        !mode_is(&mode, 0, "なし")
    })
}

fn enum_number(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number
            .as_f64()
            .filter(|v| v.is_finite())
            .map(|v| v.round() as i64),
        Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Cube,
    UvSphere,
    IcoSphere,
    Circle,
    Cylinder,
    Cone,
    Torus,
    Bezier,
    Noise3d,
}

impl Kind {
    fn parse(value: &Value) -> Self {
        if let Some(number) = enum_number(value) {
            return match number {
                10 => Kind::Cube,
                11 => Kind::UvSphere,
                12 => Kind::IcoSphere,
                13 => Kind::Circle,
                14 => Kind::Cylinder,
                15 => Kind::Cone,
                16 => Kind::Torus,
                17 => Kind::Bezier,
                18 => Kind::Noise3d,
                _ => Kind::Cube,
            };
        }
        let text = match value {
            Value::String(text) => text.trim(),
            _ => return Kind::Cube,
        };
        if text.is_empty() {
            return Kind::Cube;
        }
        let norm = norm_key(text);
        let exact = match norm.as_str() {
            "cube" => Some(Kind::Cube),
            "uvsphere" => Some(Kind::UvSphere),
            "icosphere" => Some(Kind::IcoSphere),
            "circle" => Some(Kind::Circle),
            "cylinder" => Some(Kind::Cylinder),
            "cone" => Some(Kind::Cone),
            "torus" => Some(Kind::Torus),
            "beziercurve" | "bezier" => Some(Kind::Bezier),
            "noise3d" | "3dnoise" => Some(Kind::Noise3d),
            _ => None,
        };
        if let Some(kind) = exact {
            return kind;
        }
        for (needle, kind) in [
            ("uvsphere", Kind::UvSphere),
            ("ico", Kind::IcoSphere),
            ("circle", Kind::Circle),
            ("cylinder", Kind::Cylinder),
            ("cone", Kind::Cone),
            ("torus", Kind::Torus),
            ("bezier", Kind::Bezier),
            ("noise", Kind::Noise3d),
            ("cube", Kind::Cube),
        ] {
            if norm.contains(needle) {
                return kind;
            }
        }
        let lower = text.to_ascii_lowercase();
        if text.contains("uv球") || lower.contains("uv球") {
            Kind::UvSphere
        } else if text.contains("ico球") || lower.contains("ico") {
            Kind::IcoSphere
        } else if text.contains("円柱") {
            Kind::Cylinder
        } else if text.contains("円錐") {
            Kind::Cone
        } else if text.contains("トーラス") {
            Kind::Torus
        } else if text.contains("円") {
            Kind::Circle
        } else if text.contains("立方体") {
            Kind::Cube
        } else if text.contains("ベジェ") {
            Kind::Bezier
        } else if text.contains("ノイズ") {
            Kind::Noise3d
        } else {
            Kind::Cube
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Interp {
    Cubic,
    Quadratic,
    CatmullRom,
    Linear,
}

impl Interp {
    fn parse(value: &Value) -> Self {
        if let Some(number) = enum_number(value) {
            return match number {
                0 => Interp::Cubic,
                1 => Interp::Quadratic,
                2 => Interp::CatmullRom,
                3 => Interp::Linear,
                _ => Interp::Cubic,
            };
        }
        let text = match value {
            Value::String(text) => norm_key(text),
            _ => return Interp::Cubic,
        };
        match text.as_str() {
            "cubicbezier" | "cubic" => Interp::Cubic,
            "quadraticbezier" | "quadratic" => Interp::Quadratic,
            "catmullrom" | "smooth" => Interp::CatmullRom,
            "linear" | "polyline" => Interp::Linear,
            _ => Interp::Cubic,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LineStyle {
    Tube,
    Ribbon,
}

impl LineStyle {
    fn parse(value: &Value) -> Self {
        if let Some(number) = enum_number(value) {
            return match number {
                0 => LineStyle::Tube,
                1 => LineStyle::Ribbon,
                _ => LineStyle::Tube,
            };
        }
        let text = match value {
            Value::String(text) => norm_key(text),
            _ => return LineStyle::Tube,
        };
        match text.as_str() {
            "tube3d" | "tube" => LineStyle::Tube,
            "flatribbon" | "ribbon" | "flat" => LineStyle::Ribbon,
            _ => LineStyle::Tube,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cap {
    Flat,
    Round,
    Cone,
    None,
}

impl Cap {
    fn parse(value: &Value) -> Self {
        if let Some(number) = enum_number(value) {
            return match number {
                0 => Cap::Flat,
                1 => Cap::Round,
                2 => Cap::Cone,
                3 => Cap::None,
                _ => Cap::Flat,
            };
        }
        match value {
            Value::String(text) => match norm_key(text).as_str() {
                "round" => Cap::Round,
                "cone" => Cap::Cone,
                "none" => Cap::None,
                _ => Cap::Flat,
            },
            _ => Cap::Flat,
        }
    }
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn mul(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn length(a: V3) -> f32 {
    dot(a, a).sqrt()
}

fn unit(a: V3) -> V3 {
    let len = length(a);
    if len > 1e-9 {
        mul(a, 1.0 / len)
    } else {
        [0.0, 1.0, 0.0]
    }
}

fn face_normal(a: V3, b: V3, c: V3) -> V3 {
    let normal = cross(sub(b, a), sub(c, a));
    if length(normal) > 1e-12 {
        unit(normal)
    } else {
        [0.0, 1.0, 0.0]
    }
}

struct Builder {
    verts: super::Mesh,
}

impl Builder {
    fn new() -> Self {
        Self { verts: Vec::new() }
    }

    fn tri(&mut self, p: [V3; 3], n: [V3; 3]) {
        for i in 0..3 {
            self.verts.push([
                p[i][0], p[i][1], p[i][2], n[i][0], n[i][1], n[i][2], 1.0, 1.0, 1.0, 1.0,
            ]);
        }
    }

    fn tri_flat(&mut self, p: [V3; 3]) {
        let n = face_normal(p[0], p[1], p[2]);
        self.tri(p, [n; 3]);
    }

    fn quad(&mut self, p: [V3; 4], n: [V3; 4]) {
        self.tri([p[0], p[1], p[2]], [n[0], n[1], n[2]]);
        self.tri([p[0], p[2], p[3]], [n[0], n[2], n[3]]);
    }

    fn quad_flat(&mut self, p: [V3; 4]) {
        self.tri_flat([p[0], p[1], p[2]]);
        self.tri_flat([p[0], p[2], p[3]]);
    }

    fn finish(self) -> super::Mesh {
        self.verts
    }
}

fn cube(builder: &mut Builder) {
    let h = BASE_PX * 0.5;
    let faces = [
        [[-h, -h, h], [h, -h, h], [h, h, h], [-h, h, h]],
        [[h, -h, -h], [-h, -h, -h], [-h, h, -h], [h, h, -h]],
        [[h, -h, h], [h, -h, -h], [h, h, -h], [h, h, h]],
        [[-h, -h, -h], [-h, -h, h], [-h, h, h], [-h, h, -h]],
        [[-h, h, h], [h, h, h], [h, h, -h], [-h, h, -h]],
        [[-h, -h, -h], [h, -h, -h], [h, -h, h], [-h, -h, h]],
    ];
    for face in faces {
        builder.quad_flat(face);
    }
}

fn circle(builder: &mut Builder, segments: i32) {
    let r = BASE_PX * 0.5;
    let center = [0.0, 0.0, 0.0];
    let point = |i: i32| -> V3 {
        let phi = std::f32::consts::TAU * i as f32 / segments as f32;
        [r * phi.cos(), r * phi.sin(), 0.0]
    };
    for i in 0..segments {
        builder.tri_flat([center, point(i), point(i + 1)]);
    }
}

fn uv_sphere(builder: &mut Builder, segments: i32, rings: i32, smooth: bool) {
    let r = BASE_PX * 0.5;
    let point = |u: i32, v: i32| -> V3 {
        let phi = std::f32::consts::TAU * u as f32 / segments as f32;
        let theta = std::f32::consts::PI * v as f32 / rings as f32;
        let ring = r * theta.sin();
        [ring * phi.cos(), r * theta.cos(), ring * phi.sin()]
    };
    let normal = |p: V3| -> V3 { unit(p) };
    let top = [0.0, r, 0.0];
    let bottom = [0.0, -r, 0.0];
    let emit = |builder: &mut Builder, p: [V3; 3]| {
        if smooth {
            let n = [normal(p[0]), normal(p[1]), normal(p[2])];
            builder.tri(p, n);
        } else {
            builder.tri_flat(p);
        }
    };
    for u in 0..segments {
        let a = point(u, 1);
        let b = point(u + 1, 1);
        emit(builder, [top, b, a]);
        let a = point(u, rings - 1);
        let b = point(u + 1, rings - 1);
        emit(builder, [a, b, bottom]);
        for v in 1..rings - 1 {
            let a = point(u, v);
            let b = point(u + 1, v);
            let c = point(u + 1, v + 1);
            let d = point(u, v + 1);
            if smooth {
                let n = [normal(a), normal(b), normal(c), normal(d)];
                builder.quad([a, b, c, d], n);
            } else {
                builder.quad_flat([a, b, c, d]);
            }
        }
    }
}

fn ico_sphere(builder: &mut Builder, subdivisions: i32, smooth: bool) {
    let r = BASE_PX * 0.5;
    let t = (1.0 + 5.0f32.sqrt()) * 0.5;
    let raw = [
        [-1.0, t, 0.0],
        [1.0, t, 0.0],
        [-1.0, -t, 0.0],
        [1.0, -t, 0.0],
        [0.0, -1.0, t],
        [0.0, 1.0, t],
        [0.0, -1.0, -t],
        [0.0, 1.0, -t],
        [t, 0.0, -1.0],
        [t, 0.0, 1.0],
        [-t, 0.0, -1.0],
        [-t, 0.0, 1.0],
    ];
    let mut verts: Vec<V3> = raw.iter().map(|v| unit(*v)).collect();
    let mut faces: Vec<[usize; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for face in &mut faces {
        let a = verts[face[0]];
        let b = verts[face[1]];
        let c = verts[face[2]];
        if dot(cross(sub(b, a), sub(c, a)), add(add(a, b), c)) < 0.0 {
            face.swap(1, 2);
        }
    }
    for _ in 0..subdivisions {
        let mut next = Vec::with_capacity(faces.len() * 4);
        let mut cache = std::collections::HashMap::<(usize, usize), usize>::new();
        for face in faces {
            let mut midpoint = |a: usize, b: usize| -> usize {
                let key = if a < b { (a, b) } else { (b, a) };
                if let Some(&index) = cache.get(&key) {
                    return index;
                }
                let p = unit(mul(add(verts[a], verts[b]), 0.5));
                let index = verts.len();
                verts.push(p);
                cache.insert(key, index);
                index
            };
            let ab = midpoint(face[0], face[1]);
            let bc = midpoint(face[1], face[2]);
            let ca = midpoint(face[2], face[0]);
            next.push([face[0], ab, ca]);
            next.push([face[1], bc, ab]);
            next.push([face[2], ca, bc]);
            next.push([ab, bc, ca]);
        }
        faces = next;
    }
    for face in faces {
        let p = [
            mul(verts[face[0]], r),
            mul(verts[face[1]], r),
            mul(verts[face[2]], r),
        ];
        if smooth {
            let n = [verts[face[0]], verts[face[1]], verts[face[2]]];
            builder.tri(p, n);
        } else {
            builder.tri_flat(p);
        }
    }
}

fn cylinder(builder: &mut Builder, segments: i32, cone: bool, smooth: bool) {
    let h = BASE_PX * 0.5;
    let r = BASE_PX * 0.5;
    let top_radius = if cone { 0.0 } else { r };
    let bottom = |i: i32| -> V3 {
        let phi = std::f32::consts::TAU * i as f32 / segments as f32;
        [r * phi.cos(), -h, r * phi.sin()]
    };
    let top = |i: i32| -> V3 {
        let phi = std::f32::consts::TAU * i as f32 / segments as f32;
        [top_radius * phi.cos(), h, top_radius * phi.sin()]
    };
    let side_normal = |p: V3| -> V3 {
        if cone {
            let radial = unit([p[0], 0.0, p[2]]);
            unit([radial[0], 0.5, radial[2]])
        } else {
            let radial = unit([p[0], 0.0, p[2]]);
            radial
        }
    };
    let apex = [0.0, h, 0.0];
    for i in 0..segments {
        let b0 = bottom(i);
        let b1 = bottom(i + 1);
        if cone {
            if smooth {
                let n0 = side_normal(b0);
                let n1 = side_normal(b1);
                builder.tri([b0, apex, b1], [n0, [0.0, 1.0, 0.0], n1]);
            } else {
                builder.tri_flat([b0, apex, b1]);
            }
        } else {
            let t0 = top(i);
            let t1 = top(i + 1);
            if smooth {
                let n0 = side_normal(b0);
                let n1 = side_normal(b1);
                builder.quad([b0, t0, t1, b1], [n0, n0, n1, n1]);
            } else {
                builder.quad_flat([b0, t0, t1, b1]);
            }
        }
    }
    let center_bottom = [0.0, -h, 0.0];
    for i in 0..segments {
        builder.tri_flat([center_bottom, bottom(i), bottom(i + 1)]);
    }
    if !cone {
        let center_top = [0.0, h, 0.0];
        for i in 0..segments {
            builder.tri_flat([center_top, top(i + 1), top(i)]);
        }
    }
}

fn torus(builder: &mut Builder, segments: i32, rings: i32, tube: f32, smooth: bool) {
    let major_r = (BASE_PX * 0.5) / (1.0 + tube);
    let minor_r = major_r * tube;
    let point = |u: i32, v: i32| -> (V3, V3) {
        let phi = std::f32::consts::TAU * u as f32 / segments as f32;
        let theta = std::f32::consts::TAU * v as f32 / rings as f32;
        let (rx, rz) = (phi.cos(), -phi.sin());
        let radial = major_r + minor_r * theta.cos();
        let p = [rx * radial, minor_r * theta.sin(), rz * radial];
        let n = unit([rx * theta.cos(), theta.sin(), rz * theta.cos()]);
        (p, n)
    };
    for u in 0..segments {
        for v in 0..rings {
            let (a, na) = point(u, v);
            let (b, nb) = point(u + 1, v);
            let (c, nc) = point(u + 1, v + 1);
            let (d, nd) = point(u, v + 1);
            if smooth {
                builder.quad([a, b, c, d], [na, nb, nc, nd]);
            } else {
                builder.quad_flat([a, b, c, d]);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct BezierPoint {
    pos: V3,
    size: f32,
    handle_in: V3,
    handle_out: V3,
    tilt: f32,
}

fn default_bezier_points() -> Vec<BezierPoint> {
    let mut points = vec![
        BezierPoint {
            pos: [-160.0, 35.0, 0.0],
            size: 18.0,
            handle_in: [0.0; 3],
            handle_out: [0.0; 3],
            tilt: 0.0,
        },
        BezierPoint {
            pos: [0.0, -65.0, 55.0],
            size: 24.0,
            handle_in: [0.0; 3],
            handle_out: [0.0; 3],
            tilt: 0.0,
        },
        BezierPoint {
            pos: [160.0, 35.0, 0.0],
            size: 18.0,
            handle_in: [0.0; 3],
            handle_out: [0.0; 3],
            tilt: 0.0,
        },
    ];
    let count = points.len();
    for i in 0..count {
        let pt = points[i].pos;
        let prev = points[i.saturating_sub(1)].pos;
        let next = points[(i + 1).min(count - 1)].pos;
        let direction = if i == 0 {
            sub(next, pt)
        } else if i == count - 1 {
            sub(pt, prev)
        } else {
            sub(next, prev)
        };
        let dir_len = length(direction);
        let direction = if dir_len < 1e-3 {
            [1.0, 0.0, 0.0]
        } else {
            mul(direction, 1.0 / dir_len)
        };
        let len_in = if i > 0 {
            length(sub(pt, prev)).mul_add(0.30, 0.0).max(15.0)
        } else {
            40.0
        };
        let len_out = if i < count - 1 {
            length(sub(next, pt)).mul_add(0.30, 0.0).max(15.0)
        } else {
            40.0
        };
        points[i].handle_in = mul(direction, -len_in);
        points[i].handle_out = mul(direction, len_out);
    }
    points
}

fn object_f32(entry: &serde_json::Map<String, Value>, names: &[&str], default: f32) -> f32 {
    for name in names {
        if let Some((_, value)) = find_key(entry, name)
            && !value.is_null()
        {
            return value_to_f32(value).unwrap_or(default);
        }
    }
    default
}

fn bezier_points(raw: &Value) -> Vec<BezierPoint> {
    let parsed = match raw {
        Value::String(text) => {
            if text.trim().is_empty() {
                return default_bezier_points();
            }
            match serde_json::from_str::<Value>(text) {
                Ok(value) => value,
                Err(_) => return default_bezier_points(),
            }
        }
        Value::Object(_) => raw.clone(),
        _ => return default_bezier_points(),
    };
    let Some(obj) = parsed.as_object() else {
        return default_bezier_points();
    };
    let points = find_key(obj, "Points")
        .and_then(|(_, value)| value.as_array())
        .filter(|points| !points.is_empty());
    let Some(points) = points else {
        return default_bezier_points();
    };
    let mut result = Vec::new();
    for entry in points {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        result.push(BezierPoint {
            pos: [
                object_f32(entry, &["X", "x"], 0.0),
                object_f32(entry, &["Y", "y"], 0.0),
                object_f32(entry, &["Z", "z"], 0.0),
            ],
            size: object_f32(entry, &["Size", "size"], 18.0).max(0.25),
            handle_in: [
                object_f32(entry, &["HandleInX", "handleInX"], 0.0),
                object_f32(entry, &["HandleInY", "handleInY"], 0.0),
                object_f32(entry, &["HandleInZ", "handleInZ"], 0.0),
            ],
            handle_out: [
                object_f32(entry, &["HandleOutX", "handleOutX"], 0.0),
                object_f32(entry, &["HandleOutY", "handleOutY"], 0.0),
                object_f32(entry, &["HandleOutZ", "handleOutZ"], 0.0),
            ],
            tilt: object_f32(entry, &["TiltDeg", "tiltDeg"], 0.0),
        });
    }
    if result.is_empty() {
        default_bezier_points()
    } else {
        result
    }
}

#[derive(Clone, Copy)]
struct CurveSample {
    pos: V3,
    size: f32,
    tilt: f32,
}

fn sample_bezier(
    points: &[BezierPoint],
    interp: Interp,
    steps: i32,
    closed: bool,
) -> Vec<CurveSample> {
    let count = points.len();
    if count < 2 {
        return Vec::new();
    }
    let span_count = if closed { count } else { count - 1 };
    let steps = steps.max(2);
    let mut result = Vec::new();
    for span in 0..span_count {
        let i1 = span;
        let i2 = (span + 1) % count;
        let i0 = if closed {
            (span + count - 1) % count
        } else {
            span.saturating_sub(1)
        };
        let i3 = if closed {
            (span + 2) % count
        } else {
            (span + 2).min(count - 1)
        };
        let a = points[i1];
        let b = points[i2];
        let p0 = a.pos;
        let p3 = b.pos;
        let prev = if i0 == i1 { p0 } else { points[i0].pos };
        let next = if i3 == i2 { p3 } else { points[i3].pos };
        for k in 0..steps {
            let t = k as f32 / steps as f32;
            let u = 1.0 - t;
            let pos = match interp {
                Interp::Linear => add(p0, mul(sub(p3, p0), t)),
                Interp::Quadratic => {
                    let c1 = add(p0, a.handle_out);
                    let c2 = add(p3, b.handle_in);
                    let c = mul(add(c1, c2), 0.5);
                    add(add(mul(p0, u * u), mul(c, 2.0 * u * t)), mul(p3, t * t))
                }
                Interp::CatmullRom => {
                    let t2 = t * t;
                    let t3 = t2 * t;
                    let mut out = [0.0; 3];
                    for axis in 0..3 {
                        out[axis] = 0.5
                            * (2.0 * p0[axis]
                                + (-prev[axis] + p3[axis]) * t
                                + (2.0 * prev[axis] - 5.0 * p0[axis] + 4.0 * p3[axis]
                                    - next[axis])
                                    * t2
                                + (-prev[axis] + 3.0 * p0[axis] - 3.0 * p3[axis] + next[axis])
                                    * t3);
                    }
                    out
                }
                Interp::Cubic => {
                    let c1 = add(p0, a.handle_out);
                    let c2 = add(p3, b.handle_in);
                    std::array::from_fn(|axis| {
                        cubic(
                            p0[axis] as f64,
                            c1[axis] as f64,
                            c2[axis] as f64,
                            p3[axis] as f64,
                            t as f64,
                        ) as f32
                    })
                }
            };
            let s_smooth = t * t * (3.0 - 2.0 * t);
            let size = a.size + (b.size - a.size) * s_smooth;
            let tilt = a.tilt + (b.tilt - a.tilt) * t;
            result.push(CurveSample { pos, size, tilt });
        }
    }
    if !closed {
        let last = points[count - 1];
        result.push(CurveSample {
            pos: last.pos,
            size: last.size,
            tilt: last.tilt,
        });
    }
    result
}

fn curve_tangents(samples: &[CurveSample], closed: bool) -> Vec<V3> {
    let count = samples.len();
    let mut tangents = Vec::with_capacity(count);
    for i in 0..count {
        let prev = if closed {
            samples[(i + count - 1) % count].pos
        } else {
            samples[i.saturating_sub(1)].pos
        };
        let next = if closed {
            samples[(i + 1) % count].pos
        } else {
            samples[(i + 1).min(count - 1)].pos
        };
        let tangent = sub(next, prev);
        tangents.push(if length(tangent) > 1e-9 {
            unit(tangent)
        } else {
            [0.0, 0.0, 1.0]
        });
    }
    tangents
}

fn perpendicular(tangent: V3, reference: V3) -> V3 {
    let mut u = cross(tangent, reference);
    if length(u) < 1e-5 {
        let fallback = if tangent[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        u = cross(tangent, fallback);
    }
    unit(u)
}

fn tube_cap(
    builder: &mut Builder,
    center: V3,
    tangent: V3,
    u: V3,
    v: V3,
    radius: f32,
    sides: i32,
    cap: Cap,
    start: bool,
) {
    if cap == Cap::None {
        return;
    }
    let sign = if start { -1.0 } else { 1.0 };
    let normal = mul(tangent, sign);
    let ring_point = |k: i32| -> V3 {
        let angle = std::f32::consts::TAU * k as f32 / sides as f32;
        add(
            center,
            add(mul(u, radius * angle.cos()), mul(v, radius * angle.sin())),
        )
    };
    if cap == Cap::Cone {
        let apex = add(center, mul(normal, radius));
        for k in 0..sides {
            let a = ring_point(k);
            let b = ring_point(k + 1);
            let tri = if start { [apex, b, a] } else { [apex, a, b] };
            builder.tri_flat(tri);
        }
        return;
    }
    // `Round` falls back to a flat cap, matching Blender's fill-caps behaviour
    // exposed by iy_models.py.
    let center_point = center;
    for k in 0..sides {
        let a = ring_point(k);
        let b = ring_point(k + 1);
        let tri = if start {
            [center_point, b, a]
        } else {
            [center_point, a, b]
        };
        builder.tri(tri, [normal; 3]);
    }
}

fn bezier_tube(
    builder: &mut Builder,
    samples: &[CurveSample],
    sides: i32,
    closed: bool,
    start_cap: Cap,
    end_cap: Cap,
) {
    if samples.is_empty() {
        return;
    }
    let tangents = curve_tangents(samples, closed);
    let mut u = perpendicular(tangents[0], [0.0, 1.0, 0.0]);
    let mut frames = Vec::with_capacity(samples.len());
    for (i, sample) in samples.iter().enumerate() {
        let tangent = tangents[i];
        if i > 0 {
            let projected = sub(u, mul(tangent, dot(u, tangent)));
            u = if length(projected) > 1e-4 {
                unit(projected)
            } else {
                perpendicular(tangent, [0.0, 1.0, 0.0])
            };
        }
        let v = unit(cross(tangent, u));
        let tilt = sample.tilt.to_radians();
        let (st, ct) = tilt.sin_cos();
        let ut = add(mul(u, ct), mul(v, st));
        let vt = add(mul(u, -st), mul(v, ct));
        frames.push((tangent, ut, vt));
    }
    let ring = |i: usize| -> Vec<(V3, V3)> {
        let sample = samples[i];
        let (_, u, v) = frames[i];
        (0..sides)
            .map(|k| {
                let angle = std::f32::consts::TAU * k as f32 / sides as f32;
                let radial = add(mul(u, angle.cos()), mul(v, angle.sin()));
                (add(sample.pos, mul(radial, sample.size)), radial)
            })
            .collect()
    };
    let rings: Vec<Vec<(V3, V3)>> = (0..samples.len()).map(ring).collect();
    let span_count = if closed {
        samples.len()
    } else {
        samples.len().saturating_sub(1)
    };
    for i in 0..span_count {
        let j = (i + 1) % samples.len();
        for k in 0..sides {
            let k2 = (k + 1) % sides;
            let (a, na) = rings[i][k as usize];
            let (b, nb) = rings[i][k2 as usize];
            let (c, nc) = rings[j][k2 as usize];
            let (d, nd) = rings[j][k as usize];
            builder.tri([a, b, c], [na, nb, nc]);
            builder.tri([a, c, d], [na, nc, nd]);
        }
    }
    if !closed {
        let last = samples.len() - 1;
        let (t0, u0, v0) = frames[0];
        tube_cap(
            builder,
            samples[0].pos,
            t0,
            u0,
            v0,
            samples[0].size,
            sides,
            start_cap,
            true,
        );
        let (t1, u1, v1) = frames[last];
        tube_cap(
            builder,
            samples[last].pos,
            t1,
            u1,
            v1,
            samples[last].size,
            sides,
            end_cap,
            false,
        );
    }
}

fn bezier_ribbon(builder: &mut Builder, samples: &[CurveSample], closed: bool) {
    if samples.len() < 2 {
        return;
    }
    let tangents = curve_tangents(samples, closed);
    let mut rows = Vec::with_capacity(samples.len());
    for (i, sample) in samples.iter().enumerate() {
        let tangent = tangents[i];
        let mut side = cross([0.0, 0.0, 1.0], tangent);
        if length(side) < 1e-4 {
            side = cross([1.0, 0.0, 0.0], tangent);
        }
        side = unit(side);
        let tilt = sample.tilt.to_radians();
        let normal = unit(cross(tangent, side));
        let (st, ct) = tilt.sin_cos();
        let side_t = add(mul(side, ct), mul(normal, st));
        let normal_t = add(mul(side, -st), mul(normal, ct));
        let left = add(sample.pos, mul(side_t, -sample.size));
        let right = add(sample.pos, mul(side_t, sample.size));
        rows.push((left, right, normal_t));
    }
    let span_count = if closed {
        samples.len()
    } else {
        samples.len() - 1
    };
    for i in 0..span_count {
        let j = (i + 1) % samples.len();
        let (la, ra, na) = rows[i];
        let (lb, rb, nb) = rows[j];
        builder.tri([la, lb, rb], [na, nb, nb]);
        builder.tri([la, rb, ra], [na, nb, na]);
    }
}

fn bezier(builder: &mut Builder, shape: &Value, frame: u64, duration: u64) -> Result<(), String> {
    let interp = Interp::parse(&sample_raw(
        shape,
        "BezierInterpolation",
        &Value::from(0),
        frame,
        duration,
    )?);
    let style = LineStyle::parse(&sample_raw(
        shape,
        "BezierLineStyle",
        &Value::from(0),
        frame,
        duration,
    )?);
    let sides = sample_int(shape, "BezierSides", 12, 3, 64, frame, duration)?;
    let resolution = sample_int(shape, "BezierResolution", 16, 2, 64, frame, duration)?;
    let closed = sample_bool(shape, "BezierClosed", false, frame, duration)?;
    let start_cap = Cap::parse(&sample_raw(
        shape,
        "BezierStartCap",
        &Value::from(0),
        frame,
        duration,
    )?);
    let end_cap = Cap::parse(&sample_raw(
        shape,
        "BezierEndCap",
        &Value::from(0),
        frame,
        duration,
    )?);
    let raw = sample_raw(
        shape,
        "BezierCurveData",
        &Value::String(String::new()),
        frame,
        duration,
    )?;
    let points = bezier_points(&raw);
    if points
        .len()
        .saturating_mul(resolution as usize * sides as usize * 6)
        > 990_000
    {
        return Err("Bezier tessellation exceeds the vertex budget".into());
    }
    let samples = sample_bezier(&points, interp, resolution, closed);
    match style {
        LineStyle::Tube => bezier_tube(builder, &samples, sides, closed, start_cap, end_cap),
        LineStyle::Ribbon => bezier_ribbon(builder, &samples, closed),
    }
    Ok(())
}

pub(super) fn noise(
    shape: &Value,
    frame: u64,
    duration: u64,
) -> Option<std::sync::Arc<[[f32; 4]; 7]>> {
    if !matches!(Kind::parse(&shape["ShapeKind"]), Kind::Noise3d) {
        return None;
    }
    let n = |key, default| value(shape, key, default, frame, duration);
    let kind = match shape["NoiseType"].as_str() {
        Some("Random") => 3.,
        Some("Block") => 100.,
        Some("Perlin") => 101.,
        Some("Cellular") => 102.,
        Some("Voronoi") => 103.,
        Some("Simplex") => 104.,
        Some("Curl") => 105.,
        _ => n("NoiseType", 0.),
    };
    let mode = match shape["NoiseRenderMode"].as_str() {
        Some("IsoSurface3D") => 1.,
        Some("Surface3D") => 2.,
        _ => n("NoiseRenderMode", 0.).round().clamp(0., 2.),
    };
    let mut a = super::material::linear(&shape["NoiseColorA"]);
    if shape["NoiseColorA"].is_null() {
        a = [0.57758, 0.57758, 0.57758, 1.]
    }
    let mut b = super::material::linear(&shape["NoiseColorB"]);
    a[3] *= (n("NoiseColorAAlpha", 100.) / 100.).clamp(0., 1.);
    b[3] *= (n("NoiseColorBAlpha", 100.) / 100.).clamp(0., 1.);
    Some(std::sync::Arc::new([
        [
            n("NoiseScaleX", 3.),
            n("NoiseScaleY", 3.),
            n("NoiseScaleZ", 3.),
            n("NoiseEvolution", 0.),
        ],
        [
            n("NoiseOffsetX", 0.),
            n("NoiseOffsetY", 0.),
            n("NoiseOffsetZ", 0.),
            n("NoiseSeed", 1.),
        ],
        [
            kind,
            n("NoiseComplexity", 4.).clamp(1., 8.),
            n("NoiseThreshold", 0.42),
            n("NoiseSoftness", 0.25),
        ],
        [
            n("NoiseDensity", 2.).max(0.),
            n("NoiseBumpStrength", 0.45),
            n("NoiseStepCount", 48.).round().clamp(16., 128.),
            (shape["NoiseInvert"] == true) as u8 as f32,
        ],
        a,
        b,
        [mode + 1., n("NoiseEmissionStrength", 0.).max(0.), 0., 0.],
    ]))
}

/// Builds a primitive shape at `frame` in logical pixels with white RGBA
/// vertices. The host applies scale, rotation, grounding and tint.
pub(super) fn build(shape: &Value, frame: u64, duration: u64) -> Result<super::Mesh, String> {
    let embedded = sample_raw(
        shape,
        "EmbeddedMeshData",
        &Value::String(String::new()),
        frame,
        duration,
    )?;
    if embedded
        .as_str()
        .is_some_and(|text| !text.trim().is_empty())
    {
        return Err("EmbeddedMeshData is a model, not a primitive shape".into());
    }
    let kind = Kind::parse(&sample_raw(
        shape,
        "ShapeKind",
        &Value::from(10),
        frame,
        duration,
    )?);
    let mut builder = Builder::new();
    match kind {
        Kind::Bezier => bezier(&mut builder, shape, frame, duration)?,
        Kind::Noise3d => cube(&mut builder),
        kind => {
            let smooth = sample_bool(shape, "SmoothShading", true, frame, duration)?;
            let segments = sample_int(shape, "Segments", 24, 3, 64, frame, duration)?;
            let rings = sample_int(shape, "Rings", 16, 3, 48, frame, duration)?;
            let subdivisions = sample_int(shape, "Subdivisions", 2, 0, 4, frame, duration)?;
            let tube = sample_f32(shape, "TubeRadius", 0.35, frame, duration)?.clamp(0.05, 0.90);
            match kind {
                Kind::Cube => cube(&mut builder),
                Kind::UvSphere => uv_sphere(&mut builder, segments, rings, smooth),
                Kind::IcoSphere => ico_sphere(&mut builder, subdivisions, smooth),
                Kind::Circle => circle(&mut builder, segments),
                Kind::Cylinder => cylinder(&mut builder, segments, false, smooth),
                Kind::Cone => cylinder(&mut builder, segments, true, smooth),
                Kind::Torus => torus(&mut builder, segments, rings, tube, smooth),
                Kind::Bezier | Kind::Noise3d => unreachable!(),
            }
        }
    }
    Ok(builder.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bounds(mesh: &super::super::Mesh) -> (V3, V3) {
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for v in mesh {
            for axis in 0..3 {
                lo[axis] = lo[axis].min(v[axis]);
                hi[axis] = hi[axis].max(v[axis]);
            }
        }
        (lo, hi)
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn assert_white(mesh: &super::super::Mesh) {
        assert!(!mesh.is_empty());
        for v in mesh {
            for channel in &v[6..10] {
                assert_eq!(*channel, 1.0);
            }
            assert!(close(length([v[3], v[4], v[5]]), 1.0));
        }
    }

    #[test]
    fn samples_scalar_values_like_iy_value() {
        let shape = json!({
            "ModelScale": 100.0,
            "X": {"AnimationType": 1, "Values": [{"Value": 0.0}, {"Value": 10.0}]},
            "Step": {"AnimationType": 3, "Values": [{"Value": 1.0}, {"Value": 5.0}]},
            "Move": {"AnimationType": 5, "Values": [{"Value": 2.0}, {"Value": 3.0}]},
            "Ease": {"AnimationType": 103, "Values": [{"Value": 0.0}, {"Value": 10.0}]},
            "Frames": {"AnimationType": 1, "Values": [
                {"Frame": 0, "Value": 0.0},
                {"Frame": 4, "Value": 8.0}
            ]},
            "Cubic": {"AnimationType": 10101, "Values": [{"Value": 0.0}, {"Value": 10.0}]},
            "Static": 7.0,
        });
        assert_eq!(value(&shape, "X", 0.0, 5, 10), 5.0);
        assert_eq!(value(&shape, "X", 0.0, 20, 10), 10.0);
        assert_eq!(value(&shape, "Step", 0.0, 5, 10), 1.0);
        assert_eq!(value(&shape, "Move", 0.0, 2, 10), 8.0);
        assert!(close(value(&shape, "Ease", 0.0, 5, 10), 5.0));
        assert_eq!(value(&shape, "Frames", 0.0, 2, 10), 4.0);
        assert_eq!(value(&shape, "Cubic", 0.0, 5, 10), 1.25);
        assert_eq!(value(&shape, "Static", 0.0, 0, 10), 7.0);
        assert_eq!(value(&shape, "missing", 42.0, 0, 10), 42.0);
        assert_eq!(value(&shape, "ModelScale", 0.0, 0, 10), 100.0);
        assert_eq!(
            value(&json!({"model_scale": 150.0}), "ModelScale", 0.0, 0, 10),
            150.0
        );
        let wrapped = json!({"parameters": {"Segments": 8}});
        assert_eq!(value(&wrapped, "Segments", 24.0, 0, 10), 8.0);
    }

    #[test]
    fn detects_only_animated_geometry() {
        assert!(!animated(&json!({"ShapeKind": 11, "Segments": 24})));
        assert!(animated(&json!({
            "Segments": {"AnimationType": 1, "Values": [{"Value": 8}, {"Value": 16}]}
        })));
        assert!(!animated(&json!({
            "BaseColor": {"AnimationType": 1, "Values": [{"Value": "#ffffffff"}, {"Value": "#ff0000ff"}]}
        })));
        assert!(!animated(&json!({
            "Segments": {"AnimationType": 0, "Values": [{"Value": 8}, {"Value": 16}]}
        })));
        assert!(animated(&json!({
            "parameters": {
                "BezierCurveData": {"AnimationType": 1, "Values": [{"Value": ""}, {"Value": "{}"}]}
            }
        })));
    }

    #[test]
    fn builds_cube_in_logical_pixels() {
        let mesh = build(&json!({"ShapeKind": 10}), 0, 1).unwrap();
        assert_eq!(mesh.len(), 36);
        let (lo, hi) = bounds(&mesh);
        assert!(lo.iter().all(|v| close(*v, -150.0)));
        assert!(hi.iter().all(|v| close(*v, 150.0)));
        assert_white(&mesh);
    }

    #[test]
    fn builds_spheres_and_circle() {
        let sphere = build(&json!({"ShapeKind": 11, "Segments": 8, "Rings": 6}), 0, 1).unwrap();
        assert_eq!(sphere.len(), 2 * 8 * (6 - 1) * 3);
        let (lo, hi) = bounds(&sphere);
        assert!(lo.iter().all(|v| close(*v, -150.0)));
        assert!(hi.iter().all(|v| close(*v, 150.0)));
        for v in &sphere {
            let radial = [v[0], v[1], v[2]];
            assert!(dot(radial, [v[3], v[4], v[5]]) > 0.0);
        }

        let ico = build(&json!({"ShapeKind": 12, "Subdivisions": 1}), 0, 1).unwrap();
        assert_eq!(ico.len(), 80 * 3);
        let (lo, hi) = bounds(&ico);
        assert!(lo.iter().all(|v| close(*v, -150.0)));
        assert!(hi.iter().all(|v| close(*v, 150.0)));

        let disk = build(&json!({"ShapeKind": 13, "Segments": 12}), 0, 1).unwrap();
        assert_eq!(disk.len(), 12 * 3);
        let (lo, hi) = bounds(&disk);
        assert!(close(lo[0], -150.0) && close(hi[0], 150.0));
        assert!(close(lo[1], -150.0) && close(hi[1], 150.0));
        assert!(close(lo[2], 0.0) && close(hi[2], 0.0));
        assert!(disk.iter().all(|v| close(v[5], 1.0)));
    }

    #[test]
    fn builds_cylinder_cone_and_torus() {
        let cyl = build(&json!({"ShapeKind": 14, "Segments": 8}), 0, 1).unwrap();
        assert_eq!(cyl.len(), 4 * 8 * 3);
        let (lo, hi) = bounds(&cyl);
        assert!(close(lo[1], -150.0) && close(hi[1], 150.0));
        assert!(close(hi[0], 150.0) && close(hi[2], 150.0));

        let cone = build(&json!({"ShapeKind": 15, "Segments": 8}), 0, 1).unwrap();
        assert_eq!(cone.len(), 2 * 8 * 3);
        let (_, hi) = bounds(&cone);
        assert!(close(hi[1], 150.0));

        let torus = build(
            &json!({"ShapeKind": 16, "Segments": 12, "Rings": 8, "TubeRadius": 0.35}),
            0,
            1,
        )
        .unwrap();
        assert_eq!(torus.len(), 12 * 8 * 2 * 3);
        let (lo, hi) = bounds(&torus);
        assert!(close(lo[0], -150.0) && close(hi[0], 150.0));
        let minor: f32 = (150.0 / 1.35) * 0.35;
        assert!(close(lo[1], -minor) && close(hi[1], minor));

        let noise = build(&json!({"ShapeKind": 18}), 0, 1).unwrap();
        assert_eq!(noise.len(), 36);
    }

    #[test]
    fn builds_bezier_tube_and_ribbon() {
        let curve = json!({
            "Points": [
                {"X": 0.0, "Y": 0.0, "Z": 0.0, "Size": 10.0},
                {"X": 100.0, "Y": 0.0, "Z": 0.0, "Size": 10.0}
            ]
        });
        let shape = json!({
            "ShapeKind": 17,
            "BezierInterpolation": "linear",
            "BezierLineStyle": "tube",
            "BezierResolution": 2,
            "BezierSides": 4,
            "BezierStartCap": "none",
            "BezierEndCap": "none",
            "BezierCurveData": curve.to_string(),
        });
        let mesh = build(&shape, 0, 1).unwrap();
        assert_eq!(mesh.len(), 2 * 4 * 2 * 3);
        let (lo, hi) = bounds(&mesh);
        assert!(close(lo[0], 0.0) && close(hi[0], 100.0));
        assert!(close(lo[1], -10.0) && close(hi[1], 10.0));
        assert_white(&mesh);

        let default = build(&json!({"ShapeKind": "bezier"}), 0, 1).unwrap();
        assert!(!default.is_empty());
        let ribbon = build(
            &json!({"ShapeKind": "bezier", "BezierLineStyle": "ribbon", "BezierSides": 4}),
            0,
            1,
        )
        .unwrap();
        assert!(!ribbon.is_empty());
    }

    #[test]
    fn rejects_embedded_mesh_and_accepts_aliases() {
        let err = build(
            &json!({"ShapeKind": 11, "EmbeddedMeshData": "IMSH1:{}"}),
            0,
            1,
        )
        .unwrap_err();
        assert!(err.contains("EmbeddedMeshData"));
        let jp = build(&json!({"ShapeKind": "UV球"}), 0, 1).unwrap();
        assert_eq!(jp.len(), 2 * 24 * (16 - 1) * 3);
        let aliased = build(&json!({"ShapeKind": "Torus"}), 0, 1).unwrap();
        assert!(!aliased.is_empty());
    }
}
