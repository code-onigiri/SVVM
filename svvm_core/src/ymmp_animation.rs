use crate::animation::{InterpolationMode, Keyframe};
use serde_json::{Value, json};

pub fn default_bezier(value: &Value) -> bool {
    fn point(value: &Value, position: f32) -> bool {
        let vector = |key, expected: f32| value.get(key).and_then(Value::as_object)
            .is_some_and(|vector| vector.len() == 2 && ["X", "Y"].into_iter()
                .all(|axis| vector.get(axis).and_then(Value::as_f64).is_some_and(|n| n as f32 == expected)));
        value.as_object().is_some_and(|point| point.len() == 3)
            && vector("Point", position) && vector("ControlPoint1", -0.3) && vector("ControlPoint2", 0.3)
    }
    value.as_object().is_some_and(|fields| fields.keys().all(|key| matches!(key.as_str(), "IsQuadratic" | "Points")))
        && value.get("IsQuadratic").is_none_or(|flag| flag.as_bool() == Some(false))
        && value.get("Points").is_none_or(|points| points.as_array()
            .is_some_and(|points| points.len() == 2 && point(&points[0], 0.) && point(&points[1], 1.)))
}

fn mode(value: Option<&Value>) -> Result<Option<InterpolationMode>, String> {
    let Some(mode) = value.and_then(|value| value.get("AnimationType")) else { return Ok(None) };
    match (mode.as_str(), mode.as_u64()) {
        (Some("なし"), _) | (_, Some(0)) => Ok(None),
        (Some("直線移動"), _) | (_, Some(1)) => Ok(Some(InterpolationMode::Linear)),
        (Some("補間移動"), _) | (_, Some(15)) => Ok(Some(InterpolationMode::Spline)),
        (Some("瞬間移動"), _) | (_, Some(3)) => Ok(Some(InterpolationMode::Step)),
        (Some("移動量指定"), _) | (_, Some(5)) => Ok(Some(InterpolationMode::Velocity)),
        (Some("ランダム移動"), _) | (_, Some(6)) => Ok(Some(InterpolationMode::Random(0.0, 1))),
        (Some("反復移動"), _) | (_, Some(8)) => Ok(Some(InterpolationMode::Repeat(0.0))),
        (Some("Linear_Bezier"), _) | (_, Some(100000)) => Ok(Some(InterpolationMode::Bezier([0.0, 0.0, 1.0, 1.0]))),
        (Some("Interpolation_Bezier"), _) | (_, Some(100001)) =>
            Ok(Some(InterpolationMode::InterpolationBezier { x: 1., y: 1., controls: [0.; 4] })),
        (name, id) => {
            let global = InterpolationMode::EASINGS.iter().find(|entry| entry.1 >= 10001
                && (name.is_some_and(|name| name == format!("{}_Int", entry.2)) || id == Some(entry.1 + 4)));
            global.map(|entry| Some(InterpolationMode::GlobalEasing((entry.1 + 4) as u16)))
                .or_else(|| InterpolationMode::EASINGS.iter()
                    .find(|entry| id == Some(entry.1) || name == Some(entry.2))
                    .map(|entry| Some(entry.0)))
                .ok_or_else(|| format!("unsupported AnimationType {mode}"))
        },
    }
}

pub fn is_static(value: Option<&Value>) -> bool {
    matches!(mode(value), Ok(None))
}

pub fn parse_markers(value: Option<&Value>, duration: u64) -> Result<Vec<u64>, String> {
    let Some(value) = value.filter(|value| !value.is_null()) else { return Ok(Vec::new()) };
    let markers = value.get("Frames").and_then(Value::as_array).ok_or("invalid KeyFrames.Frames")?;
    let mut frames = Vec::with_capacity(markers.len());
    for marker in markers {
        let frame = marker.as_u64().filter(|&frame| frame < duration && frame > 0)
            .ok_or("keyframe must lie strictly inside the item")?;
        if frames.last().is_some_and(|&last| last >= frame) {
            return Err("keyframe positions must be sorted and unique".into());
        }
        frames.push(frame);
    }
    Ok(frames)
}

pub fn decode(value: Option<&Value>, markers: &[u64], start: u64, duration: u64, fps: u32, default: f32)
    -> Result<(f32, Vec<Keyframe>), String>
{
    let Some(value) = value.filter(|value| !value.is_null()) else { return Ok((default, Vec::new())) };
    if value.is_number() { return Ok((number(value)?, Vec::new())); }
    if value.as_object().is_none_or(|fields| fields.keys()
        .any(|key| !matches!(key.as_str(), "AnimationType" | "Values" | "Span" | "Bezier")))
    {
        return Err("unsupported animation settings".into());
    }
    let interpolation = mode(Some(value))?;
    let values = value.get("Values").and_then(Value::as_array).ok_or("invalid animation Values")?;
    // YMM4 writes its untouched curve even when animation is disabled.
    if !matches!(interpolation, Some(InterpolationMode::Bezier(_) | InterpolationMode::InterpolationBezier { .. }))
        && value.get("Bezier").is_some_and(|curve| !default_bezier(curve))
    {
        return Err("Bezier settings require Linear_Bezier or Interpolation_Bezier animation".into());
    }
    if let Some(span) = value.get("Span") {
        let span = span.as_f64().filter(|span| span.is_finite() && *span >= 0.0)
            .ok_or("animation Span must be a nonnegative number of seconds")?;
        if span != 0.0 && !matches!(interpolation,
            Some(InterpolationMode::Repeat(_) | InterpolationMode::Random(..)))
        {
            return Err("Span is unsupported for this animation type".into());
        }
    }
    if matches!(interpolation, Some(InterpolationMode::Velocity | InterpolationMode::Repeat(_) | InterpolationMode::Random(..))) {
        if values.len() != 2 || fps == 0 {
            return Err("property-wide animation requires two values and a valid frame rate".into());
        }
        if values.iter().any(|value| value.get("Frame").is_some()) {
            return Err("animation Values must use item KeyFrames for timing".into());
        }
        let left = number(values[0].get("Value").ok_or("missing keyframe Value")?)?;
        let right = number(values[1].get("Value").ok_or("missing keyframe Value")?)?;
        let interpolation = match interpolation.unwrap() {
            InterpolationMode::Velocity => InterpolationMode::Velocity,
            InterpolationMode::Repeat(_) | InterpolationMode::Random(..) => {
                let seconds = value.get("Span").map_or(Some(0.0), Value::as_f64)
                    .filter(|span| span.is_finite() && *span >= 0.0)
                    .ok_or("animation Span must be a nonnegative number of seconds")?;
                let period = seconds * f64::from(fps);
                if !period.is_finite() {
                    return Err("animation period is out of range".into());
                }
                if matches!(interpolation, Some(InterpolationMode::Random(..))) {
                    InterpolationMode::Random(period, random_seed(start, left, right))
                } else {
                    InterpolationMode::Repeat(period)
                }
            }
            _ => unreachable!(),
        };
        let right = if interpolation == InterpolationMode::Velocity {
            left + (right * duration as f32)
        } else {
            right
        };
        if !right.is_finite() {
            return Err("animation value must be a finite number".into());
        }
        let keys = vec![
            Keyframe { frame: start, value: left, interpolation },
            Keyframe { frame: start.checked_add(duration).ok_or("keyframe position exceeds frame range")?,
                value: right, interpolation: InterpolationMode::Linear },
        ];
        return Ok((left, keys));
    }
    if let Some(interpolation) = interpolation {
        if values.len() != markers.len() + 2 {
            return Err("animation requires a value at each keyframe and both item boundaries".into());
        }
        if matches!(interpolation, InterpolationMode::Bezier(_)) {
            let curve = value.get("Bezier").ok_or("Linear_Bezier animation requires Bezier settings")?;
            return decode_bezier(curve, values, start, duration);
        }
        let mut keys = std::iter::once(0).chain(markers.iter().copied()).chain(std::iter::once(duration))
            .zip(values).map(|(relative, value)| {
                if value.get("Frame").is_some() { return Err("animation Values must use item KeyFrames for timing".into()); }
                if matches!(interpolation, InterpolationMode::InterpolationBezier { .. })
                    && value.as_object().is_some_and(|fields| fields.keys().any(|name| name != "Value"))
                {
                    return Err("Interpolation_Bezier has unsupported value settings".into());
                }
                Ok(Keyframe {
                    frame: start.checked_add(relative).ok_or("keyframe position exceeds frame range")?,
                    value: number(value.get("Value").ok_or("missing keyframe Value")?)?,
                    interpolation,
                })
            }).collect::<Result<Vec<_>, String>>()?;
        if matches!(interpolation, InterpolationMode::InterpolationBezier { .. }) {
            let curve = value.get("Bezier").ok_or("Interpolation_Bezier animation requires Bezier settings")?;
            let points = bezier_points(curve).map_err(|e| e.replace("Linear_Bezier", "Interpolation_Bezier"))?;
            if points.len() - 1 > keys.len() {
                return Err("Interpolation_Bezier has more timing segments than available value keys".into());
            }
            for (i, key) in keys.iter_mut().enumerate() {
                key.interpolation = if let Some(&((x, y), (c, d), _)) = points.get(i + 1) {
                    let (a, b) = points[i].2;
                    InterpolationMode::InterpolationBezier { x, y, controls: [a, b, c, d] }
                } else { InterpolationMode::Linear };
            }
            if duration == 0 || crate::animation::interpolation_bezier_segments(&keys).is_none() {
                return Err("Interpolation_Bezier needs increasing X, valid handles and a (1,1) endpoint".into());
            }
        }
        return Ok((keys[0].value, keys));
    }
    match values.as_slice() {
        [] => Ok((default, Vec::new())),
        [value] if value.get("Frame").is_none_or(|frame| frame.as_u64() == Some(0)) => {
            Ok((number(value.get("Value").ok_or("missing animation Value")?)?, Vec::new()))
        }
        _ => Err("multiple or nonzero-frame Values without a supported AnimationType".into()),
    }
}

// YMM4 applies the curve once to the entire item, then looks up the eased
// position in Values. Marker count sets the scale; marker times do not.
fn decode_bezier(curve: &Value, values: &[Value], start: u64, duration: u64)
    -> Result<(f32, Vec<Keyframe>), String>
{
    let segments = bezier(curve)?;
    let values = values.iter().map(|entry| {
        if entry.get("Frame").is_some() { return Err("animation Values must use item KeyFrames for timing"); }
        entry.get("Value").and_then(Value::as_f64).filter(|v| (*v as f32).is_finite())
            .ok_or("invalid Bezier keyframe Value")
    }).collect::<Result<Vec<_>, _>>()?;
    let count = (values.len() - 1) as f64;
    let breaks = values.windows(3).enumerate().filter_map(|(i, v)| {
        let scale = v[0].abs().max(v[1].abs()).max(v[2].abs());
        ((v[1] - v[0] - (v[2] - v[1])).abs() > 4. * f64::EPSILON * scale)
            .then_some((i + 1) as f64 / count)
    }).collect::<Vec<_>>();
    let at = |y: f64| {
        let p = y * count;
        let nearest = p.round();
        if (0.0..=count).contains(&nearest) && (p - nearest).abs() <= 8. * f64::EPSILON * count {
            return values[nearest as usize] as f32;
        }
        let i = (p.floor() as usize).min(values.len() - 2);
        (values[i] + (values[i + 1] - values[i]) * (p - i as f64)) as f32
    };
    let mut keys = Vec::with_capacity(segments.len() + 1);
    let mut left = Keyframe { frame: start, value: values[0] as f32, interpolation: InterpolationMode::Linear };
    let (mut x0, mut y0) = (0., 0.);
    for (x, y, controls) in segments {
        let y = if ((y * count).round() / count) as f32 == y as f32 {
            (y * count).round() / count
        } else { y };
        let [x1, y1, x2, y2] = controls.map(f64::from);
        let mut cuts = Vec::new();
        if !breaks.is_empty() && y != y0 {
            bezier_crossings(y0, y, y1, y2, &breaks, &mut cuts);
        }
        let mut prev = 0.;
        for t in cuts.into_iter().chain(std::iter::once(1.)) {
            let (u, a, b) = cubic_interval(x1, x2, prev, t)?;
            let (v, c, d) = cubic_interval(y1, y2, prev, t)?;
            let position = if t == 1. { x } else { x0 + (x - x0) * u };
            let offset = (position * duration as f64).round() as u64;
            let frame = start.checked_add(offset).ok_or("keyframe position exceeds frame range")?;
            if frame <= left.frame || offset > duration || (offset as f64 / duration as f64) as f32 != position as f32 {
                return Err("Linear_Bezier split must lie on a distinct whole frame".into());
            }
            let value = at(if t == 1. { y } else { y0 + (y - y0) * v });
            if !value.is_finite() { return Err("Linear_Bezier keyframe is out of range".into()); }
            left.interpolation = InterpolationMode::Bezier([a, c, b, d]);
            if !left.interpolation.valid() { return Err("Linear_Bezier split controls are out of range".into()); }
            keys.push(left);
            left.frame = frame;
            left.value = value;
            prev = t;
        }
        (x0, y0) = (x, y);
    }
    keys.push(left);
    Ok((keys[0].value, keys))
}

fn cubic(a: f64, b: f64, t: f64) -> f64 {
    let s = 1. - t;
    t * (3. * s * (s * a + t * b) + t * t)
}

// A restriction of a cubic is another cubic. Its handles follow from the
// endpoint tangents, scaled to the new parameter and coordinate intervals.
fn cubic_interval(a: f64, b: f64, from: f64, to: f64) -> Result<(f64, f32, f32), String> {
    if from == 0. && to == 1. { return Ok((1., a as f32, b as f32)); }
    let end = cubic(a, b, to);
    let delta = end - cubic(a, b, from);
    if delta == 0. { return Err("Linear_Bezier split cannot preserve a returning segment".into()); }
    let tangent = |t: f64| {
        let s = 1. - t;
        (s * s * a + 2. * s * t * (b - a) + t * t * (1. - b)) * (to - from) / delta
    };
    Ok((end, tangent(from) as f32, (1. - tangent(to)) as f32))
}

fn bezier_crossings(start: f64, end: f64, a: f64, b: f64, breaks: &[f64], cuts: &mut Vec<f64>) {
    // Find every crossing, including repeats when the curve overshoots.
    let (p, q) = (1. + 3. * (a - b), 2. * (b - 2. * a));
    let disc = q * q - 4. * p * a;
    let mut turns = if p == 0. {
        [-a / q, 1.]
    } else if disc <= 0. {
        [1., 1.]
    } else {
        [(-q - disc.sqrt()) / (2. * p), (-q + disc.sqrt()) / (2. * p)]
    };
    turns.sort_by(f64::total_cmp);
    let y = |t| if t == 1. { end } else { start + (end - start) * cubic(a, b, t) };
    let mut from = 0.;
    for to in turns.into_iter().filter(|&t| t > 0. && t < 1.).chain(std::iter::once(1.)) {
        let (l, r) = (y(from), y(to));
        let first = breaks.partition_point(|&k| k <= l.min(r));
        let last = breaks.partition_point(|&k| k < l.max(r));
        if first < last {
            for &level in &breaks[first..last] {
                let (mut lo, mut hi) = (from, to);
                for _ in 0..55 {
                    let t = (lo + hi) / 2.;
                    if (y(t) < level) == (l < r) { lo = t; } else { hi = t; }
                }
                cuts.push((lo + hi) / 2.);
            }
        }
        from = to;
    }
    cuts.sort_by(f64::total_cmp);
    // Crossing the same value boundary twice leaves a nonconstant segment
    // with equal endpoints. It needs a key at the intervening extremum.
    for t in turns {
        if !(0. < t && t < 1.) { continue; }
        let i = cuts.partition_point(|&cut| cut < t);
        let left = if i == 0 { start } else { y(cuts[i - 1]) };
        let right = cuts.get(i).map_or(end, |&cut| y(cut));
        if (left - right).abs() <= 8. * f64::EPSILON {
            cuts.insert(i, t);
        }
    }
}

fn random_seed(start: u64, left: f32, right: f32) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    for byte in start.to_le_bytes().into_iter()
        .chain(left.to_bits().to_le_bytes())
        .chain(right.to_bits().to_le_bytes())
    {
        hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
    }
    hash % 65_535 + 1
}

type BezierPoint = ((f32, f32), (f32, f32), (f32, f32));

fn bezier_points(value: &Value) -> Result<Vec<BezierPoint>, String> {
    fn vector(value: &Value) -> Result<(f32, f32), String> {
        if value.as_object().is_none_or(|fields| fields.len() != 2
            || !fields.contains_key("X") || !fields.contains_key("Y"))
        {
            return Err("Linear_Bezier point is invalid".into());
        }
        let coordinate = |axis| value.get(axis).and_then(Value::as_f64)
            .map(|value| value as f32).filter(|value| value.is_finite())
            .ok_or_else(|| "Linear_Bezier point is invalid".to_owned());
        Ok((coordinate("X")?, coordinate("Y")?))
    }

    let fields = value.as_object().ok_or("Linear_Bezier settings are invalid")?;
    if fields.keys().any(|key| !matches!(key.as_str(), "IsQuadratic" | "Points")) {
        return Err("Linear_Bezier has unsupported settings".into());
    }
    let quadratic = match value.get("IsQuadratic") {
        None => false,
        Some(value) => value.as_bool().ok_or("Linear_Bezier IsQuadratic is invalid")?,
    };
    let source = value.get("Points").and_then(Value::as_array)
        .filter(|points| points.len() >= 2).ok_or("Linear_Bezier requires at least two points")?;
    let mut points = Vec::with_capacity(source.len());
    for point in source {
        if point.as_object().is_none_or(|fields| fields.len() != 3
            || ["Point", "ControlPoint1", "ControlPoint2"].into_iter().any(|key| !fields.contains_key(key)))
        {
            return Err("Linear_Bezier has unsupported point settings".into());
        }
        points.push((vector(&point["Point"])?, vector(&point["ControlPoint1"])?, vector(&point["ControlPoint2"])?));
    }
    if quadratic && points.len() == 2 {
        points[0].2 = (0., 0.);
        points[1].1 = (0., 0.);
    } else if quadratic {
        // YMM4's inner quadratic points are handles. Consecutive handles
        // meet at their midpoint; elevate each quadratic to a cubic.
        for i in 0..points.len() - 1 {
            let (a, b) = (points[i].0, points[i + 1].0);
            let p = if i == 0 { a }
                else if i == points.len() - 2 { b }
                else { ((a.0 + b.0) / 2., (a.1 + b.1) / 2.) };
            let handle = |q: (f32, f32)| ((q.0 - p.0) * 2. / 3., (q.1 - p.1) * 2. / 3.);
            points[i] = (p, handle(a), handle(b));
        }
        points.pop();
    }

    let (start_x, start_y) = points[0].0;
    if start_x != 0. || start_y != 0. {
        return Err("Linear_Bezier must start at (0,0)".into());
    }
    Ok(points)
}

fn bezier(value: &Value) -> Result<Vec<(f64, f64, [f32; 4])>, String> {
    let points = bezier_points(value)?;
    let mut result = Vec::with_capacity(points.len() - 1);
    for index in 0..points.len() - 1 {
        let (p0, _, outgoing) = points[index];
        let (p3, incoming, _) = points[index + 1];
        let dx = p3.0 - p0.0;
        let dy = p3.1 - p0.1;
        if !(0.0..=1.0).contains(&p3.0) || dx <= 0. {
            return Err("Linear_Bezier X endpoints must increase within (0..=1)".into());
        }
        let c1 = (p0.0 + outgoing.0, p0.1 + outgoing.1);
        let c2 = (p3.0 + incoming.0, p3.1 + incoming.1);
        let x1 = c1.0.min(p3.0);
        let x2 = c2.0.max(p0.0);
        let controls = if dy == 0. {
            if c1.1 != p0.1 || c2.1 != p0.1 {
                return Err("Linear_Bezier has a nonconstant flat segment".into());
            }
            [1. / 3., 0., 2. / 3., 0.]
        } else {
            [(x1 - p0.0) / dx, (c1.1 - p0.1) / dy,
                (x2 - p0.0) / dx, (c2.1 - p0.1) / dy]
        };
        if !InterpolationMode::Bezier(controls).valid() {
            return Err("Linear_Bezier control point is out of range".into());
        }
        result.push((f64::from(p3.0), f64::from(p3.1), controls));
    }
    if points.last().unwrap().0 != (1., 1.) {
        return Err("Linear_Bezier must end at (1,1)".into());
    }
    Ok(result)
}

#[cfg(test)]
mod bezier_geometry_tests {
    use super::bezier;
    use serde_json::json;

    #[test]
    fn decodes_native_cubic_multipoint_geometry() {
        let value = json!({"IsQuadratic":false,"Points":[
            {"Point":{"X":0,"Y":0},"ControlPoint1":{"X":-0.3,"Y":-0.3},"ControlPoint2":{"X":0.2,"Y":0.2}},
            {"Point":{"X":0.5,"Y":0.25},"ControlPoint1":{"X":-0.1,"Y":-0.05},"ControlPoint2":{"X":0.1,"Y":0.05}},
            {"Point":{"X":1,"Y":1},"ControlPoint1":{"X":-0.2,"Y":-0.2},"ControlPoint2":{"X":0.3,"Y":0.3}}
        ]});
        let decoded = bezier(&value).unwrap();
        assert_eq!(decoded.len(), 2);
        assert_eq!((decoded[0].0, decoded[0].1), (0.5, 0.25));
        assert_eq!(decoded[0].2, [0.4, 0.8, 0.8, 0.8]);
    }

    #[test]
    fn decodes_quadratic_and_flat_native_geometry() {
        let value = json!({"IsQuadratic":true,"Points":[
            {"Point":{"X":0,"Y":0},"ControlPoint1":{"X":-0.3,"Y":-0.3},"ControlPoint2":{"X":0.3,"Y":0.3}},
            {"Point":{"X":0.5,"Y":0.5},"ControlPoint1":{"X":-0.3,"Y":-0.3},"ControlPoint2":{"X":0.3,"Y":0.3}},
            {"Point":{"X":1,"Y":1},"ControlPoint1":{"X":-0.3,"Y":-0.3},"ControlPoint2":{"X":0.3,"Y":0.3}}
        ]});
        let decoded = bezier(&value).unwrap();
        assert_eq!(decoded.len(), 1);
        assert_eq!((decoded[0].0, decoded[0].1), (1., 1.));
        assert_eq!(decoded[0].2, [1. / 3., 1. / 3., 1. - 1. / 3., 1. - 1. / 3.]);

        let flat = json!({"IsQuadratic":false,"Points":[
            {"Point":{"X":0,"Y":0},"ControlPoint1":{"X":0,"Y":0},"ControlPoint2":{"X":0,"Y":0}},
            {"Point":{"X":0.5,"Y":0.5},"ControlPoint1":{"X":0,"Y":0},"ControlPoint2":{"X":0,"Y":0}},
            {"Point":{"X":0.75,"Y":0.5},"ControlPoint1":{"X":-0.05,"Y":0},"ControlPoint2":{"X":0.05,"Y":0}},
            {"Point":{"X":1,"Y":1},"ControlPoint1":{"X":0,"Y":0},"ControlPoint2":{"X":0,"Y":0}}
        ]});
        assert_eq!(bezier(&flat).unwrap()[1].2, [1. / 3., 0., 2. / 3., 0.]);
    }

    #[test]
    fn rejects_geometry_the_keyframe_model_cannot_represent() {
        let value = json!({"IsQuadratic":false,"Points":[
            {"Point":{"X":0,"Y":0},"ControlPoint1":{"X":0,"Y":0},"ControlPoint2":{"X":-0.2,"Y":0}},
            {"Point":{"X":1,"Y":1},"ControlPoint1":{"X":0,"Y":0},"ControlPoint2":{"X":0,"Y":0}}
        ]});
        assert!(bezier(&value).is_err());
    }
}

fn value_at(keys: &[Keyframe], frame: u64) -> f32 {
    crate::animation::sample_keys(keys, frame)
}

fn restricted_mode(mode: InterpolationMode, from: f64, to: f64) -> Result<InterpolationMode, String> {
    let controls = match mode {
        InterpolationMode::Linear => [1. / 3., 1. / 3., 2. / 3., 2. / 3.],
        InterpolationMode::Smoothstep => [1. / 3., 0., 2. / 3., 1.],
        InterpolationMode::Bezier(points) => points,
        _ => return Err("a Bezier segment cannot be cut exactly in YMMP export".into()),
    };
    let [x1, y1, x2, y2] = controls.map(f64::from);
    let x_at = |t| cubic(x1, x2, t);
    let parameter = |x: f64| {
        if x == 0. || x == 1. { return x; }
        let (mut lo, mut hi) = (0., 1.);
        for _ in 0..56 {
            let mid = (lo + hi) / 2.;
            if x_at(mid) < x { lo = mid; } else { hi = mid; }
        }
        (lo + hi) / 2.
    };
    let (from, to) = (parameter(from), parameter(to));
    let (x, a, b) = cubic_interval(x1, x2, from, to)?;
    let (_, c, d) = cubic_interval(y1, y2, from, to)?;
    let result = InterpolationMode::Bezier([a, c, b, d]);
    if !result.valid() || !x.is_finite() {
        return Err("a Bezier segment cannot be cut exactly in YMMP export".into());
    }
    Ok(result)
}

fn clipped_bezier_keys(keys: &[Keyframe], start: u64, end: u64) -> Result<Vec<Keyframe>, String> {
    let mut clipped = Vec::new();
    for pair in keys.windows(2) {
        let [left, right] = [pair[0], pair[1]];
        let from = start.max(left.frame);
        let to = end.min(right.frame);
        if from >= to { continue; }
        let first = (from - left.frame) as f64 / (right.frame - left.frame) as f64;
        let last = (to - left.frame) as f64 / (right.frame - left.frame) as f64;
        let key = Keyframe {
            frame: from,
            value: value_at(keys, from),
            interpolation: if left.value == right.value {
                InterpolationMode::Bezier([1. / 3., 0., 2. / 3., 0.])
            } else {
                restricted_mode(left.interpolation, first, last)?
            },
        };
        if clipped.last().is_some_and(|previous: &Keyframe| previous.frame == from) {
            clipped.pop();
        }
        clipped.push(key);
        clipped.push(Keyframe {
            frame: to,
            value: value_at(keys, to),
            interpolation: InterpolationMode::Linear,
        });
    }
    Ok(clipped)
}

fn number(value: &Value) -> Result<f32, String> {
    value.as_f64().map(|value| value as f32).filter(|value| value.is_finite())
        .ok_or_else(|| "animation value must be a finite number".into())
}

pub use crate::document::markers;

pub fn encode(keys: &[Keyframe], base: f32, start: u64, duration: u64, frames: &[u64], fps: u32, default: f32)
    -> Result<Option<Value>, String>
{
    if keys.iter().any(|key| matches!(key.interpolation, InterpolationMode::GlobalEasing(_))) {
        let mode = keys.first().map(|key| key.interpolation);
        let global = mode.and_then(InterpolationMode::global_curve)
            .ok_or("global easing cannot be mixed with another interpolation")?;
        let end = start.checked_add(duration).ok_or("animation frame range exceeds frame range")?;
        if !mode.unwrap().valid() || keys.iter().any(|key| Some(key.interpolation) != mode)
            || keys[0].frame != start || keys.last().unwrap().frame != end
            || keys.len() != frames.len() + 2 || frames.iter().any(|frame| *frame >= duration
                || start.checked_add(*frame).is_none())
            || !keys.iter().map(|key| key.frame).eq(std::iter::once(start)
                .chain(frames.iter().map(|frame| start + frame)).chain(std::iter::once(end)))
        {
            return Err("global easing requires valid, matching item boundaries and markers".into());
        }
        let name = InterpolationMode::EASINGS.iter()
            .find(|entry| entry.0 == global && entry.1 >= 10001)
            .map(|entry| format!("{}_Int", entry.2))
            .ok_or("unsupported global easing")?;
        return Ok(Some(json!({"AnimationType":name,"Span":0,
            "Values":keys.iter().map(|key| json!({"Value":key.value})).collect::<Vec<_>>()})));
    }
    if keys.iter().any(|key| matches!(key.interpolation, InterpolationMode::InterpolationBezier { .. })) {
        let segments = crate::animation::interpolation_bezier_segments(keys)
            .ok_or("Interpolation_Bezier cannot preserve incomplete or mixed timing data")?;
        if keys[0].frame != start || keys.last().unwrap().frame.checked_sub(start) != Some(duration)
            || keys.len() != frames.len() + 2
        {
            return Err("Interpolation_Bezier requires the original item boundaries and marker count".into());
        }
        let mut points = Vec::with_capacity(segments.len() + 1);
        let (mut x0, mut y0) = (0., 0.);
        let mut incoming = json!({"X":-0.3,"Y":-0.3});
        for key in segments {
            let InterpolationMode::InterpolationBezier { x, y, controls: [a, b, c, d] } = key.interpolation else { unreachable!() };
            points.push(json!({"Point":{"X":x0,"Y":y0}, "ControlPoint1":incoming, "ControlPoint2":{"X":a,"Y":b}}));
            incoming = json!({"X":c,"Y":d});
            (x0, y0) = (x, y);
        }
        points.push(json!({"Point":{"X":1.,"Y":1.},"ControlPoint1":incoming,"ControlPoint2":{"X":0.3,"Y":0.3}}));
        return Ok(Some(json!({"AnimationType":"Interpolation_Bezier","Span":0,
            "Values":keys.iter().map(|key| json!({"Value":key.value})).collect::<Vec<_>>(),
            "Bezier":{"IsQuadratic":false,"Points":points}})));
    }
    if keys.len() < 2 {
        let value = keys.first().map_or(base, |key| key.value);
        return Ok((value != default).then(|| json!({"AnimationType":"なし", "Values":[{"Value":value}], "Span":0})));
    }
    // Split and trimmed clips retain keys beyond their boundaries for future edits.
    let end = start + duration;
    if let Some(pair) = keys.windows(2).find(|pair| {
        matches!(pair[0].interpolation, InterpolationMode::Velocity | InterpolationMode::Repeat(_) | InterpolationMode::Random(..))
            && pair[0].frame < end && pair[1].frame > start
    }) {
        let [left, right] = [pair[0], pair[1]];
        if start < left.frame || end > right.frame {
            return Err("multiple animation segments cannot represent item-wide motion in YMMP export".into());
        }
        let (name, first, second, span) = match left.interpolation {
            InterpolationMode::Velocity => {
                let delta = (right.value - left.value) / (right.frame - left.frame) as f32;
                ("移動量指定", value_at(keys, start), delta, None)
            }
            InterpolationMode::Repeat(period) | InterpolationMode::Random(period, _) => {
                if start != left.frame {
                    return Err("periodic animation cannot be phase-shifted in YMMP export".into());
                }
                let name = if matches!(left.interpolation, InterpolationMode::Random(..)) { "ランダム移動" } else { "反復移動" };
                (name, left.value, right.value, Some(period / f64::from(fps)))
            }
            _ => unreachable!(),
        };
        let mut result = json!({"AnimationType":name,"Values":[{"Value":first},{"Value":second}],"Span":0});
        if let Some(span) = span { result["Span"] = json!(span); }
        return Ok(Some(result));
    }
    if let Some(mode) = keys[..keys.len()-1].iter().map(|key| key.interpolation).find(|mode| mode.uses_neighbors()) {
        if !keys.iter().map(|key| key.frame).eq(std::iter::once(start)
            .chain(frames.iter().map(|frame| start + frame)).chain(std::iter::once(end)))
            || keys[..keys.len()-1].iter().any(|key| key.interpolation != mode)
        {
            return Err("neighbor-based interpolation requires matching keys and a single mode across the item".into());
        }
        let name = if mode == InterpolationMode::Spline { "補間移動" } else { "加減速移動" };
        return Ok(Some(json!({"AnimationType":name,"Span":0,
            "Values":keys.iter().map(|key| json!({"Value":key.value})).collect::<Vec<_>>()})));
    }
    if keys.windows(2).any(|pair| pair[0].frame < end && pair[1].frame > start
        && matches!(pair[0].interpolation, InterpolationMode::Bezier(_) | InterpolationMode::Smoothstep))
    {
        let first = keys.partition_point(|key| key.frame < start);
        let last = keys.partition_point(|key| key.frame <= end);
        let visible = &keys[first..last];
        let pad_start = visible.first().is_none_or(|key| key.frame != start);
        let pad_end = visible.last().is_none_or(|key| key.frame != end);
        if !pad_start && !pad_end {
            return encode_bezier(visible, start, duration, frames.len() + 1).map(Some);
        }
        let clipped = clipped_bezier_keys(keys, start, end)?;
        let encoded = encode_bezier(&clipped, start, duration, frames.len() + 1)?;
        let restored = decode_bezier(&encoded["Bezier"], encoded["Values"].as_array().unwrap(), start, duration)?.1;
        if (start..=end).any(|frame| {
            let expected = value_at(keys, frame);
            let actual = value_at(&restored, frame);
            (actual - expected).abs() > 8. * f32::EPSILON * expected.abs().max(1.)
        }) {
            return Err("a Bezier segment cannot be cut exactly in YMMP export".into());
        }
        return Ok(Some(encoded));
    }
    let mut mode = None;
    for pair in keys.windows(2) {
        let [left, right] = [pair[0], pair[1]];
        let changes = left.value != right.value && start < right.frame
            && if left.interpolation == InterpolationMode::Step { right.frame <= end } else { left.frame < end };
        if changes {
            if mode.is_some_and(|mode| mode != left.interpolation) {
                return Err("mixed interpolation in one property is unsupported in YMMP export".into());
            }
            if !matches!(left.interpolation, InterpolationMode::Linear | InterpolationMode::Step | InterpolationMode::Smoothstep) {
                let subdivided = frames.get(frames.partition_point(|&frame| start + frame <= left.frame))
                    .is_some_and(|&frame| start + frame < right.frame);
                if start > left.frame || end < right.frame || subdivided {
                    return Err("an easing segment cannot be cut or subdivided exactly in YMMP export".into());
                }
            }
            mode = Some(left.interpolation);
        }
    }
    let mode = mode.unwrap_or(InterpolationMode::Linear);
    let name = match mode {
        InterpolationMode::Linear => "直線移動",
        InterpolationMode::Step => "瞬間移動",
        InterpolationMode::Smoothstep => return Err("smoothstep interpolation is unsupported in YMMP export".into()),
        _ => InterpolationMode::EASINGS.iter().find(|entry| entry.0 == mode).unwrap().2,
    };
    let values = std::iter::once(0).chain(frames.iter().copied()).chain(std::iter::once(duration))
        .map(|relative| json!({"Value":value_at(keys, start + relative)}))
        .collect::<Vec<_>>();
    Ok(Some(json!({"AnimationType":name,"Values":values,"Span":0})))
}

fn encode_bezier(keys: &[Keyframe], start: u64, duration: u64, intervals: usize) -> Result<Value, String> {
    let first = f64::from(keys[0].value);
    let last = f64::from(keys[keys.len() - 1].value);
    // With one value per segment we can store each knot verbatim, even on
    // returning paths. Otherwise use an affine Values ramp so extra shared
    // markers do not change the curve or restart it.
    let indexed = intervals >= keys.len() - 1 && keys[..keys.len()-1].iter().all(|k| {
        !matches!(k.interpolation, InterpolationMode::Bezier([_, a, _, b])
            if !(0.0..=1.0).contains(&a) || !(0.0..=1.0).contains(&b))
    });
    if !indexed && first == last {
        return Err("returning Bezier motion needs enough markers and non-overshooting handles".into());
    }
    // Pad the final interval with collinear values for unrelated markers.
    let tail = if indexed { keys.len() - 2 } else { 0 };
    let tail_value = f64::from(keys[tail].value);
    let values = (0..=intervals).map(|i| {
        let value = if i <= tail { f64::from(keys[i].value) }
            else if i == intervals { last }
            else { tail_value + (last - tail_value) * ((i - tail) as f64 / (intervals - tail) as f64) };
        json!({"Value":value})
    }).collect::<Vec<_>>();
    let controls = |mode| match mode {
        InterpolationMode::Bezier(points) => Some(points),
        InterpolationMode::Linear => Some([1. / 3., 1. / 3., 2. / 3., 2. / 3.]),
        InterpolationMode::Smoothstep => Some([1. / 3., 0., 2. / 3., 1.]),
        _ => None,
    };
    let mut points = Vec::with_capacity(keys.len());
    let mut incoming = json!({"X":-0.3,"Y":-0.3});
    let (mut x, mut y) = (0., 0.);
    for (i, pair) in keys.windows(2).enumerate() {
        let [a, b, c, d] = if pair[0].value == pair[1].value {
            [1. / 3., 0., 2. / 3., 0.]
        } else {
            controls(pair[0].interpolation).ok_or("mixed interpolation in one property is unsupported in YMMP export")?
        };
        let next_x = (pair[1].frame - start) as f64 / duration as f64;
        let next_y = if i + 2 == keys.len() { 1. }
            else if indexed { (i + 1) as f64 / intervals as f64 }
            else { (f64::from(pair[1].value) - first) / (last - first) };
        let (dx, dy) = (next_x - x, next_y - y);
        points.push(json!({"Point":{"X":x,"Y":y}, "ControlPoint1":incoming,
            "ControlPoint2":{"X":dx * f64::from(a),"Y":dy * f64::from(b)}}));
        incoming = json!({"X":dx * (f64::from(c) - 1.),"Y":dy * (f64::from(d) - 1.)});
        (x, y) = (next_x, next_y);
    }
    points.push(json!({"Point":{"X":1.0,"Y":1.0},"ControlPoint1":incoming,"ControlPoint2":{"X":0.3,"Y":0.3}}));
    let curve = json!({"IsQuadratic":false,"Points":points});
    if keys.len() > 2 {
        let (_, restored) = decode_bezier(&curve, &values, start, duration)?;
        let differs = |a: f32, b: f32| (a - b).abs() > 8. * f32::EPSILON * a.abs().max(1.);
        if restored.len() != keys.len() || keys.iter().zip(&restored).enumerate().any(|(i, (before, after))| {
            if before.frame != after.frame || differs(before.value, after.value) { return true; }
            if i + 1 == keys.len() || before.value == keys[i + 1].value { return false; }
            match (controls(before.interpolation), controls(after.interpolation)) {
                (Some(a), Some(b)) =>
                    a.into_iter().zip(b).any(|(x, y)| differs(x, y)),
                _ => true,
            }
        }) {
            return Err("Bezier knots cannot be preserved at native precision".into());
        }
    }
    Ok(json!({"AnimationType":"Linear_Bezier","Values":values,"Span":0,"Bezier":curve}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_markers_resample_linear_and_hold_step_without_moving_the_switch() {
        let keys = |mode| [
            Keyframe { frame: 10, value: 20.0, interpolation: mode },
            Keyframe { frame: 15, value: 40.0, interpolation: mode },
            Keyframe { frame: 20, value: 60.0, interpolation: mode },
        ];
        let markers = [2, 5, 8];
        for (mode, values) in [
            (InterpolationMode::Linear, [20.0, 28.0, 40.0, 52.0, 60.0]),
            (InterpolationMode::Step, [20.0, 20.0, 40.0, 40.0, 60.0]),
        ] {
            let encoded = encode(&keys(mode), 0.0, 10, 10, &markers, 30, 0.0).unwrap().unwrap();
            let (base, decoded) = decode(Some(&encoded), &markers, 10, 10, 30, 0.0).unwrap();
            assert_eq!(base, 20.0);
            assert_eq!(decoded.iter().map(|key| key.frame).collect::<Vec<_>>(), [10, 12, 15, 18, 20]);
            assert_eq!(decoded.iter().map(|key| key.value).collect::<Vec<_>>(), values);
            assert!(decoded.iter().all(|key| key.interpolation == mode));
        }
    }

    #[test]
    fn trimmed_values_use_external_neighbors_without_exporting_external_frames() {
        let keys = [
            Keyframe { frame: 0, value: -100., interpolation: InterpolationMode::Smoothstep },
            Keyframe { frame: 10, value: 10., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 30, value: 50., interpolation: InterpolationMode::Step },
            Keyframe { frame: 60, value: 100., interpolation: InterpolationMode::Linear },
        ];
        let encoded = encode(&keys, 0., 14, 10, &[], 30, 0.).unwrap().unwrap();
        assert_eq!(encoded["AnimationType"], "直線移動");
        assert_eq!(encoded["Span"], 0);
        assert_eq!(encoded["Values"], json!([{"Value":18.0},{"Value":38.0}]));
        let encoded = encode(&keys, 0., 44, 20, &[16], 30, 0.).unwrap().unwrap();
        assert_eq!(encoded["AnimationType"], "瞬間移動");
        assert_eq!(encoded["Values"], json!([{"Value":50.0},{"Value":100.0},{"Value":100.0}]));
        assert!(encode(&keys, 0., 9, 22, &[1, 21], 30, 0.).is_err());
    }

    #[test]
    fn velocity_and_repeat_round_trip_without_marker_subdivision() {
        for (animation_type, name) in [(5, "移動量指定"), (8, "反復移動")] {
            let imported = if animation_type == 5 {
                json!({"AnimationType":animation_type,"Values":[{"Value":10},{"Value":2}]})
            } else {
                json!({"AnimationType":animation_type,"Span":0.5,"Values":[{"Value":10},{"Value":30}]})
            };
            let (base, keys) = decode(Some(&imported), &[5, 10], 20, 20, 30, 0.).unwrap();
            assert_eq!(base, 10.);
            assert_eq!(keys.len(), 2);
            assert_eq!(keys[0].frame, 20);
            assert_eq!(keys[1].frame, 40);
            if animation_type == 5 {
                assert_eq!(keys[1].value, 50.);
                assert_eq!(keys[0].interpolation, InterpolationMode::Velocity);
            } else {
                assert_eq!(keys[1].value, 30.);
                assert_eq!(keys[0].interpolation, InterpolationMode::Repeat(15.));
            }
            let encoded = encode(&keys, base, 20, 20, &[5, 10], 30, 0.).unwrap().unwrap();
            assert_eq!(encoded["AnimationType"], name);
            assert_eq!(encoded["Values"].as_array().unwrap().len(), 2);
            if animation_type == 8 { assert_eq!(encoded["Span"], 0.5); }
            assert_eq!(decode(Some(&encoded), &[5, 10], 20, 20, 30, 0.).unwrap().1, keys);
        }
    }

    #[test]
    fn velocity_export_adjusts_start_and_allows_tail_trim() {
        let velocity = [
            Keyframe { frame: 0, value: 10., interpolation: InterpolationMode::Velocity },
            Keyframe { frame: 10, value: 30., interpolation: InterpolationMode::Linear },
        ];
        let encoded = encode(&velocity, 10., 2, 5, &[1, 3], 30, 0.).unwrap().unwrap();
        assert_eq!(encoded["Values"], json!([{"Value":14.0},{"Value":2.0}]));
        assert_eq!(encoded["Span"], 0);
        assert!(encode(&velocity, 10., 0, 11, &[], 30, 0.).is_err());
    }

    #[test]
    fn property_wide_export_rejects_phase_shift_and_unsafe_segments() {
        let repeat = [
            Keyframe { frame: 10, value: 0., interpolation: InterpolationMode::Repeat(12.) },
            Keyframe { frame: 30, value: 1., interpolation: InterpolationMode::Linear },
        ];
        assert!(encode(&repeat, 0., 11, 10, &[], 30, 0.).unwrap_err().contains("phase-shifted"));
        let velocity = [
            Keyframe { frame: 10, value: 0., interpolation: InterpolationMode::Velocity },
            Keyframe { frame: 20, value: 10., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 30, value: 20., interpolation: InterpolationMode::Linear },
        ];
        assert!(encode(&velocity, 0., 10, 20, &[], 30, 0.).unwrap_err().contains("multiple"));
        let mut source = json!({"AnimationType":8,"Values":[{"Value":0},{"Value":1}]});
        assert_eq!(decode(Some(&source), &[], 0, 10, 30, 0.).unwrap().1[0].interpolation, InterpolationMode::Repeat(0.));
        source["Span"] = json!(-1);
        assert!(decode(Some(&source), &[], 0, 10, 30, 0.).unwrap_err().contains("Span"));
    }

    #[test]
    fn random_and_linear_bezier_animation_round_trip() {
        for (mode, animation_type, span) in [
            (InterpolationMode::Random(0.0, 1234), "ランダム移動", 0.0),
            (InterpolationMode::Random(15.0, 1234), "ランダム移動", 0.5),
        ] {
            let keys = [
                Keyframe { frame: 20, value: 10., interpolation: mode },
                Keyframe { frame: 40, value: 90., interpolation: InterpolationMode::Linear },
            ];
            let encoded = encode(&keys, 10., 20, 20, &[], 30, 0.).unwrap().unwrap();
            assert_eq!(encoded["AnimationType"], animation_type);
            assert_eq!(encoded["Span"], span);
            let (base, decoded) = decode(Some(&encoded), &[], 20, 20, 30, 0.).unwrap();
            assert_eq!(base, 10.);
            assert_eq!(decoded[0].interpolation, InterpolationMode::Random(span * 30., random_seed(20, 10., 90.)));
        }

        let mode = InterpolationMode::Bezier([0.25, -0.125, 0.75, 0.875]);
        let keys = [
            Keyframe { frame: 10, value: 0., interpolation: mode },
            Keyframe { frame: 20, value: 100., interpolation: InterpolationMode::Linear },
        ];
        let encoded = encode(&keys, 0., 10, 10, &[], 30, 0.).unwrap().unwrap();
        assert_eq!(encoded["AnimationType"], "Linear_Bezier");
        assert_eq!(encoded["Span"], 0);
        assert_eq!(encoded["Bezier"]["IsQuadratic"], false);
        assert_eq!(encoded["Bezier"]["Points"][0]["ControlPoint1"], json!({"X":-0.3,"Y":-0.3}));
        assert_eq!(encoded["Bezier"]["Points"][0]["ControlPoint2"], json!({"X":0.25,"Y":-0.125}));
        let (base, decoded) = decode(Some(&encoded), &[], 10, 10, 30, 0.).unwrap();
        assert_eq!(base, 0.);
        assert_eq!(decoded[0].interpolation, mode);
        assert_eq!(decoded[1].value, 100.);
        assert!(encode(&keys, 11., 9, 10, &[], 30, 0.).is_err());
    }

    #[test]
    fn smoothstep_and_mixed_bezier_segments_export_without_changing_samples() {
        let smoothstep = [
            Keyframe { frame: 10, value: 5., interpolation: InterpolationMode::Smoothstep },
            Keyframe { frame: 18, value: 45., interpolation: InterpolationMode::Linear },
        ];
        let encoded = encode(&smoothstep, 5., 10, 8, &[], 30, 0.).unwrap().unwrap();
        assert_eq!(encoded["AnimationType"], "Linear_Bezier");
        let restored = decode(Some(&encoded), &[], 10, 8, 30, 0.).unwrap().1;
        for frame in 10..=18 {
            assert!((value_at(&restored, frame) - value_at(&smoothstep, frame)).abs() < 0.0001);
        }

        let linear_smoothstep = [
            Keyframe { frame: 20, value: 0., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 24, value: 40., interpolation: InterpolationMode::Smoothstep },
            Keyframe { frame: 30, value: 100., interpolation: InterpolationMode::Linear },
        ];
        let encoded = encode(&linear_smoothstep, 0., 20, 10, &[2, 7], 30, 0.).unwrap().unwrap();
        assert_eq!(encoded["AnimationType"], "Linear_Bezier");
        assert_eq!(encoded["Bezier"]["IsQuadratic"], false);
        let restored = decode(Some(&encoded), &[2, 7], 20, 10, 30, 0.).unwrap().1;
        for frame in 20..=30 {
            assert!((value_at(&restored, frame) - value_at(&linear_smoothstep, frame)).abs() < 0.0001,
                "frame {frame}");
        }

        let mixed = [
            Keyframe { frame: 20, value: 0., interpolation: InterpolationMode::Bezier([0.25, 0.1, 0.75, 0.9]) },
            Keyframe { frame: 25, value: 30., interpolation: InterpolationMode::Smoothstep },
            Keyframe { frame: 30, value: 50., interpolation: InterpolationMode::Linear },
        ];
        let encoded = encode(&mixed, 0., 20, 10, &[], 30, 0.).unwrap().unwrap();
        let restored = decode(Some(&encoded), &[], 20, 10, 30, 0.).unwrap().1;
        for frame in 20..=30 {
            assert!((value_at(&restored, frame) - value_at(&mixed, frame)).abs() < 0.0001);
        }
        let encoded = encode(&mixed, 0., 20, 10, &[2], 30, 0.).unwrap().unwrap();
        let restored = decode(Some(&encoded), &[2], 20, 10, 30, 0.).unwrap().1;
        for frame in 20..=30 {
            assert!((value_at(&restored, frame) - value_at(&mixed, frame)).abs() < 0.0001);
        }
    }

    #[test]
    fn trimmed_cubic_segments_round_trip_without_resampling() {
        let keys = [
            Keyframe { frame: 0, value: 0., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 8, value: 30., interpolation: InterpolationMode::Smoothstep },
            Keyframe { frame: 16, value: 70., interpolation: InterpolationMode::Bezier([0.2, 0.1, 0.8, 0.9]) },
            Keyframe { frame: 24, value: 100., interpolation: InterpolationMode::Linear },
        ];
        let encoded = encode(&keys, 0., 3, 17, &[4, 9], 30, 0.).unwrap().unwrap();
        let restored = decode(Some(&encoded), &[4, 9], 3, 17, 30, 0.).unwrap().1;
        for frame in 3..=20 {
            assert!((value_at(&restored, frame) - value_at(&keys, frame)).abs() < 0.0001,
                "frame {frame}");
        }

        let unrepresentable = [
            Keyframe { frame: 0, value: 0., interpolation: InterpolationMode::Power(crate::animation::Degree::Quad, crate::animation::FadeMode::In) },
            Keyframe { frame: 10, value: 10., interpolation: InterpolationMode::Smoothstep },
        ];
        assert!(encode(&unrepresentable, 0., 2, 6, &[], 30, 0.).is_err());
    }

    #[test]
    fn imports_numeric_random_and_rejects_invalid_bezier_data() {
        let mut native = json!({"AnimationType":"なし","Span":0.0,"Values":[{"Value":100.0}],
            "Bezier":{"IsQuadratic":false,"Points":[
                {"Point":{"X":0,"Y":0},"ControlPoint1":{"X":-0.3,"Y":-0.3},"ControlPoint2":{"X":0.3,"Y":0.3}},
                {"Point":{"X":1,"Y":1},"ControlPoint1":{"X":-0.3,"Y":-0.3},"ControlPoint2":{"X":0.3,"Y":0.3}}
            ]}});
        assert_eq!(decode(Some(&native), &[], 0, 10, 30, 0.).unwrap(), (100., vec![]));
        native["Bezier"]["Points"][0]["ControlPoint2"]["X"] = json!(0.6);
        assert!(decode(Some(&native), &[], 0, 10, 30, 0.).is_err());
        let random = json!({"AnimationType":6,"Values":[{"Value":2},{"Value":8}],"Span":0.25});
        let named_random = json!({"AnimationType":"ランダム移動","Values":[{"Value":2},{"Value":8}],"Span":0.25});
        assert_eq!(decode(Some(&named_random), &[], 12, 10, 24, 0.).unwrap().1,
            decode(Some(&random), &[], 12, 10, 24, 0.).unwrap().1);
        let first = decode(Some(&random), &[], 12, 10, 24, 0.).unwrap().1;
        let second = decode(Some(&random), &[], 12, 10, 24, 0.).unwrap().1;
        assert_eq!(first, second);
        assert_eq!(first[0].interpolation, InterpolationMode::Random(6., random_seed(12, 2., 8.)));
        let bad = json!({"AnimationType":"Linear_Bezier","Values":[{"Value":0},{"Value":1}],
            "Bezier":{"IsQuadratic":true,"Points":[]}});
        assert!(decode(Some(&bad), &[], 0, 10, 30, 0.).is_err());
        let numeric_bezier = json!({"AnimationType":100000,"Values":[{"Value":0},{"Value":1}],
            "Bezier":{"IsQuadratic":false,"Points":[
                {"Point":{"X":0,"Y":0},"ControlPoint1":{"X":-0.3,"Y":-0.3},"ControlPoint2":{"X":0.2,"Y":0.1}},
                {"Point":{"X":1,"Y":1},"ControlPoint1":{"X":-0.2,"Y":-0.1},"ControlPoint2":{"X":0.3,"Y":0.3}}
            ]}});
        assert!(decode(Some(&numeric_bezier), &[], 0, 10, 30, 0.).is_ok());
        let missing_curve = json!({"AnimationType":100001,"Values":[{"Value":0},{"Value":1}]});
        assert!(decode(Some(&missing_curve), &[], 0, 10, 30, 0.).unwrap_err().contains("requires Bezier"));
    }

    #[test]
    fn interpolation_bezier_uses_global_time_and_clamps_both_endpoint_taps() {
        let source = json!({"AnimationType":100001,"Values":[{"Value":10},{"Value":90},{"Value":10}],
            "Bezier":{"IsQuadratic":false,"Points":[
                {"Point":{"X":0,"Y":0},"ControlPoint1":{"X":0,"Y":0},"ControlPoint2":{"X":0.25,"Y":0.25}},
                {"Point":{"X":1,"Y":1},"ControlPoint1":{"X":-0.25,"Y":-0.25},"ControlPoint2":{"X":0,"Y":0}}
            ]}});
        let (base, keys) = decode(Some(&source), &[2], 7, 20, 30, 0.).unwrap();
        for (frame, expected) in [(6,10.), (12,55.), (17,90.), (22,55.), (28,10.)] {
            assert!((value_at(&keys, frame) - expected).abs() < 0.0001);
        }
        let saved = encode(&keys, base, 7, 20, &[2], 30, 0.).unwrap().unwrap();
        assert_eq!(saved["AnimationType"], "Interpolation_Bezier");
        assert_eq!(decode(Some(&saved), &[2], 7, 20, 30, 0.).unwrap().1, keys);
        assert!(encode(&keys, base, 8, 19, &[1], 30, 0.).is_err());
        assert!(encode(&keys, base, 7, 20, &[2, 5], 30, 0.).is_err());
        let mut mixed = keys;
        mixed[1].interpolation = InterpolationMode::Step;
        assert!(encode(&mixed, base, 7, 20, &[2], 30, 0.).is_err());
        let mut invalid = source;
        invalid["Values"][1]["FutureSetting"] = json!(true);
        assert!(decode(Some(&invalid), &[2], 7, 20, 30, 0.).is_err());
    }

    #[test]
    fn interpolation_bezier_preserves_subframe_knots_returns_and_overshoot() {
        let point = |x: f64, y: f64| json!({"Point":{"X":x,"Y":y},
            "ControlPoint1":{"X":0,"Y":0},"ControlPoint2":{"X":0,"Y":0}});
        let mut source = json!({"AnimationType":"Interpolation_Bezier","Values":[{"Value":0},{"Value":80}],
            "Bezier":{"Points":[point(0.,0.),point(0.25,-0.5),point(1.,1.)]}});
        let (_, keys) = decode(Some(&source), &[], 4, 20, 30, 0.).unwrap();
        assert_eq!(value_at(&keys, 9), -5.);
        let (_, keys) = decode(Some(&source), &[], 4, 19, 30, 0.).unwrap();
        let saved = encode(&keys, 0., 4, 19, &[], 30, 0.).unwrap().unwrap();
        assert_eq!(decode(Some(&saved), &[], 4, 19, 30, 0.).unwrap().1, keys);
        source["Bezier"]["Points"][1] = point(0.,0.);
        assert!(decode(Some(&source), &[], 4, 19, 30, 0.).is_err());
        source["Bezier"]["Points"] = json!([point(0.,0.),point(0.2,0.3),point(0.6,0.4),point(1.,1.)]);
        assert!(decode(Some(&source), &[], 4, 19, 30, 0.).unwrap_err().contains("more timing segments"));
        source["Bezier"]["IsQuadratic"] = json!(true);
        let (_, keys) = decode(Some(&source), &[], 4, 19, 30, 0.).unwrap();
        let saved = encode(&keys, 0., 4, 19, &[], 30, 0.).unwrap().unwrap();
        assert_eq!(decode(Some(&saved), &[], 4, 19, 30, 0.).unwrap().1, keys);
    }

    #[test]
    fn quadratic_midpoints_become_frame_aligned_cubics() {
        let point = |x: f64, y: f64| json!({"Point":{"X":x,"Y":y},
            "ControlPoint1":{"X":0,"Y":0},"ControlPoint2":{"X":0,"Y":0}});
        let source = json!({"AnimationType":100000,"Values":[{"Value":20},{"Value":100}],
            "Bezier":{"IsQuadratic":true,"Points":[point(0.,0.),point(0.25,0.),point(0.75,0.5),point(1.,1.)]}});
        let (base, keys) = decode(Some(&source), &[], 7, 20, 30, 0.).unwrap();
        assert_eq!(keys.iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>(), [(7, 20.), (17, 40.), (27, 100.)]);
        assert!((value_at(&keys, 12) - 25.).abs() < 0.0001);
        assert!((value_at(&keys, 22) - 65.).abs() < 0.0001);
        let saved = encode(&keys, base, 7, 20, &[3, 10], 30, 0.).unwrap().unwrap();
        assert_eq!(saved["Bezier"]["IsQuadratic"], false);
        let (_, restored) = decode(Some(&saved), &[3, 10], 7, 20, 30, 0.).unwrap();
        for frame in 7..=27 {
            assert!((value_at(&keys, frame) - value_at(&restored, frame)).abs() < 0.0001);
        }
        assert!(decode(Some(&source), &[], 7, 19, 30, 0.).unwrap_err().contains("whole frame"));
        assert!(decode(Some(&source), &[], u64::MAX - 10, 20, 30, 0.).is_err());
    }

    #[test]
    fn global_bezier_splits_at_value_crossings_not_marker_times() {
        let source = json!({"AnimationType":"Linear_Bezier","Values":[{"Value":0},{"Value":100},{"Value":0}],
            "Bezier":{"IsQuadratic":false,"Points":[
                {"Point":{"X":0,"Y":0},"ControlPoint1":{"X":0,"Y":0},"ControlPoint2":{"X":0.25,"Y":0.25}},
                {"Point":{"X":1,"Y":1},"ControlPoint1":{"X":-0.25,"Y":-0.25},"ControlPoint2":{"X":0,"Y":0}}
            ]}});
        let (_, keys) = decode(Some(&source), &[2], 10, 20, 30, 0.).unwrap();
        assert_eq!(keys.iter().map(|k| k.frame).collect::<Vec<_>>(), [10, 20, 30]);
        assert_eq!(value_at(&keys, 20), 100.);
        let saved = encode(&keys, 0., 10, 20, &[2, 10], 30, 0.).unwrap().unwrap();
        let (_, restored) = decode(Some(&saved), &[2, 10], 10, 20, 30, 0.).unwrap();
        for frame in 10..=30 {
            assert!((value_at(&restored, frame) - (100. - 10. * frame.abs_diff(20) as f32)).abs() < 0.0001);
        }
        assert!(decode(Some(&source), &[2], 10, 19, 30, 0.).is_err());
    }

    #[test]
    fn spline_uses_adjacent_values_and_asymmetric_endpoint_weights() {
        let source = json!({"AnimationType":15,"Values":[{"Value":0},{"Value":80},{"Value":0}]});
        let (base, keys) = decode(Some(&source), &[10], 0, 30, 30, 0.).unwrap();
        assert!((value_at(&keys, 5) - 720./17.).abs() < 0.0001);
        assert_eq!(value_at(&keys, 10), 80.);
        assert_eq!(value_at(&keys, 20), 45.);
        let written = encode(&keys, base, 0, 30, &[10], 30, 0.).unwrap().unwrap();
        let restored = decode(Some(&written), &[10], 0, 30, 30, 0.).unwrap().1;
        assert_eq!(value_at(&restored, 5), value_at(&keys, 5));
        assert!(encode(&keys, base, 0, 30, &[10, 15], 30, 0.).is_err());
    }

    #[test]
    fn global_easing_round_trips_all_native_modes_and_rejects_lossy_markers() {
        let easings: Vec<_> = InterpolationMode::EASINGS.iter().filter(|entry| entry.1 >= 10001).collect();
        assert_eq!(easings.len(), 40);
        for entry in easings {
            let id = entry.1 + 4;
            for animation_type in [json!(id), json!(format!("{}_Int", entry.2))] {
                let source = json!({"AnimationType":animation_type,"Values":[
                    {"Value":0.0},{"Value":25.0},{"Value":90.0},{"Value":10.0}]});
                let (base, keys) = decode(Some(&source), &[3, 11], 20, 17, 30, 0.).unwrap();
                assert_eq!(base, 0.);
                assert_eq!(keys.iter().map(|key| key.frame).collect::<Vec<_>>(), [20, 23, 31, 37]);
                assert!(keys.iter().all(|key| key.interpolation == InterpolationMode::GlobalEasing(id as u16)));
                let saved = encode(&keys, base, 20, 17, &[3, 11], 30, 0.).unwrap().unwrap();
                assert_eq!(saved["AnimationType"], format!("{}_Int", entry.2));
                assert_eq!(saved["Values"], source["Values"]);
                assert_eq!(decode(Some(&saved), &[3, 11], 20, 17, 30, 0.).unwrap().1, keys);
                assert!(encode(&keys, base, 20, 17, &[4, 11], 30, 0.).is_err());
                assert!(decode(Some(&source), &[3], 20, 17, 30, 0.).is_err());
            }
        }
        let legacy = json!({"AnimationType":10001,"Values":[{"Value":0},{"Value":1}]});
        assert_eq!(decode(Some(&legacy), &[], 0, 10, 30, 0.).unwrap().1[0].interpolation,
            InterpolationMode::Power(crate::animation::Degree::Quad, crate::animation::FadeMode::In));
        let invalid = [
            Keyframe { frame: 0, value: 0., interpolation: InterpolationMode::GlobalEasing(10000) },
            Keyframe { frame: 10, value: 1., interpolation: InterpolationMode::GlobalEasing(10000) },
        ];
        assert!(encode(&invalid, 0., 0, 10, &[], 30, 0.).is_err());
        let mixed = [
            Keyframe { frame: 0, value: 0., interpolation: InterpolationMode::GlobalEasing(10005) },
            Keyframe { frame: 10, value: 1., interpolation: InterpolationMode::Linear },
        ];
        assert!(encode(&mixed, 0., 0, 10, &[], 30, 0.).is_err());
    }

    #[test]
    fn easing_modes_round_trip_whole_segments_but_reject_reparameterization() {
        for &(mode, id, name, _, _) in InterpolationMode::EASINGS {
            let imported = json!({"AnimationType":id,"Values":[{"Value":0},{"Value":80},{"Value":0}]});
            let (base, keys) = decode(Some(&imported), &[10], 0, 30, 30, 0.).unwrap();
            assert_eq!(keys[0].interpolation, mode);
            let value = encode(&keys, base, 0, 30, &[10], 30, 0.).unwrap().unwrap();
            assert_eq!(value["AnimationType"], name);
            assert_eq!(value["Values"], json!([{"Value":0.0},{"Value":80.0},{"Value":0.0}]));
            assert_eq!(decode(Some(&value), &[10], 0, 30, 30, 0.).unwrap().1[1].interpolation, mode);
            if mode.uses_neighbors() {
                assert!(encode(&keys, base, 10, 20, &[], 30, 0.).is_err());
                assert!(encode(&keys, base, 0, 30, &[5, 10], 30, 0.).is_err());
                assert!(value_at(&keys, 5) < 40.);
                assert!(value_at(&keys, 20) < 40.);
                continue;
            }
            assert!(encode(&keys, base, 10, 20, &[], 30, 0.).is_ok());
            assert!(encode(&keys, base, 1, 29, &[9], 30, 0.).unwrap_err().contains("cannot be cut"));
            assert!(encode(&keys, base, 0, 30, &[5, 10], 30, 0.).unwrap_err().contains("subdivided"));
        }
    }
}
