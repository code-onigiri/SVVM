use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    #[default]
    Voicevox,
    Nemo,
    AivisSpeech,
    Sharevox,
    Coeiroink,
    #[serde(rename = "style_bert_vits2")]
    StyleBertVits2,
    Irodori,
    Plugin,
}

impl Engine {
    pub const ALL: [Self; 8] = [Self::Voicevox, Self::Nemo, Self::AivisSpeech, Self::Sharevox,
        Self::Coeiroink, Self::StyleBertVits2, Self::Irodori, Self::Plugin];

    pub fn label(self) -> &'static str {
        match self {
            Self::Voicevox => "VOICEVOX",
            Self::Nemo => "VOICEVOX Nemo",
            Self::AivisSpeech => "AivisSpeech",
            Self::Sharevox => "SHAREVOX",
            Self::Coeiroink => "COEIROINK",
            Self::StyleBertVits2 => "Style-Bert-VITS2",
            Self::Irodori => "Irodori-TTS",
            Self::Plugin => "プラグイン音声",
        }
    }

    pub fn is_voicevox_api(self) -> bool {
        matches!(self, Self::Voicevox | Self::Nemo | Self::AivisSpeech | Self::Sharevox)
    }

}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub engine: Engine,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub voice: String,
}

impl Source {
    pub const VOICEVOX: Self = Self { engine: Engine::Voicevox, model: String::new(), voice: String::new() };

    pub fn is_default(&self) -> bool { self == &Self::VOICEVOX }

    pub fn validate(&self) -> Result<(), String> {
        if [&self.model, &self.voice].iter().any(|s| s.chars().any(char::is_control) || s.trim() != s.as_str()) {
            return Err("モデル・話者に制御文字や前後の空白は使えません。".into());
        }
        match self.engine {
            Engine::StyleBertVits2 if !self.model.is_empty() && self.model.parse::<u32>().is_err() =>
                Err("Style-Bert-VITS2 のモデルIDは0以上の整数です。".into()),
            Engine::Irodori if !self.voice.is_empty() && !safe_voice_id(&self.voice) =>
                Err("Irodori-TTS の音声名には英数字と _ - のみ使用できます。".into()),
            Engine::Irodori if !self.model.is_empty() && !matches!(self.voice.as_str(), "" | "none") =>
                Err("Irodori-TTS の登録音声と声質の説明は同時に指定できません。".into()),
            Engine::Irodori | Engine::StyleBertVits2 => Ok(()),
            Engine::Plugin if crate::plugin::valid_id(&self.model) && !self.voice.is_empty() => Ok(()),
            Engine::Plugin => Err("プラグインIDと話者IDを指定してください。".into()),
            Engine::Coeiroink if self.model.is_empty() => Ok(()),
            _ if self.model.is_empty() && self.voice.is_empty() => Ok(()),
            _ => Err(format!("{} のモデルまたは話者指定が不正です。", self.engine.label())),
        }
    }
}

pub fn safe_voice_id(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoiceTuning {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pitch: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intonation: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_phoneme_length: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_phoneme_length: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_length_scale: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_time: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub morphing_style_id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub morphing_rate: Option<f32>,
}

impl VoiceTuning {
    pub fn with_defaults(self, defaults: Self) -> Self {
        Self {
            speed: self.speed.or(defaults.speed),
            pitch: self.pitch.or(defaults.pitch),
            intonation: self.intonation.or(defaults.intonation),
            volume: self.volume.or(defaults.volume),
            pre_phoneme_length: self.pre_phoneme_length.or(defaults.pre_phoneme_length),
            post_phoneme_length: self.post_phoneme_length.or(defaults.post_phoneme_length),
            pause_length_scale: self.pause_length_scale.or(defaults.pause_length_scale),
            additional_time: self.additional_time.or(defaults.additional_time),
            morphing_style_id: self.morphing_style_id.or(defaults.morphing_style_id),
            morphing_rate: self.morphing_rate.or(defaults.morphing_rate),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.morphing_style_id.is_some_and(|id| id < -1) {
            return Err("morphing_style_id must be -1 or a nonnegative style ID".into());
        }
        for (name, value, min, max) in [
            ("speed", self.speed, 0.5, 2.0),
            ("pitch", self.pitch, -0.15, 0.15),
            ("intonation", self.intonation, 0.0, 2.0),
            ("volume", self.volume, 0.0, 2.0),
            ("pre_phoneme_length", self.pre_phoneme_length, 0.0, 1.5),
            ("post_phoneme_length", self.post_phoneme_length, 0.0, 1.5),
            ("pause_length_scale", self.pause_length_scale, 0.0, 100.0),
            ("additional_time", self.additional_time, -100_000.0, 100_000.0),
            ("morphing_rate", self.morphing_rate, 0.0, 100.0),
        ] {
            if let Some(value) = value {
                if !value.is_finite() || !(min..=max).contains(&value) {
                    return Err(format!("{name} must be between {min} and {max}"));
                }
            }
        }
        Ok(())
    }
}

fn has_metadata(value: &Value) -> bool {
    match value {
        Value::Array(values) => values.iter().any(has_metadata),
        Value::Object(fields) => fields.iter().any(|(k,v)| k.starts_with('$') || has_metadata(v)),
        _ => false,
    }
}

pub fn validate_pronounce(value: &Value) -> Result<(), String> {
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

pub fn validate_query(query: &Value) -> Result<(), String> {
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

#[cfg(test)]
mod tests {
    use super::{Engine, Source};

    #[test]
    fn plugin_source_requires_id_and_speaker() {
        assert!(Source { engine: Engine::Plugin, model: "org.example.voice".into(), voice: "v1".into() }.validate().is_ok());
        assert!(Source { engine: Engine::Plugin, model: String::new(), voice: "v1".into() }.validate().is_err());
        assert!(Source { engine: Engine::Plugin, model: "org.example.voice".into(), voice: String::new() }.validate().is_err());
    }
}
