use crate::document::ClipKind;
use serde_json::{json, Value};

pub(super) fn decode(character: &Value, fps: u32) -> Result<crate::voice_defaults::Defaults, String> {
    let mut defaults = crate::voice_defaults::Defaults::default();

    if has_any(character, &[
        "VoiceItemLength", "VoiceItemKeyFrames", "Volume", "Pan", "EchoIsEnabled",
        "PlaybackRate", "PlaybackRateAudioProcessingMode",
        "EchoInterval", "EchoAttenuation", "VoiceFadeIn", "VoiceFadeOut", "AudioEffects",
    ]) {
        let duration = duration(character, "VoiceItemLength", "VoiceItemKeyFrames")?;
        let markers = markers(character, "VoiceItemKeyFrames", duration)?;
        let mut clip = crate::document::clip(1, "", 0, duration, ClipKind::Audio);
        clip.shared_keyframes.clone_from(&markers);
        (clip.sound.volume, clip.volume_keyframes) = crate::ymmp_animation::decode(
            character.get("Volume"), &markers, 0, duration, fps, 50.0,
        ).map_err(|error| format!("Character VoiceItem Volume: {error}"))?;
        (clip.sound.pan, clip.pan_keyframes) = crate::ymmp_animation::decode(
            character.get("Pan"), &markers, 0, duration, fps, 0.0,
        ).map_err(|error| format!("Character VoiceItem Pan: {error}"))?;
        clip.echo = crate::document::ClipEcho {
            enabled: super::optional_bool(character, "EchoIsEnabled", "Character VoiceItem")?,
            interval: super::static_value(character, "EchoInterval", 0.1, "Character VoiceItem")? as f32,
            attenuation: super::static_value(character, "EchoAttenuation", 40.0, "Character VoiceItem")? as f32,
        };
        clip.fade = crate::document::ClipFade {
            in_seconds: super::static_value(character, "VoiceFadeIn", 0.0, "Character VoiceItem")? as f32,
            out_seconds: super::static_value(character, "VoiceFadeOut", 0.0, "Character VoiceItem")? as f32,
        };
        if let Some(effects) = character.get("AudioEffects").filter(|value| !value.is_null()) {
            clip.effects = crate::ymmp_effects::decode_for_clip(
                &json!({"AudioEffects": effects}), ClipKind::Audio,
                "Character VoiceItem", 0, duration, fps, &markers,
            )?;
        }
        defaults.capture(crate::voice_defaults::Part::Audio, &clip)?;
        let (playback, _) = super::parse_playback(character, "VoiceItem", "Character VoiceItem", &markers, 0, duration, fps)?;
        defaults.set_audio_playback(playback);
    }

    let caption_fields = [
        "JimakuLength", "JimakuKeyFrames", "JimakuFadeIn", "JimakuFadeOut", "Blend", "IsJimakuLocked",
        "IsInverted", "IsAlwaysOnTop", "IsZOrderEnabled", "IsClippingWithObjectAbove", "JimakuVideoEffects",
        "IsJimakuVisible", "X", "Y", "Z", "Opacity", "Zoom", "Rotation", "Font",
        "FontSize", "FontColor", "StyleColor", "LineHeight", "LineHeight2",
        "LetterSpacing", "LetterSpacing2", "Bold", "Italic", "Underline",
        "Strikethrough", "IsTrimEndSpace", "IsDevidedPerCharacter", "Style", "BasePoint", "WordWrap",
        "MaxWidth", "DisplayInterval", "HideInterval", "DisplayDirection", "HideDirection",
    ];
    if has_any(character, &caption_fields) {
        let duration = duration(character, "JimakuLength", "JimakuKeyFrames")?;
        let clip = crate::document::clip(1, "", 0, duration, ClipKind::Audio);
        let mut caption = super::voice_item::caption(
            &json!({"Serif":"字幕"}), Some(character), clip, 2, fps, &[],
        )?;
        caption.preview_locked = super::optional_bool(character, "IsJimakuLocked", "Character subtitle")?;
        defaults.capture(crate::voice_defaults::Part::Caption, &caption)?;
    }

    if has_any(character, &["TachieFaceLength", "TachieFaceKeyFrames", "TachieDefaultFaceParameter", "TachieDefaultFaceEffects"]) {
        let duration = duration(character, "TachieFaceLength", "TachieFaceKeyFrames")?;
        let markers = markers(character, "TachieFaceKeyFrames", duration)?;
        let parameter = character.get("TachieDefaultFaceParameter").filter(|value| !value.is_null());
        let wrapped = json!({"TachieFaceParameter": parameter});
        let source = super::portrait_item::voice_face_source(&wrapped, "Character default face")?
            .ok_or("Unsupported character face parameter")?.map(str::to_owned);
        let effects = match character.get("TachieDefaultFaceEffects").filter(|value| !value.is_null()) {
            None => Vec::new(),
            Some(effects) => crate::ymmp_effects::decode_for_clip(
                &json!({
                    "$type":"YukkuriMovieMaker.Project.Items.TachieFaceItem, YukkuriMovieMaker",
                    "TachieFaceEffects":effects,
                }), ClipKind::Image, "Character default face", 0, duration, fps, &markers,
            )?,
        };
        if source.is_some() || !effects.is_empty() {
            let mut clip = crate::document::clip(3, "", 0, duration, ClipKind::Audio);
            clip.shared_keyframes = markers;
            clip.voice = Some(crate::document::VoiceLine {
                source: crate::voice::Source::default(),
                pronounce: None,
                character: character["Name"].as_str().unwrap_or_default().into(),
                text: "表情".into(), spoken_text: "表情".into(), custom_reading: false,
                timed_duration: None, custom_tuning: Default::default(), custom_style: false,
                speaker: crate::ymmp_voice::speaker(character)?.unwrap_or_default(), tuning: None,
            });
            clip.voice_face = Some(Box::new(crate::document::VoiceFace { source, effects }));
            defaults.capture(crate::voice_defaults::Part::Face, &clip)?;
        }
    }

    Ok(defaults)
}

fn has_any(value: &Value, fields: &[&str]) -> bool {
    fields.iter().any(|field| value.get(field).is_some_and(|value| !value.is_null()))
}

pub(super) fn duration(value: &Value, length: &str, keyframes: &str) -> Result<u64, String> {
    let frames = match value.get(length).filter(|value| !value.is_null()) {
        None => 0,
        Some(value) => value.as_u64().ok_or_else(|| format!("Character {length} must be a non-negative integer"))?,
    };
    if frames > 0 { return Ok(frames); }
    let last_marker = value.get(keyframes).and_then(|value| value.get("Frames"))
        .and_then(Value::as_array).and_then(|frames| frames.last()).and_then(Value::as_u64)
        .unwrap_or(0);
    Ok(300.max(last_marker.checked_add(1).ok_or_else(|| format!("Character {keyframes} frame is out of range"))?))
}

fn markers(value: &Value, keyframes: &str, duration: u64) -> Result<Vec<u64>, String> {
    crate::ymmp_animation::parse_markers(value.get(keyframes), duration)
        .map_err(|error| format!("Character {keyframes}: {error}"))
}
