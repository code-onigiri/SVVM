use serde::{Deserialize, Serialize};
use std::env;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Engine {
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

    // Never take the destination from a project or MCP input: it receives the script.
    pub(super) fn base_url(self) -> Result<String, String> {
        let (key, port) = match self {
            Self::Voicevox => ("SVVM_VOICEVOX_URL", 50021),
            Self::Nemo => ("SVVM_NEMO_URL", 50121),
            Self::AivisSpeech => ("SVVM_AIVIS_SPEECH_URL", 10101),
            Self::Sharevox => ("SVVM_SHAREVOX_URL", 50025),
            Self::Coeiroink => ("SVVM_COEIROINK_URL", 50032),
            Self::StyleBertVits2 => ("SVVM_STYLE_BERT_VITS2_URL", 5000),
            Self::Irodori => ("SVVM_IRODORI_URL", 8088),
            Self::Plugin => return Err("プラグイン音声に接続先URLはありません".into()),
        };
        match env::var(key) {
            Ok(url) => super::validate_base_url(&url).map_err(|e| format!("{key} {e}")),
            Err(env::VarError::NotPresent) => Ok(format!("http://127.0.0.1:{port}")),
            Err(env::VarError::NotUnicode(_)) => Err(format!("{key} must be valid UTF-8")),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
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
            Engine::Irodori if !self.voice.is_empty() && !super::irodori::safe_voice_id(&self.voice) =>
                Err("Irodori-TTS の音声名には英数字と _ - のみ使用できます。".into()),
            Engine::Irodori if !self.model.is_empty() && !matches!(self.voice.as_str(), "" | "none") =>
                Err("Irodori-TTS の登録音声と声質の説明は同時に指定できません。".into()),
            Engine::Irodori | Engine::StyleBertVits2 => Ok(()),
            Engine::Plugin if crate::plugins::valid_id(&self.model) && !self.voice.is_empty() => Ok(()),
            Engine::Plugin => Err("プラグインIDと話者IDを指定してください。".into()),
            Engine::Coeiroink if self.model.is_empty() => Ok(()),
            _ if self.model.is_empty() && self.voice.is_empty() => Ok(()),
            _ => Err(format!("{} のモデルまたは話者指定が不正です。", self.engine.label())),
        }
    }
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
