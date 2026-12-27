use super::{gradient_stops, noise, parse_argb, read_stops, stop_array, stop_text};
use serde_json::{Map, Value, json};

pub(super) fn decode(id: &str, fields: &mut Map<String, Value>) -> Result<(), String> {
    if noise::is_noise(id) { noise::codec::decode(id, fields)?; }
    if matches!(id, "NoiseDisplacementMapEffect" | "NoiseColorShiftEffect") {
        if let Some(value) = fields.remove("Transform") {
            let Value::Object(mut transform) = value else { return Err(format!("{id}: Transform must be an object")) };
            let ty = match transform.remove("$type") {
                Some(Value::String(ty)) => ty,
                None => return Err(format!("{id}: Transform.$type is missing")),
                Some(value) => return Err(format!("{id}: Transform.$type must be text, got {value}")),
            };
            let (mode, keys): (&str, &[&str]) = if ty.ends_with("DisplacementMapMoveTransform, YukkuriMovieMaker") {
                ("Move", &["XScale", "YScale"])
            } else if ty.ends_with("DisplacementMapScaleTransform, YukkuriMovieMaker") {
                ("Scale", &["ScaleX", "ScaleY"])
            } else if ty.ends_with("DisplacementMapRotateTransform, YukkuriMovieMaker") {
                ("Rotate", &["Angle"])
            } else {
                return Err(format!("{id}: unsupported Transform type {ty}"));
            };
            let mode_index = match mode {
                "Move" => 0.,
                "Scale" => 1.,
                _ => 2.,
            };
            if let Some(value) = fields.get("Mode") {
                let matches = value.as_str() == Some(mode) || value.as_f64() == Some(mode_index);
                if !matches {
                    return Err(format!("{id}: Transform type {ty} does not match Mode {value}"));
                }
            }
            fields.entry("Mode").or_insert_with(|| json!(mode));
            for (index, key) in keys.iter().enumerate() {
                if let Some(value) = transform.remove(*key) {
                    fields.insert(if index == 0 { "XScale" } else { "YScale" }.into(), value);
                }
            }
            if mode != "Move" {
                for key in ["CenterX", "CenterY"] {
                    if let Some(value) = transform.remove(key) {
                        fields.insert(key.into(), value);
                    }
                }
            }
            if let Some(key) = transform.keys().next() {
                return Err(format!("{id}: Transform type {ty} has unsupported field {key}"));
            }
        }
    }
    if id == "GradientEffect" {
        if let Some(value) = fields.remove("Stops") {
            let stops = read_stops(&value)?;
            fields.insert("ColorFrom".into(), json!(format!("#{:08X}", stops[0].1)));
            fields.insert("ColorTo".into(), json!(format!("#{:08X}", stops.last().unwrap().1)));
            fields.insert("Stops".into(), json!(stop_text(&stops)));
        }
    }
    Ok(())
}

pub(super) fn encode(id: &str, fields: &mut Map<String, Value>) -> Result<(), String> {
    if noise::is_noise(id) { noise::codec::encode(id, fields)?; }
    if matches!(id, "NoiseDisplacementMapEffect" | "NoiseColorShiftEffect") {
        let mode = fields.get("Mode").and_then(Value::as_str).unwrap_or("Move").to_owned();
        let x = fields.remove("XScale").unwrap();
        let y = fields.remove("YScale").unwrap();
        let mut value = match mode.as_str() {
            "Move" => json!({"XScale":x,"YScale":y}),
            "Scale" => json!({"ScaleX":x,"ScaleY":y}),
            "Rotate" => json!({"Angle":x}),
            _ => return Err("Invalid displacement mode".into()),
        };
        for key in ["CenterX", "CenterY"] {
            let n = fields.remove(key).unwrap();
            if mode != "Move" {
                value[key] = n;
            }
        }
        value["$type"] =
            json!(format!("YukkuriMovieMaker.Project.Effects.DisplacementMap{mode}Transform, YukkuriMovieMaker"));
        fields.insert("Transform".into(), value);
    }
    if id == "GradientEffect" {
        let from =
            parse_argb(&fields.remove("ColorFrom").unwrap()).ok_or("Invalid gradient start color")?;
        let to = parse_argb(&fields.remove("ColorTo").unwrap()).ok_or("Invalid gradient end color")?;
        let raw = fields.remove("Stops").unwrap();
        let stops = gradient_stops(raw.as_str().ok_or("Invalid gradient data")?, from, to)?;
        fields.insert("Stops".into(), stop_array(&stops));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn displacement_transform_diagnostics_identify_unsupported_parts() {
    let mut fields = Map::new();
    fields.insert(
        "Transform".into(),
        json!({"$type":"YukkuriMovieMaker.Project.Effects.DisplacementMapSkewTransform, YukkuriMovieMaker"}),
    );
    assert_eq!(
        decode("NoiseDisplacementMapEffect", &mut fields).unwrap_err(),
        "NoiseDisplacementMapEffect: unsupported Transform type YukkuriMovieMaker.Project.Effects.DisplacementMapSkewTransform, YukkuriMovieMaker",
    );

    let mut fields = Map::new();
    fields.insert("Transform".into(), json!({
        "$type":"YukkuriMovieMaker.Project.Effects.DisplacementMapMoveTransform, YukkuriMovieMaker",
        "CenterX": 10,
    }));
    assert_eq!(
        decode("NoiseDisplacementMapEffect", &mut fields).unwrap_err(),
        "NoiseDisplacementMapEffect: Transform type YukkuriMovieMaker.Project.Effects.DisplacementMapMoveTransform, YukkuriMovieMaker has unsupported field CenterX",
    );

    let mut fields = Map::new();
    fields.insert("Mode".into(), json!("Scale"));
    fields.insert(
        "Transform".into(),
        json!({"$type":"YukkuriMovieMaker.Project.Effects.DisplacementMapMoveTransform, YukkuriMovieMaker"}),
    );
    assert_eq!(
        decode("NoiseDisplacementMapEffect", &mut fields).unwrap_err(),
        "NoiseDisplacementMapEffect: Transform type YukkuriMovieMaker.Project.Effects.DisplacementMapMoveTransform, YukkuriMovieMaker does not match Mode \"Scale\"",
    );
}
