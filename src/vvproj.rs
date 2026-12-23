use crate::document::{self, ClipKind, Project, TrackKind, VoiceLine, VoiceProfile};
use crate::voice::{self, Source, VoiceTuning};
use serde_json::Value;
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Origin {
    key: String,
    external: String,
    local: String,
}

fn digest(value: impl serde::Serialize) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(&value).map_err(|e| e.to_string())?)))
}

pub(crate) fn import(input: &Path, assets: &Path, previous: Option<Project>, aivis: bool) -> Result<Project, String> {
    let source = if aivis { Source { engine: voice::Engine::AivisSpeech, ..Default::default() } } else { Source::VOICEVOX };
    let engine = source.engine.label();
    let text = fs::read_to_string(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let root: Value = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text))
        .map_err(|e| format!("{}: malformed VVPROJ JSON: {e}", input.display()))?;
    let talk = root.get("talk").unwrap_or(&root);
    let keys = talk.get("audioKeys").and_then(Value::as_array)
        .ok_or("VVPROJ has no audioKeys array")?;
    let items = talk.get("audioItems").and_then(Value::as_object)
        .ok_or("VVPROJ has no audioItems object")?;

    let mut parsed = Vec::with_capacity(keys.len());
    let mut profiles = BTreeMap::new();
    let mut seen = std::collections::HashSet::new();
    let mut prior = BTreeMap::new();
    if let Some(project) = &previous {
        for clip in project.tracks.iter().flat_map(|t| &t.clips) {
            if let Some(origin) = &clip.imported_line {
                let voice = clip.voice.as_ref().ok_or("missing linked voice")?;
                if voice.source != source { return Err(format!("音声エンジンが異なります: {engine}")); }
                if prior.insert(origin.key.clone(), (clip.id, origin.clone(), digest(voice)?)).is_some() {
                    return Err(format!("ambiguous audio key {}", origin.key));
                }
            }
        }
        if prior.is_empty() { return Err("No VVPROJ links in this project".into()); }
    }
    for (order, key) in keys.iter().enumerate() {
        let id = key.as_str().ok_or_else(|| format!("audioKeys[{order}] must be a string"))?;
        let item = items.get(id).ok_or_else(|| format!("audioItems has no item {id:?}"))?;
        if !seen.insert(id) { return Err(format!("duplicate audio key: {id}")); }
        let text = item.get("text").and_then(Value::as_str)
            .ok_or_else(|| format!("audio item {id:?} has no text"))?;
        let external = digest(item)?;
        let linked = if previous.is_some() {
            let (clip_id, origin, local) = prior.remove(id).ok_or_else(|| format!("追加候補: {id}。新規変換で内容を確認してください。"))?;
            if external == origin.external { continue; }
            if local != origin.local { return Err(format!("調声の競合: {id}（クリップ {clip_id}）")); }
            Some(clip_id)
        } else { None };
        let (speaker, query, tuning) = saved_voice(item, source.engine)
            .map_err(|e| format!("audio item {id:?}: {e}"))?;
        let character = format!("{engine} {speaker}");
        profiles.insert(character.clone(), if aivis {
            VoiceProfile::Configured { source: source.clone(), style: speaker, tuning: Default::default(), portrait: None, defaults: None }
        } else { VoiceProfile::Style(speaker) });
        parsed.push((text.to_owned(), speaker, query, character, tuning, linked, id, external));
    }
    if !prior.is_empty() { return Err(format!("削除候補: {:?}。元のプロジェクトは変更していません。", prior.keys())); }
    if keys.is_empty() { return Err("VVPROJ contains no audio items".into()); }
    let updating = previous.is_some();
    let mut project = previous.unwrap_or_else(|| {
        let mut project = crate::empty_timeline(input.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            [1920, 1080], [30, 1], 0xff000000, 48000);
        project.tracks.clear();
        project
    });
    for (name, profile) in profiles { project.voice_characters.entry(name).or_insert(profile); }
    let mut audio = Vec::with_capacity(parsed.len());
    let mut captions = Vec::with_capacity(parsed.len());
    let mut frame = 0u64;
    for (index, (text, speaker, query, character, tuning, linked, key, external)) in parsed.into_iter().enumerate() {
        let wav = assets.join(format!("voice-{index:04}.wav"));
        let result = voice::synthesize(&source, &text, false, speaker, tuning,
            &wav, false, query.as_ref())?;
        let duration = voice::duration_frames(&wav, project.frame_rate_num, project.frame_rate_den)?.max(1);
        let id = 2 * index as u64 + 1;
        let mut clip = document::clip(id, &text, frame, duration, ClipKind::Audio);
        clip.group_id = Some(id);
        clip.source = Some(wav.to_string_lossy().into_owned());
        clip.voice = Some(VoiceLine {
            source: source.clone(), character, text: text.clone(), spoken_text: text.clone(),
            custom_reading: false, timed_duration: None, custom_tuning: tuning,
            speaker, custom_style: true, tuning: Some(tuning), pronounce: result.pronounce,
        });
        let origin = Box::new(Origin { key: key.to_owned(), external, local: digest(&clip.voice)? });
        let mut caption = document::clip(id + 1, text, frame, duration, ClipKind::Text);
        caption.group_id = Some(id);
        if let Some(voice_id) = linked {
            let old = project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == voice_id).ok_or("missing audio")?;
            let (_, prior_caption) = crate::regenerate::editor_pair(&project, old).ok_or("locked or unpaired dialogue")?;
            if prior_caption.name != old.voice.as_ref().unwrap().text {
                caption.name.clone_from(&prior_caption.name);
            }
            let generated = vec![document::track(1, "音声", TrackKind::Audio, vec![clip]),
                document::track(2, "字幕", TrackKind::Text, vec![caption])];
            let mut command = crate::regenerate::replacement(&project, voice_id, generated, true)?;
            if let document::EditCommand::ReplaceClips { insert, .. } = &mut command {
                insert.iter_mut().find(|(_, c)| c.id == voice_id).ok_or("missing replacement")?.1.imported_line = Some(origin);
            }
            project.execute(command)?;
            continue;
        }
        clip.imported_line = Some(origin);
        audio.push(clip);
        captions.push(caption);
        frame = frame.checked_add(duration).ok_or("VVPROJ timeline frame overflow")?;
    }
    if updating { return Ok(project); }
    project.tracks.push(document::track(2, "字幕", TrackKind::Text, captions));
    project.tracks.push(document::track(1, engine, TrackKind::Audio, audio));
    Ok(project)
}

// Aivis-Project/AivisSpeech: src/domain/project/schema.ts (talk.audioItems).
const AIVIS_ENGINE: &str = "1b4a5014-d9fd-11ee-b97d-83c170a68ed3";

fn saved_voice(item: &Value, engine: voice::Engine) -> Result<(u32, Option<Value>, VoiceTuning), String> {
    let aivis = engine == voice::Engine::AivisSpeech;
    let voice = &item["voice"];
    if aivis {
        let id = voice["engineId"].as_str().ok_or("missing voice.engineId")?;
        if id != AIVIS_ENGINE {
            return Err(format!("unsupported AivisSpeech engineId: {id}"));
        }
        if !voice["speakerId"].is_string() { return Err("missing voice.speakerId".into()); }
        if !item["morphingInfo"].is_null() { return Err("AivisSpeech morphingInfo is unsupported".into()); }
    }
    let speaker = voice["styleId"].as_u64()
        .or_else(|| if aivis { None } else { item["speaker"].as_u64() })
        .and_then(|id| u32::try_from(id).ok())
        .ok_or("no valid voice.styleId")?;
    if aivis && item.get("query").is_none() {
        return Ok((speaker, None, VoiceTuning::default()));
    }
    let mut query = item.get("query").filter(|v| v.is_object()).cloned()
        .ok_or("no saved query object")?;
    if query["outputSamplingRate"] == "engineDefault" {
        // The engines publish different defaults in engine_manifest.json.
        query["outputSamplingRate"] = if aivis { 44100 } else { 24000 }.into();
    }
    normalize_query(&mut query);
    voice::validate_compatible_query(engine, &query)?;
    let tuning = tuning_from_query(&query)?;
    Ok((speaker, Some(query), tuning))
}

fn tuning_from_query(query: &Value) -> Result<VoiceTuning, String> {
    if !query["pauseLength"].is_null() { return Err("fixed pauseLength is unsupported".into()); }
    let field = |key: &str| query[key].as_f64().map(|n| n as f32);
    let tuning = VoiceTuning {
        speed: field("speedScale"), pitch: field("pitchScale"), intonation: field("intonationScale"),
        volume: field("volumeScale"), pre_phoneme_length: field("prePhonemeLength"),
        post_phoneme_length: field("postPhonemeLength"), pause_length_scale: field("pauseLengthScale"),
        ..Default::default()
    };
    tuning.validate()?;
    Ok(tuning)
}

// The editor persists camelCase names; the engine uses snake_case inside accent phrases.
fn normalize_query(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (editor, engine) in [("accentPhrases", "accent_phrases"), ("pauseMora", "pause_mora"),
                ("isInterrogative", "is_interrogative"), ("consonantLength", "consonant_length"), ("vowelLength", "vowel_length")] {
                if let Some(field) = map.remove(editor) { map.insert(engine.into(), field); }
            }
            map.values_mut().for_each(normalize_query);
        }
        Value::Array(items) => items.iter_mut().for_each(normalize_query),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_query_keeps_speed_and_mora_timings() {
        let mut q = serde_json::json!({"speedScale":1.3,"accentPhrases":[{"accent":1,"moras":[
            {"text":"ア","vowel":"a","vowelLength":0.18,"pitch":5.0}]}]});
        normalize_query(&mut q);
        crate::ymmp_voice::validate_query(&q).unwrap();
        assert_eq!(tuning_from_query(&q).unwrap().speed, Some(1.3));
        assert_eq!(q["accent_phrases"][0]["moras"][0]["vowel_length"], 0.18);
    }

    #[test]
    fn aisp_saved_pronunciation_survives_engine_mapping_and_retuning() {
        let project: Value = serde_json::from_str(r#"{
            "appVersion":"1.1.0",
            "talk":{"audioKeys":["a"],"audioItems":{"a":{
                "text":"蚊？",
                "voice":{"engineId":"1b4a5014-d9fd-11ee-b97d-83c170a68ed3",
                    "speakerId":"8887533f-86e8-401d-8c03-3e0605c6d637","styleId":888753760},
                "query":{"accentPhrases":[{"accent":1,"isInterrogative":false,"moras":[
                    {"text":"カ","consonant":"k","consonantLength":0,"vowel":"a","vowelLength":0,"pitch":0},
                    {"text":"?","vowel":"pau","vowelLength":0,"pitch":0}]}],
                    "kana":"蚊？","speedScale":1.25,"pitchScale":0.05,"intonationScale":1.5,
                    "tempoDynamicsScale":0.7,"volumeScale":0.75,"pauseLengthScale":1.25,
                    "prePhonemeLength":0.25,"postPhonemeLength":0.5,
                    "outputSamplingRate":"engineDefault","outputStereo":true}
            }}},
            "song":{"tpqn":480,"tempos":[],"timeSignatures":[],"tracks":{},"trackOrder":[]}
        }"#).unwrap();
        let talk = &project["talk"];
        let mut item = talk["audioItems"][talk["audioKeys"][0].as_str().unwrap()].clone();
        let engine = voice::Engine::AivisSpeech;
        let (speaker, query, mut tuning) = saved_voice(&item, engine).unwrap();
        assert_eq!(speaker, 888753760);
        assert_eq!(tuning.speed, Some(1.25));
        tuning.speed = Some(1.5);
        let body = voice::compatible_query(engine, "", "蚊？", false, speaker, tuning, query.as_ref()).unwrap();
        assert_eq!(body["speedScale"], 1.5);
        assert_eq!(body["tempoDynamicsScale"], 0.7);
        assert_eq!(body["kana"], "蚊？");
        assert_eq!(body["outputSamplingRate"], 44100);
        assert_eq!(body["outputStereo"], true);
        assert_eq!(body["accent_phrases"], serde_json::json!([{
            "accent":1,"is_interrogative":false,"moras":[
                {"text":"カ","consonant":"k","consonant_length":0,"vowel":"a","vowel_length":0,"pitch":0},
                {"text":"?","vowel":"pau","vowel_length":0,"pitch":0}]
        }]));
        crate::ymmp_voice::validate_pronounce(&serde_json::json!({"AudioQuery":body})).unwrap();
        item["query"]["tempoDynamicsScale"] = "fast".into();
        assert!(saved_voice(&item, engine).unwrap_err().contains("tempoDynamicsScale"));
        item["voice"]["engineId"] = "other".into();
        assert!(saved_voice(&item, engine).unwrap_err().contains("engineId"));
    }

    #[test]
    fn validates_ordered_items_before_synthesis() {
        let path = std::env::temp_dir().join(format!("svvm-{}.vvproj", std::process::id()));
        fs::write(&path, r#"{"talk":{"audioKeys":["b","a"],"audioItems":{"a":{},"b":{}}}}"#).unwrap();
        for aivis in [false, true] {
            assert!(import(&path, Path::new("unused.svvm"), None, aivis).unwrap_err().contains("no text"));
        }
        fs::remove_file(path).ok();
    }
}
