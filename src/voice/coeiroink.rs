use super::{Engine, Source, Speaker, Style, VoiceTuning, get_json, request_wav};
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiSpeaker {
    speaker_name: String,
    speaker_uuid: String,
    styles: Vec<ApiStyle>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiStyle {
    style_name: String,
    style_id: u32,
    #[serde(default)]
    style_type: Option<String>,
}

pub(super) fn speakers(base: &str) -> Result<Vec<Speaker>, String> {
    let response = get_json(&format!("{base}/v1/speakers"))?;
    let api_speakers: Vec<ApiSpeaker> = serde_json::from_value(response)
        .map_err(|error| format!("Invalid COEIROINK speakers response: {error}"))?;
    Ok(api_speakers
        .into_iter()
        .map(|speaker| Speaker {
            name: speaker.speaker_name,
            styles: speaker
                .styles
                .into_iter()
                .map(|style| Style {
                    id: style.style_id,
                    name: style.style_name,
                    r#type: style.style_type,
                })
                .collect(),
            source: Source {
                engine: Engine::Coeiroink,
                model: String::new(),
                voice: speaker.speaker_uuid,
            },
        })
        .collect())
}

pub(super) fn synthesize(
    base: &str,
    source: &Source,
    style: u32,
    text: &str,
    tuning: VoiceTuning,
    output: &Path,
) -> Result<(), String> {
    if tuning.pause_length_scale.is_some_and(|v| v != 1.) {
        return Err("COEIROINK では間の倍率を指定できません。".into());
    }
    let resolved;
    let speaker_uuid = if source.voice.is_empty() {
        resolved = speakers(base)?
            .into_iter()
            .find(|speaker| speaker.styles.iter().any(|candidate| candidate.id == style))
            .map(|speaker| speaker.source.voice)
            .ok_or_else(|| format!("COEIROINK style {style} was not found."))?;
        &resolved
    } else {
        &source.voice
    };
    let body = serde_json::json!({
        "speakerUuid": speaker_uuid,
        "styleId": style,
        "text": text,
        "speedScale": tuning.speed.unwrap_or(1.0),
        "pitchScale": tuning.pitch.unwrap_or(0.0),
        "intonationScale": tuning.intonation.unwrap_or(1.0),
        "volumeScale": tuning.volume.unwrap_or(1.0),
        "prePhonemeLength": tuning.pre_phoneme_length.unwrap_or(0.1),
        "postPhonemeLength": tuning.post_phoneme_length.unwrap_or(0.1),
        "outputSamplingRate": 44100,
        "sampledIntervalValue": 0,
        "adjustedF0": [],
        "processingAlgorithm": "coeiroink",
        "prosodyDetail": [],
    })
    .to_string();
    request_wav(&format!("{base}/v1/synthesis"), Some(&body), output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_speakers_without_optional_style_type() {
        let response = serde_json::json!([{
            "speakerName": "つくよみちゃん",
            "speakerUuid": "3c37646f-3881-5374-2a83-149267990abc",
            "styles": [{ "styleName": "れいせい", "styleId": 0 }]
        }]);
        let speaker: ApiSpeaker = serde_json::from_value(response[0].clone()).unwrap();
        assert_eq!(speaker.speaker_name, "つくよみちゃん");
        assert_eq!(speaker.speaker_uuid, "3c37646f-3881-5374-2a83-149267990abc");
        assert_eq!(speaker.styles[0].style_type, None);
    }
}
