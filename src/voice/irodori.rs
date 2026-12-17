use super::{Engine, Source, Speaker, Style, VoiceTuning, get_json, request_wav};
use serde_json::{Value, json};
use std::path::Path;

const DEFAULT_VOICE: &str = "none";

pub(super) fn speakers(base: &str) -> Result<Vec<Speaker>, String> {
    let catalog = get_json(&format!("{base}/v1/audio/voices"))?;
    let voices = catalog
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "Irodori voice catalog has an unexpected schema; expected { object: \"list\", data: [...] } from GET /v1/audio/voices.".to_owned())?;

    let speakers: Vec<_> = voices
        .iter()
        .filter_map(|voice| {
            let name = voice.get("id")?.as_str()?;
            safe_voice_id(name).then(|| Speaker {
                name: name.to_owned(),
                styles: vec![Style { id: 0, name: "Default".to_owned(), r#type: None }],
                source: Source { engine: Engine::Irodori, model: String::new(), voice: name.to_owned() },
            })
        })
        .collect();
    if speakers.is_empty() {
        return Err("サーバーの voices/ に音声を登録するか、音声名 none と声質の説明を指定してください。".into());
    }
    Ok(speakers)
}

pub(super) fn synthesize(
    base: &str,
    source: &Source,
    style: u32,
    text: &str,
    tuning: VoiceTuning,
    output: &Path,
) -> Result<(), String> {
    if style != 0 {
        return Err(format!("Irodori has only style ID 0; received {style}."));
    }
    if tuning.pitch.is_some_and(|v| v != 0.) || tuning.intonation.is_some_and(|v| v != 1.)
        || tuning.volume.is_some_and(|v| v != 1.) || tuning.pause_length_scale.is_some_and(|v| v != 1.)
        || tuning.pre_phoneme_length.is_some() || tuning.post_phoneme_length.is_some()
    {
        return Err("Irodori-TTS の調声は話速と余韻のみ指定できます。".into());
    }
    let mut request = json!({
        "model": "irodori-tts",
        "input": text,
        "voice": if source.voice.is_empty() { DEFAULT_VOICE } else { &source.voice },
        "speed": tuning.speed.unwrap_or(1.0),
        "response_format": "wav",
    });
    if !source.model.is_empty() {
        request["irodori"]["voice_caption"] = json!(source.model);
    }
    request_wav(
        &format!("{base}/v1/audio/speech"),
        Some(&request.to_string()),
        output,
    )
}

pub(super) fn safe_voice_id(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::safe_voice_id;

    #[test]
    fn rejects_paths_and_urls_as_voice_ids() {
        assert!(safe_voice_id("registered-voice_1"));
        assert!(!safe_voice_id("../voice.wav"));
        assert!(!safe_voice_id("https://example.test/voice"));
    }
}
