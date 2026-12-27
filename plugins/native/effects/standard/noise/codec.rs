use super::{IDS, TYPES};
use serde_json::{Map, Value, json};

const PREFIX: &str = "YukkuriMovieMaker.Project.Effects.NoiseParameters.";
const ASSEMBLY: &str = ", YukkuriMovieMaker";

fn supported_types() -> String {
    TYPES.iter().zip(IDS).map(|(name, id)| format!("{name} ({id})")).collect::<Vec<_>>().join(", ")
}

fn index(value: &Value) -> Result<usize, String> {
    TYPES.iter().enumerate().position(|(i, name)| value.as_str() == Some(*name)
        || value.as_u64() == Some(IDS[i] as u64))
        .ok_or_else(|| format!("invalid NoiseType {value}; expected one of {}", supported_types()))
}

fn native_key(kind: usize, key: &str) -> Option<&str> {
    match (kind, key) {
        (4, "CellularOutput") | (5, "VoronoiOutput") => Some("OutputMode"),
        _ if super::applies(kind, key) => Some(key),
        _ => None,
    }
}

fn keys() -> impl Iterator<Item = &'static str> {
    super::MAP.iter().filter_map(|p| p.key.strip_prefix("NoiseParameter."))
}

fn supported_fields(kind: usize) -> String {
    keys().filter_map(|key| native_key(kind, key)).collect::<Vec<_>>().join(", ")
}

pub(in crate::standard) fn decode(id: &str, fields: &mut Map<String, Value>) -> Result<(), String> {
    let selected = match fields.remove("NoiseType") {
        Some(value) => Some(index(&value).map_err(|e| format!("{id}: {e}"))?),
        None => None,
    };
    if let Some(value) = fields.remove("NoiseParameter") {
        let Value::Object(mut parameter) = value else { return Err(format!("{id}: NoiseParameter must be an object")); };
        let ty = parameter.remove("$type").and_then(|v| v.as_str().map(str::to_owned))
            .ok_or_else(|| format!("{id}: NoiseParameter.$type must be text"))?;
        let type_name = ty.strip_prefix(PREFIX).and_then(|s| s.strip_suffix(ASSEMBLY))
            .ok_or_else(|| format!("{id}: invalid NoiseParameter type {ty}"))?;
        let nested = TYPES.iter().position(|&name| type_name.strip_suffix("NoiseParameter") == Some(name))
            .ok_or_else(|| format!("{id}: unsupported NoiseParameter type {ty}; expected one of {}", supported_types()))?;
        if selected.is_some_and(|selected| selected != nested) {
            return Err(format!("{id}: NoiseType does not match NoiseParameter type"));
        }
        fields.insert("NoiseType".into(), json!(TYPES[nested]));
        for (key, value) in parameter {
            let flat = keys().find(|k| native_key(nested, k) == Some(key.as_str()))
                .ok_or_else(|| format!("{id}: unsupported {type_name} field {key}; expected one of {}", supported_fields(nested)))?;
            let flat = format!("NoiseParameter.{flat}");
            if fields.insert(flat.clone(), value).is_some() {
                return Err(format!("{id}: duplicate field {flat}"));
            }
        }
    } else if let Some(selected) = selected {
        fields.insert("NoiseType".into(), json!(TYPES[selected]));
    }
    Ok(())
}

pub(in crate::standard) fn encode(id: &str, fields: &mut Map<String, Value>) -> Result<(), String> {
    let i = index(&fields["NoiseType"])?;
    fields.insert("NoiseType".into(), json!(IDS[i]));
    let mut parameter = Map::new();
    parameter.insert("$type".into(), json!(format!("{PREFIX}{}NoiseParameter{ASSEMBLY}", TYPES[i])));
    for key in keys() {
        if let Some(value) = fields.remove(&format!("NoiseParameter.{key}"))
            && let Some(native) = native_key(i, key) {
            parameter.insert(native.into(), value);
        }
    }
    if let Some(key) = fields.keys().find(|key| key.starts_with("NoiseParameter.")) {
        return Err(format!("{id}: unsupported field {key}"));
    }
    fields.insert("NoiseParameter".into(), Value::Object(parameter));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_parameters_round_trip_and_ignore_inactive_fields() {
        let mut fields = serde_json::from_value::<Map<String, Value>>(json!({
            "NoiseType": 102,
            "NoiseParameter": {
                "$type": "YukkuriMovieMaker.Project.Effects.NoiseParameters.CellularNoiseParameter, YukkuriMovieMaker",
                "Strength": {"AnimationType": "直線移動", "Values": [{"Value": 30}, {"Value": 40}], "Span": 0},
                "DistanceMode": "Manhattan",
                "OutputMode": "Difference"
            }
        })).unwrap();
        decode("NoiseEffect", &mut fields).unwrap();
        assert_eq!(fields["NoiseType"], "Cellular");
        assert_eq!(fields["NoiseParameter.CellularOutput"], "Difference");
        fields.insert("NoiseParameter.FractalMode".into(), json!("Ridged"));
        fields.insert("NoiseParameter.VoronoiOutput".into(), json!("Edge"));
        fields.insert("NoiseParameter.FlowAmount".into(), json!(120));
        encode("NoiseEffect", &mut fields).unwrap();
        assert_eq!(fields["NoiseType"], 102);
        let parameter = &fields["NoiseParameter"];
        assert_eq!(parameter["OutputMode"], "Difference");
        assert_eq!(parameter["Strength"]["Values"][1]["Value"], 40);
        assert_eq!(parameter["FractalMode"], "Ridged");
        assert!(parameter.get("FlowAmount").is_none());
    }

    #[test]
    fn mismatched_noise_parameter_is_rejected() {
        let mut fields = serde_json::from_value::<Map<String, Value>>(json!({
            "NoiseType": 3,
            "NoiseParameter": {"$type": "YukkuriMovieMaker.Project.Effects.NoiseParameters.FractalNoiseParameter, YukkuriMovieMaker"}
        })).unwrap();
        assert!(decode("NoiseEffect", &mut fields).is_err());
    }
    #[test]
    fn unsupported_type_diagnostic_lists_supported_noise_types() {
        let mut fields = serde_json::from_value::<Map<String, Value>>(json!({
            "NoiseParameter": {
                "$type": "YukkuriMovieMaker.Project.Effects.NoiseParameters.ValueNoiseParameter, YukkuriMovieMaker"
            }
        })).unwrap();
        let error = decode("NoiseEffect", &mut fields).unwrap_err();
        assert!(error.contains("unsupported NoiseParameter type"));
        assert!(error.contains("Perlin (101)"));
        assert!(error.contains("Flow (107)"));
    }
    #[test]
    fn unsupported_field_diagnostic_lists_fields_for_selected_type() {
        let mut fields = serde_json::from_value::<Map<String, Value>>(json!({
            "NoiseParameter": {
                "$type": "YukkuriMovieMaker.Project.Effects.NoiseParameters.FractalNoiseParameter, YukkuriMovieMaker",
                "OutputMode": "Difference"
            }
        })).unwrap();
        let error = decode("NoiseEffect", &mut fields).unwrap_err();
        assert!(error.contains("unsupported FractalNoiseParameter field OutputMode"));
        assert!(error.contains("FractalMode"));
    }
}
