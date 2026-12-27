const BRUSH_KEYS: [(&str, &str); 8] = [
    ("X", "BrushX"),
    ("Y", "BrushY"),
    ("Zoom", "BrushZoom"),
    ("Angle", "BrushAngle"),
    ("Aspect", "BrushAspect"),
    ("IsInverted", "IsInverted"),
    ("ExtendModeX", "ExtendModeX"),
    ("ExtendModeY", "ExtendModeY"),
];
pub(super) fn decode(id: &str, fields: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    if id == "TextureEffect" {
        let seconds = fields.get("ContentOffset").map(parse_timespan).transpose()?.unwrap_or(0.);
        fields.insert("ContentOffset".into(), serde_json::Value::from(seconds));
    }
    if id == "DisplacementMapEffect" {
        let mode = displacement_mode(fields.get("Mode"))?;
        if let Some(transform) = fields.remove("Transform") {
            let ty = nested_property(&transform, "$type").and_then(serde_json::Value::as_str).unwrap_or("");
            let keys: &[&str] = match mode {
                "Move" if ty.contains("DisplacementMapMoveTransform") => &["XScale", "YScale"],
                "Scale" if ty.contains("DisplacementMapScaleTransform") => &["ScaleX", "ScaleY", "CenterX", "CenterY"],
                "Rotate" if ty.contains("DisplacementMapRotateTransform") => &["Angle", "CenterX", "CenterY"],
                _ => return Err("DisplacementMapEffect transform does not match mode".into()),
            };
            for key in keys {
                if let Some(value) = nested_property(&transform, key) {
                    fields.insert((*key).into(), value.clone());
                }
            }
        }
        if let Some(brush) = fields.remove("Brush") {
            let ty = nested_property(&brush, "Type").and_then(serde_json::Value::as_str).unwrap_or("");
            if !ty.contains("BitmapBrushPlugin") {
                return Err("DisplacementMapEffect only supports bitmap brushes".into());
            }
            let parameter =
                nested_property(&brush, "Parameter").ok_or("DisplacementMapEffect brush parameter is missing")?;
            let parameter_object =
                parameter.as_object().ok_or("DisplacementMapEffect brush parameter must be an object")?;
            for (key, field) in BRUSH_KEYS {
                if let Some(value) = parameter_object.get(key) {
                    fields.insert(field.into(), value.clone());
                }
            }
            let path = nested_property(parameter, "FilePath")
                .map_or(Ok(""), |v| if v.is_null() { Ok("") } else { v.as_str().ok_or("invalid brush FilePath") })?
                .to_owned();
            let rate = nested_property(parameter, "PlaybackRate")
                .map_or(Ok(100.), |v| v.as_f64().ok_or("invalid brush PlaybackRate"))?;
            let offset = nested_property(parameter, "ContentOffset").map(parse_timespan).transpose()?.unwrap_or(0.);
            fields.insert("FilePath".into(), serde_json::Value::String(path));
            fields.insert("PlaybackRate".into(), serde_json::Value::from(rate));
            fields.insert("ContentOffset".into(), serde_json::Value::from(offset));
        } else {
            fields.insert("FilePath".into(), serde_json::Value::String(String::new()));
            fields.insert("PlaybackRate".into(), serde_json::Value::from(100.));
            fields.insert("ContentOffset".into(), serde_json::Value::from(0.));
        }
    }
    Ok(())
}

fn displacement_mode(value: Option<&serde_json::Value>) -> Result<&'static str, String> {
    match value {
        None | Some(serde_json::Value::Null) => Ok("Move"),
        Some(serde_json::Value::Number(n)) => match n.as_u64() {
            Some(0) => Ok("Move"),
            Some(1) => Ok("Scale"),
            Some(2) => Ok("Rotate"),
            _ => Err(format!("DisplacementMapEffect mode {n} is unsupported")),
        },
        Some(serde_json::Value::String(mode)) => match mode.as_str() {
            "Move" => Ok("Move"),
            "Scale" => Ok("Scale"),
            "Rotate" => Ok("Rotate"),
            _ => Err(format!("DisplacementMapEffect mode {mode} is unsupported")),
        },
        Some(value) => Err(format!("DisplacementMapEffect mode {value} is unsupported")),
    }
}

pub(super) fn encode(id: &str, fields: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    if id == "TextureEffect" {
        let seconds = fields.get("ContentOffset").and_then(serde_json::Value::as_f64).unwrap_or(0.);
        fields.insert("ContentOffset".into(), serde_json::Value::String(format_timespan(seconds)?));
    }
    if id != "DisplacementMapEffect" {
        return Ok(());
    }
    let mode = fields.get("Mode").and_then(serde_json::Value::as_str).unwrap_or("Move");
    let (ty, keys): (&str, &[&str]) = match mode {
        "Move" => ("DisplacementMapMoveTransform", &["XScale", "YScale"]),
        "Scale" => ("DisplacementMapScaleTransform", &["ScaleX", "ScaleY", "CenterX", "CenterY"]),
        "Rotate" => ("DisplacementMapRotateTransform", &["Angle", "CenterX", "CenterY"]),
        _ => return Err(format!("DisplacementMapEffect mode {mode} is unsupported")),
    };
    let mut transform = serde_json::Map::new();
    transform.insert(
        "$type".into(),
        serde_json::Value::String(format!("YukkuriMovieMaker.Project.Effects.{ty}, YukkuriMovieMaker")),
    );
    for key in keys {
        if let Some(value) = fields.remove(*key) {
            transform.insert((*key).into(), value);
        }
    }
    fields.insert("Transform".into(), serde_json::Value::Object(transform));
    for key in ["XScale", "YScale", "ScaleX", "ScaleY", "CenterX", "CenterY", "Angle"] {
        fields.remove(key);
    }
    let mut parameter = serde_json::Map::new();
    for (key, field) in BRUSH_KEYS {
        if let Some(value) = fields.remove(field) {
            parameter.insert(key.into(), value);
        }
    }
    let path = fields.remove("FilePath").unwrap_or_default();
    let rate = fields.get("PlaybackRate").and_then(serde_json::Value::as_f64).unwrap_or(100.);
    let offset = fields.get("ContentOffset").and_then(serde_json::Value::as_f64).unwrap_or(0.);
    parameter.insert(
        "$type".into(),
        serde_json::Value::String("YukkuriMovieMaker.Brush.BitmapBrushParameter, YukkuriMovieMaker".into()),
    );
    parameter.insert("FilePath".into(), path);
    parameter.insert("PlaybackRate".into(), serde_json::Value::from(rate));
    parameter.insert("ContentOffset".into(), serde_json::Value::String(format_timespan(offset)?));
    fields.insert(
        "Brush".into(),
        serde_json::json!({
            "Type": "YukkuriMovieMaker.Brush.BitmapBrushPlugin, YukkuriMovieMaker",
            "Parameter": parameter,
        }),
    );
    fields.remove("FilePath");
    fields.remove("PlaybackRate");
    fields.remove("ContentOffset");
    Ok(())
}

fn parse_timespan(value: &serde_json::Value) -> Result<f32, String> {
    if let Some(seconds) = value.as_f64() {
        return Ok(seconds as f32);
    }
    let text = value.as_str().ok_or("invalid ContentOffset TimeSpan")?;
    let (negative, text) = text.strip_prefix('-').map_or((false, text), |s| (true, s));
    let mut parts = text.split(':');
    let hour_part = parts.next().ok_or("invalid ContentOffset TimeSpan")?;
    let minute: f64 =
        parts.next().ok_or("invalid ContentOffset TimeSpan")?.parse().map_err(|_| "invalid ContentOffset TimeSpan")?;
    let second: f64 =
        parts.next().ok_or("invalid ContentOffset TimeSpan")?.parse().map_err(|_| "invalid ContentOffset TimeSpan")?;
    if parts.next().is_some() {
        return Err("invalid ContentOffset TimeSpan".into());
    }
    let (days, hour) = if let Some((days, hour)) = hour_part.split_once('.') {
        (days.parse::<f64>().map_err(|_| "invalid ContentOffset TimeSpan")?, hour)
    } else {
        (0., hour_part)
    };
    let hour: f64 = hour.parse().map_err(|_| "invalid ContentOffset TimeSpan")?;
    let value = days * 86400. + hour * 3600. + minute * 60. + second;
    if !value.is_finite() {
        return Err("invalid ContentOffset TimeSpan".into());
    }
    Ok((if negative { -value } else { value }) as f32)
}

fn format_timespan(seconds: f64) -> Result<String, String> {
    if !seconds.is_finite() {
        return Err("invalid ContentOffset seconds".into());
    }
    let ticks = (seconds * 10_000_000.).round() as i128;
    let negative = ticks < 0;
    let ticks = ticks.abs();
    let sec = ticks / 10_000_000;
    let days = sec / 86400;
    let hours = sec / 3600 % 24;
    let minutes = sec / 60 % 60;
    let seconds = sec % 60;
    let fraction = ticks % 10_000_000;
    Ok(format!("{}{days}.{:02}:{minutes:02}:{seconds:02}.{fraction:07}", if negative { "-" } else { "" }, hours))
}

fn nested_property<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => {
            map.get(key).or_else(|| map.values().find_map(|child| nested_property(child, key)))
        }
        serde_json::Value::Array(values) => values.iter().find_map(|child| nested_property(child, key)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, format_timespan, parse_timespan};

    #[test]
    fn content_offset_round_trips_days_and_negative_values() {
        for seconds in [93_784.5_f64, -1.25] {
            let encoded = format_timespan(seconds).unwrap();
            let decoded = parse_timespan(&serde_json::Value::String(encoded)).unwrap();
            assert!((f64::from(decoded) - seconds).abs() < 0.000001);
        }
    }

    #[test]
    fn displacement_map_rejects_unknown_modes() {
        let mut fields = serde_json::Map::from_iter([("Mode".into(), serde_json::json!("Perspective"))]);
        let error = decode("DisplacementMapEffect", &mut fields).unwrap_err();
        assert_eq!(error, "DisplacementMapEffect mode Perspective is unsupported");
    }
}
