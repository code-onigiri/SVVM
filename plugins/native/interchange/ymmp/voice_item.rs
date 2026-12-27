use crate::document::{Clip, VoiceLine, VoiceProfile};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::io::Read;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const MAX_VOICE_WAV_BYTES: usize = 64 * 1024 * 1024;
static CACHE_ID: AtomicU64 = AtomicU64::new(0);

pub(super) fn character<'a>(name: &str, characters: Option<&'a [Value]>) -> Option<&'a Value> {
    characters?
        .iter()
        .find(|character| character.get("Name").and_then(Value::as_str) == Some(name))
}

pub(super) fn source(
    item: &Value,
    base: &Path,
    project_file_path: Option<&str>,
    input: &Path,
    output: &Path,
    cache_transaction: &mut CacheTransaction,
) -> Result<(Option<String>, bool), String> {
    let cache = item.get("VoiceCache").filter(|value| !value.is_null());
    let encoded = match cache {
        Some(value) => Some(
            value
                .as_str()
                .ok_or("VoiceItem VoiceCache must be base64 text")?,
        ),
        None => None,
    };
    let has_cache = encoded.is_some_and(|value| !value.is_empty());
    let mut path_error = None;
    if let Some(value) = item.get("FilePath").filter(|value| !value.is_null()) {
        let reference = value
            .as_str()
            .ok_or("VoiceItem FilePath must be a string")?;
        if !reference.is_empty() {
            match super::resolve_media(base, reference, project_file_path, input, output, false) {
                Ok(path) if crate::media_audio::audio_stream_count(&path).is_ok_and(|count| count > 0) =>
                    return Ok((Some(path.to_string_lossy().into_owned()), true)),
                Ok(_) => path_error = Some(format!("VoiceItem FilePath is not audio: {reference}")),
                Err(error) => path_error = Some(error),
            }
        }
    }
    if let Some(reference) = item.get("Hatsuon").and_then(Value::as_str)
        && is_recording_reference(reference)
    {
        match super::resolve_media(base, reference, project_file_path, input, output, false) {
            Ok(path) if crate::media_audio::audio_stream_count(&path).is_ok_and(|count| count > 0) =>
                return Ok((Some(path.to_string_lossy().into_owned()), true)),
            Ok(_) => path_error = Some(format!("VoiceItem recording is not audio: {reference}")),
            Err(error) => path_error = Some(format!("VoiceItem recording cannot be resolved: {error}")),
        }
    }
    if !has_cache {
        if let Some(error) = path_error {
            return Err(error);
        }
    }
    let Some(encoded) = encoded.filter(|encoded| !encoded.is_empty()) else {
        return Ok((None, false));
    };
    let bytes = decode_cache(encoded)?;
    let wav = riff_wav(&bytes)?;
    let path = cache_transaction.write(wav)?;
    Ok((Some(path.to_string_lossy().into_owned()), false))
}

fn is_recording_reference(reference: &str) -> bool {
    let bytes = reference.as_bytes();
    (reference.starts_with("//")
        || (bytes.get(1) == Some(&b':') && bytes[0].is_ascii_alphabetic())
        || reference.starts_with(crate::ymmp_export::PORTABLE_ROOT)
        || reference.contains(['/', '\\']))
        && reference.rsplit_once('.').is_some_and(|(_, extension)|
            ["wav", "mp3", "ogg", "flac", "m4a", "aac", "opus", "wma", "aiff", "aif", "mka", "adts", "mp4", "mkv", "webm", "mov", "avi", "wmv"]
                .iter().any(|ext| extension.eq_ignore_ascii_case(ext)))
}

pub(super) fn line(
    item: &Value,
    label: &str,
    characters: Option<&[Value]>,
    ambiguous_style: bool,
    recorded: bool,
) -> Result<Option<(VoiceLine, VoiceProfile)>, String> {
    let source: crate::voice::Source = item["SVVM"].get("Source")
        .map(serde::Deserialize::deserialize)
        .transpose()
        .map_err(|error| format!("{label}: invalid Source: {error}"))?
        .unwrap_or_default();
    source.validate().map_err(|error| format!("{label}: {error}"))?;
    let external = !source.is_default();
    let speaker = if external {
        item["SVVM"]["StyleID"].as_u64().and_then(|id| u32::try_from(id).ok())
    } else {
        crate::ymmp_voice::speaker(item)?.or_else(|| recorded.then_some(0))
    };
    let Some(speaker) = speaker else {
        return Ok(None);
    };
    let character = item
        .get("CharacterName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let explicit_style = super::voice_item::character(character, characters)
        .filter(|character| character["Voice"]["API"] == "voicevox")
        .map(crate::ymmp_voice::speaker).transpose()?.flatten();
    let metadata_style = item.get("SVVM").and_then(|value| value.get("CustomStyle")).and_then(Value::as_bool);
    let text = item["SVVM"]["OriginalSerif"].as_str().filter(|text| !text.trim().is_empty())
        .or_else(|| item["Serif"].as_str()).unwrap_or("");
    if character.is_empty() || text.trim().is_empty() {
        return Ok(None);
    }
    let tuning = if external {
        let tuning: crate::voice::VoiceTuning = serde::Deserialize::deserialize(&item["SVVM"]["Tuning"])
            .map_err(|error| format!("{label}: invalid Tuning: {error}"))?;
        tuning.validate()?;
        tuning
    } else { crate::ymmp_voice::tuning(item).map_err(|error| format!("{label}: {error}"))? };
    // Native VoiceParameter contains resolved values, not the fields pinned by the user.
    let custom_tuning = if let Some(value) = item["SVVM"].get("CustomTuning") {
        let custom: crate::voice::VoiceTuning = serde::Deserialize::deserialize(value)
            .map_err(|error| format!("{label}: invalid CustomTuning: {error}"))?;
        custom.validate().map_err(|error| format!("{label}: {error}"))?;
        custom
    } else { tuning };
    let reading = if external {
        item["SVVM"]["SpokenText"].as_str().map(str::to_owned)
    } else { (!recorded).then(|| crate::ymmp_voice::reading(item, text)).flatten() };
    let custom_reading = reading.is_some() && item["SVVM"]["CustomReading"] != false;
    let timed_duration = item["SVVM"].get("TimedDuration").map(|duration| {
        duration.as_u64().filter(|&frames| frames > 0)
            .ok_or_else(|| format!("{label}: invalid TimedDuration"))
    }).transpose()?;
    let profile = VoiceProfile::Configured {
        source: source.clone(),
        style: speaker,
        defaults: None,
        tuning: tuning.clone(),
        portrait: None,
    };
    Ok(Some((
        VoiceLine { source, character: character.to_owned(),
        text: text.to_owned(),
        spoken_text: reading.unwrap_or_else(|| crate::caption_tags::spoken(text).into_owned()),
        custom_reading,
        custom_style: metadata_style.unwrap_or_else(|| {
            explicit_style.is_some_and(|style| style != speaker)
                || (explicit_style.is_none() && ambiguous_style)
        }),
        timed_duration,
        custom_tuning,
        speaker,
            tuning: (!recorded || tuning != Default::default()).then_some(tuning),
            pronounce: crate::ymmp_voice::pronounce(item).map_err(|error| format!("{label}: {error}"))?,
        },
        profile,
    )))
}

pub(super) fn has_companion_caption(items: &[Value], voice: &Value) -> bool {
    let hidden = voice
        .get("JimakuVisibility")
        .is_some_and(|value| value == 2 || value.as_str() == Some("Hidden"));
    let Some(group) = voice.get("Group").and_then(Value::as_i64).filter(|group| *group != 0) else {
        return false;
    };
    if !hidden {
        return false;
    }
    let frame = |item: &Value| item.get("Frame").and_then(Value::as_u64).unwrap_or(0);
    let length = |item: &Value| item.get("Length").and_then(Value::as_u64).unwrap_or(1);
    let matching = |item: &&Value| {
        super::type_name(item) == Some("TextItem")
            && item.get("Group").and_then(Value::as_i64) == Some(group)
            && frame(item) == frame(voice)
            && length(item) == length(voice)
    };
    let voices = items.iter().filter(|item| {
        super::type_name(item) == Some("VoiceItem")
            && item.get("Group").and_then(Value::as_i64) == Some(group)
    }).count();
    let mut companions = items.iter().filter(matching);
    voices == 1 && companions.next().is_some() && companions.next().is_none()
}

pub(super) fn caption(
    item: &Value,
    character: Option<&Value>,
    mut audio: Clip,
    caption_id: u64,
    fps: u32,
    markers: &[u64],
) -> Result<Clip, String> {
    let text = item.get("Serif").and_then(Value::as_str).unwrap_or("");
    audio.id = caption_id;
    audio.name = text.to_owned();
    audio.kind = crate::document::ClipKind::Text;
    audio.source = None;
    audio.voice = None;
    audio.recorded = false;
    audio.voice_face = None;
    audio.shape = None;
    audio.transition = None;
    audio.source_start_frame = 0;
    audio.sound = Default::default();
    audio.volume_keyframes.clear();
    audio.pan_keyframes.clear();
    audio.speed_keyframes.clear();
    audio.speed_offset = 0.;
    audio.speed_reverse = None;
    audio.playback = Default::default();
    audio.echo = Default::default();
    audio.waveform_enabled = false;
    audio.blend = Default::default();
    audio.depth = Default::default();
    audio.flip_horizontal = false;
    audio.clipping = false;
    audio.always_on_top = false;
    audio.fade = Default::default();
    audio.effects.clear();
    audio.ymmp_opaque = None;
    let custom = crate::ymmp_caption::custom(item);
    crate::ymmp_caption::apply(item, character, &mut audio)
        .map_err(|error| format!("VoiceItem caption: {error}"))?;
    let settings = if custom {
        item
    } else {
        character.unwrap_or(item)
    };
    // Character captions have their own marker grid, independent of the voice's mixer.
    let inherited_markers;
    let duration = audio.duration_frames;
    let markers = if !custom && character.is_some() && settings["JimakuKeyFrames"].is_object() {
        audio.duration_frames = super::character_defaults::duration(settings, "JimakuLength", "JimakuKeyFrames")?;
        inherited_markers = crate::ymmp_animation::parse_markers(settings.get("JimakuKeyFrames"), audio.duration_frames)?;
        audio.shared_keyframes = inherited_markers.iter().map(|frame|
            audio.start_frame.checked_add(*frame).ok_or("caption marker exceeds frame range")
        ).collect::<Result<_, _>>()?;
        inherited_markers.as_slice()
    } else {
        markers
    };
    let key = |custom_key, inherited| {
        if custom || character.is_none() {
            custom_key
        } else {
            inherited
        }
    };
    let decode = |name, default| {
        crate::ymmp_animation::decode(
            settings.get(name),
            markers,
            audio.start_frame,
            audio.duration_frames,
            fps,
            default,
        )
        .map_err(|error| format!("VoiceItem {name}: {error}"))
    };
    for (name, legacy, keys) in [
        ("FontSize", "FontSize", &mut audio.text_font_size_keyframes),
        ("LetterSpacing2", "LetterSpacing", &mut audio.text_letter_spacing_keyframes),
        ("LineHeight2", "LineHeight", &mut audio.text_line_height_keyframes),
        ("MaxWidth", "MaxWidth", &mut audio.text_max_width_keyframes),
    ] {
        let name = if settings[name].is_null() { legacy } else { name };
        if !crate::ymmp_animation::is_static(settings.get(name)) {
            *keys = decode(name, 0.)?.1;
        }
    }
    (audio.position_x, audio.position_x_keyframes) = decode(key("JimakuX", "X"), audio.position_x)?;
    (audio.position_y, audio.position_y_keyframes) = decode(key("JimakuY", "Y"), audio.position_y)?;
    (audio.scale, audio.scale_keyframes) = decode(key("JimakuZoom", "Zoom"), audio.scale)?;
    (audio.opacity, audio.opacity_keyframes) =
        decode(key("JimakuOpacity", "Opacity"), audio.opacity)?;
    (audio.rotation, audio.rotation_keyframes) =
        decode(key("JimakuRotation", "Rotation"), audio.rotation)?;
    let flag = |name| super::optional_bool(settings, name, "VoiceItem caption");
    audio.flip_horizontal = flag(key("JimakuIsInverted", "IsInverted"))?;
    audio.always_on_top = flag(key("JimakuIsAlwaysOnTop", "IsAlwaysOnTop"))?;
    audio.clipping = flag(key(
        "JimakuIsClippingWithObjectAbove",
        "IsClippingWithObjectAbove",
    ))?;
    audio.depth.ordered = flag(key("JimakuIsZOrderEnabled", "IsZOrderEnabled"))?;
    (audio.depth.z, audio.z_keyframes) = decode(key("JimakuZ", "Z"), audio.depth.z)?;
    audio.blend = crate::blend::Blend::decode(settings.get(key("JimakuBlend", "Blend")))
        .ok_or("VoiceItem caption: unsupported blend")?;
    audio.fade.in_seconds =
        super::static_value(settings, "JimakuFadeIn", 0., "VoiceItem caption")? as f32;
    audio.fade.out_seconds =
        super::static_value(settings, "JimakuFadeOut", 0., "VoiceItem caption")? as f32;
    if let Some(effects) = settings.get("JimakuVideoEffects").filter(|v| !v.is_null()) {
        let (decoded, opaque) = crate::ymmp_effects::decode_for_clip_with_opaque(
            &serde_json::json!({"VideoEffects":effects}),
            audio.kind,
            "VoiceItem caption",
            audio.start_frame,
            audio.duration_frames,
            fps,
            markers,
        )?;
        audio.effects = decoded;
        if !opaque.is_empty() {
            audio.ymmp_opaque = Some(Box::new(crate::document::YmmpOpaque {
                shape: None,
                effects: opaque,
            }));
        }
    }
    if duration != audio.duration_frames {
        crate::voice_defaults::resize_caption(&mut audio, duration)?;
    }
    Ok(audio)
}

fn decode_cache(encoded: &str) -> Result<Vec<u8>, String> {
    if encoded.len() > MAX_VOICE_WAV_BYTES.div_ceil(3) * 4 {
        return Err("VoiceItem VoiceCache exceeds 64 MiB".into());
    }
    let compressed = STANDARD
        .decode(encoded)
        .map_err(|e| format!("VoiceCache: {e}"))?;
    if compressed.starts_with(b"RIFF") {
        return Ok(compressed);
    }
    let mut wav = Vec::new();
    let result = brotli::Decompressor::new(compressed.as_slice(), 8192)
        .take(MAX_VOICE_WAV_BYTES as u64 + 1)
        .read_to_end(&mut wav);
    if wav.len() > MAX_VOICE_WAV_BYTES {
        return Err("VoiceCache expands beyond 64 MiB".into());
    }
    // YMM flushes the Brotli stream before disposal. A complete RIFF may precede the final stream marker.
    if let Err(error) = result
        && riff_wav(&wav).is_err()
    {
        return Err(format!("VoiceCache Brotli: {error}"));
    }
    Ok(wav)
}

fn riff_wav(bytes: &[u8]) -> Result<&[u8], String> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("VoiceItem VoiceCache is not a RIFF/WAVE file".into());
    }
    let length = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize + 8;
    if length < 12 || length > bytes.len() || length > MAX_VOICE_WAV_BYTES {
        return Err("VoiceItem VoiceCache has an invalid RIFF length".into());
    }
    let mut offset = 12;
    let mut format = false;
    let mut data = false;
    while offset < length {
        let end_header = offset
            .checked_add(8)
            .filter(|end| *end <= length)
            .ok_or("VoiceItem VoiceCache has a truncated RIFF chunk")?;
        let size = u32::from_le_bytes(bytes[offset + 4..end_header].try_into().unwrap()) as usize;
        let end = end_header
            .checked_add(size)
            .filter(|end| *end <= length)
            .ok_or("VoiceItem VoiceCache has a truncated RIFF chunk")?;
        format |= &bytes[offset..offset + 4] == b"fmt ";
        data |= &bytes[offset..offset + 4] == b"data";
        offset = end
            .checked_add(size & 1)
            .filter(|end| *end <= length)
            .ok_or("VoiceItem VoiceCache has a truncated RIFF chunk")?;
    }
    if offset != length || !format || !data {
        return Err("VoiceItem VoiceCache is not a complete WAV file".into());
    }
    Ok(&bytes[..length])
}

pub(super) struct CacheTransaction {
    output: PathBuf,
    directory: Option<PathBuf>,
    next_file: usize,
    committed: bool,
}

impl CacheTransaction {
    pub(super) fn new(output: &Path) -> Self {
        Self {
            output: output.to_owned(),
            directory: None,
            next_file: 0,
            committed: false,
        }
    }

    pub(super) fn commit(&mut self) {
        self.committed = true;
    }

    fn write(&mut self, wav: &[u8]) -> Result<PathBuf, String> {
        if self.directory.is_none() {
            let parent = self
                .output
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let parent = parent
                .canonicalize()
                .map_err(|error| format!("output directory cannot be resolved: {error}"))?;
            let directory = (0..100)
                .find_map(|_| {
                    let id = CACHE_ID.fetch_add(1, Ordering::Relaxed);
                    let path =
                        parent.join(format!(".svvm-voice-cache-{}-{id}", std::process::id()));
                    match fs::create_dir(&path) {
                        Ok(()) => Some(Ok(path)),
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => None,
                        Err(error) => Some(Err(error)),
                    }
                })
                .ok_or_else(|| "could not allocate a unique VoiceItem media cache".to_owned())?
                .map_err(|error| format!("cannot create VoiceItem media cache: {error}"))?;
            self.directory = Some(directory);
        }
        let path = self
            .directory
            .as_ref()
            .unwrap()
            .join(format!("voice-{}.wav", self.next_file));
        self.next_file += 1;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| format!("cannot create VoiceItem WAV cache: {error}"))?;
        file.write_all(wav)
            .map_err(|error| format!("cannot write VoiceItem WAV cache: {error}"))?;
        Ok(path)
    }
}

impl Drop for CacheTransaction {
    fn drop(&mut self) {
        if !self.committed {
            if let Some(directory) = &self.directory {
                let _ = fs::remove_dir_all(directory);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn extracts_only_bounded_valid_wav_without_overwriting() {
        let root = std::env::temp_dir().join(format!(
            "voice-item-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let wav = b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0";
        let mut compressed = Vec::new();
        brotli::CompressorWriter::new(&mut compressed, 4096, 4, 20)
            .write_all(wav)
            .unwrap();
        let item = json!({"FilePath":"","VoiceCache":STANDARD.encode(&compressed)});
        let output = root.join("out.svvm");
        let mut transaction = CacheTransaction::new(&output);
        let (first, first_recorded) = source(
            &item,
            &root,
            None,
            &root.join("edit.ymmp"),
            &output,
            &mut transaction,
        )
        .unwrap();
        let (second, second_recorded) = source(
            &item,
            &root,
            None,
            &root.join("edit.ymmp"),
            &output,
            &mut transaction,
        )
        .unwrap();
        assert!(!first_recorded && !second_recorded);
        let first = first.unwrap();
        let second = second.unwrap();
        assert_ne!(first, second);
        assert_eq!(Path::new(&first).parent(), Path::new(&second).parent());
        assert_eq!(fs::read(first).unwrap(), wav);
        transaction.commit();
        assert!(riff_wav(b"not wav").is_err());
        assert!(decode_cache("AAAA====").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resolves_recorded_hatsuon_wav_only_when_safe_and_present() {
        let root = std::env::temp_dir().join(format!(
            "voice-item-recording-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let wav = b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0";
        fs::write(root.join("voice.wav"), wav).unwrap();
        fs::write(root.join("still.png"), b"not audio").unwrap();
        let output = root.join("out.svvm");
        let input = root.join("edit.ymmp");
        let project_path = Some(r"C:\project\edit.ymmp");
        let mut transaction = CacheTransaction::new(&output);
        let (path, recorded) = source(
            &json!({"Hatsuon":r"C:\project\voice.wav"}),
            &root, project_path, &input, &output, &mut transaction,
        ).unwrap();
        assert!(recorded);
        assert_eq!(fs::read(path.unwrap()).unwrap(), wav);
        let (path, recorded) = source(
            &json!({"FilePath":"missing.wav", "Hatsuon":r"C:\project\voice.wav"}),
            &root, project_path, &input, &output, &mut transaction,
        ).unwrap();
        assert!(recorded);
        assert_eq!(fs::read(path.unwrap()).unwrap(), wav);
        assert!(source(
            &json!({"Hatsuon":r"C:\project\missing.wav"}),
            &root, project_path, &input, &output, &mut transaction,
        ).is_err());
        assert!(source(
            &json!({"Hatsuon":r"C:\outside\voice.wav"}),
            &root, project_path, &input, &output, &mut transaction,
        ).is_err());
        assert!(source(
            &json!({"Hatsuon":"voice.wav"}),
            &root, project_path, &input, &output, &mut transaction,
        ).unwrap().0.is_none());
        assert!(source(
            &json!({"Hatsuon":"コンニチハ"}),
            &root, project_path, &input, &output, &mut transaction,
        ).unwrap().0.is_none());
        assert!(source(
            &json!({"FilePath":"still.png"}),
            &root, project_path, &input, &output, &mut transaction,
        ).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn maps_non_voicevox_item_with_audio_to_recorded_dialogue() {
        let root = std::env::temp_dir().join(format!(
            "voice-item-recorded-dialogue-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let wav = b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0";
        fs::write(root.join("voice.wav"), wav).unwrap();
        let output = root.join("out.svvm");
        let input = root.join("edit.ymmp");
        let item = json!({
            "CharacterName":"録音", "Serif":"収録音声", "FilePath":"voice.wav", "Hatsuon":r"C:\project\voice.wav",
            "VoiceParameter":{"$type":"YukkuriMovieMaker.Voice.SAPI5VoiceParameter, YukkuriMovieMaker"}
        });
        let mut transaction = CacheTransaction::new(&output);
        let (source_path, recorded) = source(&item, &root, None, &input, &output, &mut transaction).unwrap();
        assert!(recorded);
        let (line, profile) = line(&item, "VoiceItem", None, false, recorded).unwrap().unwrap();
        assert!(!line.custom_reading);
        assert_eq!((line.character.as_str(), line.text.as_str(), line.spoken_text.as_str(), line.speaker),
            ("録音", "収録音声", "収録音声", 0));
        assert_eq!(profile.settings().0, 0);
        assert!(line.source.is_default());
        let mut mixed = item.clone();
        mixed["SVVM"] = json!({"Source":{"engine":"style_bert_vits2","model":"2","voice":"speaker"},
            "StyleID":12, "SpokenText":"よみ", "Tuning":{"speed":1.5}});
        let (restored, profile) = super::line(&mixed, "VoiceItem", None, false, true).unwrap().unwrap();
        assert_eq!(restored.source, *profile.source());
        assert_eq!(restored.source.engine, crate::voice::Engine::StyleBertVits2);
        assert_eq!((restored.speaker, restored.spoken_text.as_str()), (12, "よみ"));
        assert_eq!(profile.settings().1.speed, Some(1.5));
        assert_eq!(line.tuning, None);
        assert_eq!(fs::read(source_path.unwrap()).unwrap(), wav);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn matches_unique_grouped_caption_even_when_edited() {
        let voice = json!({
            "JimakuVisibility": 2, "Serif": "original", "Group": 4,
            "Frame": 10, "Length": 20
        });
        assert!(has_companion_caption(&[
            json!({"$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker", "Group":4}),
            json!({"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker", "Text":"edited", "Group":4, "Frame":10, "Length":20})
        ], &voice));
        assert!(!has_companion_caption(&[
            json!({"$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker", "Group":4}),
            json!({"$type":"TextItem", "Text":"edited", "Group":5, "Frame":10, "Length":20})
        ], &voice));
        assert!(!has_companion_caption(&[
            json!({"$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker", "Group":4}),
            json!({"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker", "Text":"one", "Group":4, "Frame":10, "Length":20}),
            json!({"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker", "Text":"two", "Group":4, "Frame":10, "Length":20})
        ], &voice));
        let defaults = json!({"JimakuVisibility":2, "Group":4});
        assert!(has_companion_caption(&[
            json!({"$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker", "Group":4}),
            json!({"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker", "Group":4, "Frame":0, "Length":1})
        ], &defaults));
    }

    #[test]
    fn ungrouped_simultaneous_text_is_not_assumed_to_be_a_companion() {
        let voice = json!({
            "JimakuVisibility": "Hidden", "Serif": "same",
            "Frame": 10, "Length": 20
        });
        assert!(!has_companion_caption(&[
            json!({"$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker", "Group":0}),
            json!({"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker", "Text":"same", "Group":0, "Frame":10, "Length":20})
        ], &voice));
        assert!(!has_companion_caption(&[
            json!({"$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker", "Group":0}),
            json!({"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker", "Text":"edited", "Group":0, "Frame":10, "Length":20})
        ], &voice));
    }

    #[test]
    fn decodes_animated_caption_z_from_jimaku_settings() {
        let audio = crate::document::clip(1, "voice", 0, 12, crate::document::ClipKind::Audio);
        let caption = caption(
            &json!({"Serif":"caption","JimakuVisibility":"Custom","JimakuIsZOrderEnabled":true,
                "JimakuKeyFrames":{"Frames":[4]},
                "JimakuZ":{"AnimationType":"直線移動","Values":[{"Value":-10.0},{"Value":20.0},{"Value":40.0}]}}),
            None,
            audio,
            2,
            30,
            &[4],
        ).unwrap();
        assert_eq!(caption.depth, crate::document::ClipDepth { z: -10.0, ordered: true });
        assert_eq!(caption.z_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(0, -10.0), (4, 20.0), (12, 40.0)]);
    }

    #[test]
    fn caption_drops_audio_only_state() {
        let mut audio = crate::document::clip(
            1,
            "voice",
            0,
            12,
            crate::document::ClipKind::Audio,
        );
        audio.recorded = true;
        audio.sound.volume = 250.;
        audio.sound.pan = 40.;
        let key = svvm_core::animation::Keyframe {
            frame: 0,
            value: 1.,
            interpolation: Default::default(),
        };
        audio.volume_keyframes.push(key);
        audio.pan_keyframes.push(key);
        audio.speed_keyframes.push(key);
        audio.speed_offset = 0.5;
        audio.speed_reverse = Some(true);
        let caption = caption(
            &json!({"Serif":"caption"}),
            None,
            audio,
            2,
            30,
            &[],
        )
        .unwrap();
        assert_eq!(caption.sound, Default::default());
        assert!(!caption.recorded);
        assert!(caption.volume_keyframes.is_empty());
        assert!(caption.pan_keyframes.is_empty());
        assert!(!crate::speed::animated(&caption));
    }

    #[test]
    fn maps_voicevox_dialogue_and_keeps_missing_media_empty() {
        let item = json!({
            "CharacterName":"ずんだもん", "Serif":"こんにちは", "Hatsuon":"コンニチハ",
            "VoiceParameter":{"$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker", "StyleID":3, "Speed":125, "Pitch":110.0, "Intonation":80.0, "MorphingStyleID":-1, "MorphingRate":0}
        });
        let (line, profile) = line(&item, "VoiceItem", None, false, false).unwrap().unwrap();
        assert_eq!(
            (
                line.character.as_str(),
                line.text.as_str(),
                line.spoken_text.as_str(),
                line.speaker
            ),
            ("ずんだもん", "こんにちは", "コンニチハ", 3)
        );
        assert!(line.custom_reading);
        assert_eq!(line.pronounce, None);
        let line_tuning = line.tuning.unwrap();
        assert_eq!(line_tuning.speed, Some(1.25));
        assert_eq!(line_tuning.morphing_style_id, Some(-1));
        assert_eq!(line_tuning.morphing_rate, Some(0.0));
        assert_eq!(profile.settings().0, 3);
        let item = json!({"CharacterName":"ずんだもん", "Serif":"こんにちは"});
        let mut transaction = CacheTransaction::new(Path::new("out.svvm"));
        assert!(
            source(
                &item,
                Path::new("."),
                None,
                Path::new("edit.ymmp"),
                Path::new("out.svvm"),
                &mut transaction
            )
            .unwrap()
            .0.is_none()
        );
    }
}
