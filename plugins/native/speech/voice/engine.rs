use super::Engine;
use std::env;

pub(super) trait Endpoint {
    fn base_url(self) -> Result<String, String>;
}

impl Endpoint for Engine {
    // Never take the destination from a project or MCP input: it receives the script.
    fn base_url(self) -> Result<String, String> {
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
