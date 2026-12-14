use serde_json::Value;

fn parameter(item: &Value) -> Option<&Value> {
    let parameter = item.get("VoiceParameter")?;
    let name = parameter.get("$type")?.as_str()?.split(',').next()?.trim();
    (name == "YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter").then_some(parameter)
}
pub(crate) fn speaker(item: &Value) -> Result<Option<u32>, String> {
    let Some(parameter) = parameter(item) else { return Ok(None) };
    let Some(style) = parameter.get("StyleID") else { return Ok(None) };
    let style = style.as_i64().ok_or("invalid VOICEVOX StyleID")?;
    if style == -1 { return Ok(None); }
    Ok(Some(u32::try_from(style).map_err(|_| "invalid VOICEVOX StyleID")?))
}

const PRONOUNCE_TYPE: &str = "YukkuriMovieMaker.Voice.VOICEVOXVoicePronounce";
const AUDIO_QUERY_TYPE: &str = "YukkuriMovieMaker.Voice.VOICEVOXAudioQuery";
const CUSTOM_PRONOUNCE_TYPE: &str = "YukkuriMovieMaker.Voice.CustomVoice.CustomVoicePronounce";

pub(crate) fn pronounce(item: &Value) -> Result<Option<Value>, String> {
    if parameter(item).is_none() { return Ok(None); }
    let Some(value) = item.get("Pronounce").filter(|value| !value.is_null()) else { return Ok(None); };
    let mut value = value.clone();
    let object = value.as_object_mut().ok_or("invalid VOICEVOX Pronounce")?;
    if let Some(ty) = object.remove("$type") {
        if valid_type(&ty, CUSTOM_PRONOUNCE_TYPE) { return Ok(None); }
        if !valid_type(&ty, PRONOUNCE_TYPE) { return Err("invalid VOICEVOX Pronounce type".into()); }
    }
    if let Some(query) = object.get_mut("AudioQuery").filter(|query| !query.is_null()) {
        let query = query.as_object_mut().ok_or("invalid VOICEVOX AudioQuery")?;
        if let Some(ty) = query.remove("$type") {
            if !valid_type(&ty, AUDIO_QUERY_TYPE) { return Err("invalid VOICEVOX AudioQuery type".into()); }
        }
    }
    validate_pronounce(&value)?;
    Ok(Some(value))
}

fn valid_type(value: &Value, expected: &str) -> bool {
    value.as_str().is_some_and(|value| value.split(',').next().is_some_and(|name| name.trim() == expected))
}

fn has_metadata(value: &Value) -> bool {
    match value {
        Value::Array(values) => values.iter().any(has_metadata),
        Value::Object(fields) => fields.iter().any(|(k,v)| k.starts_with('$') || has_metadata(v)),
        _ => false,
    }
}

pub(crate) fn validate_pronounce(value: &Value) -> Result<(), String> {
    let object = value.as_object().ok_or("invalid VOICEVOX Pronounce")?;
    for (key, field) in object {
        if key == "AudioQuery" && !field.is_null() {
            validate_query(field)?;
        } else if key.starts_with('$') || has_metadata(field)
            || (key == "LipSyncFrames" && !field.is_null() && !field.is_array()) {
            return Err("invalid VOICEVOX Pronounce metadata".into());
        }
    }
    Ok(())
}

pub(crate) fn validate_query(query: &Value) -> Result<(), String> {
    if has_metadata(query) { return Err("unexpected VOICEVOX AudioQuery metadata".into()); }
    for field in ["speedScale", "pitchScale", "intonationScale", "volumeScale", "prePhonemeLength",
        "postPhonemeLength", "pauseLengthScale", "pauseLength"] {
        if let Some(v) = query.get(field) {
            if field == "pauseLength" && v.is_null() { continue; }
            let value = v.as_f64().ok_or_else(|| format!("invalid VOICEVOX {field}"))?;
            if (field != "pitchScale" && value < 0.) || (field == "speedScale" && value == 0.) {
                return Err(format!("invalid VOICEVOX {field}"));
            }
        }
    }
    if query.get("outputSamplingRate").is_some_and(|v| !matches!(v.as_u64(), Some(1..=384000)))
        || query.get("outputStereo").is_some_and(|v| !v.is_boolean())
        || query.get("kana").is_some_and(|v| !v.is_null() && !v.is_string()) {
        return Err("invalid VOICEVOX output settings or kana".into());
    }
    for phrase in query["accent_phrases"].as_array().ok_or("invalid VOICEVOX accent_phrases")? {
        let moras = phrase["moras"].as_array().ok_or("invalid VOICEVOX moras")?;
        if !phrase["accent"].as_u64().is_some_and(|n| n > 0 && n <= moras.len() as u64)
            || phrase.get("is_interrogative").is_some_and(|v| !v.is_boolean()) {
            return Err("invalid VOICEVOX accent phrase".into());
        }
        for mora in moras.iter().chain(phrase.get("pause_mora").filter(|v| !v.is_null())) {
            let length = |v: &Value| v.as_f64().is_some_and(|n| n >= 0.);
            if !mora["text"].is_string() || !mora["vowel"].is_string() || !length(&mora["vowel_length"])
                || !length(&mora["pitch"]) || (!mora["consonant"].is_null() && !mora["consonant"].is_string())
                || (!mora["consonant_length"].is_null() && !length(&mora["consonant_length"])) {
                return Err("invalid VOICEVOX mora".into());
            }
        }
    }
    Ok(())
}


pub(crate) fn export_pronounce(value: &Value) -> Result<Value, String> {
    validate_pronounce(value)?;
    let mut result = serde_json::json!({"$type": format!("{PRONOUNCE_TYPE}, YukkuriMovieMaker")});
    for (key, field) in value.as_object().unwrap() {
        if key == "AudioQuery" && !field.is_null() {
            let mut query = serde_json::json!({"$type": format!("{AUDIO_QUERY_TYPE}, YukkuriMovieMaker")});
            query.as_object_mut().unwrap().extend(field.as_object().unwrap().clone());
            result[key] = query;
        } else {
            result[key] = field.clone();
        }
    }
    Ok(result)
}

pub(crate) fn reading(item: &Value, text: &str) -> Option<String> {
    parameter(item)?;
    let reading = item.get("Hatsuon")?.as_str()?.trim();
    if (reading == text && item["SVVM"]["CustomReading"] != true) || reading.is_empty() || reading.contains("://")
        || reading.starts_with(['/', '\\']) || reading.as_bytes().get(1) == Some(&b':') {
        return None;
    }
    let reading = reading.replace(['\r', '\n'], "");
    crate::document::valid_pronunciation_value(&reading).then_some(reading)
}

pub(crate) fn tuning(item: &Value) -> Result<crate::voice::VoiceTuning, String> {
    let Some(parameter) = parameter(item) else { return Ok(Default::default()); };
    let number = |key: &str| -> Result<Option<f32>, String> {
        parameter.get(key).map_or(Ok(None), |value| {
            let number = value.as_f64().ok_or_else(|| format!("invalid VOICEVOX {key}"))? as f32;
            if number.is_finite() {
                Ok(Some(number))
            } else {
                Err(format!("invalid VOICEVOX {key}"))
            }
        })
    };
    let percent = |key: &str| number(key).map(|value| value.map(|value| value / 100.0));
    let morphing_style_id = parameter.get("MorphingStyleID").map(|value| {
        let style = value.as_i64().ok_or("invalid VOICEVOX MorphingStyleID")?;
        i32::try_from(style)
            .ok()
            .filter(|style| *style >= -1)
            .ok_or("invalid VOICEVOX MorphingStyleID")
    }).transpose()?;
    let morphing_rate = number("MorphingRate")?;
    if morphing_rate.is_some_and(|rate| !(0.0..=100.0).contains(&rate)) {
        return Err("invalid VOICEVOX MorphingRate".into());
    }
    let pitch = number("Pitch")?.map(|value| (value - 100.0) / 100.0);
    let tuning = crate::voice::VoiceTuning {
        morphing_style_id,
        morphing_rate,
        speed: percent("Speed")?,
        pitch,
        intonation: percent("Intonation")?,
        // VOICEVOXVoiceParameter.ApplyTo does not set VOICEVOX volumeScale.
        volume: None,
        pre_phoneme_length: number("PrePhonemeLength")?,
        post_phoneme_length: number("PostPhonemeLength")?,
        pause_length_scale: percent("PauseLengthScale")?,
        additional_time: item.get("AdditionalTime").filter(|v| !v.is_null())
            .map(|v| v.as_f64().map(|s| s as f32).ok_or("invalid AdditionalTime")).transpose()?,
    };
    tuning.validate()?;
    Ok(tuning)
}

#[cfg(test)]
mod tests {
    use super::tuning;
    use crate::voice::VoiceTuning;
    use serde_json::json;

    #[test]
    fn ignores_recorded_voice_pronunciation_for_voicevox_items() {
        let item = json!({
            "VoiceParameter":{"$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker","StyleID":3},
            "Pronounce":{"$type":"YukkuriMovieMaker.Voice.CustomVoice.CustomVoicePronounce, YukkuriMovieMaker",
                "LipSyncFrames":[{"Frame":1,"Value":"a"}]}
        });
        assert_eq!(super::pronounce(&item).unwrap(), None);

        let unknown = json!({
            "VoiceParameter":{"$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker","StyleID":3},
            "Pronounce":{"$type":"Other.Pronounce, Other","LipSyncFrames":[]}
        });
        assert!(super::pronounce(&unknown).is_err());
    }

    #[test]
    fn pronunciation_roundtrip_preserves_moras_and_rejects_nested_metadata() {
        let mut saved = json!({"AudioQuery":{"accent_phrases":[{"accent":1,"is_interrogative":true,
            "moras":[{"text":"ア","vowel":"a","vowel_length":0.2,"pitch":5.7,"consonant":null,"consonant_length":null}],
            "pause_mora":{"text":"、","vowel":"pau","vowel_length":0.1,"pitch":0.0}}],
            "pauseLength":null,"outputSamplingRate":24000,"kana":"ア'？"},"LipSyncFrames":[]});
        let mut item = json!({"VoiceParameter":{"$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker"},
            "Pronounce": super::export_pronounce(&saved).unwrap()});
        assert_eq!(super::pronounce(&item).unwrap().as_ref(), Some(&saved));
        item["Pronounce"]["AudioQuery"]["accent_phrases"][0]["moras"][0]["$type"] = "Other, Other".into();
        assert!(super::pronounce(&item).is_err());
        saved["AudioQuery"]["accent_phrases"][0]["accent"] = 2.into();
        assert!(super::export_pronounce(&saved).is_err());
    }

    #[test]
    fn maps_ymm4_voicevox_percentages_to_audio_query_scales() {
        let actual = tuning(&json!({
            "VoiceParameter": {
                "$type": "YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker",
                "Speed": 125,
                "Pitch": 110.0,
                "Intonation": 80.0,
                "Volume": 50.0,
                "PrePhonemeLength": 0.25,
                "PostPhonemeLength": 0.35,
                "PauseLengthScale": 75.0
            }
        })).unwrap();
        assert_eq!(actual, VoiceTuning {
            speed: Some(1.25),
            pitch: Some(0.1),
            intonation: Some(0.8),
            volume: None,
            pre_phoneme_length: Some(0.25),
            post_phoneme_length: Some(0.35),
            pause_length_scale: Some(0.75),
            additional_time: None,
            morphing_style_id: None,
            morphing_rate: None,
        });
    }

    #[test]
    fn ignores_non_voicevox_and_missing_parameters() {
        let mut item = json!({"VoiceParameter":{"$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter"},"Hatsuon":"ズンダ'モン"});
        assert_eq!(super::reading(&item, "ずんだもん").as_deref(), Some("ズンダ'モン"));
        item["Hatsuon"] = json!(r"C:\voice.wav");
        assert_eq!(super::reading(&item, "音声"), None);
        assert_eq!(tuning(&json!({})).unwrap(), VoiceTuning::default());
        assert_eq!(tuning(&json!({"VoiceParameter":{"$type":"OtherVoiceParameter","Speed":150}})).unwrap(), VoiceTuning::default());
    }

    #[test]
    fn maps_only_concrete_voicevox_styles() {
        let mut item = json!({"VoiceParameter":{
            "$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker","StyleID":3
        }});
        assert_eq!(super::speaker(&item).unwrap(), Some(3));
        item["VoiceParameter"]["StyleID"] = json!(-1);
        assert_eq!(super::speaker(&item).unwrap(), None);
    }

    #[test]
    fn imports_explicit_morphing_style_and_zero_rate() {
        let tuning = tuning(&json!({"VoiceParameter":{
            "$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker",
            "MorphingStyleID":-1, "MorphingRate":0
        }})).unwrap();
        assert_eq!(tuning.morphing_style_id, Some(-1));
        assert_eq!(tuning.morphing_rate, Some(0.0));
    }

    #[test]
    fn rejects_invalid_morphing_values() {
        for mut parameter in [
            json!({"MorphingStyleID":"1"}),
            json!({"MorphingStyleID":-2}),
            json!({"MorphingStyleID":1.5}),
            json!({"MorphingRate":"50"}),
            json!({"MorphingRate":-0.1}),
            json!({"MorphingRate":100.1}),
        ] {
            let mut item = json!({"VoiceParameter":{
                "$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker"
            }});
            item["VoiceParameter"].as_object_mut().unwrap().append(
                parameter.as_object_mut().unwrap(),
            );
            assert!(tuning(&item).is_err());
        }
    }

    #[test]
    fn rejects_invalid_voicevox_values() {
        for speed in [json!("fast"), json!(201)] {
            assert!(tuning(&json!({"VoiceParameter":{
                "$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker","Speed":speed
            }})).is_err());
        }
    }
}
