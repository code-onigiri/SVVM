use svvm_core::standard::sound::{PITCH_TYPES, TONES};

pub(super) fn decode(id: &str, fields: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    if id == "AcousticWaveEffect"
        && let Some(value) = fields.get_mut("Tone")
        && let Some(hz_milli) = value.as_f64()
    {
        let index = if hz_milli == 0. {
            0
        } else if hz_milli == 1_000_000. {
            1
        } else {
            let index = (2. + 12. * (hz_milli / 27_500.).log2()).round();
            if !index.is_finite() || !(2.0..TONES.len() as f64).contains(&index) {
                return Err(format!("Tone: unsupported frequency {hz_milli} mHz"));
            }
            index as usize
        };
        *value = serde_json::json!(index);
    }
    if id != "PitchEffect" {
        return Ok(());
    }
    let ty = fields.get("PitchType").and_then(serde_json::Value::as_str).unwrap_or("Percent").to_owned();
    if !PITCH_TYPES.contains(&ty.as_str()) {
        return Err(format!("unsupported pitch type {ty}; expected {}", PITCH_TYPES.join(", ")));
    }
    let value = fields.remove("PitchValue");
    let Some(value) = value else {
        if ty != "Percent" {
            fields.insert("PitchValue".into(), serde_json::json!(0));
        }
        return Ok(());
    };
    let key = match ty.as_str() {
        "Percent" => "Percent2",
        "Octaves" => "Octave2",
        "Semitones" => "Semitone2",
        _ => return Err(format!("unsupported pitch type {ty}; expected {}", PITCH_TYPES.join(", "))),
    };
    let animation = value.get(key).cloned().ok_or_else(|| format!("PitchValue: missing {key}"))?;
    fields.insert("PitchValue".into(), animation);
    Ok(())
}

pub(super) fn encode(id: &str, fields: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    if id != "PitchEffect" {
        return Ok(());
    }
    let ty = fields.get("PitchType").and_then(serde_json::Value::as_str).unwrap_or("Percent");
    let (key, concrete) = match ty {
        "Percent" => ("Percent2", "PitchPercentages"),
        "Octaves" => ("Octave2", "PitchOctaves"),
        "Semitones" => ("Semitone2", "PitchSemitones"),
        _ => return Err(format!("unsupported pitch type {ty}; expected {}", PITCH_TYPES.join(", "))),
    };
    let animation = fields.remove("PitchValue").ok_or("PitchValue: missing animation")?;
    fields.insert(
        "PitchValue".into(),
        serde_json::json!({
            "$type": format!("YukkuriMovieMaker.Project.Effects.Audio.{concrete}, YukkuriMovieMaker"),
            (key): animation,
        }),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numeric_acoustic_tones_decode_as_milli_hertz() {
        for (tone, expected) in [(0., 0), (1_000_000., 1), (440_000., 50)] {
            let mut fields = serde_json::Map::from_iter([("Tone".into(), json!(tone))]);
            decode("AcousticWaveEffect", &mut fields).unwrap();
            assert_eq!(fields["Tone"], json!(expected));
        }
    }

    #[test]
    fn numeric_acoustic_tones_reject_frequencies_outside_the_catalog() {
        let mut fields = serde_json::Map::from_iter([("Tone".into(), json!(20_000.))]);
        assert!(decode("AcousticWaveEffect", &mut fields).is_err());
    }

    #[test]
    fn pitch_value_roundtrips_ymm_animation_by_unit() {
        for (unit, concrete, key) in [
            ("Percent", "PitchPercentages", "Percent2"),
            ("Octaves", "PitchOctaves", "Octave2"),
            ("Semitones", "PitchSemitones", "Semitone2"),
        ] {
            let animation = json!({"Value": 125.0});
            let mut fields = serde_json::Map::from_iter([
                ("PitchType".into(), json!(unit)),
                ("PitchValue".into(), json!({(key): animation.clone()})),
            ]);
            decode("PitchEffect", &mut fields).unwrap();
            assert_eq!(fields["PitchValue"], animation);
            encode("PitchEffect", &mut fields).unwrap();
            assert_eq!(
                fields["PitchValue"]["$type"],
                format!("YukkuriMovieMaker.Project.Effects.Audio.{concrete}, YukkuriMovieMaker")
            );
            assert_eq!(fields["PitchValue"][key], animation);
        }
    }

    #[test]
    fn pitch_decode_rejects_unknown_type_without_animation() {
        let mut fields = serde_json::Map::from_iter([("PitchType".into(), json!("Cents"))]);
        assert_eq!(
            decode("PitchEffect", &mut fields).unwrap_err(),
            "unsupported pitch type Cents; expected Percent, Octaves, Semitones"
        );
    }
}
