use crate::voice_defaults::Part;
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn encode(
    data: &crate::voice_defaults::Defaults,
    character: &mut Value,
    project: &crate::document::Project,
    output: &Path,
) -> Result<(), String> {
    if project.frame_rate_den == 0 || project.frame_rate_num % project.frame_rate_den != 0 {
        return Err("Character defaults require an integer frame rate".into());
    }
    let fps = project.frame_rate_num / project.frame_rate_den;
    if fps == 0 || fps > 240 {
        return Err("Character defaults frame rate is out of range".into());
    }

    if data.layer != 0 {
        character["Layer"] = json!(data.layer);
    }

    for part in [Part::Audio, Part::Caption, Part::Face] {
        let Some(clip) = data.sample(part)? else { continue };
        let label = format!("character default {:?}", part);
        let markers = crate::ymmp_animation::markers(&clip);
        match part {
            Part::Audio => {
                if !clip.echo.validate() || !clip.sound.validate() {
                    return Err(format!("{label}: audio defaults are out of range"));
                }
                character["VoiceItemLength"] = json!(clip.duration_frames);
                character["PlaybackRate"] = json!(clip.playback.percent);
                character["PlaybackRateAudioProcessingMode"] = json!(u8::from(clip.playback.preserve_pitch));
                if !markers.is_empty() {
                    character["VoiceItemKeyFrames"] = json!({"Frames": markers});
                }
                for (property, keys, base, bounds, default) in [
                    ("Volume", clip.volume_keyframes.as_slice(), clip.sound.volume, 0.0..=10_000.0, 50.0),
                    ("Pan", clip.pan_keyframes.as_slice(), clip.sound.pan, -100.0..=100.0, 0.0),
                ] {
                    if !bounds.contains(&base) || keys.iter().any(|key| !bounds.contains(&key.value)) {
                        return Err(format!("{label}: {property} is out of range"));
                    }
                    if let Some(animation) = crate::ymmp_animation::encode(
                        keys, base, clip.start_frame, clip.duration_frames, &markers, fps, default,
                    ).map_err(|error| format!("{label} {property}: {error}"))? {
                        character[property] = animation;
                    }
                }
                character["EchoIsEnabled"] = json!(clip.echo.enabled);
                character["EchoInterval"] = json!(clip.echo.interval);
                character["EchoAttenuation"] = json!(clip.echo.attenuation);
                if clip.fade.in_seconds != 0.0 { character["VoiceFadeIn"] = json!(clip.fade.in_seconds); }
                if clip.fade.out_seconds != 0.0 { character["VoiceFadeOut"] = json!(clip.fade.out_seconds); }
                let effects = super::portable_effects(&clip.effects, output, &label)?;
                let (audio, video) = crate::ymmp_effects::encode_for_clip(
                    &effects, &label, clip.start_frame, clip.duration_frames, &markers, fps,
                )?;
                if !video.is_empty() {
                    return Err(format!("{label}: audio defaults cannot contain video effects"));
                }
                if !audio.is_empty() {
                    character["AudioEffects"] = json!(audio);
                }
            }
            Part::Caption => {
                let mut item = super::item_with_voice_profile(
                    0, &clip, output, fps, project.width, project.height, None, None,
                )?;
                for (from, to) in [
                    ("Length", "JimakuLength"),
                    ("KeyFrames", "JimakuKeyFrames"),
                    ("X", "X"),
                    ("Y", "Y"),
                    ("Z", "Z"),
                    ("Opacity", "Opacity"),
                    ("Zoom", "Zoom"),
                    ("Rotation", "Rotation"),
                    ("FadeIn", "JimakuFadeIn"),
                    ("FadeOut", "JimakuFadeOut"),
                    ("Blend", "Blend"),
                    ("IsInverted", "IsInverted"),
                    ("IsAlwaysOnTop", "IsAlwaysOnTop"),
                    ("IsZOrderEnabled", "IsZOrderEnabled"),
                    ("IsClippingWithObjectAbove", "IsClippingWithObjectAbove"),
                    ("Font", "Font"),
                    ("FontSize", "FontSize"),
                    ("LineHeight2", "LineHeight2"),
                    ("LetterSpacing2", "LetterSpacing2"),
                    ("DisplayDirection", "DisplayDirection"),
                    ("DisplayInterval", "DisplayInterval"),
                    ("HideDirection", "HideDirection"),
                    ("HideInterval", "HideInterval"),
                    ("WordWrap", "WordWrap"),
                    ("MaxWidth", "MaxWidth"),
                    ("Style", "Style"),
                    ("BasePoint", "BasePoint"),
                    ("FontColor", "FontColor"),
                    ("StyleColor", "StyleColor"),
                    ("Bold", "Bold"),
                    ("Italic", "Italic"),
                    ("Underline", "Underline"),
                    ("Strikethrough", "Strikethrough"),
                    ("IsTrimEndSpace", "IsTrimEndSpace"),
                    ("IsDevidedPerCharacter", "IsDevidedPerCharacter"),
                    ("VideoEffects", "JimakuVideoEffects"),
                ] {
                    if let Some(value) = item.get_mut(from) { character[to] = value.take(); }
                }
                character["IsJimakuVisible"] = json!(!clip.hidden);
                character["IsJimakuLocked"] = json!(clip.preview_locked);
            }
            Part::Face => {
                character["TachieFaceLength"] = json!(clip.duration_frames);
                if !markers.is_empty() {
                    character["TachieFaceKeyFrames"] = json!({"Frames": markers});
                }
                let mut face = super::voice::encode_face(&clip, output, &label, &markers, fps)?;
                character["TachieDefaultFaceParameter"] = face["TachieFaceParameter"].take();
                if let Some(value) = face.get_mut("TachieFaceEffects") {
                    character["TachieDefaultFaceEffects"] = value.take();
                }
            }
        }
    }
    Ok(())
}

