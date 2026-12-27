use crate::document::Clip;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    path::Path,
};

pub(super) const ITEM_TYPE: &str = "YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker";
const PARAMETER_TYPE: &str = "YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker";
const TACHIE_TYPE: &str = "YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.SimpleTachiePlugin, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie";
const TACHIE_CHARACTER_PARAMETER: &str = "YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.CharacterParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie";

pub(super) fn characters(project: &crate::document::Project, output: &Path) -> Result<Option<Value>, String> {
    let mut characters = project
        .characters
        .as_ref()
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for character in &mut characters {
        let managed = character["Name"].as_str().and_then(|name| project.voice_characters.get(name))
            .is_some_and(|profile| profile.source().is_default())
            && character["Voice"]["API"] == "voicevox";
        if let Some(fields) = character.as_object_mut() {
            if managed {
                if fields.get("KeyGesture").and_then(crate::ymmp::speaker_key).is_some() {
                    fields.remove("KeyGesture");
                }
                // Regenerate only typed data understood by our codecs; never pass through arbitrary types.
                for key in [
                    "Layer", "Volume", "Pan", "VoiceFadeIn", "VoiceFadeOut", "EchoIsEnabled", "EchoInterval", "EchoAttenuation",
                    "VoiceItemLength", "VoiceItemKeyFrames", "AudioEffects", "JimakuLength", "JimakuKeyFrames",
                    "IsJimakuVisible", "JimakuFadeIn", "JimakuFadeOut", "JimakuVideoEffects",
                    "X", "Y", "Z", "Opacity", "Zoom", "Rotation", "Blend", "IsInverted", "IsAlwaysOnTop",
                    "IsZOrderEnabled", "IsClippingWithObjectAbove", "Font", "FontSize", "LineHeight", "LineHeight2",
                    "LetterSpacing", "LetterSpacing2", "DisplayDirection", "DisplayInterval", "HideDirection", "HideInterval",
                    "WordWrap", "MaxWidth", "Style", "BasePoint", "FontColor", "StyleColor", "Bold", "Italic",
                    "Underline", "Strikethrough", "IsTrimEndSpace", "IsDevidedPerCharacter", "TachieFaceLength", "TachieFaceKeyFrames",
                    "TachieDefaultFaceParameter", "TachieDefaultFaceEffects", "Color",
                ] { fields.remove(key); }
            }
            fields.remove("SVVMPortraitSource");
            fields.remove("SVVMDialogueDefaults");
        }
        if character["TachieCharacterParameter"]["$type"] == TACHIE_CHARACTER_PARAMETER
            && character["TachieType"].as_str().and_then(|name| name.strip_prefix(TACHIE_TYPE))
                .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(", Version="))
        {
            character["TachieType"] = json!(TACHIE_TYPE);
            character["TachieCharacterParameter"].as_object_mut().unwrap().remove("$type");
        }
        if let Some(parameter) = character.get_mut("VoiceParameter")
            && parameter.get("$type").and_then(Value::as_str) == Some(PARAMETER_TYPE)
        {
            let mut clean = json!({});
            for key in [
                "StyleID",
                "MorphingStyleID",
                "MorphingRate",
                "Speed",
                "Pitch",
                "Intonation",
                "PrePhonemeLength",
                "PostPhonemeLength",
                "PauseLengthScale",
            ] {
                if parameter[key].is_number() {
                    clean[key] = parameter[key].clone();
                }
            }
            *parameter = clean;
        }
    }
    for (name, profile) in &project.voice_characters {
        if !profile.source().is_default()
            && let Some(character) = characters.iter_mut().find(|v| v["Name"] == *name)
        {
            character.as_object_mut().unwrap().remove("Voice");
            character.as_object_mut().unwrap().remove("VoiceParameter");
        }
    }
    if characters.iter().any(super::contains_typed_object) {
        return Err("Characters contains typed objects and cannot be safely passed through".into());
    }
    // Json.NET reads metadata only before the first ordinary property.
    fn prepend_type(value: &mut Value, name: &str) {
        let Some(fields) = value.as_object_mut() else { return };
        let mut typed = serde_json::Map::new();
        typed.insert("$type".into(), json!(name));
        typed.append(fields);
        *fields = typed;
    }
    for character in &mut characters {
        if character["TachieType"] == TACHIE_TYPE && character["TachieCharacterParameter"].is_object() {
            prepend_type(&mut character["TachieCharacterParameter"], TACHIE_CHARACTER_PARAMETER);
        }
        if character["Voice"]["API"] == "voicevox" && character["VoiceParameter"].is_object() {
            prepend_type(&mut character["VoiceParameter"], PARAMETER_TYPE);
        }
    }
    for (name, profile) in &project.voice_characters {
        if !profile.source().is_default() {
            continue;
        }
        let (style, tuning) = profile.settings();
        let character = match characters.iter_mut().find(|v| v["Name"] == *name) {
            Some(existing) if existing["Voice"]["API"] == "voicevox" || existing["Voice"].is_null() => existing,
            Some(_) => continue,
            None => {
                characters.push(json!({"Name": name}));
                characters.last_mut().unwrap()
            }
        };
        if character["Voice"].is_null() || character["VoiceParameter"]["StyleID"] != style {
            character["Voice"] = json!({"API":"voicevox","Arg":style.to_string()});
        }
        character["VoiceParameter"] = voice_parameter(style, tuning, name)?;
        if let Some(data) = profile.defaults() {
            if let Some(color) = data.color {
                character["Color"] = json!(format!("#{color:08X}"));
            }
            if let Some(shortcut) = data.shortcut {
                let (key, modifiers) = shortcut.wpf();
                character["KeyGesture"] = json!({"Key":key,"Modifiers":modifiers});
            }
            super::character_defaults::encode(data, character, project, output)?;
            if data.has(crate::voice_defaults::Part::Face) {
                character["TachieType"] = json!(TACHIE_TYPE);
                if character["TachieCharacterParameter"]["$type"] != TACHIE_CHARACTER_PARAMETER {
                    character["TachieCharacterParameter"] = json!({"$type":TACHIE_CHARACTER_PARAMETER});
                }
            }
        }
        if let Some(folder) = profile.portrait() {
            let folder = Path::new(folder).canonicalize().map_err(|e| format!("{name}: {e}"))?;
            let closed = crate::ymmp::portrait_source(&folder)?;
            character["SVVMPortraitSource"] = json!(super::portable_path(
                closed.to_str().ok_or("Portrait path is not UTF-8")?, output, name)?);
        }
        if let Some(seconds) = tuning.additional_time {
            character["AdditionalTime"] = json!(seconds);
        } else {
            character.as_object_mut().unwrap().remove("AdditionalTime");
        }
        if let Some(volume) = tuning.volume {
            character["SVVMVoiceVolume"] = json!(volume);
        } else {
            character.as_object_mut().unwrap().remove("SVVMVoiceVolume");
        }
    }
    for line in std::iter::once(project)
        .chain(&project.additional_scenes)
        .flat_map(|s| &s.tracks)
        .flat_map(|t| &t.clips)
        .filter_map(|c| c.voice.as_ref())
    {
        if line.source.is_default() && !characters.iter().any(|v| v["Name"] == line.character) {
            characters.push(json!({"Name":line.character,"Voice":{"API":"voicevox","Arg":line.speaker.to_string()},
                "VoiceParameter":{"$type":PARAMETER_TYPE,"StyleID":line.speaker}}));
        }
    }
    for name in std::iter::once(project)
        .chain(&project.additional_scenes)
        .flat_map(|s| &s.tracks)
        .flat_map(|t| &t.clips)
        .flat_map(|clip| {
            clip.portrait
                .as_ref()
                .map(|portrait| portrait.character.as_str())
                .into_iter()
                .chain(
                    clip.voice_face
                        .as_ref()
                        .and(clip.voice.as_ref())
                        .map(|voice| voice.character.as_str()),
                )
        })
    {
        let character = characters.iter_mut().find(|v| v["Name"] == name);
        let character = match character {
            Some(character) => character,
            None => {
                characters.push(json!({"Name":name}));
                characters.last_mut().unwrap()
            }
        };
        if character["TachieCharacterParameter"]["$type"] != TACHIE_CHARACTER_PARAMETER {
            character["TachieType"] = json!(TACHIE_TYPE);
            character["TachieCharacterParameter"] = json!({"$type":TACHIE_CHARACTER_PARAMETER});
        }
    }
    Ok(
        (!characters.is_empty() || project.characters.is_some())
            .then_some(Value::Array(characters)),
    )
}

fn voice_parameter(style: u32, tuning: crate::voice::VoiceTuning, label: &str) -> Result<Value, String> {
    let style = i32::try_from(style)
        .map_err(|_| format!("{label}: VOICEVOX style ID exceeds YMM4's range"))?;
    tuning
        .validate()
        .map_err(|error| format!("{label}: {error}"))?;
    let speed = tuning
        .speed
        .map(|value| {
            let percent = value * 100.0;
            (percent.is_finite() && (percent - percent.round()).abs() < 0.0001)
                .then_some(percent.round())
                .ok_or_else(|| format!("{label}: VOICEVOX speed must be a whole percentage"))
        })
        .transpose()?;
    let mut parameter = json!({"$type":PARAMETER_TYPE,"StyleID":style});
    if let Some(style) = tuning.morphing_style_id {
        parameter["MorphingStyleID"] = json!(style);
    }
    if let Some(rate) = tuning.morphing_rate {
        parameter["MorphingRate"] = json!(rate);
    }
    if let Some(speed) = speed {
        parameter["Speed"] = json!(speed as i32);
    }
    if let Some(pitch) = tuning.pitch {
        parameter["Pitch"] = json!(100.0 + pitch * 100.0);
    }
    if let Some(intonation) = tuning.intonation {
        parameter["Intonation"] = json!(intonation * 100.0);
    }
    if let Some(pre) = tuning.pre_phoneme_length {
        parameter["PrePhonemeLength"] = json!(pre);
    }
    if let Some(post) = tuning.post_phoneme_length {
        parameter["PostPhonemeLength"] = json!(post);
    }
    if let Some(pause) = tuning.pause_length_scale {
        parameter["PauseLengthScale"] = json!(pause * 100.0);
    }
    Ok(parameter)
}

pub(super) fn encode_face(
    clip: &Clip,
    output: &Path,
    label: &str,
    markers: &[u64],
    fps: u32,
) -> Result<Value, String> {
    let Some(face) = &clip.voice_face else { return Ok(json!({})) };
    let mut value = json!({});
    value["TachieFaceParameter"] = json!({
        "$type":"YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.FaceParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie",
        "Face": face.source.as_ref()
            .map(|source| super::portable_path(source, output, label))
            .transpose()?
    });
    let opaque = clip.ymmp_opaque.as_deref().map_or(&[][..], |metadata| metadata.effects.as_slice());
    if !face.effects.is_empty() || opaque.iter().any(|entry| entry.field == "TachieFaceEffects") {
        let effects = super::portable_effects(&face.effects, output, label)?;
        let (audio, video) = crate::ymmp_effects::encode_for_clip(
            &effects, label, clip.start_frame, clip.duration_frames, markers, fps,
        )?;
        if !audio.is_empty() {
            return Err(format!("{label}: voice-face effects must be video effects"));
        }
        let video = crate::ymmp_effects::merge_opaque_effects(video, opaque, "TachieFaceEffects");
        if !video.is_empty() { value["TachieFaceEffects"] = json!(video); }
    }
    Ok(value)
}

pub(super) fn encode(
    clip: &Clip,
    profile: Option<&crate::document::VoiceProfile>,
    output: &Path,
    label: &str,
) -> Result<Value, String> {
    let line = clip.voice.as_ref().ok_or_else(|| format!("{label}: missing dialogue"))?;
    let defaults = profile.map_or_else(Default::default, |profile| profile.settings().1);
    let tuning = line.custom_tuning.with_defaults(line.tuning.unwrap_or_default()).with_defaults(defaults);
    let external = !line.source.is_default();
    let parameter = if external { voice_parameter(0, Default::default(), label)? }
        else { voice_parameter(line.speaker, tuning, label)? };
    let mut value = json!({
        "CharacterName":line.character,
        "Serif":line.text,
        "Hatsuon":line.spoken_text,
        "VoiceParameter":parameter,
        "SVVM":{"CustomStyle":line.custom_style,"CustomTuning":line.custom_tuning,"CustomReading":line.custom_reading,
            "OriginalSerif":line.text},
        "JimakuVisibility":2,
        "EchoIsEnabled":clip.echo.enabled,
        "EchoInterval":clip.echo.interval,
        "EchoAttenuation":clip.echo.attenuation
    });
    if external {
        value["SVVM"]["Source"] = json!(line.source);
        value["SVVM"]["StyleID"] = json!(line.speaker);
        value["SVVM"]["SpokenText"] = json!(line.spoken_text);
        value["SVVM"]["Tuning"] = json!(line.tuning.unwrap_or_default());
    }
    if let Some(seconds) = tuning.additional_time {
        value["AdditionalTime"] = json!(seconds);
    }
    if let Some(duration) = line.timed_duration {
        value["SVVM"]["TimedDuration"] = json!(duration);
    }
    let non_wav_source = clip.source.as_deref().is_some_and(|path| {
        !Path::new(path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
    });
    if !clip.recorded && !external && !non_wav_source && let Some(pronounce) = &line.pronounce {
        value["Pronounce"] = crate::ymmp_voice::export_pronounce(pronounce)?;
    }
    if clip.recorded || non_wav_source || external {
        let path = clip.source.as_deref().ok_or_else(|| format!("{label}: missing recorded audio; use --bundle-media"))?;
        value["Hatsuon"] = json!(super::portable_path(path, output, label)
            .map_err(|error| format!("{error}; use --bundle-media"))?);
    } else if let Some(path) = &clip.source {
        let source = Path::new(path);
        crate::voice::duration_frames(source, 1, 1)?;
        let mut wav = Vec::new();
        const LIMIT: u64 = 64 * 1024 * 1024;
        std::fs::File::open(source)
            .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut wav))
            .map_err(|e| format!("{label}: {e}"))?;
        if wav.len() as u64 > LIMIT {
            return Err(format!("{label}: VoiceCache exceeds 64 MiB"));
        }
        let mut bytes = Vec::new();
        brotli::CompressorWriter::new(&mut bytes, 8192, 4, 20)
            .write_all(&wav)
            .map_err(|e| format!("{label}: {e}"))?;
        value["VoiceCache"] = json!(STANDARD.encode(bytes));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use crate::voice::TuningFields as _;
    use super::{TACHIE_CHARACTER_PARAMETER, TACHIE_TYPE, characters, encode};
    use crate::document::{ClipKind, VoiceLine, clip};
    use std::path::Path;

    #[test]
    fn adds_simple_tachie_plugin_to_portrait_characters() {
        let mut project: crate::document::Project = serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "title": "",
            "width": 1920,
            "height": 1080,
            "frame_rate_num": 30,
            "frame_rate_den": 1,
            "characters": [{"Name": "ずんだもん", "Voice":{"API":"voicevox","Arg":"3"},
                "VoiceParameter":{"StyleID":3,"$type":super::PARAMETER_TYPE}}],
            "tracks": [{
                "id": 1,
                "name": "",
                "kind": "mixed",
                "visible": true,
                "muted": false,
                "clips": [{
                    "id": 1,
                    "name": "portrait",
                    "start_frame": 0,
                    "duration_frames": 1,
                    "source": "portrait.png",
                    "kind": "image",
                    "portrait": {"character": "ずんだもん", "role": "base"}
                }]
            }]
        })).unwrap();

        let characters = characters(&project, Path::new("project.ymmp")).unwrap().unwrap();
        assert_eq!(characters.as_array().unwrap().len(), 1);
        assert_eq!(characters[0]["Name"], "ずんだもん");
        assert_eq!(characters[0]["TachieType"], TACHIE_TYPE);
        assert_eq!(
            characters[0]["TachieCharacterParameter"]["$type"],
            TACHIE_CHARACTER_PARAMETER
        );
        assert_eq!(characters[0]["VoiceParameter"].as_object().unwrap().keys().next().unwrap(), "$type");
        project.characters = Some(characters.clone());
        project.characters.as_mut().unwrap()[0]["TachieType"] = serde_json::json!(format!(
            "{TACHIE_TYPE}, Version=1.0.0.0, Culture=neutral, PublicKeyToken=null"
        ));
        assert_eq!(super::characters(&project, Path::new("project.ymmp")).unwrap(), Some(characters));
    }

    #[test]
    fn adds_tachie_for_voice_face_without_portrait_clip() {
        use crate::document::{Track, VoiceFace};

        let mut voice = clip(1, "dialogue", 0, 1, ClipKind::Audio);
        voice.voice = Some(VoiceLine { source: Default::default(), character: "ずんだもん".into(),
        text: "こんにちは".into(),
        spoken_text: "コンニチワ".into(),
        custom_reading: false,
        custom_style: false,
        timed_duration: None,
        custom_tuning: Default::default(),
        speaker: 3,
        tuning: None, pronounce: None });
        voice.voice_face = Some(Box::new(VoiceFace::default()));
        let mut project = crate::document::Project::sample();
        project.tracks = vec![Track::empty_layer(1)];
        project.tracks[0].clips.push(voice);

        let characters = characters(&project, Path::new("project.ymmp")).unwrap().unwrap();
        assert_eq!(characters.as_array().unwrap().len(), 1);
        assert_eq!(characters[0]["Name"], "ずんだもん");
        assert_eq!(characters[0]["TachieType"], TACHIE_TYPE);
        assert_eq!(
            characters[0]["TachieCharacterParameter"]["$type"],
            TACHIE_CHARACTER_PARAMETER
        );

        project.tracks[0].clips[0].voice_face = None;
        let ordinary = self::characters(&project, Path::new("project.ymmp")).unwrap().unwrap();
        assert!(ordinary[0].get("TachieType").is_none());
    }

    #[test]
    fn effect_only_face_has_editable_null_face_parameter() {
        use crate::document::{ClipEffect, VoiceFace};

        let mut voice = clip(1, "dialogue", 0, 1, ClipKind::Audio);
        voice.voice_face = Some(Box::new(VoiceFace {
            source: None,
            effects: vec![ClipEffect::GaussianBlur {
                blur: 12.0,
                hard_border: false,
            }],
        }));

        let fields = super::encode_face(
            &voice,
            Path::new("out.ymmp"),
            "clip 1",
            &[],
            30,
        )
        .unwrap();
        assert_eq!(
            fields["TachieFaceParameter"]["$type"],
            "YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.FaceParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie"
        );
        assert!(fields["TachieFaceParameter"]["Face"].is_null());
        assert_eq!(
            fields["TachieFaceEffects"][0]["$type"],
            "YukkuriMovieMaker.Project.Effects.GaussianBlurEffect, YukkuriMovieMaker"
        );
    }

    #[test]
    fn writes_editable_voiceline_without_replacing_it_with_audio() {
        let mut clip = clip(1, "audio.wav", 12, 30, ClipKind::Audio);
        clip.voice = Some(VoiceLine { source: Default::default(),
            character: "ずんだもん".into(),
        text: "こんにちは".into(),
        spoken_text: "コンニチワ".into(),
        custom_reading: true,
        custom_style: false,
        timed_duration: None,
        custom_tuning: Default::default(),
        speaker: 3,
        tuning: Some(crate::voice::VoiceTuning {
            speed: Some(1.25),
            pitch: Some(-0.1),
            intonation: Some(0.8),
            volume: None,
            ..Default::default()
        }), pronounce: None });
        let fields = encode(&clip, None, Path::new("out.ymmp"), "clip 1").unwrap();
        assert_eq!(fields["CharacterName"], "ずんだもん");
        assert_eq!(fields["Serif"], "こんにちは");
        assert_eq!(fields["Hatsuon"], "コンニチワ");
        assert_eq!(fields["VoiceParameter"]["StyleID"], 3);
        assert_eq!(fields["JimakuVisibility"], 2);
        assert_eq!(fields["VoiceParameter"]["Speed"], 125);
        assert_eq!(fields["VoiceParameter"]["Pitch"], 90.0);
        assert_eq!(fields["VoiceParameter"]["Intonation"], 80.0);
        assert!(fields.get("FilePath").is_none());
        let item =
            super::super::item(0, &clip, Path::new("out.ymmp"), 30, 1920, 1080, None).unwrap();
        assert_eq!(item["$type"], super::ITEM_TYPE);
        assert_eq!(item["Hatsuon"], "コンニチワ");
        let timing = crate::voice::VoiceTuning::default().with_timing(["0.25", "0.5", "1.25"]).unwrap();
        clip.voice.as_mut().unwrap().custom_tuning = timing;
        let timed = encode(&clip, None, Path::new("out.ymmp"), "clip 1").unwrap();
        assert_eq!(timed["VoiceParameter"]["PauseLengthScale"], 125.);
        assert_eq!(crate::ymmp_voice::tuning(&timed).unwrap(), timing.with_defaults(clip.voice.as_ref().unwrap().tuning.unwrap()));
        for (pitch, percent) in [(-0.15, 85.), (0., 100.), (0.1, 110.), (0.15, 115.)] {
            clip.voice.as_mut().unwrap().custom_tuning.pitch = Some(pitch);
            let item = encode(&clip, None, Path::new("out.ymmp"), "clip 1").unwrap();
            assert_eq!(item["VoiceParameter"]["Pitch"], percent);
            assert_eq!(crate::ymmp_voice::tuning(&item).unwrap().pitch, Some(pitch));
        }
    }

    #[test]
    fn preserves_recording_path_and_caption_on_editable_export() {
        let root = std::env::temp_dir().join(format!("svvm-recording-export-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("recording.mp3");
        std::fs::write(&source, b"recorded media").unwrap();
        let mut clip = clip(1, "dialogue", 0, 1, ClipKind::Audio);
        clip.recorded = true;
        clip.source = Some(source.to_string_lossy().into_owned());
        clip.voice = Some(VoiceLine { source: Default::default(),
            pronounce: None,
            character: "A".into(),
            text: "edited caption".into(),
            spoken_text: "recorded pronunciation".into(),
            custom_reading: false,
            custom_style: false,
            timed_duration: None,
            custom_tuning: Default::default(),
            speaker: 0,
            tuning: None,
        });
        let output = root.join("out.ymmp");
        let item = encode(&clip, None, &output, "clip 1").unwrap();
        assert_eq!(item["Hatsuon"], format!("{}recording.mp3", crate::ymmp_export::PORTABLE_ROOT));
        assert_eq!(item["Serif"], "edited caption");
        assert_eq!(item["SVVM"]["OriginalSerif"], "edited caption");
        assert!(item.get("VoiceCache").is_none());
        assert!(item.get("FilePath").is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn exports_non_wav_voice_sources_as_recorded_hatsuon_paths() {
        let root = std::env::temp_dir().join(format!("svvm-voice-source-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("voice.mp3");
        std::fs::write(&source, b"audio").unwrap();
        let mut clip = clip(1, "dialogue", 0, 1, ClipKind::Audio);
        clip.source = Some(source.to_string_lossy().into_owned());
        clip.voice = Some(VoiceLine { source: Default::default(),
            pronounce: Some(serde_json::json!({"Words": []})),
            character: "A".into(),
            text: "caption".into(),
            spoken_text: "reading".into(),
            custom_reading: true,
            custom_style: false,
            timed_duration: None,
            custom_tuning: Default::default(),
            speaker: 0,
            tuning: None,
        });
        let output = root.join("out.ymmp");
        let item = encode(&clip, None, &output, "clip 1").unwrap();
        assert_eq!(item["Hatsuon"], format!("{}voice.mp3", crate::ymmp_export::PORTABLE_ROOT));
        assert!(item.get("FilePath").is_none());
        assert!(item.get("VoiceCache").is_none());
        assert!(item.get("Pronounce").is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_recording_paths_that_cannot_be_exported_with_bundle_guidance() {
        let mut clip = clip(1, "dialogue", 0, 1, ClipKind::Audio);
        clip.recorded = true;
        clip.source = Some("missing-recording.mp3".into());
        clip.voice = Some(VoiceLine { source: Default::default(),
            pronounce: None,
            character: "A".into(),
            text: "x".into(),
            spoken_text: "x".into(),
            custom_reading: false,
            custom_style: false,
            timed_duration: None,
            custom_tuning: Default::default(),
            speaker: 0,
            tuning: None,
        });
        let error = encode(&clip, None, Path::new("out.ymmp"), "clip 1").unwrap_err();
        assert!(error.contains("--bundle-media"));
    }

    #[test]
    fn stores_voice_audio_as_a_brotli_compressed_wav_cache() {
        use base64::Engine as _;
        use std::io::Read as _;

        let mut wav = Vec::from(&b"RIFF"[..]);
        wav.extend_from_slice(&40u32.to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&24000u32.to_le_bytes());
        wav.extend_from_slice(&48000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&4u32.to_le_bytes());
        wav.extend_from_slice(&[0, 0, 1, 0]);

        let path = std::env::temp_dir().join(format!("svvm-voice-cache-{}.wav", std::process::id()));
        std::fs::write(&path, &wav).unwrap();
        let mut clip = clip(1, "dialogue", 0, 1, ClipKind::Audio);
        clip.source = Some(path.to_str().unwrap().to_owned());
        clip.voice = Some(VoiceLine { source: Default::default(),
            character: "A".into(),
        text: "x".into(),
        spoken_text: "x".into(),
        custom_reading: false,
        custom_style: false,
        timed_duration: None,
        custom_tuning: Default::default(),
        speaker: 1,
        tuning: None, pronounce: None });

        let item = encode(&clip, None, Path::new("out.ymmp"), "clip 1").unwrap();
        let cache = base64::engine::general_purpose::STANDARD
            .decode(item["VoiceCache"].as_str().unwrap())
            .unwrap();
        let mut decoded = Vec::new();
        brotli::Decompressor::new(cache.as_slice(), 4096)
            .read_to_end(&mut decoded)
            .unwrap();
        assert_eq!(decoded, wav);
        assert!(item.get("FilePath").is_none());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn retains_item_morphing_over_different_profile_settings() {
        let mut clip = clip(1, "dialogue", 0, 1, ClipKind::Audio);
        clip.voice = Some(VoiceLine { source: Default::default(),
            character: "A".into(),
        text: "x".into(),
        spoken_text: "x".into(),
        custom_reading: false,
        custom_style: false,
        timed_duration: None,
        custom_tuning: Default::default(),
        speaker: 7,
        tuning: Some(crate::voice::VoiceTuning {
            morphing_style_id: Some(-1),
            morphing_rate: Some(0.0),
            ..Default::default()
        }), pronounce: None });
        let profile = crate::document::VoiceProfile::Configured { source: Default::default(),
            defaults: None,
            style: 7,
            tuning: crate::voice::VoiceTuning {
                morphing_style_id: Some(3),
                morphing_rate: Some(50.0),
                ..Default::default()
            },
            portrait: None,
        };
        let item = encode(&clip, Some(&profile), Path::new("out.ymmp"), "clip 1").unwrap();
        assert_eq!(item["VoiceParameter"]["MorphingStyleID"], -1);
        assert_eq!(item["VoiceParameter"]["MorphingRate"], 0.0);
    }

    #[test]
    fn uses_voice_profile_as_a_fallback_for_missing_item_tuning() {
        let mut clip = clip(1, "dialogue", 0, 1, ClipKind::Audio);
        clip.voice = Some(VoiceLine { source: Default::default(),
            character: "A".into(),
        text: "x".into(),
        spoken_text: "x".into(),
        custom_reading: false,
        custom_style: false,
        timed_duration: None,
        custom_tuning: Default::default(),
        speaker: 7,
        tuning: None, pronounce: None });
        let profile = crate::document::VoiceProfile::Configured { source: Default::default(),
            defaults: None,
            style: 7,
            tuning: crate::voice::VoiceTuning {
                speed: Some(1.3),
                pitch: None,
                intonation: None,
                volume: None,
                ..Default::default()
            },
            portrait: None,
        };
        let item = encode(&clip, Some(&profile), Path::new("out.ymmp"), "clip 1").unwrap();
        assert_eq!(item["VoiceParameter"]["StyleID"], 7);
        assert_eq!(item["VoiceParameter"]["Speed"], 130);
    }

    #[test]
    fn exports_non_voicevox_as_recorded_audio_with_source_metadata() {
        let root = std::env::temp_dir().join(format!("svvm-mixed-voice-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let wav = root.join("voice.wav");
        std::fs::write(&wav, b"recorded audio").unwrap();
        let mut clip = clip(1, "dialogue", 0, 1, ClipKind::Audio);
        let source = crate::voice::Source {
            engine: crate::voice::Engine::Nemo,
            ..Default::default()
        };
        clip.source = Some(wav.to_string_lossy().into_owned());
        clip.voice = Some(VoiceLine {
            source: source.clone(),
            character: "Nemo speaker".into(),
            text: "caption".into(),
            spoken_text: "reading".into(),
            custom_reading: true,
            custom_style: false,
            timed_duration: None,
            custom_tuning: Default::default(),
            speaker: 12,
            tuning: None,
            pronounce: Some(serde_json::json!({"Words": []})),
        });

        let item = encode(&clip, None, &root.join("out.ymmp"), "clip 1").unwrap();
        assert_eq!(item["SVVM"]["Source"]["engine"], "nemo");
        assert_eq!(item["SVVM"]["StyleID"], 12);
        assert_eq!(item["SVVM"]["SpokenText"], "reading");
        assert_eq!(item["Hatsuon"], format!("{}voice.wav", crate::ymmp_export::PORTABLE_ROOT));
        assert_eq!(item["VoiceParameter"]["StyleID"], 0);
        assert!(item.get("Pronounce").is_none());
        assert!(item.get("VoiceCache").is_none());

        let mut project = crate::empty_timeline("test".into(), [1280, 720], [30, 1], 0xff000000, 48000);
        project.voice_characters.insert("Nemo speaker".into(), crate::document::VoiceProfile::Configured {
            source,
            style: 12,
            defaults: None,
            tuning: Default::default(),
            portrait: None,
        });
        assert!(characters(&project, &root.join("out.ymmp")).unwrap().is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_unrepresentable_voicex_speed_percentages() {
        let mut clip = clip(1, "dialogue", 0, 1, ClipKind::Audio);
        clip.voice = Some(VoiceLine { source: Default::default(),
            character: "A".into(),
        text: "x".into(),
        spoken_text: "x".into(),
        custom_reading: false,
        custom_style: false,
        timed_duration: None,
        custom_tuning: Default::default(),
        speaker: 1,
        tuning: Some(crate::voice::VoiceTuning {
            speed: Some(1.251),
            ..Default::default()
        }), pronounce: None });
        assert!(encode(&clip, None, Path::new("out.ymmp"), "clip 1").is_err());
    }
}
