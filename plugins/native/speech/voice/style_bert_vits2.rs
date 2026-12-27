use super::{form_encode, get_json, request_wav, Engine, Source, Speaker, Style, VoiceTuning};
use serde_json::Value;
use std::path::Path;


pub(super) fn speakers(base: &str) -> Result<Vec<Speaker>, String> {
    let info = get_json(&format!("{base}/models/info"))?;
    let models = info
        .as_object()
        .ok_or_else(|| "Style-Bert-VITS2 /models/info response was not an object".to_owned())?;
    let mut ids = models
        .keys()
        .map(|key| key.parse::<u32>().map_err(|_| format!("Invalid Style-Bert-VITS2 model ID: {key:?}")))
        .collect::<Result<Vec<_>, _>>()?;
    ids.sort_unstable();

    let mut result = Vec::new();
    for id in ids {
        let model = models.get(&id.to_string())
            .and_then(Value::as_object)
            .ok_or_else(|| format!("Style-Bert-VITS2 model {id} was not an object"))?;
        let speakers = mapping(model.get("spk2id"), "spk2id", id)?;
        let styles: Vec<_> = mapping(model.get("style2id"), "style2id", id)?
            .into_iter().map(|(name, id)| Style { id, name, r#type: None }).collect();
        if styles.is_empty() { continue; }
        let model_name = model
            .get("model_path")
            .and_then(Value::as_str)
            .and_then(|path| Path::new(path).parent()?.file_name())
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("model {id}"));
        for (voice, _) in speakers {
            result.push(Speaker {
                name: format!("{model_name} / {voice}"),
                styles: styles.clone(),
                source: Source {
                    engine: Engine::StyleBertVits2,
                    model: id.to_string(),
                    voice,
                },
            });
        }
    }
    if result.is_empty() {
        return Err("Style-Bert-VITS2 returned no models or speakers".into());
    }
    Ok(result)
}

fn mapping(value: Option<&Value>, field: &str, model: u32) -> Result<Vec<(String, u32)>, String> {
    let object = value
        .and_then(Value::as_object)
        .ok_or_else(|| format!("Style-Bert-VITS2 model {model} has invalid {field}"))?;
    let mut result = object
        .iter()
        .map(|(name, id)| {
            let id = id
                .as_u64()
                .and_then(|id| u32::try_from(id).ok())
                .ok_or_else(|| format!("Style-Bert-VITS2 model {model} has invalid {field} ID"))?;
            Ok((name.clone(), id))
        })
        .collect::<Result<Vec<_>, String>>()?;
    result.sort_by_key(|(_, id)| *id);
    Ok(result)
}

pub(super) fn synthesize(
    base: &str,
    source: &Source,
    style: u32,
    text: &str,
    tuning: VoiceTuning,
    output: &Path,
) -> Result<(), String> {
    if tuning.pitch.is_some_and(|v| v != 0.) || tuning.volume.is_some_and(|v| v != 1.)
        || tuning.pre_phoneme_length.is_some() || tuning.post_phoneme_length.is_some()
        || tuning.pause_length_scale.is_some_and(|v| v != 1.)
    {
        return Err("Style-Bert-VITS2 の調声は話速・抑揚（スタイルの強さ）・余韻のみ指定できます。".into());
    }
    let model_id = if source.model.is_empty() { 0 } else {
        source.model.parse::<u32>().map_err(|_| "Invalid Style-Bert-VITS2 model ID")?
    };
    let info = get_json(&format!("{base}/models/info"))?;
    let model = info
        .get(model_id.to_string().as_str())
        .and_then(Value::as_object)
        .ok_or_else(|| format!("Style-Bert-VITS2 model {model_id} not found"))?;
    let speakers = mapping(model.get("spk2id"), "spk2id", model_id)?;
    let speaker_id = if source.voice.is_empty() {
        if !speakers.iter().any(|(_, id)| *id == 0) {
            return Err(format!("Style-Bert-VITS2 speaker ID 0 not found in model {model_id}"));
        }
        0
    } else {
        speakers
            .iter()
            .find(|(name, _)| name == &source.voice)
            .map(|(_, id)| *id)
            .ok_or_else(|| format!("Style-Bert-VITS2 speaker {:?} not found", source.voice))?
    };
    let styles = mapping(model.get("style2id"), "style2id", model_id)?;
    let style_name = styles
        .iter()
        .find(|(_, id)| *id == style)
        .map(|(name, _)| name.as_str())
        .ok_or_else(|| format!("Style-Bert-VITS2 style {style} not found for model {model_id}"))?;

    let mut url = format!(
        "{base}/voice?text={}&model_id={model_id}&speaker_id={speaker_id}&style={}",
        form_encode(text),
        form_encode(style_name),
    );
    if let Some(speed) = tuning.speed {
        url.push_str(&format!("&length={}", 1.0 / speed));
    }
    if let Some(weight) = tuning.intonation {
        url.push_str(&format!("&style_weight={weight}"));
    }
    request_wav(&url, None, output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_rejects_non_numeric_ids_but_orders_numeric_ones() {
        let value = serde_json::json!({"spk2id":{"B":2,"A":0}});
        assert_eq!(mapping(value.get("spk2id"), "spk2id", 0).unwrap(), [("A".into(), 0), ("B".into(), 2)]);
        let invalid = serde_json::json!({"style2id":{"bad":"one"}});
        assert!(mapping(invalid.get("style2id"), "style2id", 1).is_err());
    }
}
