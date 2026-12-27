use crate::document::{Clip, ClipAudio, ClipFade, ClipKind, LayerItem, Project, Shape, ShapeKind, StarRoundTarget, TextDecoration, TextStyle, Track, TrackKind, YmmpOpaque, YmmpOpaqueShape, DEFAULT_TRACK_COLOR};
use serde_json::{json, Value};
use std::{collections::{BTreeMap, BTreeSet}, fs, path::{Path, PathBuf}};
mod voice_item;
mod character_defaults;

mod portrait_item;

/// Read-only structural inspection of a YMM4 `.ymmp` document.
pub fn inspect(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let root: Value = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    inspect_value(&root)
}

/// Convert the supported subset of a YMM4 project without modifying either file.
pub fn import(input: &Path, output: &Path) -> Result<Project, String> {
    let text = fs::read_to_string(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let root: Value = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text))
        .map_err(|e| format!("{}: {e}", input.display()))?;
    import_value(&root, input, output)
}
fn import_value(root: &Value, input: &Path, output: &Path) -> Result<Project, String> {
    let timelines = match (root.get("Timelines").and_then(Value::as_array), root.get("Timeline")) {
        (Some(timelines), _) if !timelines.is_empty() => timelines,
        (Some(_), _) => return Err("Timelines array is empty".into()),
        (_, Some(timeline)) if timeline.is_object() => std::slice::from_ref(timeline),
        _ => return Err("unrecognized YMMP root: expected Timeline object or non-empty Timelines array".into()),
    };
    let mut scene_ids = BTreeMap::new();
    for (index, timeline) in timelines.iter().enumerate() {
        let Some(id) = timeline.get("ID").and_then(Value::as_str) else { continue };
        if id.is_empty() || scene_ids.insert(id.to_ascii_lowercase(), index).is_some() {
            return Err(format!("Timeline {index} has a missing or duplicate ID"));
        }
    }
    let project_file_path = root.get("FilePath").and_then(Value::as_str);
    let character_configs = root.get("Characters").and_then(Value::as_array).map(Vec::as_slice);
    let mut line_styles = BTreeMap::new();
    let mut ambiguous_styles = BTreeSet::new();
    for item in timelines.iter().flat_map(|timeline| timeline["Items"].as_array().into_iter().flatten()) {
        if type_name(item) != Some("VoiceItem") { continue; }
        let Some(name) = item["CharacterName"].as_str().map(str::trim).filter(|name| !name.is_empty()) else { continue };
        if let Some(style) = crate::ymmp_voice::speaker(item)?
            && line_styles.insert(name, style).is_some_and(|previous| previous != style)
        {
            ambiguous_styles.insert(name);
        }
    }
    let mut voice_cache = crate::ymmp::voice_item::CacheTransaction::new(output);
    let mut projects = timelines.iter().enumerate().map(|(index, timeline)| {
        import_timeline(timeline, input, output, index, &scene_ids, project_file_path,
            character_configs, &ambiguous_styles, &mut voice_cache)
    });
    let mut project = projects.next().unwrap()?;
    let mut additional_scenes = projects.collect::<Result<Vec<_>, _>>()?;
    let mut ambiguous = BTreeSet::new();
    for scene in &additional_scenes {
        for (name, profile) in &scene.voice_characters {
            if ambiguous.contains(name) { continue; }
            if project.voice_characters.get(name).is_some_and(|existing| existing != profile) {
                project.voice_characters.remove(name);
                ambiguous.insert(name.clone());
            } else {
                project.voice_characters.insert(name.clone(), profile.clone());
            }
        }
    }
    // Explicit character defaults take precedence over profiles inferred from individual lines.
    for character in character_configs.unwrap_or_default() {
        let Some(name) = character["Name"].as_str().map(str::trim).filter(|s| !s.is_empty()) else { continue };
        if character["Voice"]["API"] != "voicevox" { continue; }
        if let Some(style) = crate::ymmp_voice::speaker(character)? {
            let mut tuning = crate::ymmp_voice::tuning(character)?;
            if let Some(volume) = character.get("SVVMVoiceVolume") {
                tuning.volume = Some(volume.as_f64().ok_or("invalid SVVMVoiceVolume")? as f32);
                tuning.validate()?;
            }
            let portrait = character.get("SVVMPortraitSource").map(|value| {
                let source = value.as_str().ok_or("invalid SVVMPortraitSource")?;
                let base = input.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
                let closed = resolve_media(base, source, project_file_path, input, output, false)?;
                let folder = closed.parent().ok_or("Missing portrait folder")?;
                if portrait_source(folder)? != closed { return Err("Expected closed portrait image for SVVMPortraitSource".to_owned()); }
                folder.to_str().map(str::to_owned).ok_or_else(|| "Portrait path is not UTF-8".to_owned())
            }).transpose()?;
            let mut native = character_defaults::decode(character, project.frame_rate_num)
                .map_err(|error| format!("{name}: {error}"))?;
            native.shortcut = speaker_key(character.get("KeyGesture").unwrap_or(&Value::Null));
            native.color = match character.get("Color").filter(|value| !value.is_null()) {
                None => None,
                Some(value) => Some(parse_argb(value).ok_or_else(|| format!("{name}: invalid Character Color"))?),
            };
            let mut defaults = if !native.is_empty() {
                Some(Box::new(native))
            } else {
                character.get("SVVMDialogueDefaults").map(|value|
                    serde::Deserialize::deserialize(value)
                        .map_err(|error| format!("{name}: invalid dialogue defaults: {error}"))).transpose()?
            };
            if let Some(value) = character.get("Layer") {
                let layer = value.as_u64().filter(|layer| *layer <= 500)
                    .ok_or_else(|| format!("{name}: Character Layer must be an integer from 0 to 500"))?;
                if layer != 0 || defaults.is_some() {
                    defaults.get_or_insert_with(Default::default).layer = layer as u16;
                }
            }
            if let Some(data) = &mut defaults {
                let base = input.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
                data.map_paths(|source| {
                    *source = resolve_media(base, source, project_file_path, input, output, false)?
                        .into_os_string().into_string().map_err(|_| "Invalid default media path")?;
                    Ok(())
                })?;
            }
            project.voice_characters.insert(name.to_owned(), crate::document::VoiceProfile::Configured { source: Default::default(),
                style, tuning, portrait, defaults,
            });
        }
    }
    for scene in &mut additional_scenes { scene.voice_characters.clear(); }
    project.additional_scenes = additional_scenes;
    let scene_count = project.additional_scenes.len() + 1;
    project.selected_timeline_index = match root.get("SelectedTimelineIndex") {
        None | Some(Value::Null) => 0,
        Some(value) => usize::try_from(value.as_u64()
            .ok_or("SelectedTimelineIndex must be a non-negative integer")?)
            .unwrap_or(usize::MAX).min(scene_count - 1),
    };
    project.layout_xml = match root.get("LayoutXml") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_str().ok_or("LayoutXml must be a string")?.to_owned()),
    };
    project.tool_states = optional_project_object(root, "ToolStates")?;
    project.characters = optional_project_array(root, "Characters")?;
    if let Some(entries) = root.get("SVVMPronunciation") {
        for entry in entries.as_array().ok_or("SVVMPronunciation must be an array")? {
            let [term, reading]: [String; 2] = serde::Deserialize::deserialize(entry)
                .map_err(|error| format!("Invalid SVVMPronunciation entry: {error}"))?;
            if project.pronunciation.insert(term, reading).is_some() {
                return Err("Duplicate SVVMPronunciation term".into());
            }
        }
    }
    project.collapsed_groups = match root.get("CollapsedGroups") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(values)) => values.iter().enumerate().map(|(index, value)| {
            value.as_str().map(str::to_owned).ok_or_else(|| format!("CollapsedGroups[{index}] must be a string"))
        }).collect::<Result<_, _>>()?,
        Some(_) => return Err("CollapsedGroups must be an array of strings".into()),
    };
    project.validate()?;
    voice_cache.commit();
    Ok(project)
}

fn optional_project_object(root: &Value, key: &str) -> Result<Option<Value>, String> {
    match root.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) if value.is_object() => Ok(Some(value.clone())),
        Some(_) => Err(format!("{key} must be an object")),
    }
}

fn optional_project_array(root: &Value, key: &str) -> Result<Option<Value>, String> {
    match root.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) if value.is_array() => Ok(Some(value.clone())),
        Some(_) => Err(format!("{key} must be an array")),
    }
}

pub(crate) fn speaker_key(value: &Value) -> Option<crate::shortcuts::SpeakerKey> {
    fn number(value: &Value) -> Option<u8> {
        value.as_u64().and_then(|n| n.try_into().ok()).or_else(|| value.as_str()?.parse().ok())
    }
    let key = value.get("Key")?;
    let code = if let Some(code) = number(key) { code } else {
        match key.as_str()?.as_bytes() {
            [b'D', digit @ b'0'..=b'9'] => 34 + (digit - b'0'),
            [letter @ b'A'..=b'Z'] => 44 + (letter - b'A'),
            [b'F', ..] => {
                let n = key.as_str()?[1..].parse::<u8>().ok()?;
                if !(1..=24).contains(&n) { return None; }
                89 + n
            }
            _ => return None,
        }
    };
    let modifiers = value.get("Modifiers")?;
    let bits = if let Some(bits) = number(modifiers) { bits } else {
        let mut bits = 0;
        for name in modifiers.as_str()?.split(',').map(str::trim) {
            bits |= match name {
                "None" => 0, "Alt" => 1, "Control" => 2, "Shift" => 4, _ => return None,
            };
        }
        bits
    };
    crate::shortcuts::SpeakerKey::from_wpf(code, bits)
}

fn import_timeline(timeline: &Value, input: &Path, output: &Path, scene_index: usize, scene_ids: &BTreeMap<String, usize>, project_file_path: Option<&str>, character_configs: Option<&[Value]>, ambiguous_styles: &BTreeSet<&str>, voice_cache: &mut crate::ymmp::voice_item::CacheTransaction) -> Result<Project, String> {
    let items = timeline.get("Items").and_then(Value::as_array)
        .ok_or_else(|| format!("Timeline {scene_index} has no Items array"))?;
    let video = timeline.get("VideoInfo").ok_or_else(|| format!("Timeline {scene_index} has no VideoInfo"))?;
    let width = positive(video, "Width")?;
    let height = positive(video, "Height")?;
    let fps = positive(video, "FPS")?;
    let audio_sample_rate = if video.get("Hz").is_some() {
        u32::try_from(positive(video, "Hz")?).ok().filter(|&rate| crate::document::valid_audio_sample_rate(rate))
            .ok_or_else(|| format!("Timeline {scene_index}: Hz must be between 8000 and 192000"))?
    } else {
        crate::document::DEFAULT_AUDIO_SAMPLE_RATE
    };
    let background_argb = match video.get("BackgroundColor") {
        None => 0,
        Some(color) => parse_argb(color)
            .ok_or_else(|| format!("Timeline {scene_index}: invalid BackgroundColor"))?,
    };
    if fps > 240 || width > 16_384 || height > 16_384 {
        return Err("video dimensions or frame rate exceed YMM4 supported ranges".into());
    }
    let project_dir = input.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let mut tracks: BTreeMap<i64, Track> = parse_layer_settings(timeline, scene_index)?
        .into_iter()
        .map(|(layer, (name, visible, color_argb, volume))| (layer, Track {
            id: layer as u64 + 1,
            audio: Default::default(),
            name: name.unwrap_or_default(),
            kind: TrackKind::Mixed,
            visible,
            muted: false,
            color_argb,
            volume,
            clips: Vec::new(),
        }))
        .collect();
    let caption_layers = voice_caption_layers(items, &tracks)
        .map_err(|_| format!("Timeline {scene_index}: no free layer for VoiceItem captions"))?;
    for layer in caption_layers.iter().flatten().copied().collect::<BTreeSet<_>>() {
        tracks.entry(layer).or_insert_with(|| Track {
            id: layer as u64 + 1,
            audio: Default::default(),
            name: String::new(),
            kind: TrackKind::Text,
            visible: true,
            muted: false,
            color_argb: DEFAULT_TRACK_COLOR,
            volume: 100.0,
            clips: Vec::new(),
        });
    }
    let mut groups = BTreeMap::new();
    let mut voice_characters = BTreeMap::new();
    let mut ambiguous_voice_characters = BTreeSet::new();
    let mut max_layer = tracks.keys().next_back().copied();
    for (index, item) in items.iter().enumerate() {
        let label = format!("Timeline {scene_index} item {index}");
        let kind = type_name(item).ok_or_else(|| {
            let raw = item.get("$type").and_then(Value::as_str).unwrap_or("(missing)");
            format!("{label}: unsupported item type {raw}")
        })?;

        let scene_ref = if kind == "SceneItem" {
            let id = item.get("SceneId").and_then(Value::as_str)
                .ok_or_else(|| format!("{label}: SceneId is missing or invalid"))?;
            Some(*scene_ids.get(&id.to_ascii_lowercase())
                .ok_or_else(|| format!("{label}: SceneId references a missing or ambiguous timeline"))?)
        } else {
            None
        };
        let timer_item = kind == "ShapeItem" && is_timer_shape(item, &label)?;
        let svg_source = if kind == "ShapeItem" {
            crate::svg_shape::parameter_source(item, &label)?
        } else {
            None
        };
        let is_svg_shape = svg_source.is_some();
        let (clip_kind, track_kind) = match kind {
            "VoiceItem" => (ClipKind::Audio, TrackKind::Audio),
            "TextItem" => (ClipKind::Text, TrackKind::Text),
            "ImageItem" | "TransitionItem" | "TachieItem" | "TachieFaceItem" => (ClipKind::Image, TrackKind::Video),
            "VideoItem" => (ClipKind::Video, TrackKind::Video),
            "AudioItem" => (ClipKind::Audio, TrackKind::Audio),
            "SceneItem" => (ClipKind::Video, TrackKind::Video),
            "ShapeItem" if timer_item => (ClipKind::Text, TrackKind::Text),
            "ShapeItem" => (ClipKind::Image, TrackKind::Video),
            "FrameBufferItem" | "GroupItem" | "EffectItem" => (ClipKind::Image, TrackKind::Video),
            other => return Err(format!("{label}: unsupported item type {other}")),
        };
        let start = nonnegative(item, "Frame", 0, &label)?;
        let duration = positive_default(item, "Length", 1, &label)?;
        let markers = crate::ymmp_animation::parse_markers(item.get("KeyFrames"), duration)
            .map_err(|error| format!("{label}: {error}"))?;
        let decoded_transition = if kind == "TransitionItem" {
            decode_transition(item, &label, &markers, start, duration, fps as u32)?
        } else {
            DecodedTransition::default()
        };
        let transition = decoded_transition.interpolation;
        let transition_style = decoded_transition.style;
        let TransitionChannels {
            angle: transition_angle_keyframes,
            fade_start: transition_fade_start_keyframes,
            slices: transition_slices_keyframes,
            shift: transition_shift_keyframes,
            fov: transition_fov_keyframes,
            fit: transition_fit_keyframes,
            shadow: transition_shadow_keyframes,
            radius: transition_radius_keyframes,
            lines: transition_lines_keyframes,
            randomness: transition_randomness_keyframes,
            tolerance: transition_tolerance_keyframes,
        } = decoded_transition.channels;
        let mut channels = ShapeChannels::default();
        let mut opaque_shape = if kind == "ShapeItem" && !timer_item && svg_source.is_none() {
            opaque_iyahon_shape(item, &label)?
        } else { None };
        let geometry = if kind == "EffectItem" || kind == "ShapeItem" && !timer_item
            && svg_source.is_none() && opaque_shape.is_none()
        {
            Some(parse_shape(item, &label, [width as u32, height as u32], &markers,
                start, duration, fps as u32, &mut channels)?)
        } else { None };
        let shape = geometry.filter(|_| kind == "ShapeItem");
        let mut mask_blur_keyframes = Vec::new();
        let layer_item = match kind {
            "FrameBufferItem" => Some(LayerItem::FrameBuffer {
                clear_background: optional_bool(item, "ClearBackground", &label)?,
                alpha: optional_bool(item, "IsAlphaEnabled", &label)?,
                frame_out: optional_bool(item, "IsFrameOutImageRenderingEnabled", &label)?,
            }),
            "GroupItem" => Some(LayerItem::Group {
                range: u32::try_from(nonnegative(item, "GroupRange", 50, &label)?)
                    .map_err(|_| format!("{label}: invalid GroupRange"))?,
                group_only: optional_bool(item, "IsGroupOnly", &label)?,
                composite: optional_bool(item, "IsComposite", &label)?,
                audio_composite: optional_bool(item, "IsAudioComposite", &label)?,
                center: match item.get("CompositeCenter") {
                    None | Some(Value::Null) => "ScreenCenter".to_owned(),
                    Some(Value::String(value)) if matches!(value.as_str(), "ScreenCenter" | "ImageCenter") => value.clone(),
                    Some(Value::Number(value)) if value.as_i64() == Some(0) => "ScreenCenter".to_owned(),
                    Some(Value::Number(value)) if value.as_i64() == Some(1) => "ImageCenter".to_owned(),
                    _ => return Err(format!("{label}: invalid CompositeCenter")),
                },
            }),
            "EffectItem" => {
                let blur;
                (blur, mask_blur_keyframes) = shape_channel(item, "Blur", 0., 0.0..=250.,
                    &markers, start, duration, fps as u32, &label)?;
                Some(LayerItem::Effect {
                    mask: geometry.expect("parsed effect mask"),
                    invert: optional_bool(item, "InvertMask", &label)?,
                    blur,
                })
            }
            _ => None,
        };
        let audio_track_index = match item.get("AudioTrackIndex").filter(|value| !value.is_null()) {
            None => 0,
            Some(value) => {
                let index = value.as_u64()
                    .filter(|index| *index <= 100_000)
                    .ok_or_else(|| format!("{label}: invalid AudioTrackIndex"))?;
                if index != 0 && !matches!(kind, "VideoItem" | "AudioItem") {
                    return Err(format!("{label}: AudioTrackIndex is supported only for direct video or audio items"));
                }
                index as usize
            }
        };
        let voice_source = if kind == "VoiceItem" {
            Some(crate::ymmp::voice_item::source(item, project_dir, project_file_path, input, output, voice_cache)?)
        } else {
            None
        };
        let voice_data = if kind == "VoiceItem" {
            crate::ymmp::voice_item::line(
                item, &label, character_configs,
                ambiguous_styles.contains(item["CharacterName"].as_str().unwrap_or("").trim()),
                voice_source.as_ref().is_some_and(|(source, recorded)| source.is_some() && *recorded),
            )?
        } else {
            None
        };
        if kind == "VoiceItem" && voice_data.is_none()
            && item.get("VoiceParameter").is_some_and(|value| !value.is_null())
            && voice_source.as_ref().is_none_or(|(source, _)| source.is_none())
        {
            return Err(format!("{label}: unsupported VoiceItem voice parameter"));
        }
        let source_group = match item.get("Group") {
            None => None,
            Some(value) => Some(i32::try_from(value.as_i64()
                .ok_or_else(|| format!("{label}: invalid Group"))?)
                .map_err(|_| format!("{label}: invalid Group"))?),
        };
        let group_id = source_group.filter(|group| *group != 0).map(|group| {
            let next = groups.len() as u64 + 1;
            *groups.entry(group).or_insert(next)
        });
        let layer = match item.get("Layer") {
            None => 0,
            Some(value) => value.as_i64().filter(|layer| (0..=999).contains(layer))
                .ok_or_else(|| format!("{label}: Layer must be an integer from 0 to 999"))?,
        };
        max_layer = Some(max_layer.map_or(layer, |max| max.max(layer)));
        let fade = ClipFade {
            in_seconds: static_value(item, if kind == "VoiceItem" { "VoiceFadeIn" } else { "FadeIn" }, 0.0, &label)? as f32,
            out_seconds: static_value(item, if kind == "VoiceItem" { "VoiceFadeOut" } else { "FadeOut" }, 0.0, &label)? as f32,
        };
        if !fade.validate() {
            return Err(format!("{label}: FadeIn/FadeOut must be between 0 and 100000 seconds"));
        }
        let always_on_top = optional_bool(item, "IsAlwaysOnTop", &label)?;
        let blend = crate::blend::Blend::decode(item.get("Blend"))
            .ok_or_else(|| format!("{label}: unsupported Blend: {}", item["Blend"]))?;
        let flip_horizontal = optional_bool(item, "IsInverted", &label)?;
        if flip_horizontal && matches!(kind, "AudioItem" | "VoiceItem") {
            return Err(format!("{label}: audio flipping is unsupported"));
        }
        let clipping = optional_bool(item, "IsClippingWithObjectAbove", &label)?;
        let (z, z_keyframes) = crate::ymmp_animation::decode(
            item.get("Z"), &markers, start, duration, fps as u32, 0.0,
        ).map_err(|error| format!("{label} Z: {error}"))?;
        if !(-100_000.0..=100_000.0).contains(&z)
            || z_keyframes.iter().any(|key| !(-100_000.0..=100_000.0).contains(&key.value))
        {
            return Err(format!("{label}: Z is out of range"));
        }
        let depth = crate::document::ClipDepth {
            z,
            ordered: optional_bool(item, "IsZOrderEnabled", &label)?,
        };
        let (playback, speed_keyframes) = parse_playback(item, kind, &label, &markers, start, duration, fps as u32)?;

        let speed_offset = item.get("SVVMSpeedOffset").filter(|value| !value.is_null())
            .map(|value| value.as_f64().ok_or_else(|| format!("{label}: invalid SVVMSpeedOffset")))
            .transpose()?.unwrap_or(0.0);
        let speed_reverse = item.get("SVVMSpeedReverse").filter(|value| !value.is_null())
            .map(|value| value.as_bool().ok_or_else(|| format!("{label}: invalid SVVMSpeedReverse")))
            .transpose()?;
        let content_offset = content_offset(item, kind, fps as u32, &label, speed_offset)?;
        reject_unmapped_settings(item, kind, &label)?;

        let (mut effects, mut opaque_effects) = crate::ymmp_effects::decode_for_clip_with_opaque(
            item, clip_kind, &label, start, duration, fps as u32, &markers)?;
        let resolve_effects = |effects: &mut [crate::document::ClipEffect]| -> Result<(), String> {
            for effect in effects {
                if let crate::document::ClipEffect::Standard(data) = effect.base_mut()
                    && data.entry.spec.file && !data.text.is_empty() {
                    data.text = resolve_media(project_dir, &data.text, project_file_path, input, output, false)?
                        .into_os_string().into_string().map_err(|_| "invalid effect media path")?;
                }
            }
            Ok(())
        };
        resolve_effects(&mut effects)?;
        let voice_face = if voice_data.is_some() {
            if let Some(face_path) = portrait_item::voice_face_source(item, &label)? {
                let source = face_path.map(|path| {
                    resolve_media(project_dir, path, project_file_path, input, output, false)
                        .map(|resolved| resolved.to_string_lossy().into_owned())
                        .map_err(|error| format!("{label}: {error}"))
                }).transpose()?;
                let face_effects = item.get("TachieFaceEffects").filter(|value| !value.is_null());
                let effects = if let Some(face_effects) = face_effects {
                    let wrapper = json!({
                        "$type":"YukkuriMovieMaker.Project.Items.TachieFaceItem, YukkuriMovieMaker",
                        "TachieFaceEffects":face_effects
                    });
                    let (mut effects, face_opaque) = crate::ymmp_effects::decode_for_clip_with_opaque(
                        &wrapper, ClipKind::Image, &format!("{label} TachieFaceEffects"),
                        start, duration, fps as u32, &markers,
                    )?;
                    resolve_effects(&mut effects)?;
                    opaque_effects.extend(face_opaque);
                    effects
                } else {
                    Vec::new()
                };
                (source.is_some() || !effects.is_empty())
                    .then_some(crate::document::VoiceFace { source, effects })
            } else {
                None
            }
        } else {
            None
        };
        let mut transition_before_effects = Vec::new();
        let mut transition_after_effects = Vec::new();
        if kind == "TransitionItem" {
            for (key, decoded) in [
                ("BeforeVideoEffects", &mut transition_before_effects),
                ("AfterVideoEffects", &mut transition_after_effects),
            ] {
                if let Some(value) = item.get(key).filter(|value| !value.is_null()) {
                    if !value.is_array() {
                        return Err(format!("{label}: invalid {key}"));
                    }
                    let wrapped = json!({"VideoEffects":value});
                    let (mut decoded_effects, mut transition_opaque) = crate::ymmp_effects::decode_for_clip_with_opaque(
                        &wrapped, clip_kind, &format!("{label} {key}"), start, duration, fps as u32, &markers,
                    )?;
                    resolve_effects(&mut decoded_effects)?;
                    for entry in &mut transition_opaque { entry.field = key.to_owned(); }
                    opaque_effects.extend(transition_opaque);
                    *decoded = decoded_effects;
                }
            }
        }
        let (voice_path, recorded) = voice_source.unwrap_or_default();
        let (source, media_name) = if kind == "VoiceItem" {
            (voice_path, None)
        } else if kind == "ShapeItem" && svg_source.is_some() {
            let source = svg_source.map(|source| {
                crate::svg_shape::file_source(&source).map_or_else(
                    || Ok(source.clone()),
                    |file| resolve_media(project_dir, file, project_file_path, input, output, false)
                        .map(|path| format!("svg-file:{}", path.to_string_lossy()))
                )
            }).transpose().map_err(|error| format!("{label}: {error}"))?;
            (source, None)
        } else if let Some(shape) = &opaque_shape
            && let Some(key) = shape_source_key(shape)
            && let Some(file) = shape.shape_parameter[key].as_str()
            && valid_shape_source(key, Path::new(file))
        {
            // Keep unresolved references opaque for lossless round trips. Never
            // let the live renderer open the raw reference from the YMMP.
            let path = resolve_media(project_dir, file, project_file_path, input, output, false).ok();
            (path.map(|p| p.to_string_lossy().into_owned()), None)
        } else if kind == "ShapeItem" && channels.audio_source.is_some() {
            let file = channels.audio_source.take().expect("audio spectrum source");
            let media_name = file.rsplit(['/', '\\']).next().map(str::to_owned);
            let resolved = resolve_media(project_dir, &file, project_file_path, input, output, false)
                .map_err(|e| format!("{label}: {e}"))?;
            (Some(resolved.to_string_lossy().into_owned()), media_name)
        } else if matches!(kind, "TextItem" | "ShapeItem" | "TransitionItem" | "FrameBufferItem" | "GroupItem" | "EffectItem") || scene_ref.is_some() {
            (None, None)
        } else {
            let file = if matches!(kind, "TachieItem" | "TachieFaceItem") {
                portrait_item::file_path(item, kind, &label)?
            } else {
                item.get("FilePath").and_then(Value::as_str).filter(|s| !s.is_empty())
            }.ok_or_else(|| format!("{label}: missing FilePath"))?;
            let linked_pose = kind == "ImageItem" && group_id.is_some()
                && item["SVVMPose"].as_str().is_some_and(crate::regenerate::is_pose_name);
            let media_name = file.rsplit(['/', '\\']).next().map(str::to_owned);
            let resolved = resolve_media(project_dir, file, project_file_path, input, output, linked_pose)
                .map_err(|e| format!("{label}: {e}"))?;
            (Some(resolved.to_string_lossy().into_owned()), media_name)
        };
        let manual_pose = kind == "ImageItem" && group_id.is_some()
            && item["SVVMManualPose"].as_bool() == Some(true)
            && item["SVVMPose"].as_str().is_some_and(crate::regenerate::is_pose_name);
        let pose = if manual_pose {
            item["SVVMPose"].as_str()
        } else if kind == "ImageItem" && group_id.is_some() {
            source.as_deref().and_then(|path| {
                item["SVVMPose"].as_str()
                    .filter(|name| crate::regenerate::pose_matches(Path::new(path), name))
            })
        } else { None };
        let name = if let Some(pose) = pose {
            pose.to_owned()
        }         else if kind == "TextItem" {
            item.get("Text").and_then(Value::as_str).filter(|s| !s.is_empty())
                .ok_or_else(|| format!("{label}: missing text"))?.to_owned()
        } else if timer_item { "タイマー".to_owned() }
        else if kind == "ShapeItem" && is_svg_shape { "SVG Shape".to_owned() }
        else if kind == "ShapeItem" { "Shape".to_owned() }
        else if kind == "TransitionItem" { "Transition".to_owned() }
        else if kind == "FrameBufferItem" { "Frame Buffer".to_owned()         } else if kind == "GroupItem" { "Group".to_owned() }
        else if kind == "EffectItem" { "Effect".to_owned()         } else if matches!(kind, "TachieItem" | "TachieFaceItem") {
            item.get("CharacterName").and_then(Value::as_str).filter(|name| !name.is_empty())
                .map(|character| format!("{character} portrait")).unwrap_or_else(|| media_name.clone().unwrap_or_else(|| "Portrait".to_owned()))
        } else if kind == "VoiceItem" {
            item.get("Serif").and_then(Value::as_str).filter(|text| !text.is_empty())
                .or_else(|| item.get("CharacterName").and_then(Value::as_str)).unwrap_or("Voice").to_owned()
        } else { media_name.unwrap_or_else(|| format!("Scene {scene_ref:?}")) };
        let decorations = if kind == "TextItem" {
            parse_decorations(item, &name, &label)?
        } else {
            Vec::new()
        };
        let mut text_font_size_keyframes = Vec::new();
        let mut text_line_height_keyframes = Vec::new();
        let mut text_letter_spacing_keyframes = Vec::new();
        let mut text_max_width_keyframes = Vec::new();
        let (timer, text_style) = if timer_item {
            let (timer, style) = parse_timer(item, &label)?;
            (Some(timer), Some(style))
        } else if matches!(clip_kind, ClipKind::Text) {
            let decode_text = |property, default| crate::ymmp_animation::decode(
                item.get(property), &markers, start, duration, fps as u32, default)
                .map_err(|e| format!("{label}: {property}: {e}"));
            let (font_size, font_keys) = decode_text("FontSize", 34.0)?;
            text_font_size_keyframes = font_keys;
            if !(1.0..=f32::from(TextStyle::MAX_FONT_SIZE)).contains(&font_size) || font_size.fract() != 0.0 {
                return Err(format!("{label}: FontSize must be a whole number between 1 and {}", TextStyle::MAX_FONT_SIZE));
            }
            let height_key = if item.get("LineHeight2").is_some_and(|v| !v.is_null()) {
                "LineHeight2"
            } else { "LineHeight" };
            let height = animation_base(item, height_key, 100., &label)?;
            if !crate::ymmp_animation::is_static(item.get(height_key)) {
                text_line_height_keyframes = decode_text(height_key, 100.)?.1;
            }
            let spacing = (height - 100.0) * f64::from(font_size) / 100.0;
            if text_line_height_keyframes.is_empty() && (!(0.0..=f64::from(u16::MAX)).contains(&spacing.round()) || (spacing - spacing.round()).abs() > 1e-9) {
                return Err(format!("{label}: {height_key} must correspond to 0–65535 whole pixels of extra line spacing"));
            }
            let font_color = match item.get("FontColor") {
                None => 0xffff_ffff,
                Some(color) => parse_argb(color)
                    .ok_or_else(|| format!("{label}: invalid FontColor"))?,
            };
            let outline = match item.get("StyleColor") {
                None => 0xff00_0000,
                Some(color) => parse_argb(color).filter(|argb| argb >> 24 == 255)
                    .ok_or_else(|| format!("{label}: StyleColor must be an opaque color"))?,
            };
            let [normal, light] = crate::caption_layout::border_widths(font_size as u16);
            use crate::document::TextShadow;
            let (outline_width, shadow, border_join) = match item.get("Style") {
                None | Some(Value::Null) => (0, None, crate::document::TextBorderJoin::Round),
                Some(v) if v == 0 || v == "Normal" => (0, None, crate::document::TextBorderJoin::Round),
                Some(v) if v == 1 || v == "Shadow" => (0, Some(TextShadow::Normal), crate::document::TextBorderJoin::Round),
                Some(v) if v == 2 || v == "ShadowLight" => (0, Some(TextShadow::Light), crate::document::TextBorderJoin::Round),
                Some(v) if v == 3 || v == "Border" => (normal, None, crate::document::TextBorderJoin::Round),
                Some(v) if v == 4 || v == "BorderLight" => (light, None, crate::document::TextBorderJoin::Round),
                Some(v) if v == 5 || v == "SharpBorder" => (normal, None, crate::document::TextBorderJoin::MiterOrBevel),
                Some(v) if v == 6 || v == "SharpBorderLight" => (light, None, crate::document::TextBorderJoin::MiterOrBevel),
                Some(_) => return Err(format!("{label}: unsupported text Style")),
            };
            let font_family = match item.get("Font") {
                None | Some(Value::Null) => String::new(),
                Some(value) => {
                    let name = value.as_str().ok_or_else(|| format!("{label}: invalid Font"))?;
                    if !crate::document::valid_font_family(name) {
                        return Err(format!("{label}: invalid Font"));
                    }
                    name.to_owned()
                }
            };
            let (max_width, max_width_keys) = decode_text("MaxWidth", 1920.0)?;
            if !(1.0..=100_000.0).contains(&max_width) || max_width.fract() != 0.0 {
                return Err(format!("{label}: MaxWidth must be an integer from 1 to 100000"));
            }
            text_max_width_keyframes = max_width_keys;
            let (alignment, vertical_alignment, vertical, wrap_width, whole_word) = parse_text_layout(item, &label)?;
            let (display_interval_ms, hide_interval_ms, display_direction, hide_direction) =
                parse_typewriter(item, &label)?;
            (None, Some(TextStyle {
                font_family,
                font_size: font_size as u16,
                fill: font_color & 0x00ff_ffff,
                fill_alpha: (font_color >> 24) as u8,
                outline: outline & 0x00ff_ffff,
                outline_width,
                border_join,
                shadow,
                outer_outline: None,
                drop_shadow: None,
                line_spacing: spacing.round() as u16,
                bold: optional_bool(item, "Bold", &label)?,
                italic: optional_bool(item, "Italic", &label)?,
                underline: optional_bool(item, "Underline", &label)?,
                strikethrough: optional_bool(item, "Strikethrough", &label)?,
                trim_end_space: optional_bool(item, "IsTrimEndSpace", &label)?,
                split_by_character: optional_bool(item, "IsDevidedPerCharacter", &label)?,
                alignment,
                vertical_alignment,
                vertical,
                wrap_width,
                whole_word,
                display_interval_ms,
                hide_interval_ms,
                display_direction,
                hide_direction,
                letter_spacing: {
                    let property = if item.get("LetterSpacing2").is_some_and(|v| !v.is_null()) { "LetterSpacing2" } else { "LetterSpacing" };
                    if !crate::ymmp_animation::is_static(item.get(property)) {
                        text_letter_spacing_keyframes = decode_text(property, 0.)?.1;
                    }
                    animation_base(item, property, 0., &label)?
                },
            }))
        } else { (None, None) };
        let decode = |property, default| crate::ymmp_animation::decode(
            item.get(property), &markers, start, duration, fps as u32, default)
            .map_err(|e| format!("{label}: {property}: {e}"));
        let (scale, scale_keyframes) = decode("Zoom", 100.0)?;
        let (position_x, position_x_keyframes) = decode("X", 0.0)?;
        let (position_y, position_y_keyframes) = decode("Y", 0.0)?;
        let (rotation, rotation_keyframes) = decode("Rotation", 0.0)?;
        let (opacity, opacity_keyframes) = decode("Opacity", 100.0)?;
        use crate::document::TransformProperty::*;
        if [
            (scale, &scale_keyframes, Scale.range()),
            (position_x, &position_x_keyframes, PositionX.range()),
            (position_y, &position_y_keyframes, PositionY.range()),
            (z, &z_keyframes, PositionZ.range()),
            (rotation, &rotation_keyframes, Rotation.range()),
            (opacity, &opacity_keyframes, Opacity.range()),
        ].into_iter().any(|(base, keys, bounds)| {
            !bounds.contains(&base) || keys.iter().any(|key| !bounds.contains(&key.value))
        }) {
            return Err(format!("{label}: transform values are out of range"));
        }
        let echo = if matches!(kind, "AudioItem" | "VideoItem" | "SceneItem" | "VoiceItem") {
            let echo = crate::document::ClipEcho {
                enabled: optional_bool(item, "EchoIsEnabled", &label)?,
                interval: static_value(item, "EchoInterval", 0.1, &label)? as f32,
                attenuation: static_value(item, "EchoAttenuation", 40.0, &label)? as f32,
            };
            if !echo.validate() {
                return Err(format!("{label}: EchoInterval or EchoAttenuation is out of range"));
            }
            echo
        } else {
            crate::document::ClipEcho::default()
        };
        let (sound, volume_keyframes, pan_keyframes) = if matches!(kind, "AudioItem" | "VideoItem" | "SceneItem" | "VoiceItem") {
            let decode = |property, default| crate::ymmp_animation::decode(
                item.get(property), &markers, start, duration, fps as u32, default)
                .map_err(|e| format!("{label}: {property}: {e}"));
            let (volume, volume_keyframes) = decode("Volume", 50.0)?;
            let (pan, pan_keyframes) = decode("Pan", 0.0)?;
            if !(0.0..=10_000.0).contains(&volume)
                || volume_keyframes.iter().any(|key| !(0.0..=10_000.0).contains(&key.value))
                || !(-100.0..=100.0).contains(&pan)
                || pan_keyframes.iter().any(|key| !(-100.0..=100.0).contains(&key.value))
            {
                return Err(format!("{label}: Volume or Pan is out of range"));
            }
            (ClipAudio { volume, pan }, volume_keyframes, pan_keyframes)
        } else {
            (ClipAudio::default(), Vec::new(), Vec::new())
        };
        let hidden = optional_bool(item, "IsHidden", &label)?;
        let remark = optional_string(item, "Remark", &label)?;
        let item_color = match item.get("ItemColor").filter(|value| !value.is_null()) {
            None => None,
            Some(value) => Some(parse_argb(value).ok_or_else(|| format!("{label}: invalid ItemColor"))?),
        };
        let track = tracks.entry(layer).or_insert_with(|| Track {
            id: layer as u64 + 1,
            audio: Default::default(),
            name: String::new(),
            kind: track_kind,
            visible: true,
            muted: false,
            color_argb: DEFAULT_TRACK_COLOR,
            volume: 100.0,
            clips: Vec::new(),
        });
        if track.clips.is_empty() {
            track.kind = track_kind;
        } else if !track.kind.accepts(clip_kind) {
            track.kind = TrackKind::Mixed;
        }
        let resolve_maps=|value:&mut Value,sources:&mut std::collections::BTreeMap<String,String>|{
            map_textures(value, &mut |raw|{
                if sources.len()<64 && !sources.contains_key(raw)
                    && let Ok(path)=resolve_media(project_dir,raw,project_file_path,input,output,false)
                {
                    sources.insert(raw.to_owned(),path.to_string_lossy().into_owned());
                }
                Ok(None)
            },0).map(drop)
        };
        if let Some(shape)=&mut opaque_shape {
            resolve_maps(&mut shape.shape_parameter,&mut shape.sources)?;
        }
        for entry in &mut opaque_effects {
            resolve_maps(&mut entry.value,&mut entry.sources)?;
        }
        let mut clip = Clip {
            item_color,
            ymmp_opaque: (!opaque_effects.is_empty() || opaque_shape.is_some()).then(|| Box::new(YmmpOpaque {
                shape: opaque_shape.map(Box::new),
                effects: opaque_effects,
            })),
            plugin_effect: None,
            matte: None,
            timer,
            portrait: if matches!(kind, "TachieItem" | "TachieFaceItem") {
                Some(crate::document::PortraitClip {
                    character: portrait_item::character_name(item, &label)?.to_owned(),
                    role: if kind == "TachieItem" { crate::document::PortraitRole::Base } else { crate::document::PortraitRole::Expression },
                    hide_when_no_speech: if kind == "TachieItem" {
                        portrait_item::hide_when_no_speech(item, &label)?
                    } else {
                        false
                    },
                })
            } else { None },
            id: index as u64 + 1,
            name,
            start_frame: start,
            duration_frames: duration,
            source,
            kind: clip_kind,
            layer_item,
            shape,
            transition,
            transition_style,
            transition_rule_file: decoded_transition.rule_file.as_deref().map(|file|
                resolve_media(project_dir, file, project_file_path, input, output, false)
                    .map(|path| path.to_string_lossy().into_owned())).transpose()?,
            transition_angle_keyframes,
            transition_fade_start_keyframes,
            transition_slices_keyframes,
            transition_shift_keyframes,
            transition_fov_keyframes,
            transition_fit_keyframes,
            transition_shadow_keyframes,
            transition_radius_keyframes,
            transition_lines_keyframes,
            transition_randomness_keyframes,
            transition_tolerance_keyframes,
            transition_before_effects,
            transition_after_effects,
            source_start_frame: content_offset,
            voice: voice_data.as_ref().map(|(voice, _)| voice.clone()),
            recorded,
            voice_face: voice_face.map(Box::new),
            manual_pose,
            follow_expressions: matches!(kind, "TachieItem" | "TachieFaceItem") && item["SVVMFollowExpressions"].as_bool() == Some(true),
            single_dialogue: kind == "TachieItem" && item["SVVMSingleDialogue"].as_bool() == Some(true),
            caption_anchor: None,
            time_anchor: None,
            imported_line: None,
            review: None,
            portrait_fade_span: None,
            face_start: None,
            projected_z: 0.,
            native_image_size: matches!(kind, "ImageItem" | "TachieItem" | "TachieFaceItem"),
            scale,
            position_x,
            position_y,
            rotation,
            opacity,
            scale_keyframes, position_x_keyframes, position_y_keyframes, z_keyframes, rotation_keyframes, opacity_keyframes,
            stroke_keyframes: channels.stroke, width_keyframes: channels.width, height_keyframes: channels.height,
            line_length_rate_keyframes: channels.line_length_rate,
            line_dash_offset_keyframes: channels.line_dash_offset,
            line_thickness_keyframes: channels.line_thickness,
            line_path: channels.line_path,
            center_angle_keyframes: channels.angle, center_angle_base_keyframes: channels.angle_base,
            superformula_m_keyframes: channels.superformula_m, superformula_n_keyframes: channels.superformula_n,
            round_keyframes: channels.round, dent_keyframes: channels.dent,
            mask_blur_keyframes,
            shared_keyframes: markers.iter().copied().map(|relative| {
                start.checked_add(relative).ok_or_else(|| format!("{label}: keyframe position exceeds frame range"))
            }).collect::<Result<_, _>>()?,
            sound,
            echo,
            volume_keyframes,
            pan_keyframes,
            playback,
            speed_keyframes,
            speed_offset,
            speed_reverse,
            audio_track_index,
            fade,
            effects,
            text_style,
            text_font_size_keyframes,
            text_line_height_keyframes,
            text_letter_spacing_keyframes,
            text_max_width_keyframes,
            decorations,
            group_id,
            scene_ref,
            hidden,
            waveform_enabled: matches!(clip_kind, ClipKind::Audio | ClipKind::Video)
                && optional_bool(item, "IsWaveformEnabled", &label)?,
            preview_locked: optional_bool(item, "IsLocked", &label)?,
            always_on_top,
            blend,
            depth,
            depth_test: optional_bool(item, "_useD3D11DepthSort", &label)?,
            unlit: optional_bool(item, "_disableD3D11Lighting", &label)?,
            flip_horizontal,
            clipping,
            remark,
        };
        let caption = if caption_layers[index].is_some() {
            let character = voice_data.as_ref().map(|(voice, _)| voice.character.as_str())
                .or_else(|| item.get("CharacterName").and_then(Value::as_str)).unwrap_or("");
            let character = crate::ymmp::voice_item::character(character, character_configs);
            let caption_id = u64::try_from(items.len()).ok().and_then(|count| count.checked_add(index as u64 + 1))
                .ok_or_else(|| format!("{label}: caption ID exceeds range"))?;
            // Imported group IDs occupy 1..=items.len(); synthetic pairs must not collide with them.
            clip.group_id.get_or_insert(caption_id);
            let mut caption = voice_item::caption(item, character, clip.clone(), caption_id, fps as u32, &markers)?;
            resolve_effects(&mut caption.effects)?;
            Some(caption)
        } else { None };
        track.clips.push(clip);
        if let Some(caption) = caption {
            let layer = caption_layers[index].expect("VoiceItem captions reserve a text layer");
            tracks.get_mut(&layer).expect("reserved VoiceItem caption layer").clips.push(caption);
        }
        if let Some((voice, profile)) = voice_data {
            if !ambiguous_voice_characters.contains(&voice.character) {
                if voice_characters.get(&voice.character).is_some_and(|existing| existing != &profile) {
                    voice_characters.remove(&voice.character);
                    ambiguous_voice_characters.insert(voice.character);
                } else {
                    voice_characters.insert(voice.character, profile);
                }
            }
        }
    }
    for layer in 0..=max_layer.unwrap_or(-1) {
        tracks.entry(layer).or_insert_with(|| Track {
            id: layer as u64 + 1,
            audio: Default::default(),
            name: String::new(),
            kind: TrackKind::Mixed,
            visible: true,
            muted: false,
            color_argb: DEFAULT_TRACK_COLOR,
            volume: 100.0,
            clips: Vec::new(),
        });
    }
    let mut tracks: Vec<_> = tracks.into_values().collect();
    for track in &mut tracks { track.clips.sort_by_key(|clip| (clip.start_frame, clip.id)); }


    Ok(Project {
        schema_version: 1,
        camera: None,
        title: timeline.get("Name").and_then(Value::as_str).filter(|name| !name.is_empty())
            .map(str::to_owned).unwrap_or_else(|| input.file_stem().and_then(|s| s.to_str())
                .unwrap_or("Imported YMM4 project").to_owned()),
        width: width as u32, height: height as u32, frame_rate_num: fps as u32, frame_rate_den: 1,
        audio_sample_rate,
        background_argb,
        voice_characters,
        pronunciation: Default::default(),
        scale: 100.0, position_x: 0.0, position_y: 0.0, rotation: 0.0, opacity: 100.0, tracks, additional_scenes: Vec::new(),
        current_frame: nonnegative(timeline, "CurrentFrame", 0, &format!("Timeline {scene_index}"))?
            .min(i32::MAX as u64),
        grid: timeline.get("VerticalLine").filter(|v| !v.is_null())
            .map(crate::timeline_grid::Grid::decode).transpose().map_err(|e| format!("Timeline {scene_index} VerticalLine: {e}"))?,
        selected_timeline_index: 0, layout_xml: None, tool_states: None, characters: None,
        collapsed_groups: Vec::new(),
    })
}

fn voice_caption_layers(items: &[Value], tracks: &BTreeMap<i64, Track>) -> Result<Vec<Option<i64>>, ()> {
    if !items.iter().any(|item| type_name(item) == Some("VoiceItem")) {
        return Ok(vec![None; items.len()]);
    }
    let mut conflicts: BTreeMap<i64, Vec<(u64, u64)>> = BTreeMap::new();
    let mut occupied: BTreeSet<i64> = tracks.keys().copied().collect();
    for item in items {
        let layer = item.get("Layer").and_then(Value::as_i64).unwrap_or(0);
        occupied.insert(layer);
        let start = item.get("Frame").and_then(Value::as_u64).unwrap_or(0);
        let end = start.saturating_add(item.get("Length").and_then(Value::as_u64).unwrap_or(1));
        conflicts.entry(layer).or_default().push((start, end));
    }

    let free: Vec<_> = (0..=999).filter(|layer| !occupied.contains(layer)).collect();
    let mut layers = vec![None; items.len()];
    for (index, item) in items.iter().enumerate() {
        if type_name(item) != Some("VoiceItem")
            || !item.get("Serif").and_then(Value::as_str).is_some_and(|text| !text.is_empty())
            || crate::ymmp::voice_item::has_companion_caption(items, item)
        {
            continue;
        }
        let start = item.get("Frame").and_then(Value::as_u64).unwrap_or(0);
        let end = start.saturating_add(item.get("Length").and_then(Value::as_u64).unwrap_or(1));
        let overlaps = |layer: i64| {
            conflicts.get(&layer).into_iter().flatten()
                .any(|(other_start, other_end)| start < *other_end && end > *other_start)
        };
        let hint = item.get("SVVMCaptionLayer").and_then(Value::as_i64)
            .filter(|layer| (0..=999).contains(layer));
        let layer = hint.filter(|layer| !overlaps(*layer)).or_else(|| {
            free.iter().copied().find(|layer| !overlaps(*layer))
        }).ok_or(())?;
        conflicts.entry(layer).or_default().push((start, end));
        layers[index] = Some(layer);
    }
    Ok(layers)
}

fn parse_layer_settings(timeline: &Value, scene_index: usize) -> Result<BTreeMap<i64, (Option<String>, bool, u32, f64)>, String> {
    let mut settings = BTreeMap::new();
    let Some(value) = timeline.get("LayerSettings").filter(|value| !value.is_null()) else { return Ok(settings) };
    let label = format!("Timeline {scene_index} LayerSettings");
    let object = value.as_object().ok_or_else(|| format!("{label} must be an object"))?;
    if object.keys().any(|key| key != "Items") {
        return Err(format!("{label} has unknown keys"));
    }
    let items = object.get("Items").and_then(Value::as_array)
        .ok_or_else(|| format!("{label}.Items must be an array"))?;
    for (index, item) in items.iter().enumerate() {
        let item_label = format!("{label}.Items[{index}]");
        let object = item.as_object().ok_or_else(|| format!("{item_label} must be an object"))?;
        if object.keys().any(|key| !["Layer", "Label", "Color", "IsHidden", "Volume"].contains(&key.as_str())) {
            return Err(format!("{item_label} has unknown keys"));
        }
        let layer = item.get("Layer").and_then(Value::as_i64).filter(|layer| (0..=999).contains(layer))
            .ok_or_else(|| format!("{item_label}: Layer must be an integer from 0 to 999"))?;
        let name = match item.get("Label") {
            None | Some(Value::Null) => None,
            Some(value) => Some(value.as_str().ok_or_else(|| format!("{item_label}: invalid Label"))?.to_owned()),
        };
        let color_argb = match item.get("Color") {
            None => DEFAULT_TRACK_COLOR,
            Some(value) => parse_argb(value)
                .ok_or_else(|| format!("{item_label}: invalid Color"))?,
        };
        let hidden = optional_bool(item, "IsHidden", &item_label)?;
        let volume = match item.get("Volume") {
            None => 100.0,
            Some(value) => value.as_f64()
                .filter(|volume| volume.is_finite() && (0.0..=10_000.0).contains(volume))
                .ok_or_else(|| format!("{item_label}: invalid Volume"))?,
        };
        if settings.insert(layer, (name, !hidden, color_argb, volume)).is_some() {
            return Err(format!("{item_label}: duplicate Layer {layer}"));
        }
    }
    Ok(settings)
}

pub(crate) fn optional_bool(item: &Value, key: &str, label: &str) -> Result<bool, String> {
    match item.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(value) => value.as_bool().ok_or_else(|| format!("{label}: invalid {key}")),
    }
}

pub(crate) fn optional_string(item: &Value, key: &str, label: &str) -> Result<String, String> {
    match item.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(value) => value.as_str().map(str::to_owned)
            .ok_or_else(|| format!("{label}: invalid {key}")),
    }
}

pub(crate) use svvm_core::standard::{parse_argb, parse_argb_hex};

#[derive(Default)]
struct TransitionChannels {
    angle: Vec<svvm_core::animation::Keyframe>,
    fade_start: Vec<svvm_core::animation::Keyframe>,
    slices: Vec<svvm_core::animation::Keyframe>,
    shift: Vec<svvm_core::animation::Keyframe>,
    fov: Vec<svvm_core::animation::Keyframe>,
    fit: Vec<svvm_core::animation::Keyframe>,
    shadow: Vec<svvm_core::animation::Keyframe>,
    radius: Vec<svvm_core::animation::Keyframe>,
    lines: Vec<svvm_core::animation::Keyframe>,
    randomness: Vec<svvm_core::animation::Keyframe>,
    tolerance: Vec<svvm_core::animation::Keyframe>,
}

#[derive(Default)]
struct DecodedTransition {
    interpolation: Option<svvm_core::animation::InterpolationMode>,
    style: crate::document::TransitionStyle,
    rule_file: Option<String>,
    channels: TransitionChannels,
}

fn decode_transition(
    item: &Value, label: &str, markers: &[u64], start: u64, duration: u64, fps: u32,
) -> Result<DecodedTransition, String> {
    use crate::document::{TransitionSide, TransitionStyle};
    use svvm_core::animation::InterpolationMode;
    for key in ["VideoEffects", "AudioEffects"] {
        if item.get(key).is_some_and(|value| !value.is_null()
            && value.as_array().is_none_or(|effects| !effects.is_empty()))
        {
            return Err(format!("{label}: transition {key} are unsupported"));
        }
    }
    let plugin = item.get("TransitionType")
        .and_then(|value| plugin_name(value, "YukkuriMovieMaker.Transition."))
        .ok_or_else(|| format!("{label}: unsupported TransitionType"))?;
    let parameter = item.get("TransitionParameter").filter(|value| value.is_object())
        .ok_or_else(|| format!("{label}: missing or invalid TransitionParameter"))?;
    let parameter_type = parameter.get("$type").or_else(|| parameter.get("Type"))
        .and_then(|value| plugin_name(value, "YukkuriMovieMaker.Transition."))
        .ok_or_else(|| format!("{label}: unsupported transition parameter"))?;
    let mut angle_keyframes = Vec::new();
    let mut fade_start_keyframes = Vec::new();
    let mut slices_keyframes = Vec::new();
    let mut shift_keyframes = Vec::new();
    let mut fov_keyframes = Vec::new();
    let mut fit_keyframes = Vec::new();
    let mut shadow_keyframes = Vec::new();
    let mut radius_keyframes = Vec::new();
    let mut lines_keyframes = Vec::new();
    let mut randomness_keyframes = Vec::new();
    let mut tolerance_keyframes = Vec::new();
    let mut rule_file = None;
    let style = match (plugin, parameter_type) {
        ("FadeTransitionPlugin", "FadeTransitionParameter") => {
            if parameter.as_object().unwrap().keys().any(|key| !matches!(key.as_str(), "$type" | "Type" | "EasingType" | "EasingMode")) {
                return Err(format!("{label}: unsupported transition parameter settings"));
            }
            TransitionStyle::Fade
        }
        ("ColorFadeTransitionPlugin", "ColorFadeTransitionParameter") => {
            if parameter.as_object().unwrap().keys().any(|key| !matches!(key.as_str(), "$type" | "Type" | "Color" | "Hold" | "EasingType" | "EasingMode")) {
                return Err(format!("{label}: unsupported transition parameter settings"));
            }
            let color = parameter.get("Color").map_or(Some(0xff00_0000), crate::ymmp::parse_argb)
                .ok_or_else(|| format!("{label}: invalid transition Color"))?;
            let hold = match parameter.get("Hold") {
                None => 0.0,
                Some(value) => value.as_f64().filter(|hold| hold.is_finite())
                    .ok_or_else(|| format!("{label}: invalid transition Hold"))?,
            };
            if !(0.0..=100.0).contains(&hold) {
                return Err(format!("{label}: transition Hold must be between 0 and 100"));
            }
            TransitionStyle::ColorFade { color_argb: color, hold: hold as f32 }
        }
        ("PushTransitionPlugin", "PushTransitionParameter") |
        ("SlideTransitionPlugin", "SlideTransitionParameter") |
        ("DoubleOpenDoorTransitionPlugin", "DoubleOpenDoorTransitionParameter") |
        ("DoubleSlideDoorTransitionPlugin", "DoubleSlideDoorTransitionParameter") => {
            if parameter.as_object().unwrap().keys().any(|key| !matches!(key.as_str(), "$type" | "Type" | "Angle" | "Target" | "EasingType" | "EasingMode")) {
                return Err(format!("{label}: unsupported transition parameter settings"));
            }
            let (angle, decoded_keys) = crate::ymmp_animation::decode(
                parameter.get("Angle"), markers, start, duration, fps, 0.,
            ).map_err(|error| format!("{label} Angle: {error}"))?;
            if !(-100_000.0..=100_000.0).contains(&angle)
                || decoded_keys.iter().any(|key| !(-100_000.0..=100_000.0).contains(&key.value))
            {
                return Err(format!("{label}: transition Angle is out of range"));
            }
            angle_keyframes = decoded_keys;
            if plugin == "PushTransitionPlugin" {
                if parameter.get("Target").is_some() {
                    return Err(format!("{label}: Push transition does not support Target"));
                }
                TransitionStyle::Push { angle }
            } else {
                let target = match parameter.get("Target") {
                    None => TransitionSide::Before,
                    Some(Value::Number(value)) => match value.as_u64() {
                        Some(0) => TransitionSide::Before,
                        Some(1) => TransitionSide::After,
                        _ => return Err(format!("{label}: invalid transition Target")),
                    },
                    Some(Value::String(value)) => match value.as_str() {
                        "Before" => TransitionSide::Before,
                        "After" => TransitionSide::After,
                        _ => return Err(format!("{label}: invalid transition Target")),
                    },
                    _ => return Err(format!("{label}: invalid transition Target")),
                };
                match plugin {
                    "SlideTransitionPlugin" => TransitionStyle::Slide { angle, target },
                    "DoubleOpenDoorTransitionPlugin" => TransitionStyle::DoubleOpenDoor { angle, target },
                    "DoubleSlideDoorTransitionPlugin" => TransitionStyle::DoubleSlideDoor { angle, target },
                    _ => unreachable!(),
                }
            }
        }
        ("SliceTransitionPlugin", "SliceTransitionParameter") => {
            if parameter.as_object().unwrap().keys().any(|key| !matches!(key.as_str(),
                "$type" | "Type" | "Angle" | "Slices" | "Shift" | "Start" | "Direction" | "Target" | "EasingType" | "EasingMode"))
            {
                return Err(format!("{label}: unsupported transition parameter settings"));
            }
            let (angle, angle_keys) = crate::ymmp_animation::decode(
                parameter.get("Angle"), markers, start, duration, fps, 0.,
            ).map_err(|error| format!("{label} Angle: {error}"))?;
            let (slices, decoded_slices) = crate::ymmp_animation::decode(
                parameter.get("Slices"), markers, start, duration, fps, 6.,
            ).map_err(|error| format!("{label} Slices: {error}"))?;
            let (shift, decoded_shift) = crate::ymmp_animation::decode(
                parameter.get("Shift"), markers, start, duration, fps, 0.,
            ).map_err(|error| format!("{label} Shift: {error}"))?;
            if !(-100_000.0..=100_000.0).contains(&angle)
                || angle_keys.iter().any(|key| !(-100_000.0..=100_000.0).contains(&key.value))
            {
                return Err(format!("{label}: transition Angle is out of range"));
            }
            if !(1.0..=100.0).contains(&slices)
                || decoded_slices.iter().any(|key| !(1.0..=100.0).contains(&key.value))
            {
                return Err(format!("{label}: transition Slices must be between 1 and 100"));
            }
            if !(0.0..=100_000.0).contains(&shift)
                || decoded_shift.iter().any(|key| !(0.0..=100_000.0).contains(&key.value))
            {
                return Err(format!("{label}: transition Shift must be between 0 and 100000"));
            }
            let start = match parameter.get("Start") {
                None => crate::document::SliceStart::Left,
                Some(Value::Number(value)) => match value.as_u64() {
                    Some(0) => crate::document::SliceStart::Left,
                    Some(1) => crate::document::SliceStart::Right,
                    Some(2) => crate::document::SliceStart::Center,
                    Some(3) => crate::document::SliceStart::Outside,
                    _ => return Err(format!("{label}: invalid transition Start")),
                },
                Some(Value::String(value)) => match value.as_str() {
                    "Left" => crate::document::SliceStart::Left,
                    "Right" => crate::document::SliceStart::Right,
                    "Center" => crate::document::SliceStart::Center,
                    "Outside" => crate::document::SliceStart::Outside,
                    _ => return Err(format!("{label}: invalid transition Start")),
                },
                _ => return Err(format!("{label}: invalid transition Start")),
            };
            let direction = match parameter.get("Direction") {
                None => crate::document::SliceDirection::Alternating,
                Some(Value::Number(value)) => match value.as_u64() {
                    Some(0) => crate::document::SliceDirection::Up,
                    Some(1) => crate::document::SliceDirection::Down,
                    Some(2) => crate::document::SliceDirection::Alternating,
                    _ => return Err(format!("{label}: invalid transition Direction")),
                },
                Some(Value::String(value)) => match value.as_str() {
                    "Up" => crate::document::SliceDirection::Up,
                    "Down" => crate::document::SliceDirection::Down,
                    "Alternating" => crate::document::SliceDirection::Alternating,
                    _ => return Err(format!("{label}: invalid transition Direction")),
                },
                _ => return Err(format!("{label}: invalid transition Direction")),
            };
            let target = match parameter.get("Target") {
                None => TransitionSide::Before,
                Some(Value::Number(value)) => match value.as_u64() {
                    Some(0) => TransitionSide::Before,
                    Some(1) => TransitionSide::After,
                    _ => return Err(format!("{label}: invalid transition Target")),
                },
                Some(Value::String(value)) => match value.as_str() {
                    "Before" => TransitionSide::Before,
                    "After" => TransitionSide::After,
                    _ => return Err(format!("{label}: invalid transition Target")),
                },
                _ => return Err(format!("{label}: invalid transition Target")),
            };
            angle_keyframes = angle_keys;
            slices_keyframes = decoded_slices;
            shift_keyframes = decoded_shift;
            TransitionStyle::Slice { angle, slices, shift, target, start, direction }
        }
        ("FlipTransitionPlugin", "FlipTransitionParameter")
        | ("CubeRotationTransitionPlugin", "CubeRotationTransitionParameter") => {
            if parameter.as_object().unwrap().keys().any(|key| !matches!(key.as_str(),
                "$type" | "Type" | "Fov" | "Fit" | "Shadow" | "Direction" | "EasingType" | "EasingMode"))
            {
                return Err(format!("{label}: unsupported transition parameter settings"));
            }
            let get = |key: &str, default: f32, max: f32| -> Result<(f32, Vec<svvm_core::animation::Keyframe>), String> {
                let (value, keys) = crate::ymmp_animation::decode(parameter.get(key), markers, start, duration, fps, default)
                    .map_err(|error| format!("{label} {key}: {error}"))?;
                if !(0.0..=max).contains(&value) || keys.iter().any(|key| !(0.0..=max).contains(&key.value)) {
                    return Err(format!("{label}: transition {key} must be between 0 and {max}"));
                }
                Ok((value, keys))
            };
            let (fov, fov_keys) = get("Fov", if plugin == "FlipTransitionPlugin" { 56.738094 } else { 30. }, 179.9)?;
            let (fit, fit_keys) = get("Fit", 100., 100.)?;
            let (shadow, shadow_keys) = get("Shadow", 50., 100.)?;
            let direction = transition_enum(parameter.get("Direction"), &["Left", "Right", "Up", "Down"], 0, label, "Direction")?;
            fov_keyframes = fov_keys;
            fit_keyframes = fit_keys;
            shadow_keyframes = shadow_keys;
            let direction = match direction {
                0 => crate::document::TurnDirection::Left, 1 => crate::document::TurnDirection::Right,
                2 => crate::document::TurnDirection::Up, _ => crate::document::TurnDirection::Down,
            };
            if plugin == "FlipTransitionPlugin" {
                TransitionStyle::Flip { direction, fov, fit, shadow }
            } else {
                TransitionStyle::CubeRotation { direction, fov, fit, shadow }
            }
        }
        ("SwapTransitionPlugin", "SwapTransitionParameter") => {
            if parameter.as_object().unwrap().keys().any(|key| !matches!(key.as_str(),
                "$type" | "Type" | "Orbit" | "Direction" | "Radius" | "Fov" | "EasingType" | "EasingMode"))
            {
                return Err(format!("{label}: unsupported transition parameter settings"));
            }
            let decode_channel = |key: &str, default: f32, max: f32|
                -> Result<(f32, Vec<svvm_core::animation::Keyframe>), String> {
                let (value, keys) = crate::ymmp_animation::decode(
                    parameter.get(key), markers, start, duration, fps, default,
                ).map_err(|error| format!("{label} {key}: {error}"))?;
                if !(0.0..=max).contains(&value)
                    || keys.iter().any(|key| !(0.0..=max).contains(&key.value))
                {
                    return Err(format!("{label}: transition {key} must be between 0 and {max}"));
                }
                Ok((value, keys))
            };
            let (radius, radius_keys) = decode_channel("Radius", 100., 100_000.)?;
            let (fov, fov_keys) = decode_channel("Fov", 56.738094, 179.9)?;
            let orbit = match transition_enum(parameter.get("Orbit"),
                &["HalfCircle", "FullCircle"], 1, label, "Orbit")? {
                0 => crate::document::SwapOrbit::HalfCircle,
                _ => crate::document::SwapOrbit::FullCircle,
            };
            let direction = match transition_enum(parameter.get("Direction"),
                &["Right", "Left", "Up", "Down"], 0, label, "Direction")? {
                0 => crate::document::TurnDirection::Right,
                1 => crate::document::TurnDirection::Left,
                2 => crate::document::TurnDirection::Up,
                _ => crate::document::TurnDirection::Down,
            };
            radius_keyframes = radius_keys;
            fov_keyframes = fov_keys;
            TransitionStyle::Swap { orbit, direction, radius, fov }
        }
        ("RandomLineTransitionPlugin", "RandomLineTransitionParameter") => {
            if parameter.as_object().unwrap().keys().any(|key| !matches!(key.as_str(),
                "$type" | "Type" | "Direction" | "Lines" | "Randomness" | "EasingType" | "EasingMode"))
            {
                return Err(format!("{label}: unsupported transition parameter settings"));
            }
            let (lines, line_keys) = crate::ymmp_animation::decode(
                parameter.get("Lines"), markers, start, duration, fps, 4000.,
            ).map_err(|error| format!("{label} Lines: {error}"))?;
            let (randomness, random_keys) = crate::ymmp_animation::decode(
                parameter.get("Randomness"), markers, start, duration, fps, 100.,
            ).map_err(|error| format!("{label} Randomness: {error}"))?;
            if !(1.0..=100_000.0).contains(&lines)
                || line_keys.iter().any(|key| !(1.0..=100_000.0).contains(&key.value))
            {
                return Err(format!("{label}: transition Lines must be between 1 and 100000"));
            }
            if !(0.0..=100.0).contains(&randomness)
                || random_keys.iter().any(|key| !(0.0..=100.0).contains(&key.value))
            {
                return Err(format!("{label}: transition Randomness must be between 0 and 100"));
            }
            let vertical = transition_enum(parameter.get("Direction"), &["Horizontal", "Vertical"], 0, label, "Direction")? == 1;
            lines_keyframes = line_keys;
            randomness_keyframes = random_keys;
            TransitionStyle::RandomLine { vertical, lines, randomness }
        }
        ("RuleImageTransitionPlugin", "RuleImageTransitionParameter") => {
            if parameter.as_object().unwrap().keys().any(|key| !matches!(key.as_str(),
                "$type" | "Type" | "File" | "Angle" | "Tolerance" | "KeepAspect" | "IsFixedCoveringScale" | "IsReversed" | "EasingType" | "EasingMode"))
            {
                return Err(format!("{label}: unsupported transition parameter settings"));
            }
            let (angle, angle_keys) = crate::ymmp_animation::decode(
                parameter.get("Angle"), markers, start, duration, fps, 0.,
            ).map_err(|error| format!("{label} Angle: {error}"))?;
            if !(-100_000.0..=100_000.0).contains(&angle)
                || angle_keys.iter().any(|key| !(-100_000.0..=100_000.0).contains(&key.value))
            {
                return Err(format!("{label}: transition Angle is out of range"));
            }
            let (tolerance, tolerance_keys) = crate::ymmp_animation::decode(
                parameter.get("Tolerance"), markers, start, duration, fps, 3.,
            ).map_err(|error| format!("{label} Tolerance: {error}"))?;
            if !(-50.0..=450.0).contains(&tolerance)
                || tolerance_keys.iter().any(|key| !(-50.0..=450.0).contains(&key.value))
            {
                return Err(format!("{label}: transition Tolerance must be between -50 and 450"));
            }
            let optional_flag = |key: &str, default: bool| -> Result<bool, String> {
                match parameter.get(key) {
                    None | Some(Value::Null) => Ok(default),
                    Some(Value::Bool(value)) => Ok(*value),
                    _ => Err(format!("{label}: invalid transition {key}")),
                }
            };
            let file = match parameter.get("File") {
                None | Some(Value::Null) => None,
                Some(Value::String(file)) if file.is_empty() => None,
                Some(Value::String(file)) => Some(file.clone()),
                _ => return Err(format!("{label}: invalid transition File")),
            };
            angle_keyframes = angle_keys;
            tolerance_keyframes = tolerance_keys;
            rule_file = file;
            TransitionStyle::RuleImage {
                angle, tolerance,
                keep_aspect: optional_flag("KeepAspect", true)?,
                fixed_scale: optional_flag("IsFixedCoveringScale", false)?,
                reversed: optional_flag("IsReversed", false)?,
            }
        }
        ("SwitchTransitionPlugin", "SwitchTransitionParameter") => {
            if parameter.as_object().unwrap().keys().any(|key| !matches!(key.as_str(), "$type" | "Type")) {
                return Err(format!("{label}: unsupported transition parameter settings"));
            }
            TransitionStyle::Switch
        }
        ("NoneTransitionPlugin", "NoneTransitionParameter") => {
            if parameter.as_object().unwrap().keys().any(|key| !matches!(key.as_str(), "$type" | "Type" | "OverlayTarget")) {
                return Err(format!("{label}: unsupported transition parameter settings"));
            }
            let target = match parameter.get("OverlayTarget") {
                None => TransitionSide::Before,
                Some(Value::Number(value)) => match value.as_u64() {
                    Some(0) => TransitionSide::Before,
                    Some(1) => TransitionSide::After,
                    _ => return Err(format!("{label}: invalid transition OverlayTarget")),
                },
                Some(Value::String(value)) => match value.as_str() {
                    "Before" => TransitionSide::Before,
                    "After" => TransitionSide::After,
                    _ => return Err(format!("{label}: invalid transition OverlayTarget")),
                },
                _ => return Err(format!("{label}: invalid transition OverlayTarget")),
            };
            TransitionStyle::Overlay { target }
        }
        ("GetUpTransitionPlugin", "GetUpTransitionParameter") => {
            if parameter.as_object().unwrap().keys().any(|key| !matches!(key.as_str(),
                "$type" | "Type" | "Base" | "Target" | "EasingType" | "EasingMode"))
            {
                return Err(format!("{label}: unsupported transition parameter settings"));
            }
            let base = transition_enum(parameter.get("Base"), &["Top", "Bottom", "Left", "Right"], 1, label, "Base")?;
            let target = match parameter.get("Target") {
                None => TransitionSide::After,
                Some(Value::Number(value)) => match value.as_u64() {
                    Some(0) => TransitionSide::Before,
                    Some(1) => TransitionSide::After,
                    _ => return Err(format!("{label}: invalid transition Target")),
                },
                Some(Value::String(value)) => match value.as_str() {
                    "Before" => TransitionSide::Before,
                    "After" => TransitionSide::After,
                    _ => return Err(format!("{label}: invalid transition Target")),
                },
                _ => return Err(format!("{label}: invalid transition Target")),
            };
            TransitionStyle::GetUp { base: match base {
                0 => crate::document::TurnDirection::Up, 1 => crate::document::TurnDirection::Down,
                2 => crate::document::TurnDirection::Left, _ => crate::document::TurnDirection::Right,
            }, target }
        }
        ("ShrinkRotateTransitionPlugin", "ShrinkRotateTransitionParameter") => {
            if parameter.as_object().unwrap().keys().any(|key| !matches!(key.as_str(),
                "$type" | "Type" | "Angle" | "FadeStart" | "Target" | "EasingType" | "EasingMode"))
            {
                return Err(format!("{label}: unsupported transition parameter settings"));
            }
            let (angle, angle_keys) = crate::ymmp_animation::decode(
                parameter.get("Angle"), markers, start, duration, fps, 360.,
            ).map_err(|error| format!("{label} Angle: {error}"))?;
            let (fade_start, fade_keys) = crate::ymmp_animation::decode(
                parameter.get("FadeStart"), markers, start, duration, fps, 50.,
            ).map_err(|error| format!("{label} FadeStart: {error}"))?;
            if !(-100_000.0..=100_000.0).contains(&angle)
                || angle_keys.iter().any(|key| !(-100_000.0..=100_000.0).contains(&key.value))
            {
                return Err(format!("{label}: transition Angle is out of range"));
            }
            if !(0.0..=100.0).contains(&fade_start)
                || fade_keys.iter().any(|key| !(0.0..=100.0).contains(&key.value))
            {
                return Err(format!("{label}: transition FadeStart must be between 0 and 100"));
            }
            angle_keyframes = angle_keys;
            fade_start_keyframes = fade_keys;
            let target = match parameter.get("Target") {
                None => TransitionSide::Before,
                Some(Value::Number(value)) => match value.as_u64() {
                    Some(0) => TransitionSide::Before,
                    Some(1) => TransitionSide::After,
                    _ => return Err(format!("{label}: invalid transition Target")),
                },
                Some(Value::String(value)) => match value.as_str() {
                    "Before" => TransitionSide::Before,
                    "After" => TransitionSide::After,
                    _ => return Err(format!("{label}: invalid transition Target")),
                },
                _ => return Err(format!("{label}: invalid transition Target")),
            };
            TransitionStyle::ShrinkRotate { angle, fade_start, target }
        }
        _ => return Err(format!("{label}: unsupported TransitionType or parameter")),
    };
    let no_easing = matches!(style, TransitionStyle::Switch | TransitionStyle::Overlay { .. });
    let mode = if parameter.get("EasingMode").is_none() && matches!(style, TransitionStyle::GetUp { .. }) {
        svvm_core::animation::FadeMode::Out
    } else { decode_fade_mode(parameter, label)? };
    let easing = if no_easing {
        "Linear"
    } else if matches!(style, TransitionStyle::ColorFade { .. } | TransitionStyle::RuleImage { .. }
        | TransitionStyle::RandomLine { .. }) && parameter.get("EasingType").is_none() {
        "Linear"
    } else if matches!(style, TransitionStyle::ShrinkRotate { .. } | TransitionStyle::Flip { .. } | TransitionStyle::CubeRotation { .. } | TransitionStyle::Swap { .. }) && parameter.get("EasingType").is_none() {
        "Sine"
    } else { decode_easing_type(parameter.get("EasingType"), label)? };
    use svvm_core::animation::{Degree, FadeMode};
    let interpolation = match easing {
        "Linear" => InterpolationMode::Linear,
        "Sine" => match mode {
            FadeMode::In => InterpolationMode::SineIn,
            FadeMode::Out => InterpolationMode::SineOut,
            FadeMode::InOut => InterpolationMode::SineInOut,
            FadeMode::OutIn => InterpolationMode::SineOutIn,
        },
        "Quad" => InterpolationMode::Power(Degree::Quad, mode),
        "Cubic" => InterpolationMode::Power(Degree::Cubic, mode),
        "Quart" => InterpolationMode::Power(Degree::Quart, mode),
        "Quint" => InterpolationMode::Power(Degree::Quint, mode),
        "Circ" => InterpolationMode::Circ(mode),
        "Expo" => InterpolationMode::Expo(mode),
        "Back" => InterpolationMode::Back(mode),
        "Elastic" => InterpolationMode::Elastic(mode),
        "Bounce" => InterpolationMode::Bounce(mode),
        "Jump" => InterpolationMode::Jump(mode),
        "Acceleration" => InterpolationMode::Acceleration,
        _ => unreachable!(),
    };

    Ok(DecodedTransition {
        interpolation: Some(interpolation),
        style,
        channels: TransitionChannels {
            angle: angle_keyframes,
            fade_start: fade_start_keyframes,
            slices: slices_keyframes,
            shift: shift_keyframes,
            fov: fov_keyframes,
            fit: fit_keyframes,
            shadow: shadow_keyframes,
            radius: radius_keyframes,
            lines: lines_keyframes,
            randomness: randomness_keyframes,
            tolerance: tolerance_keyframes,
        },
        rule_file,
    })
}

fn transition_enum(value: Option<&Value>, names: &[&str], default: usize, label: &str, key: &str) -> Result<usize, String> {
    match value {
        None => Ok(default),
        Some(Value::Number(number)) => number.as_u64().and_then(|index| usize::try_from(index).ok())
            .filter(|index| *index < names.len()).ok_or_else(|| format!("{label}: invalid transition {key}")),
        Some(Value::String(name)) => names.iter().position(|candidate| *candidate == name)
            .ok_or_else(|| format!("{label}: invalid transition {key}")),
        _ => Err(format!("{label}: invalid transition {key}")),
    }
}

fn decode_easing_type(value: Option<&Value>, label: &str) -> Result<&'static str, String> {
    match value {
        None => Ok("Expo"),
        Some(Value::String(name)) if name == "Acceleration" => Ok("Acceleration"),
        Some(value) if value.is_string() || value.is_number() => {
            const NAMES: [&str; 12] = ["Linear", "Sine", "Quad", "Cubic", "Quart", "Quint", "Expo", "Circ", "Back", "Elastic", "Bounce", "Jump"];
            NAMES.into_iter().enumerate().find_map(|(i, name)| {
                (value.as_str() == Some(name) || value.as_u64() == Some(i as u64 + 1)).then_some(name)
            }).ok_or_else(|| format!("{label}: unsupported transition EasingType {value}"))
        }
        _ => Err(format!("{label}: invalid transition EasingType")),
    }
}

fn decode_fade_mode(parameter: &Value, label: &str) -> Result<svvm_core::animation::FadeMode, String> {
    match parameter.get("EasingMode") {
        None => Ok(svvm_core::animation::FadeMode::InOut),
        Some(Value::String(mode)) => match mode.as_str() {
            "In" => Ok(svvm_core::animation::FadeMode::In),
            "Out" => Ok(svvm_core::animation::FadeMode::Out),
            "InOut" => Ok(svvm_core::animation::FadeMode::InOut),
            "OutIn" => Ok(svvm_core::animation::FadeMode::OutIn),
            other => Err(format!("{label}: unsupported transition EasingMode {other}")),
        },
        Some(Value::Number(number)) => match number.as_u64() {
            Some(1) => Ok(svvm_core::animation::FadeMode::In),
            Some(2) => Ok(svvm_core::animation::FadeMode::Out),
            Some(3) => Ok(svvm_core::animation::FadeMode::InOut),
            Some(4) => Ok(svvm_core::animation::FadeMode::OutIn),
            _ => Err(format!("{label}: unsupported transition EasingMode {number}")),
        },
        _ => Err(format!("{label}: invalid transition EasingMode")),
    }
}

pub(crate) fn type_name(item: &Value) -> Option<&str> {
    let raw = item.get("$type").or_else(|| item.get("Type")).or_else(|| item.get("type"))?.as_str()?;
    let mut fields = raw.split(',').map(str::trim);
    let name = fields.next()?.strip_prefix("YukkuriMovieMaker.Project.Items.")?;
    if fields.next().is_some_and(|assembly| assembly != "YukkuriMovieMaker") || fields.next().is_some() {
        return None;
    }
    matches!(name, "TextItem" | "ImageItem" | "VideoItem" | "AudioItem" | "SceneItem" | "ShapeItem" | "TransitionItem" | "FrameBufferItem" | "GroupItem" | "EffectItem" | "TachieItem" | "TachieFaceItem" | "VoiceItem").then_some(name)
}

fn plugin_name<'a>(value: &'a Value, namespace: &str) -> Option<&'a str> {
    let raw = value.as_str()?;
    let mut fields = raw.split(',').map(str::trim);
    let name = fields.next()?.strip_prefix(namespace)?;
    if name.is_empty() || name.contains('.')
        || fields.next().is_some_and(|assembly| assembly != "YukkuriMovieMaker")
        || fields.any(|field| !["Version=", "Culture=", "PublicKeyToken="]
            .iter().any(|prefix| field.starts_with(prefix))) {
        return None;
    }
    Some(name)
}

pub(super) fn iyahon_type_name(raw: &str) -> Option<&str> {
    let mut fields = raw.split(',').map(str::trim);
    let full = fields.next()?;
    if let Some(assembly) = fields.next() {
        if assembly != "Iyahon_D3D11Renderer_Core"
            || fields.any(|field| !["Version=", "Culture=", "PublicKeyToken="]
                .iter().any(|prefix| field.starts_with(prefix)))
        {
            return None;
        }
    }
    full.strip_prefix("Iyahon_D3D11Renderer_Core.")
}

pub(super) fn shape_source_key(shape: &YmmpOpaqueShape) -> Option<&'static str> {
    match iyahon_type_name(&shape.shape_type2)? {
        "Model3D.D3DModelShapePlugin" if shape.shape_parameter["EmbeddedMeshData"].as_str().is_none_or(|s| s.trim().is_empty()) => Some("FilePath"),
        "Lighting.D3DEnvironmentShapePlugin" => Some("EnvironmentMapPath"),
        _ => None,
    }
}

pub(super) fn valid_shape_source(key: &str, path: &Path) -> bool {
    match key {
        "EnvironmentMapPath" => path.extension().is_some_and(|e| e.eq_ignore_ascii_case("hdr")),
        "FilePath" => is_mesh_path(path),
        _ => false,
    }
}

pub(crate) fn is_mesh_path(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ["obj", "gltf", "glb", "pmx"].iter().any(|name| ext.eq_ignore_ascii_case(name)))
}

pub(crate) fn is_iyahon_shape_plugin(value: &Value) -> bool {
    value.as_str().and_then(iyahon_type_name)
        .is_some_and(|name| name.ends_with("ShapePlugin"))
}

pub(crate) fn is_iyahon_effect(effect: &Value) -> bool {
    effect.is_object()
        && effect.get("$type").and_then(Value::as_str).and_then(iyahon_type_name)
            .is_some_and(|name| name.ends_with("VideoEffect"))
}

// Traverse only texture slots; unknown plugin strings must round-trip byte for byte.
pub(super) fn map_textures(value:&mut Value,visit:&mut impl FnMut(&str)->Result<Option<String>,String>,depth:u8)->Result<bool,String>{
    if depth>32 {return Ok(false)}
    let mut changed=false;
    match value {
        Value::Array(values)=>for v in values {changed|=map_textures(v,visit,depth+1)?},
        Value::Object(items)=>for (k,v) in items {
            if let Some(raw)=v.as_str(){
                if (matches!(k.as_str(),"NormalMapPath"|"RoughnessMapPath"|"ImagePath"|"DisplaceImagePath"|"TexturePath") || (depth>0 && k=="FilePath"))
                    && Path::new(raw).extension().is_some_and(|e| ["png","jpg","jpeg"].iter().any(|k|e.eq_ignore_ascii_case(k)))
                    && let Some(path)=visit(raw)? {
                    *v=Value::String(path);
                    changed=true;
                } else if matches!(k.as_str(),"ModifierStackData"|"MaterialNodeGraph"|"NodeGraph"|"EmbeddedMeshData"|"GeometryNodesJson"|"ng"|"MaterialNodeGraphJson"|"ShaderGraph"|"MaterialGraph")
                    && raw.len()<=16<<20 && raw.contains("Path")
                    && let Some(start)=raw.find(['{','['])
                    && let Ok(mut nested)=serde_json::from_str::<Value>(&raw[start..])
                    && map_textures(&mut nested,visit,depth+1)?{
                    *v=Value::String(format!("{}{nested}",&raw[..start]));
                    changed=true;
                }
            }else{changed|=map_textures(v,visit,depth+1)?}
        },
        _=>{}
    }
    Ok(changed)
}

fn opaque_iyahon_shape(item: &Value, label: &str) -> Result<Option<YmmpOpaqueShape>, String> {
    let Some(shape_type2) = item.get("ShapeType2").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    if !is_iyahon_shape_plugin(shape_type2) {
        return Ok(None);
    }
    let shape_type2 = shape_type2.as_str()
        .ok_or_else(|| format!("{label}: invalid ShapeType2"))?.to_owned();
    let shape_parameter = item.get("ShapeParameter").filter(|value| !value.is_null())
        .ok_or_else(|| format!("{label}: ShapeParameter is missing or invalid"))?;
    if !shape_parameter.is_object() {
        return Err(format!("{label}: ShapeParameter is missing or invalid"));
    }
    Ok(Some(YmmpOpaqueShape {
        shape_type2,
        sources:Default::default(),
        shape_parameter: shape_parameter.clone(),
        shape_type: item.get("ShapeType").filter(|value| !value.is_null()).cloned(),
    }))
}

pub(crate) fn solid_brush_parameter(brush: &Value) -> Result<&Value, &'static str> {
    let namespace = "YukkuriMovieMaker.Plugin.Brush.";
    if plugin_name(&brush["Type"], namespace) != Some("SolidColorBrushPlugin") {
        return Err("unsupported brush type");
    }
    let parameter = &brush["Parameter"];
    let kind = parameter.get("$type").unwrap_or(&parameter["Type"]);
    if plugin_name(kind, namespace) != Some("SolidColorBrushParameter") {
        return Err("unsupported brush parameter");
    }
    Ok(parameter)
}

fn shape_animation_max(parameter: &Value, key: &str, default: f64, max: f64, label: &str) -> Result<f32, String> {
    if parameter.get(key).and_then(|value| value.get("Values")).and_then(Value::as_array).is_some_and(Vec::is_empty) {
        return Err(format!("{label}: shape {key} has no static value"));
    }
    let value = static_value(parameter, key, default, label)?;
    if !(0.0..=max).contains(&value) {
        return Err(format!("{label}: shape {key} must be between 0 and {max}"));
    }
    Ok(value as f32)
}

fn line_enum(
    parameter: &Value, key: &str, names: &[&str], default: usize, label: &str,
) -> Result<usize, String> {
    let Some(value) = parameter.get(key).filter(|value| !value.is_null()) else { return Ok(default) };
    if value.is_object() && !crate::ymmp_animation::is_static(Some(value)) {
        return Err(format!("{label}: animated line {key} is unsupported"));
    }
    let result = value.as_str().and_then(|name| names.iter().position(|candidate| *candidate == name))
        .or_else(|| value.as_u64().and_then(|ordinal| usize::try_from(ordinal).ok()));
    result.filter(|ordinal| *ordinal < names.len())
        .ok_or_else(|| format!("{label}: invalid line {key}"))
}

fn parse_line_style(parameter: &Value, label: &str) -> Result<crate::document::LineStyle, String> {
    use crate::document::{LineCap, LineDashPattern, LineDashStyle, LineStyle};
    let mut style = LineStyle::default();
    style.dash_style = match line_enum(parameter, "DashStyle",
        &["Solid", "Dash", "Dot", "DashDot", "DashDotDot", "Custom"], 0, label)? {
        0 => LineDashStyle::Solid, 1 => LineDashStyle::Dash, 2 => LineDashStyle::Dot,
        3 => LineDashStyle::DashDot, 4 => LineDashStyle::DashDotDot, _ => LineDashStyle::Custom,
    };
    let cap = |key, default| -> Result<LineCap, String> {
        Ok(match line_enum(parameter, key, &["Flat", "Square", "Round", "Triangle"], default, label)? {
            0 => LineCap::Flat, 1 => LineCap::Square, 2 => LineCap::Round, _ => LineCap::Triangle,
        })
    };
    style.start_cap = cap("StartCap", 2)?;
    style.end_cap = cap("EndCap", 2)?;
    style.dash_cap = cap("DashCap", 2)?;
    for (key, range) in [("DashOffset", -100_000.0..=100_000.0), ("LengthRate", 0.0..=100_000.0)] {
        if crate::ymmp_animation::is_static(parameter.get(key)) {
            let value = static_value(parameter, key, if key == "DashOffset" { 0.0 } else { 100.0 }, label)?;
            if !range.contains(&(value as f32)) {
                return Err(format!("{label}: line {key} is out of range"));
            }
            if key == "DashOffset" { style.dash_offset = value as f32; } else { style.length_rate = value as f32; }
        }
    }
    if let Some(pattern) = parameter.get("DashPattern").filter(|value| !value.is_null()) {
        let text = match pattern {
            Value::String(text) => text.as_str(),
            Value::Object(fields) => {
                if !crate::ymmp_animation::is_static(Some(pattern)) {
                    return Err(format!("{label}: animated line DashPattern is unsupported"));
                }
                if fields.keys().any(|key| !matches!(key.as_str(), "AnimationType" | "Values" | "Span" | "Bezier")) {
                    return Err(format!("{label}: invalid line DashPattern"));
                }
                fields.get("Values").and_then(Value::as_array)
                    .and_then(|values| match values.as_slice() {
                        [value] if value.get("Frame").is_none_or(|frame| frame.as_u64() == Some(0)) =>
                            value.get("Value").and_then(Value::as_str),
                        _ => None,
                    })
                    .ok_or_else(|| format!("{label}: invalid line DashPattern"))?
            }
            _ => return Err(format!("{label}: invalid line DashPattern")),
        };
        style.dash_pattern = text.parse::<LineDashPattern>()
            .map_err(|error| format!("{label}: invalid line DashPattern: {error}"))?;
    }
    if !style.validate() {
        return Err(format!("{label}: invalid line style"));
    }
    Ok(style)
}

fn decode_line_path(
    parameter: &Value, markers: &[u64], start: u64, duration: u64, fps: u32,
    width: f32, label: &str,
) -> Result<Option<Box<crate::document::LinePath>>, String> {
    use crate::document::{LineJoin, LineKind, LinePath, LinePoint};
    let kind = match line_enum(parameter, "LineType", &["Straight", "QuadraticBezier", "CubicBezier"], 0, label)? {
        0 => LineKind::Straight, 1 => LineKind::QuadraticBezier, _ => LineKind::CubicBezier,
    };
    let join = match line_enum(parameter, "LineJoin", &["Miter", "Bevel", "Round", "MiterOrBevel"], 2, label)? {
        0 => LineJoin::Miter, 1 => LineJoin::Bevel, 2 => LineJoin::Round, _ => LineJoin::MiterOrBevel,
    };
    let (miter, miter_keys) = shape_channel(parameter, "MiterLimit", 100.0, 0.0..=100_000.0,
        markers, start, duration, fps, label)?;
    for key in ["TipShapeParameter", "BaseShapeParameter"] {
        if parameter.get(key).is_some_and(|value| !value.is_null()) {
            return Err(format!("{label}: line {key} is unsupported"));
        }
    }
    for key in ["TipShapeType", "BaseShapeType"] {
        if parameter.get(key).filter(|value| !value.is_null())
            .is_some_and(|value| plugin_name(value, "YukkuriMovieMaker.Shape.") != Some("LineShapePlugin")) {
            return Err(format!("{label}: nondefault line {key} is unsupported"));
        }
    }
    for key in ["TipAngle", "BaseAngle"] {
        if static_value(parameter, key, 0.0, label)? != 0.0 {
            return Err(format!("{label}: nondefault line {key} is unsupported"));
        }
    }
    for key in ["IsTipAngleFixed", "IsBaseAngleFixed"] {
        if parameter.get(key).and_then(Value::as_bool).unwrap_or(false) {
            return Err(format!("{label}: nondefault line {key} is unsupported"));
        }
    }
    let closed = match parameter.get("IsClosed").filter(|value| !value.is_null()) {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(format!("{label}: invalid line IsClosed")),
    };
    let fill_argb = match parameter.get("FillBrush") {
        None | Some(Value::Null) => 0,
        Some(brush) => {
            let p = solid_brush_parameter(brush).map_err(|error| format!("{label}: line FillBrush: {error}"))?;
            parse_argb(&p["Color"]).ok_or_else(|| format!("{label}: invalid line FillBrush color"))?
        }
    };
    let mut points = Vec::new();
    if let Some(value) = parameter.get("Points").filter(|value| !value.is_null()) {
        let array = value.as_array().ok_or_else(|| format!("{label}: invalid line Points"))?;
        for (index, point) in array.iter().enumerate() {
            let mut values = [0.0; 5];
            let mut channels: [Vec<svvm_core::animation::Keyframe>; 5] = std::array::from_fn(|_| Vec::new());
            for (channel, key) in ["X", "Y", "Angle", "Length1", "Length2"].into_iter().enumerate() {
                (values[channel], channels[channel]) = shape_channel(point, key,
                    if channel == 3 || channel == 4 { 25.0 } else { 0.0 },
                    -100_000.0..=100_000.0, markers, start, duration, fps, label)
                    .map_err(|error| format!("{label}: line point {index} {key}: {error}"))?;
            }
            if point.as_object().is_none_or(|fields| fields.keys()
                .any(|key| !matches!(key.as_str(), "$type" | "Type" | "X" | "Y" | "Angle" | "Length1" | "Length2"))) {
                return Err(format!("{label}: invalid line point fields"));
            }
            if let Some(ty) = point.get("$type").or_else(|| point.get("Type"))
                && !matches!(plugin_name(ty, "YukkuriMovieMaker.Shape."), Some("LineShapePoint" | "CubicBezierLineShapePoint")) {
                return Err(format!("{label}: invalid line point type"));
            }
            points.push(LinePoint { values, channels });
        }
    } else {
        points = if parameter.get("Width").is_some() { LinePath::straight(width) } else { LinePath::default() }.points;
    }
    let legacy = parameter.get("Width").is_some() && !closed && kind == LineKind::Straight
        && join == LineJoin::Round && miter == 100.0
        && miter_keys.is_empty() && fill_argb == 0 && points.len() == 2
        && points[0].values[0] == -width / 2.0 && points[1].values[0] == width / 2.0
        && points.iter().all(|point| point.values[1..] == [0.0, 0.0, 25.0, 25.0]
            && point.channels.iter().all(Vec::is_empty));
    if legacy { return Ok(None); }
    let path = LinePath { kind, closed, join, miter, miter_keys, fill_argb, points };
    if !path.validate() { return Err(format!("{label}: invalid line path")); }
    Ok(Some(Box::new(path)))
}

fn decode_shape_dimensions(
    parameter: &Value, markers: &[u64], start: u64, duration: u64, fps: u32, label: &str,
) -> Result<(f32, f32, Vec<svvm_core::animation::Keyframe>, Vec<svvm_core::animation::Keyframe>), String> {
    let size_mode = match parameter.get("SizeMode") {
        None | Some(Value::Null) => 0,
        Some(value) => value.as_str().and_then(|mode| match mode {
            "SizeAspect" => Some(0), "WidthHeight" => Some(1), _ => None,
        }).or_else(|| value.as_i64().and_then(|mode| (0..=1).contains(&mode).then_some(mode as i32)))
            .ok_or_else(|| format!("{label}: invalid shape SizeMode"))?,
    };
    let dimension = |key: &str| shape_channel(parameter, key, 100., 0.0..=8192., markers, start, duration, fps, label);
    if size_mode == 1 {
        let (width, width_keys) = dimension("Width")?;
        let (height, height_keys) = dimension("Height")?;
        Ok((width, height, width_keys, height_keys))
    } else {
        let aspect = static_value(parameter, "AspectRate", 0.0, label)?;
        if !(-100.0..=100.0).contains(&aspect) {
            return Err(format!("{label}: shape AspectRate must be between -100 and 100"));
        }
        let (size, keys) = dimension("Size")?;
        let width_scale = 1.0 - (aspect / 100.0).max(0.0);
        let height_scale = 1.0 + (aspect / 100.0).min(0.0);
        // Both factors are in [0, 1]; the unscaled Size already passed the dimension limit.
        let scaled = |v: f32, factor: f64| (f64::from(v) * factor) as f32;
        let mut width_keys = keys;
        let mut height_keys = width_keys.clone();
        for (w, h) in width_keys.iter_mut().zip(&mut height_keys) {
            w.value = scaled(w.value, width_scale);
            h.value = scaled(h.value, height_scale);
        }
        Ok((scaled(size, width_scale), scaled(size, height_scale), width_keys, height_keys))
    }
}

#[derive(Default)]
struct ShapeChannels {
    line_length_rate: Vec<svvm_core::animation::Keyframe>,
    line_dash_offset: Vec<svvm_core::animation::Keyframe>,
    line_thickness: Vec<svvm_core::animation::Keyframe>,
    line_path: Option<Box<crate::document::LinePath>>,
    stroke: Vec<svvm_core::animation::Keyframe>,
    width: Vec<svvm_core::animation::Keyframe>,
    height: Vec<svvm_core::animation::Keyframe>,
    angle: Vec<svvm_core::animation::Keyframe>,
    angle_base: Vec<svvm_core::animation::Keyframe>,
    superformula_m: Vec<svvm_core::animation::Keyframe>,
    superformula_n: Vec<svvm_core::animation::Keyframe>,
    round: Vec<svvm_core::animation::Keyframe>,
    dent: Vec<svvm_core::animation::Keyframe>,
    audio_source: Option<String>,
}

fn shape_channel(
    parameter: &Value, key: &str, default: f32, range: std::ops::RangeInclusive<f32>,
    markers: &[u64], start: u64, duration: u64, fps: u32, label: &str,
) -> Result<(f32, Vec<svvm_core::animation::Keyframe>), String> {
    let value = parameter.get(key);
    if value.and_then(|value| value.get("Values")).and_then(Value::as_array).is_some_and(Vec::is_empty) {
        return Err(format!("{label}: shape {key} has no static value"));
    }
    let (base, keys) = if crate::ymmp_animation::is_static(value) {
        (static_value(parameter, key, f64::from(default), label)? as f32, Vec::new())
    } else {
        crate::ymmp_animation::decode(value, markers, start, duration, fps, default)
            .map_err(|error| format!("{label}: shape {key}: {error}"))?
    };
    if !range.contains(&base) || keys.iter().any(|key| !range.contains(&key.value)) {
        return Err(format!("{label}: shape {key} is out of range"));
    }
    Ok((base, keys))
}

fn legacy_shape_plugin(value: &Value) -> Option<&'static str> {
    Some(match (value.as_str(), value.as_u64()) {
        (Some("Background"), _) | (_, Some(0)) => "BackgroundShapePlugin",
        (Some("Circle"), _) | (_, Some(1)) => "CircleShapePlugin",
        (Some("Quadrilateral" | "RoundedRectangle"), _) | (_, Some(2 | 100)) => "QuadrilateralShapePlugin",
        (Some("Triangle"), _) | (_, Some(3)) => "TriangleShapePlugin",
        (Some("Pentagon"), _) | (_, Some(4)) => "PentagonShapePlugin",
        (Some("Hexagon"), _) | (_, Some(5)) => "HexagonShapePlugin",
        (Some("Star"), _) | (_, Some(6)) => "StarShapePlugin",
        (Some("Fan"), _) | (_, Some(101)) => "FanShapePlugin",
        (Some("Wedge"), _) | (_, Some(102)) => "WedgeShapePlugin",
        (Some("Arrow"), _) | (_, Some(103)) => "ArrowShapePlugin",
        (Some("Superformula"), _) | (_, Some(104)) => "SuperformulaShapePlugin",
        (Some("ConcentrationLine"), _) | (_, Some(201)) => "ConcentrationLineShapePlugin",
        (Some("Timer"), _) | (_, Some(202)) => "TimerShapePlugin",
        _ => return None,
    })
}

fn timer_parameter(item: &Value, label: &str) -> Result<Option<Value>, String> {
    if item.get("ShapeType2").is_some_and(is_iyahon_shape_plugin) { return Ok(None); }
    let legacy = item.get("ShapeType").filter(|value| !value.is_null())
        .map(|value| legacy_shape_plugin(value).ok_or_else(|| format!("{label}: unsupported ShapeType {value}"))).transpose()?;
    let current = match item.get("ShapeType2").filter(|value| !value.is_null()) {
        None => None,
        Some(value) => Some(plugin_name(value, "YukkuriMovieMaker.Shape.")
            .ok_or_else(|| format!("{label}: invalid ShapeType2"))?),
    };
    if legacy.is_some_and(|old| current.is_some_and(|new| old != new)) {
        return Err(format!("{label}: inconsistent ShapeType and ShapeType2"));
    }
    let Some(plugin) = current.or(legacy) else { return Ok(None) };
    if plugin != "TimerShapePlugin" { return Ok(None); }
    let nested = item.get("ShapeParameter").filter(|value| !value.is_null());
    let mut parameter = match nested {
        Some(value) if value.is_object() => value.clone(),
        None if legacy.is_some() => json!({}),
        _ => return Err(format!("{label}: ShapeParameter is missing or invalid")),
    };
    if let Some(ty) = parameter.get("$type").or_else(|| parameter.get("Type")) {
        if plugin_name(ty, "YukkuriMovieMaker.Project.Items.") != Some("TimerShapeParameter") {
            return Err(format!("{label}: ShapeParameter does not match {plugin}"));
        }
    } else if legacy.is_none() {
        return Err(format!("{label}: ShapeParameter type is missing"));
    }
    const FIELDS: &[&str] = &[
        "Format", "Direction", "InitialValue", "PlaybackRate", "Font", "FontSize",
        "LetterSpacing2", "BasePoint", "FontColor", "Style", "StyleColor", "Bold", "Italic",
    ];
    if parameter.as_object().is_some_and(|fields| fields.keys().any(|key| {
        !FIELDS.contains(&key.as_str()) && !matches!(key.as_str(), "$type" | "Type")
    })) {
        return Err(format!("{label}: unsupported timer parameter setting"));
    }
    if legacy.is_some() {
        for key in FIELDS {
            let Some(value) = item.get(*key).filter(|value| !value.is_null()) else { continue };
            if parameter.get(*key).is_some_and(|old| !old.is_null() && old != value) {
                return Err(format!("{label}: conflicting timer {key}"));
            }
            parameter[key] = value.clone();
        }
    }
    Ok(Some(parameter))
}

fn is_timer_shape(item: &Value, label: &str) -> Result<bool, String> {
    Ok(timer_parameter(item, label)?.is_some())
}

fn claims_timer_shape(item: &Value) -> bool {
    item.get("ShapeType").and_then(legacy_shape_plugin) == Some("TimerShapePlugin")
        || item.get("ShapeType2").and_then(|value| plugin_name(value, "YukkuriMovieMaker.Shape.")) == Some("TimerShapePlugin")
}

fn parse_timer(item: &Value, label: &str) -> Result<(crate::timer::Timer, TextStyle), String> {
    let parameter = timer_parameter(item, label)?
        .ok_or_else(|| format!("{label}: not a timer shape"))?;
    let enum_value = |key: &str, names: &[&str], default: usize| -> Result<usize, String> {
        match parameter.get(key) {
            None | Some(Value::Null) => Ok(default),
            Some(Value::String(value)) => names.iter().position(|name| *name == value)
                .ok_or_else(|| format!("{label}: invalid timer {key}")),
            Some(Value::Number(value)) => value.as_u64().and_then(|value| usize::try_from(value).ok())
                .filter(|value| *value < names.len())
                .ok_or_else(|| format!("{label}: invalid timer {key}")),
            _ => Err(format!("{label}: invalid timer {key}")),
        }
    };
    let format = enum_value("Format", &["s", "ss", "sss", "ssss", "ssff", "mmss", "mmssff", "hhmmss", "hhmmssff"], 6)?;
    let direction = enum_value("Direction", &["CountUp", "CountDown"], 0)?;
    let initial_value = static_value(&parameter, "InitialValue", 0.0, label)?;
    let playback_rate = static_value(&parameter, "PlaybackRate", 100.0, label)?;
    if !(-2_147_483_648.0..=2_147_483_647.0).contains(&initial_value) {
        return Err(format!("{label}: timer InitialValue is out of range"));
    }
    if !(0.0..=100_000.0).contains(&playback_rate) {
        return Err(format!("{label}: timer PlaybackRate is out of range"));
    }
    let font = match parameter.get("Font") {
        None | Some(Value::Null) => String::new(),
        Some(value) => {
            let value = value.as_str().ok_or_else(|| format!("{label}: invalid timer Font"))?;
            if !crate::document::valid_font_family(value) {
                return Err(format!("{label}: invalid timer Font"));
            }
            value.to_owned()
        }
    };
    let font_size = static_value(&parameter, "FontSize", 34.0, label)?;
    if !(1.0..=f64::from(TextStyle::MAX_FONT_SIZE)).contains(&font_size) || font_size.fract() != 0.0 {
        return Err(format!("{label}: timer FontSize must be a whole number between 1 and {}", TextStyle::MAX_FONT_SIZE));
    }
    let letter_spacing = static_value(&parameter, "LetterSpacing2", 0.0, label)?;
    if !(-100_000.0..=100_000.0).contains(&letter_spacing) {
        return Err(format!("{label}: timer LetterSpacing2 is out of range"));
    }
    let font_color = match parameter.get("FontColor") {
        None => 0xffff_ffff,
        Some(value) => parse_argb(value).ok_or_else(|| format!("{label}: invalid timer FontColor"))?,
    };
    let outline = match parameter.get("StyleColor") {
        None => 0xff00_0000,
        Some(value) => parse_argb(value).filter(|color| color >> 24 == 255)
            .ok_or_else(|| format!("{label}: timer StyleColor must be an opaque color"))?,
    };
    let style = enum_value("Style", &["Normal", "Shadow", "ShadowLight", "Border", "BorderLight", "SharpBorder", "SharpBorderLight"], 0)?;
    let [normal, light] = crate::caption_layout::border_widths(font_size as u16);
    use crate::document::TextShadow;
    let (outline_width, shadow, border_join) = match style {
        0 => (0, None, crate::document::TextBorderJoin::Round),
        1 => (0, Some(TextShadow::Normal), crate::document::TextBorderJoin::Round),
        2 => (0, Some(TextShadow::Light), crate::document::TextBorderJoin::Round),
        3 => (normal, None, crate::document::TextBorderJoin::Round),
        4 => (light, None, crate::document::TextBorderJoin::Round),
        5 => (normal, None, crate::document::TextBorderJoin::MiterOrBevel),
        _ => (light, None, crate::document::TextBorderJoin::MiterOrBevel),
    };
    let (alignment, vertical_alignment, vertical, _, _) = parse_text_layout(&parameter, label)?;
    let text_style = TextStyle {
        font_family: font,
        font_size: font_size as u16,
        fill: font_color & 0x00ff_ffff,
        fill_alpha: (font_color >> 24) as u8,
        outline: outline & 0x00ff_ffff,
        outline_width, border_join, shadow,
        alignment, vertical_alignment, vertical,
        letter_spacing,
        bold: optional_bool(&parameter, "Bold", label)?,
        italic: optional_bool(&parameter, "Italic", label)?,
        ..TextStyle::default()
    };
    Ok((crate::timer::Timer {
        format: match format {
            0 => crate::timer::TimerFormat::S, 1 => crate::timer::TimerFormat::Ss,
            2 => crate::timer::TimerFormat::Sss, 3 => crate::timer::TimerFormat::Ssss,
            4 => crate::timer::TimerFormat::Ssff, 5 => crate::timer::TimerFormat::Mmss,
            6 => crate::timer::TimerFormat::Mmssff, 7 => crate::timer::TimerFormat::Hhmmss,
            _ => crate::timer::TimerFormat::Hhmmssff,
        },
        count_down: direction == 1,
        initial_value,
        playback_rate,
    }, text_style))
}

fn parse_shape(item: &Value, label: &str, [canvas_width, canvas_height]: [u32; 2],
    markers: &[u64], start: u64, duration: u64, fps: u32, channels: &mut ShapeChannels,
) -> Result<Shape, String> {
    for key in ["FilePath", "SceneId"] {
        if item.get(key).is_some_and(|value| !value.is_null()) {
            return Err(format!("{label}: ShapeItem {key} is unsupported"));
        }
    }
    let legacy = item.get("ShapeType").filter(|v| !v.is_null())
        .map(|v| legacy_shape_plugin(v).ok_or_else(|| format!("{label}: unsupported ShapeType {v}"))).transpose()?;
    let type_name = match item.get("ShapeType2").filter(|v| !v.is_null()) {
        Some(value) => plugin_name(value, "YukkuriMovieMaker.Shape.")
            .ok_or_else(|| format!("{label}: invalid ShapeType2"))?,
        None => legacy.ok_or_else(|| format!("{label}: ShapeType2 is missing"))?,
    };
    if legacy.is_some_and(|old| old != type_name) {
        return Err(format!("{label}: inconsistent ShapeType and ShapeType2"));
    }
    let (kind, expected_parameter) = match type_name {
        "QuadrilateralShapePlugin" => (ShapeKind::Rectangle, "RectangleShapeParameter"),
        "CircleShapePlugin" => (ShapeKind::Ellipse, "CircleShapeParameter"),
        "TriangleShapePlugin" => (ShapeKind::Triangle, "TriangleShapeParameter"),
        "PentagonShapePlugin" => (ShapeKind::Pentagon, "PentagonShapeParameter"),
        "HexagonShapePlugin" => (ShapeKind::Hexagon, "HexagonShapeParameter"),
        "StarShapePlugin" => (ShapeKind::Star, "StarShapeParameter"),
        "BackgroundShapePlugin" => (ShapeKind::Background, "BackgroundShapeParameter"),
        "ArrowShapePlugin" => (ShapeKind::Arrow, "ArrowShapeParameter"),
        "WedgeShapePlugin" => (ShapeKind::Wedge, "WedgeShapeParameter"),
        "LineShapePlugin" => (ShapeKind::Line, "LineShapeParameter"),
        "FanShapePlugin" => (ShapeKind::Fan, "FanShapeParameter"),
        "SuperformulaShapePlugin" => (ShapeKind::Superformula, "SuperformulaShapeParameter"),
        "ConcentrationLineShapePlugin" => (ShapeKind::ConcentrationLine, "ConcentrationLineShapeParameter"),
        "AudioSpectrumShapePlugin" => (ShapeKind::AudioSpectrum, "AudioSpectrumShapeParameter"),
        other => return Err(format!("{label}: unsupported shape type {other}")),
    };
    // Old projects stored these settings on the item itself. Only allocate
    // a merged parameter object if both representations are actually present.
    let nested = item.get("ShapeParameter").filter(|v| !v.is_null());
    let mut parameter = match nested {
        Some(p) if p.is_object() => std::borrow::Cow::Borrowed(p),
        None if legacy.is_some() => std::borrow::Cow::Owned(json!({})),
        _ => return Err(format!("{label}: ShapeParameter is missing or invalid")),
    };
    let namespace = if matches!(kind, ShapeKind::Line | ShapeKind::AudioSpectrum) {
        "YukkuriMovieMaker.Shape."
    } else { "YukkuriMovieMaker.Project.Items." };
    if let Some(t) = parameter.get("$type").or_else(|| parameter.get("Type")) {
        let actual = plugin_name(t, namespace);
        if actual != Some(expected_parameter)
            && !(kind == ShapeKind::Rectangle && actual == Some("RoundedRectangleShapeParameter")) {
            return Err(format!("{label}: ShapeParameter does not match {type_name}"));
        }
    } else if legacy.is_none() {
        return Err(format!("{label}: ShapeParameter type is missing"));
    }
    for key in ["Size", "AspectRate", "StrokeThickness", "Stroke"] {
        if let Some(value) = item.get(key).filter(|v| !v.is_null()) {
            if parameter.get(key).is_some_and(|v| !v.is_null() && v != value) {
                return Err(format!("{label}: conflicting shape {key}"));
            }
            parameter.to_mut()[key] = value.clone();
        }
    }
    let parameter = parameter.as_ref();
    if kind == ShapeKind::AudioSpectrum {
        let source = parameter.get("AudioSourceParameter")
            .and_then(|value| value.get("FilePath"))
            .and_then(Value::as_str)
            .or_else(|| parameter.get("FilePath").and_then(Value::as_str))
            .filter(|path| !path.is_empty())
            .map(str::to_owned);
        channels.audio_source = source;
        let spectrum = parameter.get("AudioSpectrumParameter").unwrap_or(parameter);
        let enum_value = |key: &str, names: &[&str], default: usize| -> Result<usize, String> {
            match spectrum.get(key).or_else(|| parameter.get(key)) {
                None | Some(Value::Null) => Ok(default),
                Some(Value::Number(n)) => n.as_u64().and_then(|n| usize::try_from(n).ok())
                    .and_then(|n| n.checked_sub(usize::from(matches!(key, "Direction" | "WaveformDataType"))))
                    .filter(|&n| n < names.len())
                    .ok_or_else(|| format!("{label}: invalid audio spectrum {key}")),
                Some(Value::String(s)) => names.iter().position(|name| s.eq_ignore_ascii_case(name))
                    .ok_or_else(|| format!("{label}: invalid audio spectrum {key}")),
                _ => Err(format!("{label}: invalid audio spectrum {key}")),
            }
        };
        let value = |key: &str, default: f64, range: std::ops::RangeInclusive<f64>| -> Result<f32, String> {
            let value = static_value(if spectrum.get(key).is_some() { spectrum } else { parameter }, key, default, label)?;
            if !range.contains(&value) { return Err(format!("{label}: audio spectrum {key} is out of range")); }
            Ok(value as f32)
        };
        let layout = enum_value("Layout", &["Linear", "Circular"], 0)?;
        let direction = enum_value("Direction", &["Upward", "Downward", "Both"], 0)?;
        let data_type = enum_value("WaveformDataType", &["Spectrum", "Waveform"], 0)?;
        let channel = enum_value("Channel", &["Both", "Left", "Right"], 0)?;
        let spectrum_type = parameter.get("SpectrumType").and_then(Value::as_str)
            .or_else(|| spectrum.get("$type").and_then(Value::as_str)).unwrap_or("Bar");
        let spectrum_type = if spectrum_type.contains("Blocks") { crate::document::AudioSpectrumType::Blocks }
            else if spectrum_type.contains("Bezier") { crate::document::AudioSpectrumType::Bezier }
            else { crate::document::AudioSpectrumType::Bar };
        let color = spectrum.get("Color").and_then(parse_argb).unwrap_or(0xffff_ffff);
        let dimension = |key: &str, default| {
            // Earlier SVVM exports put animated dimensions on the outer shape.
            let owner = if parameter.get(key).is_some() && crate::ymmp_animation::is_static(spectrum.get(key)) {
                parameter
            } else { spectrum };
            shape_channel(owner, key, default, 0.0..=8192., markers, start, duration, fps, label)
        };
        let (width, width_keys) = dimension("Width", 500.)?;
        let (height, height_keys) = dimension("Height", 300.)?;
        channels.width = width_keys;
        channels.height = height_keys;
        let mut shape = Shape {
            kind,
            width,
            height,
            color_argb: color,
            audio_spectrum_type: spectrum_type,
            audio_spectrum_layout: if layout == 1 { crate::document::AudioSpectrumLayout::Circular } else { crate::document::AudioSpectrumLayout::Linear },
            audio_spectrum_direction: match direction {
                1 => crate::document::AudioSpectrumDirection::Downward,
                2 => crate::document::AudioSpectrumDirection::Both,
                _ => crate::document::AudioSpectrumDirection::Upward,
            },
            audio_spectrum_data_type: if data_type == 1 {
                crate::document::AudioSpectrumDataType::Waveform
            } else { crate::document::AudioSpectrumDataType::Spectrum },
            audio_spectrum_absolute: optional_bool(parameter, "IsAbsolute", label)?,
            audio_spectrum_channel: match channel {
                1 => crate::document::AudioSpectrumChannel::Left,
                2 => crate::document::AudioSpectrumChannel::Right,
                _ => crate::document::AudioSpectrumChannel::Both,
            },
            audio_spectrum_volume: value("Volume", 100.0, 0.0..=10000.0)?,
            audio_spectrum_content_offset: 0.0,
            audio_spectrum_frequency_resolution: value("FrequencyResolution", 32.0, 1.0..=1000.0)?,
            audio_spectrum_frequency_range: value("FrequencyRange", 100.0, 0.0..=100.0)?,
            audio_spectrum_frequency_position: value("FrequencyPosition", 50.0, 0.0..=100.0)?,
            audio_spectrum_smooth: value("Smooth", 3.0, 1.0..=100.0)?,
            audio_spectrum_duration: value("Duration", 1.0, 0.0..=10.0)?,
            audio_spectrum_waveform_resolution: value("WaveformResolution", 100.0, 0.0..=100.0)?,
            audio_spectrum_thickness: value("Thickness", if spectrum_type == crate::document::AudioSpectrumType::Bezier { 1.0 } else { 4.0 }, 0.0..=100000.0)?,
            audio_spectrum_blocks: value("Blocks", 10.0, 1.0..=100000.0)?,
            audio_spectrum_block_width: value("BlockWidth", 70.0, 0.0..=100000.0)?,
            audio_spectrum_block_height: value("BlockHeight", 70.0, 0.0..=100000.0)?,
            audio_spectrum_edge_only: spectrum.get("IsEdgeBlockOnly").and_then(Value::as_bool).unwrap_or(false),
            audio_spectrum_line_only: spectrum.get("IsLineOnly").and_then(Value::as_bool).unwrap_or(false),
            ..Shape::default()
        };
        if let Some(offset) = parameter.get("ContentOffset").and_then(Value::as_str) {
            let sign = if offset.starts_with('-') { -1. } else { 1. };
            shape.audio_spectrum_content_offset = offset.parse::<f32>().ok().or_else(||
                crate::ymmp_time::parse_ticks(offset.strip_prefix('-').unwrap_or(offset))
                    .map(|ticks| sign * ticks as f32 / 10_000_000.)
            ).ok_or_else(|| format!("{label}: invalid audio spectrum ContentOffset"))?;
        }
        if !shape.validate() { return Err(format!("{label}: invalid audio spectrum settings")); }
        return Ok(shape);
    }
    if kind == ShapeKind::ConcentrationLine {
        let allowed = ["$type", "Type", "Size", "Density", "Thickness", "Length", "CenterWidth", "Speed", "Stroke"];
        if parameter.as_object().is_some_and(|fields| fields.keys().any(|key| !allowed.contains(&key.as_str()))) {
            return Err(format!("{label}: unsupported concentration-line setting"));
        }
        let size = static_value(parameter, "Size", 2000.0, label)?;
        let max_size = f64::from(crate::document::ConcentrationLineStyle::MAX_SIZE);
        if !(0.0..=max_size).contains(&size) {
            return Err(format!("{label}: concentration-line Size must be between 0 and {max_size}"));
        }
        let channel = |key, default| -> Result<f32, String> {
            let value = static_value(parameter, key, default, label)?;
            if !(0.0..=100.0).contains(&value) {
                return Err(format!("{label}: concentration-line {key} must be between 0 and 100"));
            }
            Ok(value as f32)
        };
        let color = item.get("Stroke").filter(|v| !v.is_null())
            .or_else(|| parameter.get("Stroke").filter(|v| !v.is_null()));
        let color_argb = match color {
            None => 0xffff_ffff,
            Some(color) => parse_argb(color).ok_or_else(|| format!("{label}: invalid concentration-line Stroke"))?,
        };
        let shape = Shape {
            kind, width: size as f32, height: size as f32, color_argb,
            concentration: crate::document::ConcentrationLineStyle {
                density: channel("Density", 40.0)?,
                speed: channel("Speed", 25.0)?,
                thickness: channel("Thickness", 0.0)?,
                length: channel("Length", 85.0)?,
                center_width: channel("CenterWidth", 10.0)?,
            },
            ..Shape::default()
        };
        if !shape.validate() {
            return Err(format!("{label}: invalid concentration-line dimensions"));
        }
        return Ok(shape);
    }
    let (width, height, width_keys, height_keys) = decode_shape_dimensions(parameter, markers, start, duration, fps, label)?;
    if kind == ShapeKind::Line && (!width_keys.is_empty() || !height_keys.is_empty()) {
        return Err(format!("{label}: animated line dimensions are unsupported"));
    }
    channels.width = width_keys;
    channels.height = height_keys;
    let channel = |key, default, range| shape_channel(parameter, key, default, range, markers, start, duration, fps, label);
    let mut line_style = if kind == ShapeKind::Line {
        parse_line_style(parameter, label)?
    } else {
        crate::document::LineStyle::default()
    };
    if kind == ShapeKind::Background {
        for key in ["SizeMode", "Width", "Height", "Round", "Size", "AspectRate"] {
            if parameter.get(key).is_some_and(|value| !value.is_null()) {
                return Err(format!("{label}: background shape {key} is unsupported"));
            }
        }
    }
    let arrow_length = if kind == ShapeKind::Arrow { shape_animation_max(parameter, "BarLength", 100.0, 100_000.0, label)? } else { 100.0 };
    let arrow_thickness = if kind == ShapeKind::Arrow { shape_animation_max(parameter, "BarThickness", 50.0, 100.0, label)? } else { 50.0 };
    let arrow_bar_shape = if kind == ShapeKind::Arrow {
        match parameter.get("BarShapeType") {
            None | Some(Value::Null) => crate::document::ArrowBarShape::Triangle,
            Some(Value::Number(value)) => match value.as_i64() {
                Some(0) => crate::document::ArrowBarShape::Triangle,
                Some(1) => crate::document::ArrowBarShape::Rectangle,
                Some(2) => crate::document::ArrowBarShape::Arrow,
                _ => return Err(format!("{label}: invalid arrow bar shape")),
            },
            Some(Value::String(value)) => match value.as_str() {
                "Triangle" => crate::document::ArrowBarShape::Triangle,
                "Rectangle" => crate::document::ArrowBarShape::Rectangle,
                "Arrow" => crate::document::ArrowBarShape::Arrow,
                _ => return Err(format!("{label}: invalid arrow bar shape")),
            },
            Some(_) => return Err(format!("{label}: invalid arrow bar shape")),
        }
    } else { crate::document::ArrowBarShape::Triangle };
    let mut line_thickness = 6.0;
    if kind == ShapeKind::Line {
        channels.line_path = decode_line_path(parameter, markers, start, duration, fps, width, label)?;
        (line_style.length_rate, channels.line_length_rate) =
            channel("LengthRate", 100.0, 0.0..=100_000.0)?;
        (line_style.dash_offset, channels.line_dash_offset) =
            channel("DashOffset", 0.0, -100_000.0..=100_000.0)?;
        (line_thickness, channels.line_thickness) =
            channel("Thickness", 6.0, 0.0..=100_000.0)?;
    } else if ["LengthRate", "DashOffset", "Thickness"].iter()
        .any(|key| parameter.get(*key).is_some_and(|value| !value.is_null())) {
        return Err(format!("{label}: line-only shape settings are unsupported"));
    }
    let round;
    match kind {
        ShapeKind::Background | ShapeKind::Ellipse | ShapeKind::Fan => {
            if parameter.get("Round").is_some_and(|value| !value.is_null()) {
                return Err(format!("{label}: circle or fan Round is unsupported"));
            }
            round = 0.;
        }
        ShapeKind::Arrow | ShapeKind::Wedge => {
            let max = if kind == ShapeKind::Arrow { 30. } else { 100. };
            (round, channels.dent) = channel("Dent", 30., 0.0..=max)?;
        }
        ShapeKind::Line => round = shape_animation_max(parameter, "Round", 0., 8192., label)?,
        _ => (round, channels.round) = channel("Round", 0., 0.0..=100_000.)?,
    }
    let (star_inflation, star_round_target) = if kind == ShapeKind::Star {
        let inflation = static_value(parameter, "InflationRatio", 50.0, label)?;
        if !(0.0..=100.0).contains(&inflation) {
            return Err(format!("{label}: star InflationRatio must be between 0 and 100"));
        }
        let target = match parameter.get("CornerRoundTarget").filter(|value| !value.is_null()) {
            None => StarRoundTarget::OuterOnly,
            Some(Value::String(name)) => match name.as_str() {
                "Both" => StarRoundTarget::Both,
                "OuterOnly" => StarRoundTarget::OuterOnly,
                "InnerOnly" => StarRoundTarget::InnerOnly,
                _ => return Err(format!("{label}: invalid star CornerRoundTarget")),
            },
            Some(value) => match value.as_i64() {
                Some(0) => StarRoundTarget::Both,
                Some(1) => StarRoundTarget::OuterOnly,
                Some(2) => StarRoundTarget::InnerOnly,
                _ => return Err(format!("{label}: invalid star CornerRoundTarget")),
            },
        };
        (inflation as f32, target)
    } else {
        if ["InflationRatio", "CornerRoundTarget"].iter()
            .any(|key| parameter.get(key).is_some_and(|value| !value.is_null())) {
            return Err(format!("{label}: non-star shape has star-only settings"));
        }
        (50.0, StarRoundTarget::OuterOnly)
    };
    let brush_color = match parameter.get("Brush") {
        Some(brush) => solid_brush_parameter(brush).map_err(|error| format!("{label}: {error}"))?.get("Color"),
        None if legacy.is_some() || parameter.get("Stroke").is_some() => None,
        None => return Err(format!("{label}: shape Brush is missing or invalid")),
    };
    let color = item.get("Stroke").filter(|v| !v.is_null())
        .or_else(|| parameter.get("Stroke").filter(|v| !v.is_null())).or(brush_color);
    let color_argb = match color {
        None => 0xffff_ffff,
        Some(color) => parse_argb(color).ok_or_else(|| format!("{label}: invalid shape color"))?,
    };
    let show_cut_line = if matches!(kind, ShapeKind::Wedge | ShapeKind::Fan) {
        optional_bool(parameter, "IsShowCutLine", label)?
    } else {
        if parameter.get("IsShowCutLine").is_some_and(|value| !value.is_null()) {
            return Err(format!("{label}: IsShowCutLine is only supported for wedge or fan shapes"));
        }
        false
    };
    let mut shape = Shape { kind, width, height, round, color_argb, star_inflation, star_round_target, arrow_length,
        arrow_thickness, arrow_bar_shape, line_thickness, line_style, show_cut_line, ..Shape::default() };
    if kind == ShapeKind::Fan {
        (shape.center_angle, channels.angle) = channel("CenterAngle", 270., 0.0..=360.)?;
        (shape.center_angle_base, channels.angle_base) = channel("CenterAngleBase", 0., -100.0..=100.)?;
    }
    if kind == ShapeKind::Superformula {
        (shape.superformula_m, channels.superformula_m) = channel("M", 4., 0.0..=100.)?;
        (shape.superformula_n, channels.superformula_n) = channel("N", 2.5, 0.0..=100.)?;
    } else if ["M", "N"].iter().any(|key| parameter.get(*key).is_some_and(|value| !value.is_null())) {
        return Err(format!("{label}: M and N are only supported for superformula shapes"));
    }
    if kind != ShapeKind::Line {
        let stroke;
        (stroke, channels.stroke) = channel("StrokeThickness", 4000., 0.0..=100_000.)?;
        if stroke != shape.resolved_stroke(canvas_width, canvas_height) {
            shape.stroke_thickness = Some(stroke);
        }
    }
    if !shape.validate() {
        return Err(format!("{label}: invalid shape dimensions"));
    }
    Ok(shape)
}

fn positive(value: &Value, key: &str) -> Result<u64, String> {
    value.get(key).and_then(Value::as_u64).filter(|n| *n > 0)
        .ok_or_else(|| format!("Timeline VideoInfo.{key} must be a positive integer"))
}

fn nonnegative(item: &Value, key: &str, default: u64, label: &str) -> Result<u64, String> {
    match item.get(key) { None => Ok(default), Some(v) => v.as_u64().ok_or_else(|| format!("{label}: invalid {key}")) }
}

fn positive_default(item: &Value, key: &str, default: u64, label: &str) -> Result<u64, String> {
    let n = nonnegative(item, key, default, label)?;
    if n == 0 { Err(format!("{label}: {key} must be positive")) } else { Ok(n) }
}

fn parse_playback(
    item: &Value, kind: &str, label: &str, markers: &[u64], start: u64, duration: u64, fps: u32,
) -> Result<(crate::document::ClipPlayback, Vec<svvm_core::animation::Keyframe>), String> {
    let legacy = static_value(item, "PlaybackRate", 100.0, label)?;
    let canonical = item.get("PlaybackRate2");
    let (percent, speed_keyframes) = if let Some(canonical) = canonical {
        if crate::ymmp_animation::is_static(Some(canonical)) {
            let percent = crate::ymmp_animation::decode(Some(canonical), markers, start, duration, fps, 100.0)
                .map_err(|error| format!("{label}: PlaybackRate2: {error}"))?.0;
            if legacy != 100.0 && legacy != f64::from(percent) {
                return Err(format!("{label}: conflicting PlaybackRate and PlaybackRate2"));
            }
            (f64::from(percent), Vec::new())
        } else {
            if legacy != 100.0 {
                return Err(format!("{label}: conflicting PlaybackRate and animated PlaybackRate2"));
            }
            let (base, keys) = crate::ymmp_animation::decode(Some(canonical), markers, start, duration, fps, 100.0)
                .map_err(|error| format!("{label}: PlaybackRate2: {error}"))?;
            for rate in std::iter::once(base).chain(keys.iter().map(|key| key.value)) {
                if !(rate == 0.0 || (0.1..=100_000.0).contains(&rate.abs())) {
                    return Err(format!("{label}: PlaybackRate2 must be zero or between 0.1 and 100000 in either direction"));
                }
            }
            (f64::from(base), keys)
        }
    } else {
        (legacy, Vec::new())
    };
    let mode = match item.get("PlaybackRateAudioProcessingMode").filter(|value| !value.is_null()) {
        None => 0,
        Some(value) if !crate::ymmp_animation::is_static(Some(value)) =>
            return Err(format!("{label}: animated PlaybackRateAudioProcessingMode is unsupported")),
        Some(value) => {
            let mode = value.as_str().or_else(|| value.get("Values")?
                .as_array()?.first()?.get("Value")?.as_str());
            match mode {
                Some("Resampling") => 0,
                Some("Sola") => 1,
                _ => {
                    let numeric = static_value(item, "PlaybackRateAudioProcessingMode", 0.0, label)?;
                    if numeric == 0.0 { 0 } else if numeric == 1.0 { 1 }
                    else { return Err(format!("{label}: unsupported PlaybackRateAudioProcessingMode")); }
                }
            }
        }
    };
    let looped = if matches!(kind, "VideoItem" | "AudioItem" | "SceneItem" | "VoiceItem") {
        optional_bool(item, "IsLooped", label)?
    } else {
        false
    };
    let playback = crate::document::ClipPlayback {
        percent: percent as f32,
        preserve_pitch: mode == 1,
        looped,
    };
    if !playback.validate() {
        return Err(format!("{label}: PlaybackRate2 must be zero or between 0.1 and 100000 in either direction"));
    }
    if !matches!(kind, "VideoItem" | "AudioItem" | "SceneItem" | "VoiceItem")
        && (playback != crate::document::ClipPlayback::default() || !speed_keyframes.is_empty())
    {
        return Err(format!("{label}: playback changes are supported only for direct video, audio, and scene items"));
    }
    let speed_offset = item.get("SVVMSpeedOffset").filter(|value| !value.is_null())
        .and_then(Value::as_f64).unwrap_or(0.0);
    if (speed_offset != 0.0 || item.get("SVVMSpeedReverse").is_some())
        && !matches!(kind, "VideoItem" | "AudioItem" | "SceneItem" | "VoiceItem")
    {
        return Err(format!("{label}: speed metadata is supported only for direct video, audio, and scene items"));
    }
    Ok((playback, speed_keyframes))
}

pub(crate) fn static_value(item: &Value, key: &str, default: f64, label: &str) -> Result<f64, String> {
    let Some(value) = item.get(key).filter(|value| !value.is_null()) else { return Ok(default) };
    if !crate::ymmp_animation::is_static(Some(value)) {
        return Err(format!("{label}: animated {key} is unsupported"));
    }
    let n = if let Some(n) = value.as_f64() { n } else {
        let values = value.get("Values").and_then(Value::as_array)
            .ok_or_else(|| format!("{label}: unsupported {key} animation"))?;
        let mut found = None;
        for keyframe in values {
            if keyframe.get("Frame").and_then(Value::as_i64).unwrap_or(0) != 0 {
                return Err(format!("{label}: animated {key} is unsupported"));
            }
            let v = keyframe.get("Value").and_then(Value::as_f64)
                .ok_or_else(|| format!("{label}: invalid {key} value"))?;
            if found.replace(v).is_some() { return Err(format!("{label}: animated {key} is unsupported")); }
        }
        found.unwrap_or(default)
    };
    if n.is_finite() { Ok(n) } else { Err(format!("{label}: non-finite {key}")) }
}

fn inspect_effects(item: &Value, fps: u32) -> Result<usize, String> {
    let effect_keys: &[&str] = if type_name(item) == Some("TransitionItem") {
        &["BeforeVideoEffects", "AfterVideoEffects", "VideoEffects", "AudioEffects"]
    } else if type_name(item) == Some("TachieFaceItem") {
        &["TachieFaceEffects", "VideoEffects", "AudioEffects"]
    } else {
        &["VideoEffects", "AudioEffects"]
    };
    if !effect_keys.iter().any(|key| {
        item.get(*key).filter(|value| !value.is_null()).is_some_and(|value| value.as_array().is_none_or(|effects| !effects.is_empty()))
    }) {
        return Ok(0);
    }
    let timer = type_name(item) == Some("ShapeItem") && is_timer_shape(item, "inspection")?;
    let clip_kind = match type_name(item) {
        Some("TextItem") => ClipKind::Text,
        Some("ShapeItem") if timer => ClipKind::Text,
        Some("ImageItem" | "ShapeItem" | "TransitionItem" | "GroupItem" | "FrameBufferItem" | "EffectItem" | "TachieItem" | "TachieFaceItem") => ClipKind::Image,
        Some("VideoItem" | "SceneItem" | "VoiceItem") => ClipKind::Video,
        Some("AudioItem") => ClipKind::Audio,
        _ => return Err("unsupported item type".into()),
    };
    let start = item.get("Frame").and_then(Value::as_u64).unwrap_or(0);
    let duration = item.get("Length").and_then(Value::as_u64).filter(|&duration| duration > 0).unwrap_or(1);
    let markers = crate::ymmp_animation::parse_markers(item.get("KeyFrames"), duration)?;
    if type_name(item) == Some("TransitionItem") {
        let mut count = 0;
        for key in ["BeforeVideoEffects", "AfterVideoEffects"] {
            if let Some(effects) = item.get(key).filter(|value| !value.is_null()) {
                let wrapped = json!({"VideoEffects":effects});
                let (decoded, opaque) = crate::ymmp_effects::decode_for_clip_with_opaque(
                    &wrapped, clip_kind, "inspection", start, duration, fps, &markers,
                )?;
                count += decoded.len() + opaque.len();
            }
        }
        if ["VideoEffects", "AudioEffects"].iter().any(|key| {
            item.get(*key).filter(|value| !value.is_null()).is_some_and(|value| value.as_array().is_none_or(|effects| !effects.is_empty()))
        }) {
            return Err("unsupported transition effect stack".into());
        }
        Ok(count)
    } else {
        let (decoded, opaque) = crate::ymmp_effects::decode_for_clip_with_opaque(
            item, clip_kind, "inspection", start, duration, fps, &markers,
        )?;
        Ok(decoded.len() + opaque.len())
    }
}

pub(crate) fn animation_base(item: &Value, key: &str, default: f64, label: &str) -> Result<f64, String> {
    let Some(value) = item.get(key).filter(|value| !value.is_null()) else { return Ok(default) };
    if crate::ymmp_animation::is_static(Some(value)) {
        return static_value(item, key, default, label);
    }
    let number = value.get("Values").and_then(Value::as_array).and_then(|values| values.first())
        .and_then(|value| value.get("Value")).and_then(Value::as_f64)
        .ok_or_else(|| format!("{label}: invalid {key} value"))?;
    number.is_finite().then_some(number).ok_or_else(|| format!("{label}: non-finite {key}"))
}

pub(crate) fn parse_text_layout(item: &Value, label: &str) -> Result<(crate::document::TextAlign, crate::document::TextVerticalAlign, bool, u32, bool), String> {
    let base_point = match item.get("BasePoint").filter(|value| !value.is_null()) {
        None => Some(0),
        Some(value) => value.as_u64().and_then(|n| usize::try_from(n).ok())
            .or_else(|| value.as_str().and_then(|name| BASE_POINTS.iter().position(|point| *point == name))),
    };
    let (alignment, vertical_alignment, vertical) = base_point
        .and_then(base_point_layout)
        .ok_or_else(|| format!("{label}: unsupported BasePoint"))?;
    let word_wrap = match item.get("WordWrap").filter(|value| !value.is_null()) {
        None => 1,
        Some(value) => value.as_u64().and_then(|n| u8::try_from(n).ok())
            .or_else(|| match value.as_str() {
                Some("NoWrap") => Some(1), Some("WholeWord") => Some(3), Some("Character") => Some(4),
                _ => None,
            }).ok_or_else(|| format!("{label}: unsupported WordWrap"))?,
    };
    let max_width = animation_base(item, "MaxWidth", 1920.0, label)?;
    let (wrap_width, whole_word) = match word_wrap {
        1 if max_width == 1920.0 => (0, false),
        1 => return Err(format!("{label}: custom MaxWidth requires WordWrap=Character")),
        3 | 4 if (1.0..=100_000.0).contains(&max_width) && max_width.fract() == 0.0 =>
            (max_width as u32, word_wrap == 3),
        3 => return Err(format!("{label}: WholeWord MaxWidth must be a static integer from 1 to 100000")),
        4 => return Err(format!("{label}: Character MaxWidth must be a static integer from 1 to 100000")),
        _ => return Err(format!("{label}: unsupported WordWrap value")),
    };
    Ok((alignment, vertical_alignment, vertical, wrap_width, whole_word))
}

const BASE_POINTS: [&str; 18] = [
    "LeftTop", "CenterTop", "RightTop", "LeftCenter", "CenterCenter", "RightCenter",
    "LeftBottom", "CenterBottom", "RightBottom", "VTopRight", "VCenterRight",
    "VBottomRight", "VTopCenter", "VCenterCenter", "VBottomCenter", "VTopLeft",
    "VCenterLeft", "VBottomLeft",
];

pub(crate) fn base_point_layout(index: usize) -> Option<(crate::document::TextAlign, crate::document::TextVerticalAlign, bool)> {
    use crate::document::{TextAlign::{Center, Left, Right}, TextVerticalAlign::{Bottom, Center as Middle, Top}};
    Some(match index {
        0 => (Left, Top, false), 1 => (Center, Top, false), 2 => (Right, Top, false),
        3 => (Left, Middle, false), 4 => (Center, Middle, false), 5 => (Right, Middle, false),
        6 => (Left, Bottom, false), 7 => (Center, Bottom, false), 8 => (Right, Bottom, false),
        9 => (Right, Top, true), 10 => (Right, Middle, true), 11 => (Right, Bottom, true),
        12 => (Center, Top, true), 13 => (Center, Middle, true), 14 => (Center, Bottom, true),
        15 => (Left, Top, true), 16 => (Left, Middle, true), 17 => (Left, Bottom, true),
        _ => return None,
    })
}

pub(crate) fn parse_typewriter(item: &Value, label: &str) -> Result<(f64, f64, crate::document::TypewriterDirection, crate::document::TypewriterDirection), String> {
    use crate::document::TypewriterDirection::{FromFirst, FromLast, Random};
    let interval = |key: &str| -> Result<f64, String> {
        let value = static_value(item, key, 0.0, label)?;
        if !value.is_finite() || !(0.0..=100_000.0).contains(&value) {
            return Err(format!("{label}: {key} must be between 0 and 100000 milliseconds"));
        }
        Ok(value)
    };
    let direction = |key: &str| -> Result<crate::document::TypewriterDirection, String> {
        match item.get(key) {
            None | Some(Value::Null) => Ok(FromFirst),
            Some(Value::String(value)) => match value.as_str() {
                "FromFirst" => Ok(FromFirst),
                "FromLast" => Ok(FromLast),
                "Random" => Ok(Random),
                _ => Err(format!("{label}: invalid {key}")),
            },
            Some(Value::Number(value)) => match value.as_u64() {
                Some(0) => Ok(FromFirst),
                Some(1) => Ok(FromLast),
                Some(2) => Ok(Random),
                _ => Err(format!("{label}: invalid {key}")),
            },
            _ => Err(format!("{label}: invalid {key}")),
        }
    };
    Ok((interval("DisplayInterval")?, interval("HideInterval")?,
        direction("DisplayDirection")?, direction("HideDirection")?))
}

fn reject_unmapped_settings(item: &Value, kind: &str, label: &str) -> Result<(), String> {
    if matches!(kind, "TextItem" | "VoiceItem") {
        for key in ["LetterSpacing2", "LetterSpacing"] {
            if item.get(key).is_some_and(|value| !value.is_null()) {
                let spacing = animation_base(item, key, 0.0, label)?;
                if !(-100_000.0..=100_000.0).contains(&spacing) {
                    return Err(format!("{label}: {key} is out of range"));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn parse_decorations(item: &Value, text: &str, label: &str) -> Result<Vec<TextDecoration>, String> {
    let Some(values) = item.get("Decorations").filter(|value| !value.is_null()) else { return Ok(Vec::new()) };
    let values = values.as_array().ok_or_else(|| format!("{label}: Decorations must be an array"))?;
    let mut decorations = Vec::with_capacity(values.len());
    let mut units = text.encode_utf16();
    let mut offset = 0;
    for (index, value) in values.iter().enumerate() {
        let error = || format!("{label}: invalid Decorations[{index}]");
        let number = |key: &str, default: f64| -> Result<f64, String> {
            match value.get(key).filter(|v| !v.is_null()) {
                None => Ok(default),
                Some(v) => v.as_f64().ok_or_else(error),
            }
        };
        let integer = |key: &str, default: usize| -> Result<usize, String> {
            match value.get(key).filter(|v| !v.is_null()) {
                None => Ok(default),
                Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(error),
            }
        };
        let boolean = |key: &str, default: bool| -> Result<bool, String> {
            match value.get(key).filter(|v| !v.is_null()) {
                None => Ok(default),
                Some(v) => v.as_bool().ok_or_else(error),
            }
        };
        let color = |key: &str| -> Result<Option<u32>, String> {
            match value.get(key).filter(|v| !v.is_null()) {
                None => Ok(None),
                Some(v) => parse_argb(v).map(Some).ok_or_else(error),
            }
        };
        let font = match value.get("Font").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => Some(v.as_str().filter(|font| crate::document::valid_font_family(font))
                .ok_or_else(error)?.to_owned()),
        };
        let start = integer("Start", 0)?;
        let length = integer("Length", 0)?;
        if start < offset || value.get("Length").is_none() { return Err(error()); }
        if boolean("IsLineBreak", false)? {
            if !(1..=2).contains(&length) { return Err(error()); }
            let first = units.nth(start - offset);
            if !matches!((first, length), (Some(10 | 13), 1))
                && !(first == Some(13) && length == 2 && units.next() == Some(10)) { return Err(error()); }
            offset = start + length;
            continue;
        }
        let run = TextDecoration {
            start, length,
            bold: boolean("IsBold", false)?,
            italic: boolean("IsItalic", false)?,
            underline: boolean("IsUnderline", false)?,
            strikethrough: boolean("IsStrikethrough", false)?,
            scale: number("Scale", 1.0)?,
            font,
            foreground: color("Foreground")?,
            decoration_color: color("DecorationColor")?,
            style_type: value.get("StyleType").filter(|v| !v.is_null())
                .map(|_| u8::try_from(integer("StyleType", 0)?).map_err(|_| error())).transpose()?,
            character_spacing: value.get("CharacterSpacing").filter(|v| !v.is_null())
                .map(|_| number("CharacterSpacing", 0.0)).transpose()?,
            offset_x: number("OffsetX", 0.0)?,
            offset_y: number("OffsetY", 0.0)?,
            absolute_x: boolean("IsAbsoluteX", false)?,
            absolute_y: boolean("IsAbsoluteY", false)?,
            rotation_z: number("RotationZ", 0.0)?,
            rotation_group: integer("RotationGroupId", 0)?,
            position_group: integer("PositionGroupId", 0)?,
        };
        if length == 0 && run.is_plain() { continue; }
        let end = start.checked_add(length).ok_or_else(error)?;
        if end <= offset || units.nth(end - offset - 1).is_none() { return Err(error()); }
        offset = end;
        decorations.push(run);
    }
    if !crate::document::valid_decorations(text, &decorations) {
        return Err(format!("{label}: Decorations must be ordered, non-overlapping, and within the text"));
    }
    decorations.retain(|r| !r.is_plain());
    Ok(decorations)
}

fn content_offset(item: &Value, kind: &str, fps: u32, label: &str, speed_offset: f64) -> Result<u64, String> {
    let Some(value) = item.get("ContentOffset").filter(|value| !value.is_null()) else { return Ok(0) };
    let offset = value.as_str().filter(|offset| !offset.is_empty())
        .ok_or_else(|| format!("{label}: invalid ContentOffset"))?;
    if !matches!(kind, "SceneItem" | "VideoItem" | "AudioItem" | "VoiceItem") {
        return if offset == "00:00:00" { Ok(0) }
            else { Err(format!("{label}: nonzero ContentOffset is unsupported for {kind}")) };
    }
    if speed_offset == 0.0 {
        return crate::ymmp_time::parse_offset(offset, fps).map_err(|error| format!("{label}: {error}"));
    }
    let ticks = crate::ymmp_time::parse_ticks(offset).ok_or_else(|| format!("{label}: invalid ContentOffset"))?;
    let base_ticks = ticks as f64 - speed_offset * 10_000_000.0 / f64::from(fps);
    if !base_ticks.is_finite() || base_ticks < -1.0 || base_ticks > i64::MAX as f64 {
        return Err(format!("{label}: ContentOffset and speed offset are out of range"));
    }
    let base = crate::ymmp_time::format_ticks(base_ticks.max(0.0).round() as u64);
    crate::ymmp_time::parse_offset(&base, fps).map_err(|error| format!("{label}: {error}"))
}

// Only the closed mouth is serialized. Check every sibling that synthesis may later open.
pub(crate) fn portrait_source(folder: &Path) -> Result<PathBuf, String> {
    let mut closed = None;
    let mut blink_count = 0;
    for file in crate::lipsync::pose_files() {
        let path = crate::lipsync::pose_path(folder, file);
        match path.symlink_metadata() {
            Ok(entry) if entry.is_file() => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !matches!(file, "closed.png" | "open.png") => continue,
            _ => return Err(format!("立ち絵には通常の画像ファイルが必要です: {}", path.display())),
        }
        match file {
            "closed.png" => closed = Some(path),
            "blink-closed.png" | "blink-open.png" => blink_count += 1,
            _ => {}
        }
    }
    if blink_count == 1 { return Err("まばたき用の閉じ口と開き口を両方指定してください。".into()); }
    closed.ok_or_else(|| "閉じ口画像がありません。".into())
}

fn resolve_media(base: &Path, reference: &str, project_file_path: Option<&str>, input: &Path, output: &Path, linked_pose: bool) -> Result<PathBuf, String> {
    let portable = crate::ymmp_export::PORTABLE_ROOT.replace('\\', "/");
    let reference = reference.replace('\\', "/");
    let reference = reference.strip_prefix(&portable).unwrap_or(&reference);
    let bytes = reference.as_bytes();
    let windows_absolute = reference.starts_with("//")
        || (bytes.get(1) == Some(&b':') && bytes[0].is_ascii_alphabetic());
    if reference.starts_with('/') && !windows_absolute {
        return Err(format!("absolute media reference cannot be verified here: {reference}"));
    }
    let relative = if windows_absolute {
        let original = project_file_path.ok_or_else(|| format!("Windows absolute media reference cannot be verified here: {reference}"))?
            .replace('\\', "/");
        let directory = original.rsplit_once('/').map(|(dir, _)| dir)
            .filter(|dir| original.as_bytes().get(1..3) == Some(b":/") && !dir.split('/').any(|part| matches!(part, "." | "..")))
            .ok_or_else(|| format!("invalid Windows project path: {original}"))?;
        reference.get(..directory.len()).filter(|prefix| prefix.eq_ignore_ascii_case(directory))
            .and_then(|_| reference[directory.len()..].strip_prefix('/'))
            .ok_or_else(|| format!("Windows media reference is outside the project directory: {reference}"))?
    } else {
        reference
    };
    if relative.starts_with('/') || relative.split('/').any(|part| part == "..") {
        return Err(format!("media reference escapes the project directory: {reference}"));
    }
    let canonical_base = base.canonicalize()
        .map_err(|e| format!("project directory cannot be resolved: {e}"))?;
    let candidate = base.join(relative);
    if linked_pose && candidate.symlink_metadata().is_ok_and(|entry| entry.file_type().is_symlink()) {
        return Err(format!("linked portrait asset cannot be a symlink: {reference}"));
    }
    let resolved = candidate.canonicalize()
        .map_err(|e| format!("media reference {reference:?} is missing or ambiguous: {e}"))?;
    if !resolved.starts_with(&canonical_base) {
        return Err(format!("media reference escapes the project directory: {reference}"));
    }
    if resolved == input.canonicalize().unwrap_or_else(|_| input.to_path_buf())
        || (!output.as_os_str().is_empty() && resolved == output.canonicalize().unwrap_or_else(|_| output.to_path_buf())) {
        return Err(format!("media reference overlaps project input/output: {reference}"));
    }
    if !resolved.is_file() { return Err(format!("media reference is not a file: {reference}")); }
    Ok(resolved)
}

#[cfg(test)]
mod import_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    pub(super) fn fixture(doc: Value, media: bool) -> (PathBuf, PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("svvm-ymmp-{}", SystemTime::now()
            .duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&dir).unwrap();
        let input = dir.join("edit.ymmp");
        let output = dir.join("out.svvm");
        if media { fs::write(dir.join("still.png"), b"fixture").unwrap(); }
        fs::write(&input, serde_json::to_vec(&doc).unwrap()).unwrap();
        (dir, input, output)
    }

    pub(super) fn doc(items: Value) -> Value {
        json!({"Timelines":[{"ID":"00000000-0000-0000-0000-000000000001","Name":"Main","VideoInfo":{"Width":1920,"Height":1080,"FPS":30},"Items":items}]})
    }
    #[test]
    fn inherited_voice_settings_stay_editable_after_ymmp_roundtrip() {
        let value = doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker",
            "CharacterName":"A","Serif":"声",
            "VoiceParameter":{"$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker","StyleID":3}
        }]));
        let (dir, input, output) = fixture(value, false);
        let mut project = import(&input, &output).unwrap();
        let defaults = crate::voice::VoiceTuning {
            speed: Some(1.25), volume: Some(0.8), additional_time: Some(0.5), morphing_style_id: Some(1), ..Default::default()
        };
        project.voice_characters.insert("A".into(), crate::document::VoiceProfile::Configured { source: Default::default(),
            style: 3, tuning: defaults, portrait: None, defaults: None,
        });
        let custom = crate::voice::VoiceTuning {
            pitch: Some(0.05), volume: Some(1.2), additional_time: Some(-0.25), morphing_style_id: Some(-1), ..Default::default()
        };
        let line = project.tracks[0].clips[0].voice.as_mut().unwrap();
        line.custom_tuning = custom;
        line.timed_duration = Some(42);
        line.spoken_text = "こえ".into();
        let path = dir.join("editable.ymmp");
        crate::ymmp_export::write(&project, &path).unwrap();
        let mut root: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let parameter = &root["Timelines"][0]["Items"][0]["VoiceParameter"];
        assert_eq!(parameter["Speed"], 125);
        assert_eq!(parameter["MorphingStyleID"], -1);
        assert_eq!(root["Timelines"][0]["Items"][0]["AdditionalTime"], -0.25);
        let restored = import(&path, &output).unwrap();
        assert_eq!(restored.voice_characters["A"].settings().1, defaults);
        let line = restored.tracks[0].clips[0].voice.as_ref().unwrap();
        assert_eq!(line.custom_tuning, custom);
        assert_eq!(line.timed_duration, Some(42));
        assert_eq!(line.spoken_text, "こえ");
        assert!(!line.custom_reading);
        root["Timelines"][0]["Items"][0]["SVVM"]["TimedDuration"] = json!(0);
        assert!(import_value(&root, &path, &output).is_err());
        root["Timelines"][0]["Items"][0]["SVVM"]["TimedDuration"] = json!(42);
        root["Timelines"][0]["Items"][0]["SVVM"]["CustomTuning"]["volume"] = json!(3.);
        assert!(import_value(&root, &path, &output).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn voice_style_pins_roundtrip_independently_of_character_defaults() {
        let voice_type = "YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker";
        let parameter = |style| json!({
            "$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker",
            "StyleID":style
        });
        let mut value = doc(json!([
            {"$type":voice_type,"CharacterName":"A","Serif":"default","VoiceParameter":parameter(1)},
            {"$type":voice_type,"CharacterName":"A","Serif":"other","VoiceParameter":parameter(2)},
            {"$type":voice_type,"CharacterName":"A","Serif":"pinned default","VoiceParameter":parameter(1),
                "SVVM":{"CustomStyle":true}}
        ]));
        value["Characters"] = json!([{
            "Name":"A","Voice":{"API":"voicevox","Arg":"1"},"VoiceParameter":parameter(1),
            "Layer":321,"Color":"#FF123456","FontColor":"#FFABCDEF",
            "KeyGesture":{"Key":"D1","Modifiers":"Control, Alt"},
            "UnmappedCharacterField":"preserved"
        }, {"Name":"raw","Color":"#FF654321","UnmappedCharacterField":"untouched"},
        {"Name":"unknown","Voice":{"API":"voicevox","Arg":"1"},"VoiceParameter":parameter(1),
            "KeyGesture":{"Key":"Oem1","Modifiers":"Control, Meta"}}]);
        value["Timelines"][0]["Items"][0]["ItemColor"] = json!("#FF112233");
        let (dir, input, output) = fixture(value, false);
        let project = import(&input, &output).unwrap();
        let lines = project.tracks[0].clips.iter().map(|clip| clip.voice.as_ref().unwrap()).collect::<Vec<_>>();
        assert_eq!(lines.iter().map(|line| line.custom_style).collect::<Vec<_>>(), [false, true, true]);
        assert_eq!(project.voice_characters["A"].settings().0, 1);
        assert_eq!(project.voice_characters["A"].defaults().map_or(0, |defaults| defaults.layer), 321);
        assert_eq!(project.voice_characters["A"].defaults().and_then(|defaults| defaults.color), Some(0xff12_3456));
        assert_eq!(project.voice_characters["A"].defaults().and_then(|defaults| defaults.shortcut).unwrap().label(), "Ctrl+Alt+1");
        assert!(project.voice_characters["unknown"].defaults().is_none());
        assert_eq!(project.tracks[0].clips[0].item_color, Some(0xff11_2233));

        let exported = dir.join("roundtrip.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let root: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        assert_eq!(root["Characters"][0]["Layer"], 321);
        assert_eq!(root["Characters"][0]["Color"], "#FF123456");
        assert_eq!(root["Characters"][0]["FontColor"], "#FFABCDEF");
        assert_eq!(root["Characters"][0]["KeyGesture"], json!({"Key":35,"Modifiers":3}));
        assert_eq!(root["Characters"][0]["UnmappedCharacterField"], "preserved");
        assert_eq!(root["Characters"][2]["KeyGesture"], json!({"Key":"Oem1","Modifiers":"Control, Meta"}));
        assert_eq!(root["Characters"][1], json!({"Name":"raw","Color":"#FF654321","UnmappedCharacterField":"untouched"}));
        let items = root["Timelines"][0]["Items"].as_array().unwrap();
        assert_eq!(items.iter().filter(|item| item["$type"] == voice_type)
            .map(|item| item["SVVM"]["CustomStyle"].as_bool().unwrap()).collect::<Vec<_>>(), [false, true, true]);
        let roundtrip = import(&exported, &output).unwrap();
        let lines = roundtrip.tracks[0].clips.iter().map(|clip| clip.voice.as_ref().unwrap()).collect::<Vec<_>>();
        assert_eq!(lines.iter().map(|line| line.custom_style).collect::<Vec<_>>(), [false, true, true]);
        assert_eq!(roundtrip.voice_characters["A"].settings().0, 1);
        assert_eq!(roundtrip.voice_characters["A"].defaults().map_or(0, |defaults| defaults.layer), 321);
        assert_eq!(roundtrip.voice_characters["A"].defaults().and_then(|defaults| defaults.color), Some(0xff12_3456));
        assert_eq!(roundtrip.voice_characters["A"].defaults().and_then(|defaults| defaults.shortcut).unwrap().label(), "Ctrl+Alt+1");

        let mut cleared = roundtrip;
        cleared.voice_characters.insert("A".into(), crate::document::VoiceProfile::Style(1));
        let reset = dir.join("reset.ymmp");
        crate::ymmp_export::write(&cleared, &reset).unwrap();
        let mut value = root;
        let reset_root: Value = serde_json::from_slice(&fs::read(&reset).unwrap()).unwrap();
        assert!(reset_root["Characters"][0].get("Layer").is_none());
        assert!(reset_root["Characters"][0].get("Color").is_none());
        assert!(reset_root["Characters"][0].get("KeyGesture").is_none());
        assert_eq!(reset_root["Characters"][2]["KeyGesture"], json!({"Key":"Oem1","Modifiers":"Control, Meta"}));
        value["Characters"][0]["Layer"] = json!(501);
        assert!(import_value(&value, &input, &output).unwrap_err().contains("Character Layer"));
        value["Characters"][0]["Layer"] = json!(321);
        value["Characters"][0]["Color"] = json!("not-a-color");
        assert!(import_value(&value, &input, &output).unwrap_err().contains("Character Color"));
        fs::remove_dir_all(dir).unwrap();

        let ambiguous = doc(json!([
            {"$type":voice_type,"CharacterName":"B","Serif":"one","VoiceParameter":parameter(1)},
            {"$type":voice_type,"CharacterName":"B","Serif":"two","VoiceParameter":parameter(2)}
        ]));
        let (dir, input, output) = fixture(ambiguous, false);
        let project = import(&input, &output).unwrap();
        assert!(!project.voice_characters.contains_key("B"));
        assert!(project.tracks[0].clips.iter().all(|clip| clip.voice.as_ref().unwrap().custom_style));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn audio_track_index_imports_roundtrips_and_rejects_invalid_values() {
        let (dir, input, output) = fixture(doc(json!([
            {"$type":"YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker","FilePath":"still.png","AudioTrackIndex":2},
            {"$type":"YukkuriMovieMaker.Project.Items.VideoItem, YukkuriMovieMaker","FilePath":"still.png","AudioTrackIndex":100000},
            {"$type":"YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker","FilePath":"still.png"}
        ])), true);
        let project = import(&input, &output).unwrap();
        assert_eq!(project.tracks[0].clips[0].audio_track_index, 2);
        assert_eq!(project.tracks[0].clips[1].audio_track_index, 100_000);
        assert_eq!(project.tracks[0].clips[2].audio_track_index, 0);

        let exported = dir.join("roundtrip.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let root: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        assert_eq!(root["Timelines"][0]["Items"][0]["AudioTrackIndex"], 2);
        assert_eq!(root["Timelines"][0]["Items"][1]["AudioTrackIndex"], 100_000);
        assert!(root["Timelines"][0]["Items"][2].get("AudioTrackIndex").is_none());
        let roundtrip = import_value(&root, &exported, &output).unwrap();
        assert_eq!(roundtrip.tracks[0].clips[0].audio_track_index, 2);
        assert_eq!(roundtrip.tracks[0].clips[1].audio_track_index, 100_000);

        for invalid in [json!(-1), json!(1.5), json!("2"), json!(100001)] {
            let mut value = doc(json!([{
                "$type":"YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker",
                "FilePath":"still.png"
            }]));
            value["Timelines"][0]["Items"][0]["AudioTrackIndex"] = invalid;
            assert!(import_value(&value, &input, &output).unwrap_err().contains("AudioTrackIndex"));
        }
        for item in [
            json!({"$type":"YukkuriMovieMaker.Project.Items.ImageItem, YukkuriMovieMaker","FilePath":"still.png","AudioTrackIndex":1}),
            json!({"$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker","FilePath":"still.png","AudioTrackIndex":1}),
            json!({"$type":"YukkuriMovieMaker.Project.Items.SceneItem, YukkuriMovieMaker","SceneId":"00000000-0000-0000-0000-000000000001","AudioTrackIndex":1})
        ] {
            assert!(import_value(&doc(json!([item])), &input, &output).unwrap_err().contains("AudioTrackIndex"));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keeps_only_explicit_voice_portrait_groups() {
        let voice_type = "YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker";
        let portrait_type = "YukkuriMovieMaker.Project.Items.TachieItem, YukkuriMovieMaker";
        let parameter = json!({
            "$type":"YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.ItemParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie",
            "DefaultFace":"still.png"
        });
        let (dir, input, output) = fixture(doc(json!([
            {"$type":voice_type,"CharacterName":"A","Frame":0,"Length":20,"Layer":0,"Group":5},
            {"$type":portrait_type,"CharacterName":"A","Frame":0,"Length":20,"Layer":1,
                "TachieItemParameter":parameter},
            {"$type":portrait_type,"CharacterName":"A","Frame":0,"Length":20,"Layer":2,"Group":5,
                "TachieItemParameter":parameter}
        ])), true);
        let project = import(&input, &output).unwrap();
        let voice = project.tracks.iter().flat_map(|track| &track.clips)
            .find(|clip| matches!(clip.kind, crate::document::ClipKind::Audio)).unwrap();
        let portraits = project.tracks.iter().flat_map(|track| &track.clips)
            .filter(|clip| clip.portrait.is_some()).collect::<Vec<_>>();
        assert_eq!(voice.group_id, Some(1));
        assert_eq!(portraits.iter().filter(|clip| clip.group_id == Some(1)).count(), 1);
        assert_eq!(portraits.iter().filter(|clip| clip.group_id.is_none()).count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_audio_defaults_legacy_frame_zero_and_volume_pan_limits() {
        let (dir, input, output) = fixture(doc(json!([
            {"$type":"YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker","FilePath":"still.png"},
            {"$type":"YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker","FilePath":"still.png",
             "Volume":{"Values":[{"Frame":0,"Value":75.0}]}}
        ])), true);
        let imported = import(&input, &output).unwrap();
        assert_eq!(imported.tracks[0].clips[0].sound, ClipAudio { volume: 50.0, pan: 0.0 });
        assert_eq!(imported.tracks[0].clips[1].sound, ClipAudio { volume: 75.0, pan: 0.0 });

        for (volume, pan) in [(0.0, -100.0), (10_000.0, 100.0)] {
            let source = doc(json!([{"$type":"YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker",
                "FilePath":"still.png","Volume":volume,"Pan":pan}]));
            let imported = import_value(&source, &input, &output).unwrap();
            assert_eq!(imported.tracks[0].clips[0].sound, ClipAudio { volume, pan });
        }
        for (property, value) in [("Volume", json!(10_001.0)), ("Pan", json!(-100.01))] {
            let mut source = doc(json!([{"$type":"YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker",
                "FilePath":"still.png"}]));
            source["Timelines"][0]["Items"][0][property] = value;
            assert!(import_value(&source, &input, &output).unwrap_err().contains("Volume or Pan is out of range"));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn voice_cache_import_commits_once_and_rolls_back_failures() {
        let wav = b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0";
        let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, wav);
        let voice = || json!({
            "$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker",
            "FilePath":"C:\\\\stale-project\\\\missing.wav","VoiceCache":encoded.as_str()
        });
        let (dir, input, output) = fixture(doc(json!([voice(), voice()])), false);
        let project = import(&input, &output).unwrap();
        let sources = project.tracks.iter().flat_map(|track| &track.clips)
            .filter_map(|clip| clip.source.as_deref()).collect::<Vec<_>>();
        assert_eq!(sources.len(), 2);
        assert_ne!(sources[0], sources[1]);
        assert_eq!(Path::new(sources[0]).parent(), Path::new(sources[1]).parent());
        assert!(sources.iter().all(|source| fs::read(source).unwrap() == wav));

        let cached_dirs = || fs::read_dir(&dir).unwrap().filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".svvm-voice-cache-")).count();
        assert_eq!(cached_dirs(), 1);

        fs::write(&input, serde_json::to_vec(&doc(json!([voice(), {"$type":"Unknown.Item"}]))).unwrap()).unwrap();
        assert!(import(&input, &output).is_err());
        assert_eq!(cached_dirs(), 1);

        let mut invalid = doc(json!([voice()]));
        invalid["CollapsedGroups"] = json!("invalid");
        fs::write(&input, serde_json::to_vec(&invalid).unwrap()).unwrap();
        assert!(import(&input, &output).is_err());
        assert_eq!(cached_dirs(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn item_color_survives_native_save_ymmp_roundtrip_and_undo_without_losing_remark() {
        let source = json!({
            "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Text":"colored","ItemColor":"#7F123456","Remark":"keep this remark"
        });
        let (dir, input, output) = fixture(doc(json!([source])), false);
        let mut project = import(&input, &output).unwrap();
        assert_eq!(project.tracks[0].clips[0].item_color, Some(0x7f12_3456));
        assert_eq!(project.tracks[0].clips[0].remark, "keep this remark");

        let native = dir.join("colored.svvm");
        project.save(&native).unwrap();
        project = Project::load(&native).unwrap();
        assert_eq!(project.tracks[0].clips[0].item_color, Some(0x7f12_3456));
        assert_eq!(project.tracks[0].clips[0].remark, "keep this remark");

        let mut history = crate::document::History::default();
        history.execute(&mut project, crate::document::EditCommand::SetClipItemColor {
            clip_id: 1, color: Some(0xffaabbcc),
        }).unwrap();
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(project.tracks[0].clips[0].item_color, Some(0x7f12_3456));
        assert!(history.redo(&mut project).unwrap());
        assert_eq!(project.tracks[0].clips[0].item_color, Some(0xffaa_bbcc));

        let roundtrip = dir.join("roundtrip.ymmp");
        crate::ymmp_export::write(&project, &roundtrip).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&roundtrip).unwrap()).unwrap();
        assert_eq!(saved["Timelines"][0]["Items"][0]["ItemColor"], "#FFAABBCC");
        assert_eq!(saved["Timelines"][0]["Items"][0]["Remark"], "keep this remark");
        let restored = import(&roundtrip, &output).unwrap();
        assert_eq!(restored.tracks[0].clips[0].item_color, Some(0xffaa_bbcc));
        assert_eq!(restored.tracks[0].clips[0].remark, "keep this remark");
        fs::remove_dir_all(dir).unwrap();
    }


    #[test]
    fn rich_text_roundtrips_utf16_ranges_and_signed_letter_spacing() {
        let mut text = json!({"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Text":"𠮷野\r\n月", "LetterSpacing2":{"Values":[{"Value":-1.25}]},
            "Decorations":[{"Start":0,"Length":2,"Foreground":"#80123456","IsBold":true},
                {"Start":5,"Length":1,"IsUnderline":true,"Scale":1.25,"CharacterSpacing":0.75}]});
        let (dir, input, output) = fixture(doc(json!([text])), false);
        let project = import(&input, &output).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!(clip.decorations[0].foreground, Some(0x80123456));
        assert_eq!(clip.decorations[1].character_spacing, Some(0.75));
        assert_eq!(clip.text_style.as_ref().unwrap().letter_spacing, -1.25);
        let exported = dir.join("ranges.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let native: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        let runs = native["Timelines"][0]["Items"][0]["Decorations"].as_array().unwrap();
        assert_eq!(runs.iter().map(|r| (r["Start"].as_u64().unwrap(), r["Length"].as_u64().unwrap(),
            r["IsLineBreak"].as_bool().unwrap_or(false))).collect::<Vec<_>>(),
            [(0,2,false),(2,1,false),(3,2,true),(5,1,false)]);
        let restored = import(&exported, &output).unwrap();
        assert_eq!(restored.tracks[0].clips[0].decorations, clip.decorations);
        assert_eq!(restored.tracks[0].clips[0].text_style, clip.text_style);
        text["Decorations"][0]["Length"] = json!(1);
        fs::write(&input, doc(json!([text])).to_string()).unwrap();
        assert!(import(&input, &output).unwrap_err().contains("Decorations"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn decoration_placement_roundtrips_with_defaults_and_group_id_bounds() {
        let source = json!({
            "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Text":"ab",
            "Decorations":[
                {"Start":0,"Length":1,"IsBold":true,"OffsetX":-100000.0,"OffsetY":100000.0,
                 "IsAbsoluteX":true,"IsAbsoluteY":true,"RotationZ":-360.0,
                 "RotationGroupId":2147483647,"PositionGroupId":2147483647},
                {"Start":1,"Length":1,"IsItalic":true,"OffsetX":0.0,"OffsetY":0.0,
                 "IsAbsoluteX":false,"IsAbsoluteY":false,"RotationZ":0.0,
                 "RotationGroupId":0,"PositionGroupId":0}
            ]
        });
        let (dir, input, output) = fixture(doc(json!([source])), false);
        let project = import(&input, &output).unwrap();
        let decorations = &project.tracks[0].clips[0].decorations;
        assert_eq!(decorations[0].offset_x, -100000.0);
        assert_eq!(decorations[0].offset_y, 100000.0);
        assert_eq!(decorations[0].rotation_group, i32::MAX as usize);
        assert_eq!(decorations[0].position_group, i32::MAX as usize);
        assert_eq!(decorations[1].offset_x, 0.0);
        assert_eq!(decorations[1].offset_y, 0.0);
        assert_eq!(decorations[1].rotation_group, 0);
        assert_eq!(decorations[1].position_group, 0);

        let exported = dir.join("placement.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let native: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        let runs = native["Timelines"][0]["Items"][0]["Decorations"].as_array().unwrap();
        for key in ["OffsetX", "OffsetY", "IsAbsoluteX", "IsAbsoluteY", "RotationZ", "RotationGroupId", "PositionGroupId"] {
            assert_eq!(runs[0][key], source["Decorations"][0][key]);
        }
        for key in ["OffsetX", "OffsetY", "IsAbsoluteX", "IsAbsoluteY", "RotationZ", "RotationGroupId", "PositionGroupId"] {
            assert!(runs[1].get(key).is_none());
        }
        let restored = import(&exported, &output).unwrap();
        assert_eq!(&restored.tracks[0].clips[0].decorations, decorations);

        let mut invalid = source;
        invalid["Decorations"][0]["RotationGroupId"] = json!(2147483648u64);
        fs::write(&input, doc(json!([invalid])).to_string()).unwrap();
        assert!(import(&input, &output).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn typewriter_settings_roundtrip_and_validate_milliseconds() {
        let text = json!({
            "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Text":"typed",
            "DisplayInterval":{"Values":[{"Frame":0,"Value":12.5}]},
            "HideInterval":37.25,
            "DisplayDirection":"FromLast",
            "HideDirection":2
        });
        let (dir, input, output) = fixture(doc(json!([text])), false);
        let mut project = import(&input, &output).unwrap();
        let style = project.tracks[0].clips[0].text_style.as_ref().unwrap();
        assert_eq!((style.display_interval_ms, style.hide_interval_ms), (12.5, 37.25));
        assert_eq!(style.display_direction, crate::document::TypewriterDirection::FromLast);
        assert_eq!(style.hide_direction, crate::document::TypewriterDirection::Random);
        let native = dir.join("typed.svvm");
        project.save(&native).unwrap();
        let loaded = Project::load(&native).unwrap();
        assert_eq!(loaded.tracks[0].clips[0].text_style, project.tracks[0].clips[0].text_style);
        let exported = dir.join("typed-roundtrip.ymmp");
        crate::ymmp_export::write(&loaded, &exported).unwrap();
        let roundtrip = import(&exported, &output).unwrap();
        assert_eq!(roundtrip.tracks[0].clips[0].text_style, project.tracks[0].clips[0].text_style);
        project.tracks[0].clips[0].text_style.as_mut().unwrap().display_interval_ms = f64::INFINITY;
        assert!(crate::ymmp_export::write(&project, &dir.join("invalid.ymmp")).is_err());

        for invalid in [-1.0, 100_001.0] {
            let mut invalid_text = text.clone();
            invalid_text["DisplayInterval"] = json!(invalid);
            fs::write(&input, doc(json!([invalid_text])).to_string()).unwrap();
            assert!(import(&input, &output).is_err());
        }
        fs::write(&input, doc(json!([{"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker","Text":"default"}])).to_string()).unwrap();
        let default = import(&input, &output).unwrap();
        let style = default.tracks[0].clips[0].text_style.as_ref().unwrap();
        assert_eq!((style.display_interval_ms, style.hide_interval_ms), (0.0, 0.0));
        assert_eq!(style.display_direction, crate::document::TypewriterDirection::FromFirst);
        assert_eq!(style.hide_direction, crate::document::TypewriterDirection::FromFirst);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_text_decoration_flags_and_defaults_them_off() {
        let (dir, input, output) = fixture(doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Text":"decorated  ","Underline":true,"Strikethrough":true,"IsTrimEndSpace":true,"IsDevidedPerCharacter":true
        }])), false);
        let project = import(&input, &output).unwrap();
        let style = project.tracks[0].clips[0].text_style.as_ref().unwrap();
        assert!(style.underline && style.strikethrough && style.split_by_character);
        let roundtrip = dir.join("roundtrip.ymmp");
        crate::ymmp_export::write(&project, &roundtrip).unwrap();
        let roundtrip = import(&roundtrip, &output).unwrap();
        let style = roundtrip.tracks[0].clips[0].text_style.as_ref().unwrap();
        assert!(style.underline && style.strikethrough && style.trim_end_space && style.split_by_character);
        assert_eq!(roundtrip.tracks[0].clips[0].name, "decorated  ");

        fs::write(&input, doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Text":"plain","IsDevidedPerCharacter":"invalid"
        }])).to_string()).unwrap();
        assert!(import(&input, &output).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dialogue_caption_and_ymmp_round_borders_preserve_width_and_color() {
        let text = json!({"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Text":"こんにちは","FontSize":{"Values":[{"Value":56}]},"StyleColor":"#FF1256AB"});
        let (dir, input, output) = fixture(doc(json!([text])), false);
        let exported = dir.join("border.ymmp");
        use crate::document::{TextBorderJoin, TextShadow};
        for (style, width, shadow, join) in [
            (json!(0), 0, None, TextBorderJoin::Round),
            (json!(3), 4, None, TextBorderJoin::Round),
            (json!("BorderLight"), 2, None, TextBorderJoin::Round),
            (json!("SharpBorder"), 4, None, TextBorderJoin::MiterOrBevel),
            (json!(6), 2, None, TextBorderJoin::MiterOrBevel),
            (json!("Shadow"), 0, Some(TextShadow::Normal), TextBorderJoin::Round),
            (json!(2), 0, Some(TextShadow::Light), TextBorderJoin::Round),
        ] {
            let mut item = text.clone();
            item["Style"] = style;
            fs::write(&input, doc(json!([item])).to_string()).unwrap();
            let project = import(&input, &output).unwrap();
            let before = project.tracks[0].clips[0].text_style.as_ref().unwrap();
            assert_eq!((before.outline_width, before.outline, before.shadow, before.border_join), (width, 0x1256ab, shadow, join));
            crate::ymmp_export::write(&project, &exported).unwrap();
            let after = import(&exported, &output).unwrap();
            assert_eq!(after.tracks[0].clips[0].text_style.as_ref(), Some(before));
            fs::remove_file(&exported).unwrap();
        }
        let mut project = import(&input, &output).unwrap();
        crate::caption_layout::style_dialogue(&mut project.tracks[0].clips[0], 1920, 1080);
        crate::ymmp_export::write(&project, &exported).unwrap();
        let after = import(&exported, &output).unwrap();
        assert_eq!(after.tracks[0].clips[0].text_style, project.tracks[0].clips[0].text_style);
        fs::remove_file(&exported).unwrap();
        project.tracks[0].clips[0].text_style.as_mut().unwrap().outline_width = 12;
        assert!(crate::ymmp_export::write(&project, &exported).unwrap_err().contains("outline"));
        assert!(!exported.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn animated_typography_imports_samples_and_roundtrips() {
        let text = json!({
            "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Text":"caption","Length":12,"FontSize":{"AnimationType":"直線移動","Values":[
                {"Value":20},{"Value":32},{"Value":48}
            ]},"WordWrap":4,
            "MaxWidth":{"AnimationType":1,"Values":[{"Value":200},{"Value":100},{"Value":300}]},
            "LineHeight2":{"AnimationType":1,"Values":[{"Value":100},{"Value":125},{"Value":100}]},
            "LetterSpacing2":{"AnimationType":1,"Values":[{"Value":0},{"Value":1.5},{"Value":3}]},
            "KeyFrames":{"Frames":[5]}
        });
        let (dir, input, output) = fixture(doc(json!([text])), false);
        let project = import(&input, &output).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!(clip.text_style_at(clip.start_frame).unwrap().font_size, 20);
        assert_eq!(clip.text_style_at(clip.start_frame + 5).unwrap().font_size, 32);
        let exported = dir.join("animated.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let restored = import(&exported, &output).unwrap();
        assert_eq!(restored.tracks[0].clips[0].text_font_size_keyframes, clip.text_font_size_keyframes);
        let middle = restored.tracks[0].clips[0].text_style_at(clip.start_frame + 5).unwrap();
        assert_eq!((middle.letter_spacing, middle.line_spacing, middle.wrap_width), (1.5, 8, 100));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn text_line_spacing_converts_legacy_and_current_percentages_without_rounding_away_data() {
        let mut text = json!({"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Text":"一行目\n二行目","FontSize":40,"LineHeight":125});
        let (dir, input, output) = fixture(doc(json!([text])), false);
        let mut project = import(&input, &output).unwrap();
        let style = project.tracks[0].clips[0].text_style.as_mut().unwrap();
        assert_eq!(style.line_spacing, 10);
        style.font_size = 37;
        style.line_spacing = 64;
        let exported = dir.join("spacing.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        let percent = saved["Timelines"][0]["Items"][0]["LineHeight2"]["Values"][0]["Value"].as_f64().unwrap();
        assert!((percent - 272.972972973).abs() < 1e-8);
        let after = import(&exported, &output).unwrap();
        assert_eq!(after.tracks[0].clips[0].text_style, project.tracks[0].clips[0].text_style);
        text["LineHeight2"] = json!(262.5);
        fs::write(&input, doc(json!([text])).to_string()).unwrap();
        assert_eq!(import(&input, &output).unwrap().tracks[0].clips[0].text_style.as_ref().unwrap().line_spacing, 65);
        for height in [json!(99), json!(101),
            json!({"Values":[{"Value":100},{"Value":125}]})] {
            text["LineHeight2"] = height;
            fs::write(&input, doc(json!([text])).to_string()).unwrap();
            assert!(import(&input, &output).unwrap_err().contains("LineHeight2"));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn text_layout_roundtrips_and_rejects_unrepresentable_modes() {
        let text = json!({
            "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Text":"caption\nsecond line","Font":"源ノ明朝 JP","FontSize":{"Values":[{"Value":42}]},
            "Bold":true,"Italic":true,"BasePoint":6,"WordWrap":4,
            "MaxWidth":{"Values":[{"Value":377}]}
        });
        let (dir, input, output) = fixture(doc(json!([text])), false);
        let project = import(&input, &output).unwrap();
        let style = project.tracks[0].clips[0].text_style.as_ref().unwrap();
        assert!(style.bold && style.italic);
        assert_eq!((style.alignment, style.vertical_alignment, style.wrap_width),
            (crate::document::TextAlign::Left, crate::document::TextVerticalAlign::Bottom, 377));
        let exported = dir.join("roundtrip.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let imported = import(&exported, &output).unwrap();
        assert_eq!(imported.tracks[0].clips[0].name, "caption\nsecond line");
        assert_eq!(style.font_family, "源ノ明朝 JP");
        assert_eq!(imported.tracks[0].clips[0].text_style.as_ref(), Some(style));

        for (base_point, expected) in [
            (None, (crate::document::TextAlign::Left, crate::document::TextVerticalAlign::Top)),
            (Some(4), (crate::document::TextAlign::Center, crate::document::TextVerticalAlign::Center)),
        ] {
            let mut item = json!({
                "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
                "Text":"caption"
            });
            if let Some(value) = base_point { item["BasePoint"] = json!(value); }
            let imported = import_value(&doc(json!([item])), &input, &output).unwrap();
            let style = imported.tracks[0].clips[0].text_style.as_ref().unwrap();
            assert_eq!((style.alignment, style.vertical_alignment), expected);
            assert_eq!(style.wrap_width, 0);
        }

        for (key, value) in [
            ("BasePoint", json!(18)), ("BasePoint", json!("not-a-base-point")),
            ("WordWrap", json!(5)), ("Italic", json!("true")),
            ("StyleColor", json!("#80000000")),
            ("Font", json!(5)), ("Font", json!("a\nb")), ("Font", json!("a".repeat(257)))] {
            let mut item = json!({
                "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
                "Text":"caption"
            });
            item[key] = value;
            let error = import_value(&doc(json!([item])), &input, &output).unwrap_err();
            assert!(error.contains(key), "{error}");
        }
        let invalid_width = doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Text":"caption","WordWrap":4,"MaxWidth":{"Values":[{"Value":100001}]}
        }]));
        let error = import_value(&invalid_width, &input, &output).unwrap_err();
        assert!(error.contains("MaxWidth"), "{error}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn all_base_points_and_whole_word_roundtrip() {
        let (dir, input, output) = fixture(doc(json!([])), false);
        for (index, name) in BASE_POINTS.iter().enumerate() {
            for (mode, base_point) in [json!(index), json!(name)].into_iter().enumerate() {
                let item = json!({"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
                    "Text":"caption","BasePoint":base_point,"WordWrap":"WholeWord",
                    "MaxWidth":{"Values":[{"Value":321}]}});
                let project = import_value(&doc(json!([item])), &input, &output).unwrap();
                let style = project.tracks[0].clips[0].text_style.as_ref().unwrap();
                assert_eq!(style.vertical, index >= 9);
                assert_eq!((style.wrap_width, style.whole_word), (321, true));
                let exported = dir.join(format!("base-point-{index}-{mode}.ymmp"));
                crate::ymmp_export::write(&project, &exported).unwrap();
                let value: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
                assert_eq!(value["Timelines"][0]["Items"][0]["BasePoint"], json!(index));
                let imported = import(&exported, &output).unwrap();
                assert_eq!(imported.tracks[0].clips[0].text_style.as_ref(), Some(style));
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    fn source_shape(shape_type: &str, parameter_type: &str, mode: &str) -> Value {
        let mut parameter = json!({
            "$type":format!("YukkuriMovieMaker.Project.Items.{parameter_type}, YukkuriMovieMaker"),
            "SizeMode":mode,
            "StrokeThickness":{"AnimationType":"なし","Values":[{"Value":4000.0}],"Span":0},
            "Brush":{
                "Type":"YukkuriMovieMaker.Plugin.Brush.SolidColorBrushPlugin, YukkuriMovieMaker",
                "Parameter":{
                    "$type":"YukkuriMovieMaker.Plugin.Brush.SolidColorBrushParameter, YukkuriMovieMaker",
                    "Color":"#80445566"
                }
            }
        });
        if mode == "WidthHeight" {
            parameter["Width"] = json!({"AnimationType":"なし","Values":[{"Value":120.0}],"Span":0});
            parameter["Height"] = json!({"AnimationType":"なし","Values":[{"Value":60.0}],"Span":0});
        } else {
            parameter["Size"] = json!({"AnimationType":"なし","Values":[{"Value":100.0}],"Span":0});
            parameter["AspectRate"] = json!({"AnimationType":"なし","Values":[{"Value":-50.0}],"Span":0});
        }
        if parameter_type != "CircleShapeParameter" {
            parameter["Round"] = json!({"AnimationType":"なし","Values":[{"Value":12.0}],"Span":0});
        }
        json!({
            "$type":"YukkuriMovieMaker.Project.Items.ShapeItem, YukkuriMovieMaker",
            "ShapeType2":format!("YukkuriMovieMaker.Shape.{shape_type}, YukkuriMovieMaker, Version=4.58.0.0, Culture=neutral, PublicKeyToken=null"),
            "ShapeParameter":parameter,
            "Frame":4,"Length":12,"X":20.0,"FadeIn":0.5,"IsClippingWithObjectAbove":true
        })
    }
    #[test]
    fn imports_background_shapes_with_explicit_stroke_thickness() {
        let mut background = source_shape("BackgroundShapePlugin", "BackgroundShapeParameter", "WidthHeight");
        let parameter = background["ShapeParameter"].as_object_mut().unwrap();
        for key in ["SizeMode", "Width", "Height", "Round"] { parameter.remove(key); }
        let imported = import_value(&doc(json!([background.clone()])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        let shape = imported.tracks[0].clips[0].shape.unwrap();
        assert_eq!((shape.kind, shape.width, shape.height, shape.round), (ShapeKind::Background, 100.0, 100.0, 0.0));
        let mut wide = doc(json!([background.clone()]));
        wide["Timelines"][0]["VideoInfo"]["Width"] = json!(10000);
        wide["Timelines"][0]["VideoInfo"]["Height"] = json!(8000);
        assert_eq!(
            import_value(&wide, Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap().tracks[0].clips[0].shape.unwrap().stroke_thickness,
            Some(4000.0)
        );
        background["ShapeParameter"]["StrokeThickness"]["Values"][0]["Value"] = json!(4001.0);
        let mut wide = doc(json!([background]));
        wide["Timelines"][0]["VideoInfo"]["Width"] = json!(10000);
        wide["Timelines"][0]["VideoInfo"]["Height"] = json!(8000);
        let imported = import_value(&wide, Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        assert_eq!(imported.tracks[0].clips[0].shape.unwrap().color_argb, 0x8044_5566);
        assert_eq!(imported.tracks[0].clips[0].shape.unwrap().stroke_thickness, None);
    }

    #[test]
    fn animated_stroke_uses_item_markers_on_shapes_and_masks() {
        let (dir, input, output) = fixture(doc(json!([])), false);
        for kind in ["ShapeItem", "EffectItem"] {
            let mut item = source_shape("QuadrilateralShapePlugin", "RectangleShapeParameter", "WidthHeight");
            item["$type"] = json!(format!("YukkuriMovieMaker.Project.Items.{kind}, YukkuriMovieMaker"));
            item["KeyFrames"] = json!({"Frames":[4]});
            item["ShapeParameter"]["StrokeThickness"] = json!({"AnimationType":"直線移動",
                "Values":[{"Value":0},{"Value":10},{"Value":30}]});
            let project = import_value(&doc(json!([item])), &input, &output).unwrap();
            let file = dir.join(format!("{kind}.ymmp"));
            crate::ymmp_export::write(&project, &file).unwrap();
            let saved = import(&file, &output).unwrap();
            let clip = &saved.tracks[0].clips[0];
            assert_eq!([4, 6, 8, 16].map(|frame|
                clip.value_at(crate::document::TransformProperty::StrokeThickness, frame)), [0., 5., 10., 30.]);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn roundtrips_animated_shape_dimensions_on_shapes_and_masks() {
        let (dir, input, output) = fixture(doc(json!([])), false);
        for kind in ["ShapeItem", "EffectItem"] {
            let mut item = source_shape("QuadrilateralShapePlugin", "RectangleShapeParameter", "WidthHeight");
            item["$type"] = json!(format!("YukkuriMovieMaker.Project.Items.{kind}, YukkuriMovieMaker"));
            item["KeyFrames"] = json!({"Frames":[3, 8]});
            item["ShapeParameter"]["Width"] = json!({"AnimationType":"直線移動",
                "Values":[{"Value":120.0},{"Value":80.0},{"Value":200.0},{"Value":240.0}]});
            item["ShapeParameter"]["Height"] = json!({"AnimationType":"瞬間移動",
                "Values":[{"Value":60.0},{"Value":90.0},{"Value":30.0},{"Value":180.0}]});
            let project = import_value(&doc(json!([item])), &input, &output).unwrap();
            let clip = &project.tracks[0].clips[0];
            assert_eq!(clip.width_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
                [(4, 120.0), (7, 80.0), (12, 200.0), (16, 240.0)]);
            assert_eq!(clip.height_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
                [(4, 60.0), (7, 90.0), (12, 30.0), (16, 180.0)]);
            let file = dir.join(format!("{kind}-dimensions.ymmp"));
            crate::ymmp_export::write(&project, &file).unwrap();
            let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            assert_eq!(saved["Timelines"][0]["Items"][0]["KeyFrames"]["Frames"], json!([3, 8]));
            let restored = import(&file, &output).unwrap();
            let clip = &restored.tracks[0].clips[0];
            assert_eq!(clip.width_keyframes, project.tracks[0].clips[0].width_keyframes);
            assert_eq!(clip.height_keyframes, project.tracks[0].clips[0].height_keyframes);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn converts_animated_size_with_static_aspect_without_loss() {
        let mut circle = source_shape("CircleShapePlugin", "CircleShapeParameter", "SizeAspect");
        circle["ShapeParameter"]["AspectRate"] = json!({"AnimationType":"なし","Values":[{"Value":-50.0}],"Span":0});
        circle["ShapeParameter"]["Size"] = json!({"AnimationType":"直線移動",
            "Values":[{"Value":100.0},{"Value":200.0}]});
        let project = import_value(&doc(json!([circle.clone()])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!((clip.shape.unwrap().width, clip.shape.unwrap().height), (100.0, 50.0));
        assert_eq!(clip.width_keyframes.iter().map(|key| key.value).collect::<Vec<_>>(), [100.0, 200.0]);
        assert_eq!(clip.height_keyframes.iter().map(|key| key.value).collect::<Vec<_>>(), [50.0, 100.0]);
        let (dir, _, output) = fixture(doc(json!([circle])), false);
        let file = dir.join("size-aspect.ymmp");
        crate::ymmp_export::write(&project, &file).unwrap();
        let restored = import(&file, &output).unwrap();
        assert_eq!(restored.tracks[0].clips[0].width_keyframes, clip.width_keyframes);
        assert_eq!(restored.tracks[0].clips[0].height_keyframes, clip.height_keyframes);

        let mut lossy = source_shape("CircleShapePlugin", "CircleShapeParameter", "SizeAspect");
        lossy["ShapeParameter"]["AspectRate"] = json!({"AnimationType":"なし","Values":[{"Value":-100.0}],"Span":0});
        lossy["ShapeParameter"]["Size"] = json!({"AnimationType":"直線移動",
            "Values":[{"Value":5000.0},{"Value":8192.0}]});
        let flat = import_value(&doc(json!([lossy.clone()])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        let end = flat.tracks[0].clips[0].geometry_at(16).unwrap();
        assert_eq!((end.width, end.height), (8192., 0.));
        lossy["ShapeParameter"]["Size"]["Values"][1]["Value"] = json!(8193.0);
        assert!(import_value(&doc(json!([lossy])), Path::new("edit.ymmp"), Path::new("out.svvm")).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn roundtrips_explicit_shape_stroke_thickness() {
        let (dir, input, output) = fixture(doc(json!([])), false);
        for thickness in [0.0, 0.25, 20.0, 100_000.0] {
            let mut shape = source_shape("QuadrilateralShapePlugin", "RectangleShapeParameter", "WidthHeight");
            shape["ShapeParameter"]["StrokeThickness"]["Values"][0]["Value"] = json!(thickness);
            let project = import_value(&doc(json!([shape])), &input, &output).unwrap();
            assert_eq!(project.tracks[0].clips[0].shape.unwrap().stroke_thickness, Some(thickness as f32));
            let exported = dir.join(format!("stroke-{thickness}.ymmp"));
            crate::ymmp_export::write(&project, &exported).unwrap();
            let value: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
            assert_eq!(value["Timelines"][0]["Items"][0]["ShapeParameter"]["StrokeThickness"]["Values"][0]["Value"], thickness);
            let imported = import(&exported, &output).unwrap();
            assert_eq!(imported.tracks[0].clips[0].shape.unwrap().stroke_thickness, Some(thickness as f32));
        }

        let mut malformed = source_shape("QuadrilateralShapePlugin", "RectangleShapeParameter", "WidthHeight");
        malformed["ShapeParameter"]["StrokeThickness"] = json!({"Values":[]});
        assert!(import_value(&doc(json!([malformed])), &input, &output).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_legacy_shape_settings_and_preserves_animated_corners_and_dents() {
        let (dir, input, output) = fixture(doc(json!([])), false);
        let legacy = json!({
            "$type":"YukkuriMovieMaker.Project.Items.ShapeItem, YukkuriMovieMaker",
            "ShapeType":2,"Frame":0,"Length":12,"Size":180.0,"AspectRate":-25.0,
            "StrokeThickness":5.0,"Stroke":"#FF90ABCD"
        });
        let project = import_value(&doc(json!([legacy])), &input, &output).unwrap();
        let shape = project.tracks[0].clips[0].shape.unwrap();
        assert_eq!((shape.width, shape.height, shape.stroke_thickness, shape.color_argb),
            (180., 135., Some(5.), 0xff90abcd));

        for (id, parameter, name, end) in [
            (json!(100), "RoundedRectangleShapeParameter", "Round", 100_000.),
            (json!("RoundedRectangle"), "RectangleShapeParameter", "Round", 30.),
            (json!(3), "TriangleShapeParameter", "Round", 35.),
            (json!("Star"), "StarShapeParameter", "Round", 10.),
            (json!(102), "WedgeShapeParameter", "Dent", 100.),
            (json!("Arrow"), "ArrowShapeParameter", "Dent", 30.),
        ] {
            let mut item = source_shape("", parameter, "WidthHeight");
            item.as_object_mut().unwrap().remove("ShapeType2");
            item["ShapeType"] = id;
            item["ShapeParameter"]["Round"] = Value::Null;
            item["ShapeParameter"][name] = json!({"AnimationType":"直線移動",
                "Values":[{"Value":0.},{"Value":5.},{"Value":end}]});
            item["KeyFrames"] = json!({"Frames":[4]});
            for kind in ["ShapeItem", "EffectItem"] {
                item["$type"] = json!(format!("YukkuriMovieMaker.Project.Items.{kind}, YukkuriMovieMaker"));
                let project = import_value(&doc(json!([item.clone()])), &input, &output).unwrap();
                let path = dir.join(format!("{parameter}-{kind}.ymmp"));
                crate::ymmp_export::write(&project, &path).unwrap();
                let restored = import(&path, &output).unwrap();
                let clip = &restored.tracks[0].clips[0];
                assert_eq!([4, 8, 16].map(|frame| clip.geometry_at(frame).unwrap().round),
                    [0., 5., end], "{parameter} / {kind}");
            }
            item["ShapeParameter"][name]["Values"][2]["Value"] = json!(100_001.);
            assert!(import_value(&doc(json!([item])), &input, &output).is_err());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn partial_filter_blur_roundtrips_separately_from_shape() {
        let (dir, input, output) = fixture(doc(json!([])), false);
        let mut item = source_shape("QuadrilateralShapePlugin", "RectangleShapeParameter", "WidthHeight");
        item["$type"] = json!("YukkuriMovieMaker.Project.Items.EffectItem, YukkuriMovieMaker");
        item["Blur"] = json!({"AnimationType":"直線移動","Values":[{"Value":5.},{"Value":250.},{"Value":0.}]});
        item["KeyFrames"] = json!({"Frames":[5]});
        let project = import_value(&doc(json!([item.clone()])), &input, &output).unwrap();
        let path = dir.join("mask-blur.ymmp");
        crate::ymmp_export::write(&project, &path).unwrap();
        let restored = import(&path, &output).unwrap();
        let clip = &restored.tracks[0].clips[0];
        assert_eq!(clip.mask_blur_keyframes.iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>(),
            [(4,5.), (9,250.), (16,0.)]);
        assert_eq!(clip.geometry_at(9).unwrap().round, 12.);
        item["Blur"]["Values"][1]["Value"] = json!(251.);
        assert!(import_value(&doc(json!([item])), &input, &output).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fan_angles_roundtrip_on_shapes_and_effect_masks() {
        let (dir, input, output) = fixture(doc(json!([])), false);
        for kind in ["ShapeItem", "EffectItem"] {
            let mut fan = source_shape("FanShapePlugin", "FanShapeParameter", "WidthHeight");
            fan["$type"] = json!(format!("YukkuriMovieMaker.Project.Items.{kind}, YukkuriMovieMaker"));
            fan["ShapeParameter"]["Round"] = Value::Null;
            fan["ShapeParameter"]["IsShowCutLine"] = json!(true);
            fan["ShapeParameter"]["CenterAngle"] = json!({"AnimationType":"直線移動",
                "Values":[{"Value":270.0},{"Value":180.0},{"Value":90.0},{"Value":45.0}]});
            fan["ShapeParameter"]["CenterAngleBase"] = json!({"AnimationType":"直線移動",
                "Values":[{"Value":0.0},{"Value":-10.0},{"Value":10.0},{"Value":20.0}]});
            fan["KeyFrames"] = json!({"Frames":[3, 8]});
            let project = import_value(&doc(json!([fan])), &input, &output).unwrap();
            let clip = &project.tracks[0].clips[0];
            let shape = clip.geometry().unwrap();
            assert_eq!((shape.kind, shape.center_angle, shape.center_angle_base, shape.show_cut_line),
                (ShapeKind::Fan, 270.0, 0.0, true));
            assert_eq!(clip.center_angle_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
                [(4, 270.0), (7, 180.0), (12, 90.0), (16, 45.0)]);
            assert_eq!(clip.center_angle_base_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
                [(4, 0.0), (7, -10.0), (12, 10.0), (16, 20.0)]);

            let file = dir.join(format!("{kind}-fan.ymmp"));
            crate::ymmp_export::write(&project, &file).unwrap();
            let restored = import(&file, &output).unwrap();
            let clip = &restored.tracks[0].clips[0];
            assert_eq!(clip.geometry(), project.tracks[0].clips[0].geometry());
            assert_eq!(clip.center_angle_keyframes, project.tracks[0].clips[0].center_angle_keyframes);
            assert_eq!(clip.center_angle_base_keyframes, project.tracks[0].clips[0].center_angle_base_keyframes);
        }

        let mut fan = source_shape("FanShapePlugin", "FanShapeParameter", "WidthHeight");
        fan["ShapeParameter"]["Round"] = Value::Null;
        fan["ShapeParameter"]["CenterAngle"] = json!({"AnimationType":"なし","Values":[{"Value":123.0}]});
        fan["ShapeParameter"]["CenterAngleBase"] = json!({"AnimationType":"なし","Values":[{"Value":-45.0}]});
        let plain = import_value(&doc(json!([fan.clone()])), &input, &output).unwrap();
        assert_eq!((plain.tracks[0].clips[0].shape.unwrap().center_angle,
            plain.tracks[0].clips[0].shape.unwrap().center_angle_base), (123.0, -45.0));
        let plain_file = dir.join("plain-fan.ymmp");
        crate::ymmp_export::write(&plain, &plain_file).unwrap();
        let restored = import(&plain_file, &output).unwrap();
        assert_eq!((restored.tracks[0].clips[0].shape.unwrap().center_angle,
            restored.tracks[0].clips[0].shape.unwrap().center_angle_base), (123.0, -45.0));

        for (key, value) in [("CenterAngle", 361.0), ("CenterAngleBase", 101.0)] {
            let mut invalid = fan.clone();
            invalid["ShapeParameter"][key] = json!({"AnimationType":"なし","Values":[{"Value":value}]});
            assert!(import_value(&doc(json!([invalid])), &input, &output).is_err());
            let mut invalid = fan.clone();
            invalid["ShapeParameter"][key] = json!({"AnimationType":"直線移動","Values":[{"Value":0.0},{"Value":value}]});
            assert!(import_value(&doc(json!([invalid])), &input, &output).is_err());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn superformula_parameters_roundtrip_on_shapes_and_effect_masks() {
        let (dir, input, output) = fixture(doc(json!([])), false);
        for kind in ["ShapeItem", "EffectItem"] {
            let mut item = source_shape("SuperformulaShapePlugin", "SuperformulaShapeParameter", "WidthHeight");
            item["$type"] = json!(format!("YukkuriMovieMaker.Project.Items.{kind}, YukkuriMovieMaker"));
            item["ShapeParameter"]["M"] = json!({"AnimationType":"直線移動",
                "Values":[{"Value":4.0},{"Value":6.0},{"Value":8.0},{"Value":10.0}]});
            item["ShapeParameter"]["N"] = json!({"AnimationType":"直線移動",
                "Values":[{"Value":2.5},{"Value":3.0},{"Value":5.0},{"Value":7.5}]});
            item["KeyFrames"] = json!({"Frames":[3, 8]});
            let project = import_value(&doc(json!([item])), &input, &output).unwrap();
            let clip = &project.tracks[0].clips[0];
            let shape = clip.geometry().unwrap();
            assert_eq!((shape.kind, shape.superformula_m, shape.superformula_n),
                (ShapeKind::Superformula, 4.0, 2.5));
            assert_eq!(clip.superformula_m_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
                [(4, 4.0), (7, 6.0), (12, 8.0), (16, 10.0)]);
            assert_eq!(clip.superformula_n_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
                [(4, 2.5), (7, 3.0), (12, 5.0), (16, 7.5)]);

            let file = dir.join(format!("{kind}-superformula.ymmp"));
            crate::ymmp_export::write(&project, &file).unwrap();
            let restored = import(&file, &output).unwrap();
            let clip = &restored.tracks[0].clips[0];
            assert_eq!(clip.geometry(), project.tracks[0].clips[0].geometry());
            assert_eq!(clip.superformula_m_keyframes, project.tracks[0].clips[0].superformula_m_keyframes);
            assert_eq!(clip.superformula_n_keyframes, project.tracks[0].clips[0].superformula_n_keyframes);
        }

        let mut legacy = source_shape("SuperformulaShapePlugin", "SuperformulaShapeParameter", "WidthHeight");
        legacy.as_object_mut().unwrap().remove("ShapeType2");
        legacy["ShapeType"] = json!(104);
        assert_eq!(import_value(&doc(json!([legacy])), &input, &output).unwrap()
            .tracks[0].clips[0].shape.unwrap().kind, ShapeKind::Superformula);

        let mut defaults = source_shape("SuperformulaShapePlugin", "SuperformulaShapeParameter", "WidthHeight");
        defaults["ShapeParameter"].as_object_mut().unwrap().remove("M");
        defaults["ShapeParameter"].as_object_mut().unwrap().remove("N");
        let defaulted = import_value(&doc(json!([defaults])), &input, &output).unwrap();
        let shape = defaulted.tracks[0].clips[0].shape.unwrap();
        assert_eq!((shape.superformula_m, shape.superformula_n), (4.0, 2.5));

        for (key, value) in [("M", -0.01), ("M", 100.01), ("N", -0.01), ("N", 100.01)] {
            let mut invalid = source_shape("SuperformulaShapePlugin", "SuperformulaShapeParameter", "WidthHeight");
            invalid["ShapeParameter"][key] = json!({"AnimationType":"なし","Values":[{"Value":value}]});
            assert!(import_value(&doc(json!([invalid.clone()])), &input, &output).is_err());
            invalid["ShapeParameter"][key] = json!({"AnimationType":"直線移動","Values":[{"Value":0.0},{"Value":value}]});
            invalid["KeyFrames"] = json!({"Frames":[3, 8]});
            assert!(import_value(&doc(json!([invalid])), &input, &output).is_err());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn wedge_cut_and_arrow_tails_survive_ymmp_for_shapes_and_masks() {
        let (dir, input, output) = fixture(doc(json!([])), false);
        for kind in ["ShapeItem", "EffectItem"] {
            for (index, name) in ["Wedge", "Arrow", "Arrow", "Arrow"].into_iter().enumerate() {
                let mut item = source_shape(&format!("{name}ShapePlugin"), &format!("{name}ShapeParameter"), "WidthHeight");
                item["$type"] = json!(format!("YukkuriMovieMaker.Project.Items.{kind}, YukkuriMovieMaker"));
                let param = &mut item["ShapeParameter"];
                param.as_object_mut().unwrap().remove("Round");
                param["Dent"] = json!({"Values":[{"Value":if index == 0 { 65. } else { 15. }}]});
                if index == 0 {
                    param["IsShowCutLine"] = json!(true);
                } else {
                    param["BarShapeType"] = json!(index - 1);
                    param["BarLength"] = json!({"Values":[{"Value":82.}]});
                }
                let project = import_value(&doc(json!([item])), &input, &output).unwrap();
                let file = dir.join(format!("{kind}-{index}.ymmp"));
                crate::ymmp_export::write(&project, &file).unwrap();
                let saved = import(&file, &output).unwrap();
                let shape = saved.tracks[0].clips[0].geometry().unwrap();
                assert_eq!(Some(shape), project.tracks[0].clips[0].geometry());
                assert_eq!(shape.show_cut_line, index == 0);
                assert_eq!(shape.round, if index == 0 { 65. } else { 15. });
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_source_shaped_rectangles_and_circles() {
        let mut rectangle = source_shape("QuadrilateralShapePlugin", "RectangleShapeParameter", "WidthHeight");
        rectangle["ShapeParameter"]["Brush"]["Parameter"]["Color"] = json!("#ff000000");
        rectangle["Stroke"] = json!("#80445566");
        let circle = source_shape("CircleShapePlugin", "CircleShapeParameter", "SizeAspect");
        let project = import_value(&doc(json!([rectangle, circle])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        let clips = &project.tracks[0].clips;
        assert_eq!(clips.len(), 2);
        assert!(clips.iter().all(|clip| matches!(clip.kind, ClipKind::Image) && clip.source.is_none()));
        assert_eq!((clips[0].shape.unwrap().width, clips[0].shape.unwrap().height, clips[0].shape.unwrap().round),
            (120.0, 60.0, 12.0));
        assert_eq!(clips[0].shape.unwrap().color_argb, 0x8044_5566);
        assert_eq!((clips[1].shape.unwrap().width, clips[1].shape.unwrap().height), (100.0, 50.0));
        assert!(clips[0].clipping);
        assert_eq!((clips[0].position_x, clips[0].fade.in_seconds), (20.0, 0.5));
    }
    #[test]
    fn imports_star_defaults_and_static_parameters() {
        let mut star = source_shape("StarShapePlugin", "StarShapeParameter", "WidthHeight");
        star["ShapeParameter"]["InflationRatio"] = json!({"AnimationType":"なし","Values":[{"Value":63.0}],"Span":0});
        star["ShapeParameter"]["CornerRoundTarget"] = json!(2);
        let imported = import_value(&doc(json!([star.clone()])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        let shape = imported.tracks[0].clips[0].shape.unwrap();
        assert_eq!((shape.kind, shape.star_inflation, shape.star_round_target),
            (ShapeKind::Star, 63.0, StarRoundTarget::InnerOnly));

        star["ShapeParameter"].as_object_mut().unwrap().remove("InflationRatio");
        star["ShapeParameter"].as_object_mut().unwrap().remove("CornerRoundTarget");
        let defaulted = import_value(&doc(json!([star.clone()])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        let shape = defaulted.tracks[0].clips[0].shape.unwrap();
        assert_eq!((shape.star_inflation, shape.star_round_target), (50.0, StarRoundTarget::OuterOnly));

        star["ShapeParameter"]["CornerRoundTarget"] = json!("Both");
        assert_eq!(import_value(&doc(json!([star.clone()])), Path::new("edit.ymmp"), Path::new("out.svvm"))
            .unwrap().tracks[0].clips[0].shape.unwrap().star_round_target, StarRoundTarget::Both);
        star["ShapeParameter"]["InflationRatio"] = json!({"AnimationType":"直線移動","Values":[{"Value":20.0},{"Value":80.0}]});
        assert!(import_value(&doc(json!([star.clone()])), Path::new("edit.ymmp"), Path::new("out.svvm")).is_err());
        star["ShapeParameter"]["InflationRatio"] = json!({"Values":[{"Value":101.0}]});
        assert!(import_value(&doc(json!([star])), Path::new("edit.ymmp"), Path::new("out.svvm")).is_err());
    }
    #[test]
    fn roundtrips_source_shaped_polygons() {
        let (dir, input, output) = fixture(doc(json!([
            source_shape("TriangleShapePlugin", "TriangleShapeParameter", "WidthHeight"),
            source_shape("PentagonShapePlugin", "PentagonShapeParameter", "WidthHeight"),
            source_shape("HexagonShapePlugin", "HexagonShapeParameter", "WidthHeight")
        ])), false);
        let project = import(&input, &output).unwrap();
        let shapes = project.tracks[0].clips.iter().map(|clip| clip.shape.unwrap()).collect::<Vec<_>>();
        assert_eq!(shapes.iter().map(|shape| shape.kind).collect::<Vec<_>>(),
            [ShapeKind::Triangle, ShapeKind::Pentagon, ShapeKind::Hexagon]);
        assert!(shapes.iter().all(|shape| (shape.width, shape.height, shape.round, shape.color_argb)
            == (120.0, 60.0, 12.0, 0x8044_5566)));
        let ymmp = dir.join("roundtrip.ymmp");
        crate::ymmp_export::write(&project, &ymmp).unwrap();
        let imported = import(&ymmp, &output).unwrap();
        assert_eq!(imported.tracks[0].clips.iter().map(|clip| clip.shape.unwrap()).collect::<Vec<_>>(), shapes);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn inspection_classifies_shapes_with_image_effect_support() {
        let mut item = source_shape("QuadrilateralShapePlugin", "RectangleShapeParameter", "WidthHeight");
        item["VideoEffects"] = json!([{
            "$type":"YukkuriMovieMaker.Project.Effects.GammaCorrectionEffect, YukkuriMovieMaker",
            "Gamma":{"AnimationType":"なし","Values":[{"Value":1.0}]}
        }]);
        let report = inspect_value(&doc(json!([item]))).unwrap();
        assert!(report["unsupported_or_unknown"].as_array().unwrap().is_empty());
        assert_eq!(report["scenes"][0]["supported_effect_count"], 1);
    }

    #[test]
    fn refuses_shapes_that_cannot_be_preserved() {
        let item = source_shape("QuadrilateralShapePlugin", "RectangleShapeParameter", "WidthHeight");
        let mut bad_type = item.clone();
        bad_type["ShapeType2"] = json!("Other.ShapePlugin, Other");
        assert!(import_value(&doc(json!([bad_type])), Path::new("edit.ymmp"), Path::new("out.svvm")).is_err());
        let mut bad_brush = item.clone();
        bad_brush["ShapeParameter"]["Brush"]["Type"] = json!("Other.BrushPlugin, Other");
        let mut animated = item.clone();
        animated["ShapeParameter"]["Width"]["AnimationType"] = json!("直線移動");
        let mut malformed_stroke = item.clone();
        malformed_stroke["ShapeParameter"]["StrokeThickness"] = json!({"Values":[{"Value":"bad"}]});
        for bad in [bad_type, bad_brush, animated, malformed_stroke] {
            assert!(import_value(&doc(json!([bad])), Path::new("edit.ymmp"), Path::new("out.svvm")).is_err());
        }
    }
    #[test]
    fn imports_echo_settings_for_all_media_item_types_and_rejects_invalid_values() {
        let mut source = doc(json!([
            {"$type":"YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker","FilePath":"still.png",
             "EchoIsEnabled":false,"EchoInterval":1.5,"EchoAttenuation":13.5},
            {"$type":"YukkuriMovieMaker.Project.Items.VideoItem, YukkuriMovieMaker","FilePath":"still.png","Layer":1,
             "EchoIsEnabled":true,"EchoInterval":0.25,"EchoAttenuation":90.0},
            {"$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker","Layer":2,"Frame":0,"Length":1,
             "CharacterName":"speaker","Serif":"hello","Hatsuon":"hello","JimakuVisibility":2,
             "VoiceParameter":{"$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker","StyleID":1},
             "EchoIsEnabled":false,"EchoInterval":0.0,"EchoAttenuation":0.0},
            {"$type":"YukkuriMovieMaker.Project.Items.SceneItem, YukkuriMovieMaker","Layer":3,
             "SceneId":"00000000-0000-0000-0000-000000000002",
             "EchoIsEnabled":true,"EchoInterval":1.0,"EchoAttenuation":50.0},
            {"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker","Layer":4,"Text":"hello",
             "Frame":0,"Length":1}
        ]));
        source["Timelines"].as_array_mut().unwrap().push(json!({
            "ID":"00000000-0000-0000-0000-000000000002",
            "Name":"Second","VideoInfo":{"Width":1920,"Height":1080,"FPS":30},"Items":[]
        }));
        let (dir, input, output) = fixture(source, true);
        let project = import(&input, &output).unwrap();
        let clips = project.tracks.iter().flat_map(|track| &track.clips).collect::<Vec<_>>();
        assert_eq!(clips.iter().filter(|clip| clip.id <= 4).map(|clip| clip.echo).collect::<Vec<_>>(), vec![
            crate::document::ClipEcho { enabled: false, interval: 1.5, attenuation: 13.5 },
            crate::document::ClipEcho { enabled: true, interval: 0.25, attenuation: 90.0 },
            crate::document::ClipEcho { enabled: false, interval: 0.0, attenuation: 0.0 },
            crate::document::ClipEcho { enabled: true, interval: 1.0, attenuation: 50.0 },
        ]);
        let exported = dir.join("echo-roundtrip.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let root: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        let items = root["Timelines"][0]["Items"].as_array().unwrap();
        let echo_for = |kind| items.iter().find(|item| type_name(item) == Some(kind)).unwrap();
        let audio = echo_for("AudioItem");
        assert_eq!(audio["EchoIsEnabled"], false);
        assert_eq!(audio["EchoInterval"], 1.5);
        assert_eq!(audio["EchoAttenuation"], 13.5);
        let video = echo_for("VideoItem");
        assert_eq!(video["EchoIsEnabled"], true);
        assert_eq!(video["EchoInterval"], 0.25);
        assert_eq!(video["EchoAttenuation"], 90.0);
        let voice = echo_for("VoiceItem");
        assert_eq!(voice["EchoIsEnabled"], false);
        assert_eq!(voice["EchoInterval"], 0.0);
        assert_eq!(voice["EchoAttenuation"], 0.0);
        let scene = echo_for("SceneItem");
        assert_eq!(scene["EchoIsEnabled"], true);
        assert_eq!(scene["EchoInterval"], 1.0);
        assert_eq!(scene["EchoAttenuation"], 50.0);
        assert!(clips.iter().any(|clip| clip.id == 3 && clip.voice.is_some()));

        for (key, invalid) in [
            ("EchoIsEnabled", json!("false")),
            ("EchoInterval", json!(-0.1)),
            ("EchoInterval", json!(2.1)),
            ("EchoInterval", json!("0.1")),
            ("EchoAttenuation", json!(90.1)),
            ("EchoAttenuation", json!(-0.1)),
        ] {
            let mut source = doc(json!([{
                "$type":"YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker","FilePath":"still.png"
            }]));
            source["Timelines"][0]["Items"][0][key] = invalid;
            assert!(import_value(&source, &input, &output).unwrap_err().contains(key));
        }
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn imports_static_item_audio_and_animated_video_volume() {
        let source = |kind: &str, name: &str, layer: u64| json!({
            "$type":format!("YukkuriMovieMaker.Project.Items.{kind}, YukkuriMovieMaker"),
            "FilePath":"still.png","Text":name,"Layer":layer
        });
        let mut video = source("VideoItem", "video", 1);
        video["Volume"] = json!({"AnimationType":"なし","Values":[{"Value":83.25}],"Span":0});
        video["Pan"] = json!({"AnimationType":"なし","Values":[{"Value":-40.5}],"Span":0});
        let mut audio = source("AudioItem", "audio", 0);
        audio["FadeIn"] = json!(1.25);
        audio["FadeOut"] = json!(2.5);
        let mut text = source("TextItem", "visual", 2);
        text.as_object_mut().unwrap().remove("FilePath");
        let (dir, input, output) = fixture(doc(json!([audio, video, text])), true);
        let project = import(&input, &output).unwrap();
        assert_eq!(project.tracks[0].clips[0].sound, ClipAudio { volume: 50.0, pan: 0.0 });
        assert_eq!(project.tracks[1].clips[0].sound, ClipAudio { volume: 83.25, pan: -40.5 });
        assert_eq!(project.tracks[2].clips[0].sound, ClipAudio::default());
        assert_eq!(project.tracks[0].clips[0].fade, ClipFade { in_seconds: 1.25, out_seconds: 2.5 });
        let ymmp = dir.join("audio-roundtrip.ymmp");
        crate::ymmp_export::write(&project, &ymmp).unwrap();
        let imported = import(&ymmp, &output).unwrap();
        assert_eq!(imported.tracks[0].clips[0].fade, project.tracks[0].clips[0].fade);
        let mut animated = source("VideoItem", "animated", 0);
        animated["Volume"] = json!({"AnimationType":"直線移動","Values":[{"Value":50.0},{"Value":75.0}]});
        animated["Length"] = json!(60);
        let project = import_value(&doc(json!([animated])), &input, &output).unwrap();
        assert_eq!(project.tracks[0].clips[0].value_at(crate::document::TransformProperty::Volume, 30), 62.5);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_fade_transition_and_roundtrips_ymmp() {
        let source = json!({
            "$type":"YukkuriMovieMaker.Project.Items.TransitionItem, YukkuriMovieMaker",
            "Frame":12,"Length":30,"Layer":0,
            "TransitionType":"YukkuriMovieMaker.Transition.FadeTransitionPlugin, YukkuriMovieMaker",
            "TransitionParameter":{
                "$type":"YukkuriMovieMaker.Transition.FadeTransitionParameter, YukkuriMovieMaker",
                "EasingType":2,"EasingMode":2
            },
            "BeforeVideoEffects":[{
                "$type":"YukkuriMovieMaker.Project.Effects.OpacityEffect, YukkuriMovieMaker",
                "Opacity":{"AnimationType":"なし","Values":[{"Value":40.0}]}
            }],
            "AfterVideoEffects":[{
                "$type":"YukkuriMovieMaker.Project.Effects.SharpenEffect, YukkuriMovieMaker",
                "Sharpness":{"AnimationType":"なし","Values":[{"Value":2.0}]}
            }]
        });
        let (dir, input, output) = fixture(doc(json!([source.clone()])), false);
        let project = import(&input, &output).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert!(matches!(clip.kind, ClipKind::Image));
        assert!(clip.source.is_none() && clip.shape.is_none() && !clip.native_image_size);
        assert_eq!(clip.transition, Some(svvm_core::animation::InterpolationMode::SineOut));
        assert_eq!(clip.transition_style, crate::document::TransitionStyle::Fade);
        assert!(clip.effects.is_empty());
        assert_eq!(clip.transition_before_effects.len(), 1);
        assert_eq!(clip.transition_after_effects.len(), 1);
        let report = inspect_value(&doc(json!([source.clone()]))).unwrap();
        assert!(report["unsupported_items"].as_array().unwrap().is_empty());
        assert_eq!(report["scenes"][0]["supported_effect_count"], 2);

        let exported = dir.join("roundtrip.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        let transition = &saved["Timelines"][0]["Items"][0];
        assert_eq!(transition["$type"], "YukkuriMovieMaker.Project.Items.TransitionItem, YukkuriMovieMaker");
        assert_eq!(transition["TransitionType"], "YukkuriMovieMaker.Transition.FadeTransitionPlugin, YukkuriMovieMaker");
        assert_eq!(transition["TransitionParameter"]["EasingType"], 2);
        assert_eq!(transition["TransitionParameter"]["EasingMode"], 2);
        assert_eq!(transition["BeforeVideoEffects"][0]["Opacity"], source["BeforeVideoEffects"][0]["Opacity"]);
        assert_eq!(transition["AfterVideoEffects"][0]["Sharpness"], source["AfterVideoEffects"][0]["Sharpness"]);
        let restored = import(&exported, &output).unwrap();
        let restored = &restored.tracks[0].clips[0];
        assert_eq!(restored.transition, clip.transition);
        assert_eq!(restored.effects, clip.effects);
        assert_eq!(restored.transition_before_effects, clip.transition_before_effects);
        assert_eq!(restored.transition_after_effects, clip.transition_after_effects);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_and_roundtrips_swap_switch_and_overlay_transitions() {
        use crate::document::{SwapOrbit, TransitionSide, TransitionStyle};
        use svvm_core::animation::InterpolationMode;
        let transition = |frame, plugin: &str, parameter: Value| json!({
            "$type":"YukkuriMovieMaker.Project.Items.TransitionItem, YukkuriMovieMaker",
            "Frame":frame,"Length":30,"Layer":0,
            "TransitionType":format!("YukkuriMovieMaker.Transition.{plugin}TransitionPlugin, YukkuriMovieMaker"),
            "TransitionParameter":parameter
        });
        let mut swap = transition(0, "Swap", json!({
            "$type":"YukkuriMovieMaker.Transition.SwapTransitionParameter, YukkuriMovieMaker",
            "Orbit":0,"Direction":0,
            "Radius":{"AnimationType":"直線移動","Values":[{"Value":80.0},{"Value":120.0},{"Value":160.0}]},
            "Fov":{"AnimationType":"直線移動","Values":[{"Value":40.0},{"Value":60.0},{"Value":80.0}]}
        }));
        swap["KeyFrames"] = json!({"Frames":[10]});
        let source = doc(json!([
            swap,
            transition(30, "Switch", json!({
                "$type":"YukkuriMovieMaker.Transition.SwitchTransitionParameter, YukkuriMovieMaker"
            })),
            transition(60, "None", json!({
                "$type":"YukkuriMovieMaker.Transition.NoneTransitionParameter, YukkuriMovieMaker",
                "OverlayTarget":0
            })),
            transition(90, "Swap", json!({
                "$type":"YukkuriMovieMaker.Transition.SwapTransitionParameter, YukkuriMovieMaker"
            }))
        ]));
        let report = inspect_value(&source).unwrap();
        assert!(report["unsupported_items"].as_array().unwrap().is_empty());
        let (dir, input, output) = fixture(source, false);
        let project = import(&input, &output).unwrap();
        let clips = &project.tracks[0].clips;
        assert_eq!(clips[0].transition_style, TransitionStyle::Swap {
            orbit: SwapOrbit::HalfCircle, direction: crate::document::TurnDirection::Right,
            radius: 80.0, fov: 40.0,
        });
        assert_eq!(clips[0].transition, Some(InterpolationMode::SineInOut));
        assert_eq!(clips[0].transition_radius_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(0, 80.0), (10, 120.0), (30, 160.0)]);
        assert_eq!(clips[0].transition_fov_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(0, 40.0), (10, 60.0), (30, 80.0)]);
        assert_eq!(clips[1].transition_style, TransitionStyle::Switch);
        assert_eq!(clips[1].transition, Some(InterpolationMode::Linear));
        assert_eq!(clips[2].transition_style, TransitionStyle::Overlay { target: TransitionSide::Before });
        assert_eq!(clips[2].transition, Some(InterpolationMode::Linear));
        assert_eq!(clips[3].transition_style, TransitionStyle::Swap {
            orbit: SwapOrbit::FullCircle, direction: crate::document::TurnDirection::Right,
            radius: 100.0, fov: 56.738094,
        });
        assert_eq!(clips[3].transition, Some(InterpolationMode::SineInOut));

        let exported = dir.join("swap-switch-overlay-roundtrip.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        let items = saved["Timelines"][0]["Items"].as_array().unwrap();
        assert_eq!(items[0]["TransitionParameter"]["Orbit"], 0);
        assert_eq!(items[0]["TransitionParameter"]["Direction"], 0);
        assert_eq!(items[0]["TransitionParameter"]["Radius"]["Values"][1]["Value"], 120.0);
        assert_eq!(items[0]["TransitionParameter"]["Fov"]["Values"][1]["Value"], 60.0);
        assert!(items[3]["TransitionParameter"].get("Radius").is_none());
        assert!(items[3]["TransitionParameter"].get("Fov").is_none());
        assert!(items[1]["TransitionParameter"].get("EasingType").is_none());
        assert!(items[1]["TransitionParameter"].get("EasingMode").is_none());
        assert!(items[2]["TransitionParameter"].get("EasingType").is_none());
        assert!(items[2]["TransitionParameter"].get("EasingMode").is_none());
        assert_eq!(items[2]["TransitionParameter"]["OverlayTarget"], 0);

        let restored = import(&exported, &output).unwrap();
        let restored = &restored.tracks[0].clips;
        assert_eq!(restored.iter().map(|clip| clip.transition_style).collect::<Vec<_>>(),
            clips.iter().map(|clip| clip.transition_style).collect::<Vec<_>>());
        assert_eq!(restored.iter().map(|clip| clip.transition).collect::<Vec<_>>(),
            clips.iter().map(|clip| clip.transition).collect::<Vec<_>>());
        assert_eq!(restored[0].transition_radius_keyframes, clips[0].transition_radius_keyframes);
        assert_eq!(restored[0].transition_fov_keyframes, clips[0].transition_fov_keyframes);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_and_roundtrips_flip_cube_rotation_and_getup_transitions() {
        use crate::document::{TransitionSide, TransitionStyle, TurnDirection};
        use svvm_core::animation::InterpolationMode;
        let transition = |frame, plugin: &str, parameter: Value| json!({
            "$type":"YukkuriMovieMaker.Project.Items.TransitionItem, YukkuriMovieMaker",
            "Frame":frame,"Length":30,"Layer":0,
            "TransitionType":format!("YukkuriMovieMaker.Transition.{plugin}TransitionPlugin, YukkuriMovieMaker"),
            "TransitionParameter":parameter
        });
        let flip = transition(0, "Flip", json!({
            "$type":"YukkuriMovieMaker.Transition.FlipTransitionParameter, YukkuriMovieMaker",
            "Direction":2,"Fov":{"AnimationType":"直線移動","Values":[{"Value":40.0},{"Value":60.0},{"Value":80.0}]},
            "Fit":{"AnimationType":"直線移動","Values":[{"Value":75.0},{"Value":50.0},{"Value":0.0}]},
            "Shadow":{"AnimationType":"直線移動","Values":[{"Value":25.0},{"Value":0.0},{"Value":100.0}]},
            "EasingType":7,"EasingMode":2
        }));
        let cube = transition(30, "CubeRotation", json!({
            "$type":"YukkuriMovieMaker.Transition.CubeRotationTransitionParameter, YukkuriMovieMaker",
            "Direction":3,"Fov":45.0,"Fit":80.0,"Shadow":20.0,"EasingType":4,"EasingMode":1
        }));
        let getup = transition(60, "GetUp", json!({
            "$type":"YukkuriMovieMaker.Transition.GetUpTransitionParameter, YukkuriMovieMaker",
            "Base":2,"Target":0,"EasingType":11,"EasingMode":4
        }));
        let omitted = [
            transition(90, "Flip", json!({"$type":"YukkuriMovieMaker.Transition.FlipTransitionParameter, YukkuriMovieMaker"})),
            transition(120, "CubeRotation", json!({"$type":"YukkuriMovieMaker.Transition.CubeRotationTransitionParameter, YukkuriMovieMaker"})),
            transition(150, "GetUp", json!({"$type":"YukkuriMovieMaker.Transition.GetUpTransitionParameter, YukkuriMovieMaker"})),
        ];
        let mut animated_flip = flip;
        animated_flip["KeyFrames"] = json!({"Frames":[10]});
        let source = doc(json!([animated_flip, cube, getup, omitted[0].clone(), omitted[1].clone(), omitted[2].clone()]));
        let (dir, input, output) = fixture(source.clone(), false);
        let project = import(&input, &output).unwrap();
        let clips = &project.tracks[0].clips;
        assert_eq!(clips[0].transition_style, TransitionStyle::Flip {
            direction: TurnDirection::Up, fov: 40.0, fit: 75.0, shadow: 25.0,
        });
        assert_eq!(clips[0].transition_fov_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(0, 40.0), (10, 60.0), (30, 80.0)]);
        assert_eq!(clips[0].transition, Some(InterpolationMode::Expo(svvm_core::animation::FadeMode::Out)));
        assert_eq!(clips[1].transition_style, TransitionStyle::CubeRotation {
            direction: TurnDirection::Down, fov: 45.0, fit: 80.0, shadow: 20.0,
        });
        assert_eq!(clips[1].transition, Some(InterpolationMode::Power(svvm_core::animation::Degree::Cubic, svvm_core::animation::FadeMode::In)));
        assert_eq!(clips[2].transition_style, TransitionStyle::GetUp {
            base: TurnDirection::Left, target: TransitionSide::Before,
        });
        assert_eq!(clips[2].transition, Some(InterpolationMode::Bounce(svvm_core::animation::FadeMode::OutIn)));
        assert_eq!(clips[3].transition_style, TransitionStyle::Flip {
            direction: TurnDirection::Left, fov: 56.738094, fit: 100.0, shadow: 50.0,
        });
        assert_eq!(clips[3].transition, Some(InterpolationMode::SineInOut));
        assert_eq!(clips[4].transition_style, TransitionStyle::CubeRotation {
            direction: TurnDirection::Left, fov: 30.0, fit: 100.0, shadow: 50.0,
        });
        assert_eq!(clips[4].transition, Some(InterpolationMode::SineInOut));
        assert_eq!(clips[5].transition_style, TransitionStyle::GetUp {
            base: TurnDirection::Down, target: TransitionSide::After,
        });
        assert_eq!(clips[5].transition, Some(InterpolationMode::Expo(svvm_core::animation::FadeMode::Out)));

        let report = inspect_value(&source).unwrap();
        assert!(report["unsupported_items"].as_array().unwrap().is_empty());
        let exported = dir.join("flip-cube-getup-roundtrip.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        let encoded = saved["Timelines"][0]["Items"].as_array().unwrap();
        assert_eq!(encoded[0]["TransitionParameter"]["Direction"], 2);
        assert_eq!(encoded[0]["TransitionParameter"]["Fov"]["Values"][1]["Value"], 60.0);
        assert_eq!(encoded[1]["TransitionParameter"]["Direction"], 3);
        assert_eq!(encoded[2]["TransitionParameter"]["Base"], 2);
        assert_eq!(encoded[2]["TransitionParameter"]["Target"], 0);
        assert!(encoded[3]["TransitionParameter"].get("Fov").is_none());
        assert_eq!(encoded[5]["TransitionParameter"]["Base"], 1);
        let restored = import(&exported, &output).unwrap();
        let restored = &restored.tracks[0].clips;
        assert_eq!(restored.iter().map(|clip| clip.transition_style).collect::<Vec<_>>(),
            clips.iter().map(|clip| clip.transition_style).collect::<Vec<_>>());
        assert_eq!(restored.iter().map(|clip| clip.transition).collect::<Vec<_>>(),
            clips.iter().map(|clip| clip.transition).collect::<Vec<_>>());
        assert_eq!(restored[0].transition_fov_keyframes, clips[0].transition_fov_keyframes);
        assert_eq!(restored[0].transition_fit_keyframes, clips[0].transition_fit_keyframes);
        assert_eq!(restored[0].transition_shadow_keyframes, clips[0].transition_shadow_keyframes);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_colorfade_push_slide_and_door_transitions() {
        use crate::document::{TransitionSide, TransitionStyle};
        let transition = |plugin: &str, parameter: Value| json!({
            "$type":"YukkuriMovieMaker.Project.Items.TransitionItem, YukkuriMovieMaker",
            "TransitionType":format!("YukkuriMovieMaker.Transition.{plugin}, YukkuriMovieMaker"),
            "TransitionParameter":parameter
        });
        let mut items = [
            transition("ColorFadeTransitionPlugin", json!({
                "$type":"YukkuriMovieMaker.Transition.ColorFadeTransitionParameter, YukkuriMovieMaker",
                "Color":"#12345678","Hold":35,"EasingType":1,"EasingMode":3
            })),
            transition("PushTransitionPlugin", json!({
                "$type":"YukkuriMovieMaker.Transition.PushTransitionParameter, YukkuriMovieMaker",
                "Angle":{"AnimationType":"なし","Values":[{"Value":-42.5}]},"EasingType":7,"EasingMode":3
            })),
            transition("SlideTransitionPlugin", json!({
                "$type":"YukkuriMovieMaker.Transition.SlideTransitionParameter, YukkuriMovieMaker",
                "Angle":90,"Target":1,"EasingType":2,"EasingMode":2
            })),
            transition("DoubleOpenDoorTransitionPlugin", json!({
                "$type":"YukkuriMovieMaker.Transition.DoubleOpenDoorTransitionParameter, YukkuriMovieMaker",
                "Angle":45,"Target":0,"EasingType":7,"EasingMode":3
            })),
            transition("DoubleSlideDoorTransitionPlugin", json!({
                "$type":"YukkuriMovieMaker.Transition.DoubleSlideDoorTransitionParameter, YukkuriMovieMaker",
                "Angle":-30,"Target":1,"EasingType":4,"EasingMode":1
            })),
        ];
        for (frame, item) in items.iter_mut().enumerate() { item["Frame"] = json!(frame); }
        items[1]["Length"] = json!(30);
        items[1]["KeyFrames"] = json!({"Frames":[10]});
        items[1]["TransitionParameter"]["Angle"] = json!({
            "AnimationType":"直線移動","Values":[{"Value":-42.5},{"Value":0.0},{"Value":42.5}]
        });
        items[1]["BeforeVideoEffects"] = json!([{
            "$type":"YukkuriMovieMaker.Project.Effects.OpacityEffect, YukkuriMovieMaker",
            "Opacity":{"AnimationType":"なし","Values":[{"Value":40.0}]}
        }]);
        items[1]["AfterVideoEffects"] = json!([{
            "$type":"YukkuriMovieMaker.Project.Effects.SharpenEffect, YukkuriMovieMaker",
            "Sharpness":{"AnimationType":"なし","Values":[{"Value":2.0}]}
        }]);
        let (dir, input, output) = fixture(doc(json!(items)), false);
        let project = import(&input, &output).unwrap();
        let clips = &project.tracks[0].clips;
        assert_eq!(clips[0].transition_style, TransitionStyle::ColorFade { color_argb: 0x1234_5678, hold: 35.0 });
        assert_eq!(clips[1].transition_style, TransitionStyle::Push { angle: -42.5 });
        assert_eq!(clips[2].transition_style, TransitionStyle::Slide { angle: 90.0, target: TransitionSide::After });
        assert_eq!(clips[3].transition_style, TransitionStyle::DoubleOpenDoor { angle: 45.0, target: TransitionSide::Before });
        assert_eq!(clips[3].transition, Some(svvm_core::animation::InterpolationMode::Expo(svvm_core::animation::FadeMode::InOut)));
        assert_eq!(clips[4].transition_style, TransitionStyle::DoubleSlideDoor { angle: -30.0, target: TransitionSide::After });
        assert_eq!(clips[4].transition, Some(svvm_core::animation::InterpolationMode::Power(svvm_core::animation::Degree::Cubic, svvm_core::animation::FadeMode::In)));
        assert_eq!(clips[1].transition_angle_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(1, -42.5), (11, 0.0), (31, 42.5)]);
        assert_eq!(clips[1].transition_before_effects.len(), 1);
        assert_eq!(clips[1].transition_after_effects.len(), 1);

        let exported = dir.join("wipe-roundtrip.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        let items = saved["Timelines"][0]["Items"].as_array().unwrap();
        assert_eq!(items[0]["TransitionType"], "YukkuriMovieMaker.Transition.ColorFadeTransitionPlugin, YukkuriMovieMaker");
        assert_eq!(items[0]["TransitionParameter"]["Color"], "#12345678");
        assert_eq!(items[0]["TransitionParameter"]["Hold"], 35.0);
        assert_eq!(items[1]["TransitionParameter"]["Angle"]["Values"][0]["Value"], -42.5);
        assert_eq!(items[2]["TransitionParameter"]["Angle"]["Values"][0]["Value"], 90.0);
        assert_eq!(items[2]["TransitionParameter"]["Target"], 1);
        assert_eq!(items[2]["TransitionParameter"]["EasingType"], 2);
        assert_eq!(items[2]["TransitionParameter"]["EasingMode"], 2);
        assert_eq!(items[3]["TransitionType"], "YukkuriMovieMaker.Transition.DoubleOpenDoorTransitionPlugin, YukkuriMovieMaker");
        assert_eq!(items[3]["TransitionParameter"]["$type"], "YukkuriMovieMaker.Transition.DoubleOpenDoorTransitionParameter, YukkuriMovieMaker");
        assert_eq!(items[3]["TransitionParameter"]["Angle"]["Values"][0]["Value"], 45.0);
        assert_eq!(items[3]["TransitionParameter"]["Target"], 0);
        assert_eq!(items[3]["TransitionParameter"]["EasingType"], 7);
        assert_eq!(items[3]["TransitionParameter"]["EasingMode"], 3);
        assert_eq!(items[4]["TransitionType"], "YukkuriMovieMaker.Transition.DoubleSlideDoorTransitionPlugin, YukkuriMovieMaker");
        assert_eq!(items[4]["TransitionParameter"]["$type"], "YukkuriMovieMaker.Transition.DoubleSlideDoorTransitionParameter, YukkuriMovieMaker");
        assert_eq!(items[4]["TransitionParameter"]["Angle"]["Values"][0]["Value"], -30.0);
        assert_eq!(items[4]["TransitionParameter"]["Target"], 1);
        assert_eq!(items[4]["TransitionParameter"]["EasingType"], 4);
        assert_eq!(items[4]["TransitionParameter"]["EasingMode"], 1);
        assert_eq!(clips[0].transition, Some(svvm_core::animation::InterpolationMode::Linear));
        let restored = import(&exported, &output).unwrap();
        assert_eq!(restored.tracks[0].clips.iter().map(|clip| clip.transition_style).collect::<Vec<_>>(),
            clips.iter().map(|clip| clip.transition_style).collect::<Vec<_>>());
        assert_eq!(restored.tracks[0].clips[1].transition_angle_keyframes, clips[1].transition_angle_keyframes);
        assert_eq!(restored.tracks[0].clips[1].transition_before_effects, clips[1].transition_before_effects);
        assert_eq!(restored.tracks[0].clips[1].transition_after_effects, clips[1].transition_after_effects);

        assert_eq!(items[1]["KeyFrames"]["Frames"], json!([10]));
        assert_eq!(items[1]["TransitionParameter"]["Angle"]["Values"][1]["Value"], 0.0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_and_roundtrips_shrink_rotate_transition() {
        use crate::document::{TransitionSide, TransitionStyle};
        use svvm_core::animation::InterpolationMode;
        let parameter = |extra: Value| {
            let mut parameter = json!({
                "$type":"YukkuriMovieMaker.Transition.ShrinkRotateTransitionParameter, YukkuriMovieMaker"
            });
            for (key, value) in extra.as_object().unwrap() {
                parameter[key] = value.clone();
            }
            parameter
        };
        let transition = |frame, parameter| json!({
            "$type":"YukkuriMovieMaker.Project.Items.TransitionItem, YukkuriMovieMaker",
            "Frame":frame,"Length":30,"Layer":0,
            "TransitionType":"YukkuriMovieMaker.Transition.ShrinkRotateTransitionPlugin, YukkuriMovieMaker",
            "TransitionParameter":parameter
        });
        let mut animated = transition(0, parameter(json!({
            "Angle":{"AnimationType":"直線移動","Values":[{"Value":10.0},{"Value":20.0},{"Value":30.0}]},
            "FadeStart":{"AnimationType":"直線移動","Values":[{"Value":0.0},{"Value":50.0},{"Value":100.0}]},
            "Target":1
        })));
        animated["KeyFrames"] = json!({"Frames":[10]});
        let omitted = transition(30, parameter(json!({})));
        let mut static_zero = transition(60, parameter(json!({
            "Angle":{"AnimationType":"なし","Values":[{"Value":0.0}]}
        })));
        static_zero["Length"] = json!(30);
        let source = doc(json!([animated, omitted, static_zero]));
        let (dir, input, output) = fixture(source, false);
        let project = import(&input, &output).unwrap();
        let clips = &project.tracks[0].clips;
        assert_eq!(clips[0].transition_style, TransitionStyle::ShrinkRotate {
            angle: 10.0, fade_start: 0.0, target: TransitionSide::After,
        });
        assert_eq!(clips[0].transition, Some(InterpolationMode::SineInOut));
        assert_eq!(clips[0].transition_angle_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(0, 10.0), (10, 20.0), (30, 30.0)]);
        assert_eq!(clips[0].transition_fade_start_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(0, 0.0), (10, 50.0), (30, 100.0)]);
        assert_eq!(clips[1].transition_style, TransitionStyle::ShrinkRotate {
            angle: 360.0, fade_start: 50.0, target: TransitionSide::Before,
        });
        assert_eq!(clips[1].transition, Some(InterpolationMode::SineInOut));
        assert_eq!(clips[2].transition_style, TransitionStyle::ShrinkRotate {
            angle: 0.0, fade_start: 50.0, target: TransitionSide::Before,
        });

        let exported = dir.join("shrink-rotate-roundtrip.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        let items = saved["Timelines"][0]["Items"].as_array().unwrap();
        assert_eq!(items[0]["TransitionType"], "YukkuriMovieMaker.Transition.ShrinkRotateTransitionPlugin, YukkuriMovieMaker");
        assert_eq!(items[0]["TransitionParameter"]["$type"], "YukkuriMovieMaker.Transition.ShrinkRotateTransitionParameter, YukkuriMovieMaker");
        assert_eq!(items[0]["KeyFrames"]["Frames"], json!([10]));
        assert_eq!(items[0]["TransitionParameter"]["Angle"]["Values"][1]["Value"], 20.0);
        assert_eq!(items[0]["TransitionParameter"]["FadeStart"]["Values"][1]["Value"], 50.0);
        assert_eq!(items[0]["TransitionParameter"]["Target"], 1);
        assert_eq!(items[0]["TransitionParameter"]["EasingType"], 2);
        assert_eq!(items[0]["TransitionParameter"]["EasingMode"], 3);
        assert!(items[1]["TransitionParameter"].get("Angle").is_none());
        assert!(items[1]["TransitionParameter"].get("FadeStart").is_none());
        assert_eq!(items[2]["TransitionParameter"]["Angle"]["Values"][0]["Value"], 0.0);
        let restored = import(&exported, &output).unwrap();
        let restored = &restored.tracks[0].clips;
        assert_eq!(restored.iter().map(|clip| clip.transition_style).collect::<Vec<_>>(),
            clips.iter().map(|clip| clip.transition_style).collect::<Vec<_>>());
        assert_eq!(restored[0].transition_angle_keyframes, clips[0].transition_angle_keyframes);
        assert_eq!(restored[0].transition_fade_start_keyframes, clips[0].transition_fade_start_keyframes);
        assert_eq!(restored[0].transition, clips[0].transition);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_and_roundtrips_slice_transition_channels_and_defaults() {
        use crate::document::{SliceDirection, SliceStart, TransitionSide, TransitionStyle};
        use svvm_core::animation::InterpolationMode;
        let parameter = json!({
            "$type":"YukkuriMovieMaker.Transition.SliceTransitionParameter, YukkuriMovieMaker",
            "Angle":{"AnimationType":"直線移動","Values":[{"Value":10.0},{"Value":20.0},{"Value":30.0}]},
            "Slices":{"AnimationType":"直線移動","Values":[{"Value":4.0},{"Value":6.0},{"Value":8.0}]},
            "Shift":{"AnimationType":"直線移動","Values":[{"Value":0.0},{"Value":50.0},{"Value":100.0}]},
            "Start":3,"Direction":0,"Target":1
        });
        let transition = |frame, parameter| json!({
            "$type":"YukkuriMovieMaker.Project.Items.TransitionItem, YukkuriMovieMaker",
            "Frame":frame,"Length":30,"Layer":0,
            "TransitionType":"YukkuriMovieMaker.Transition.SliceTransitionPlugin, YukkuriMovieMaker",
            "TransitionParameter":parameter
        });
        let mut animated = transition(0, parameter);
        animated["KeyFrames"] = json!({"Frames":[10]});
        let omitted = transition(30, json!({
            "$type":"YukkuriMovieMaker.Transition.SliceTransitionParameter, YukkuriMovieMaker"
        }));
        let mut defaults = transition(60, json!({
            "$type":"YukkuriMovieMaker.Transition.SliceTransitionParameter, YukkuriMovieMaker"
        }));
        defaults["TransitionParameter"]["Direction"] = json!(0);
        let (dir, input, output) = fixture(doc(json!([animated, omitted, defaults])), false);
        let project = import(&input, &output).unwrap();
        let clips = &project.tracks[0].clips;
        assert_eq!(clips[0].transition_style, TransitionStyle::Slice {
            angle:10.0, slices:4.0, shift:0.0, target:TransitionSide::After,
            start:SliceStart::Outside, direction:SliceDirection::Up,
        });
        assert_eq!(clips[0].transition, Some(InterpolationMode::Expo(svvm_core::animation::FadeMode::InOut)));
        assert_eq!(clips[0].transition_angle_keyframes.iter().map(|key| (key.frame,key.value)).collect::<Vec<_>>(),
            [(0,10.0),(10,20.0),(30,30.0)]);
        assert_eq!(clips[0].transition_slices_keyframes.iter().map(|key| (key.frame,key.value)).collect::<Vec<_>>(),
            [(0,4.0),(10,6.0),(30,8.0)]);
        assert_eq!(clips[0].transition_shift_keyframes.iter().map(|key| (key.frame,key.value)).collect::<Vec<_>>(),
            [(0,0.0),(10,50.0),(30,100.0)]);
        assert_eq!(clips[1].transition_style, TransitionStyle::Slice {
            angle:0.0,slices:6.0,shift:0.0,target:TransitionSide::Before,
            start:SliceStart::Left,direction:SliceDirection::Alternating,
        });
        assert_eq!(clips[2].transition_style, TransitionStyle::Slice {
            angle:0.0,slices:6.0,shift:0.0,target:TransitionSide::Before,
            start:SliceStart::Left,direction:SliceDirection::Up,
        });
        let report = inspect_value(&doc(json!([animated.clone()]))).unwrap();
        assert!(report["unsupported_items"].as_array().unwrap().is_empty());

        let exported = dir.join("slice-roundtrip.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        let items = saved["Timelines"][0]["Items"].as_array().unwrap();
        let parameter = &items[0]["TransitionParameter"];
        assert_eq!(items[0]["TransitionType"], "YukkuriMovieMaker.Transition.SliceTransitionPlugin, YukkuriMovieMaker");
        assert_eq!(parameter["$type"], "YukkuriMovieMaker.Transition.SliceTransitionParameter, YukkuriMovieMaker");
        assert_eq!(items[0]["KeyFrames"]["Frames"], json!([10]));
        assert_eq!(parameter["Angle"]["Values"][1]["Value"],20.0);
        assert_eq!(parameter["Slices"]["Values"][1]["Value"],6.0);
        assert_eq!(parameter["Shift"]["Values"][1]["Value"],50.0);
        assert_eq!(parameter["Start"],3);
        assert_eq!(parameter["Direction"],0);
        assert_eq!(parameter["Target"],1);
        let restored = import(&exported, &output).unwrap();
        assert_eq!(restored.tracks[0].clips.iter().map(|clip| clip.transition_style).collect::<Vec<_>>(),
            clips.iter().map(|clip| clip.transition_style).collect::<Vec<_>>());
        assert_eq!(restored.tracks[0].clips[0].transition_angle_keyframes, clips[0].transition_angle_keyframes);
        assert_eq!(restored.tracks[0].clips[0].transition_slices_keyframes, clips[0].transition_slices_keyframes);
        assert_eq!(restored.tracks[0].clips[0].transition_shift_keyframes, clips[0].transition_shift_keyframes);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_slice_transition_channel_ranges() {
        for (channel, value) in [("Slices", 0.0), ("Slices", 101.0), ("Shift", -1.0), ("Shift", 100_001.0)] {
            let source = doc(json!([{
                "$type":"YukkuriMovieMaker.Project.Items.TransitionItem, YukkuriMovieMaker",
                "TransitionType":"YukkuriMovieMaker.Transition.SliceTransitionPlugin, YukkuriMovieMaker",
                "TransitionParameter":{
                    "$type":"YukkuriMovieMaker.Transition.SliceTransitionParameter, YukkuriMovieMaker",
                    (channel):value
                }
            }]));
            let (dir, input, output) = fixture(source, false);
            let error = import(&input, &output).unwrap_err();
            assert!(error.contains(channel), "{error}");
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn rejects_slice_transition_animation_ranges() {
        let source = doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.TransitionItem, YukkuriMovieMaker",
            "TransitionType":"YukkuriMovieMaker.Transition.SliceTransitionPlugin, YukkuriMovieMaker",
            "TransitionParameter":{
                "$type":"YukkuriMovieMaker.Transition.SliceTransitionParameter, YukkuriMovieMaker",
                "Slices":{"AnimationType":"直線移動","Values":[{"Value":6.0},{"Value":101.0}]}
            }
        }]));
        let (dir, input, output) = fixture(source, false);
        let error = import(&input, &output).unwrap_err();
        assert!(error.contains("Slices"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_shrink_rotate_fade_start_out_of_range() {
        let source = doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.TransitionItem, YukkuriMovieMaker",
            "TransitionType":"YukkuriMovieMaker.Transition.ShrinkRotateTransitionPlugin, YukkuriMovieMaker",
            "TransitionParameter":{
                "$type":"YukkuriMovieMaker.Transition.ShrinkRotateTransitionParameter, YukkuriMovieMaker",
                "FadeStart":101
            }
        }]));
        let (dir, input, output) = fixture(source, false);
        let error = import(&input, &output).unwrap_err();
        assert!(error.contains("FadeStart must be between 0 and 100"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_acceleration_transition_easing() {
        assert_eq!(decode_easing_type(Some(&json!("Acceleration")), "test").unwrap(), "Acceleration");
    }

    #[test]
    fn rejects_unsupported_transition_types_parameters_easings_and_effects() {
        let valid = json!({
            "$type":"YukkuriMovieMaker.Project.Items.TransitionItem, YukkuriMovieMaker",
            "TransitionType":"YukkuriMovieMaker.Transition.FadeTransitionPlugin, YukkuriMovieMaker",
            "TransitionParameter":{
                "$type":"YukkuriMovieMaker.Transition.FadeTransitionParameter, YukkuriMovieMaker",
                "EasingType":7,"EasingMode":3
            }
        });
        let mut other_type = valid.clone();
        other_type["TransitionType"] = json!("YukkuriMovieMaker.Transition.PushTransitionPlugin, YukkuriMovieMaker");
        let mut other_parameter = valid.clone();
        other_parameter["TransitionParameter"]["$type"] = json!("YukkuriMovieMaker.Transition.PushTransitionParameter, YukkuriMovieMaker");
        let mut mismatched_door = valid.clone();
        mismatched_door["TransitionType"] = json!("YukkuriMovieMaker.Transition.DoubleSlideDoorTransitionPlugin, YukkuriMovieMaker");
        mismatched_door["TransitionParameter"]["$type"] = json!("YukkuriMovieMaker.Transition.DoubleOpenDoorTransitionParameter, YukkuriMovieMaker");
        let mut effect = valid.clone();
        effect["BeforeVideoEffects"] = json!([{"$type":"YukkuriMovieMaker.Project.Effects.BlurEffect, YukkuriMovieMaker"}]);
        for item in [other_type, other_parameter, mismatched_door, effect] {
            assert!(import_value(&doc(json!([item])), Path::new("edit.ymmp"), Path::new("out.svvm")).is_err());
        }
    }

    #[test]
    fn preserves_item_markers_without_promoting_static_properties_to_animation() {
        let source = doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Frame":12,"Length":30,"Text":"Static markers","KeyFrames":{"Frames":[5,20]},"X":32.0
        }]));
        let (dir, path, output) = fixture(source, false);
        let project = import(&path, &output).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!(clip.shared_keyframes, [17, 32]);
        assert!(clip.position_x_keyframes.is_empty());
        let exported = dir.join("roundtrip.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        assert_eq!(saved["Timelines"][0]["Items"][0]["KeyFrames"]["Frames"], json!([5, 20]));
        let restored = import(&exported, &output).unwrap();
        let clip = &restored.tracks[0].clips[0];
        assert_eq!(clip.shared_keyframes, [17, 32]);
        assert!(clip.position_x_keyframes.is_empty());
        assert_eq!(clip.position_x, 32.0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn transform_limits_are_not_slider_limits() {
        let import = |x, zoom| import_value(&doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Length":30,"Text":"Large","X":x,"Y":-100000,
            "Zoom":{"AnimationType":1,"Values":[{"Value":300},{"Value":zoom}]}
        }])), Path::new("large.ymmp"), Path::new("large.json"));
        let project = import(100000, 100000).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!((clip.position_x, clip.position_y, clip.scale), (100000., -100000., 300.));
        assert_eq!(clip.scale_keyframes[1].value, 100000.);
        assert!(import(-100001, 100).is_err());
        assert!(import(0, 100001).is_err());
        assert!(import(0, -1).is_err());
    }

    #[test]
    fn imports_source_shaped_transform_animations() {
        let item = json!({
            "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Frame":12,"Length":30,"Text":"Animated",
            "KeyFrames":{"Frames":[5,20]},
            "Zoom":{"AnimationType":1,"Values":[{"Value":100.0},{"Value":125.0},{"Value":80.0},{"Value":110.0}]},
            "Y":{"AnimationType":"直線移動","Values":[{"Value":-10.0},{"Value":0.0},{"Value":20.0},{"Value":30.0}]},
            "X":{"AnimationType":"直線移動","Values":[{"Value":2.0},{"Value":12.0},{"Value":22.0},{"Value":32.0}]},
            "Rotation":{"AnimationType":"直線移動","Values":[{"Value":-45.0},{"Value":0.0},{"Value":45.0},{"Value":90.0}]},
            "Opacity":{"AnimationType":3,"Values":[{"Value":100.0},{"Value":75.0},{"Value":50.0},{"Value":25.0}]},
            "FadeIn":{"Values":[{"Frame":0,"Value":0.75}]},
            "FadeOut":{"Values":[{"Frame":0,"Value":1.25}]}
        });
        let project = import_value(&doc(json!([item, {
            "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker","Frame":42,"Text":"Static","Rotation":30.0
        }])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!(clip.fade.in_seconds, 0.75);
        assert_eq!(clip.fade.out_seconds, 1.25);
        assert_eq!((clip.scale, clip.position_x, clip.rotation, clip.opacity), (100.0, 2.0, -45.0, 100.0));
        assert_eq!(clip.position_y, -10.0);
        assert_eq!(clip.position_y_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(12, -10.0), (17, 0.0), (32, 20.0), (42, 30.0)]);
        assert_eq!(clip.rotation_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(12, -45.0), (17, 0.0), (32, 45.0), (42, 90.0)]);
        assert_eq!(project.tracks[0].clips[1].rotation, 30.0);
        assert_eq!(clip.scale_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(12, 100.0), (17, 125.0), (32, 80.0), (42, 110.0)]);
        assert_eq!(clip.position_x_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(12, 2.0), (17, 12.0), (32, 22.0), (42, 32.0)]);
        assert_eq!(clip.opacity_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(12, 100.0), (17, 75.0), (32, 50.0), (42, 25.0)]);
    }

    #[test]
    fn imports_supported_effects_in_order_with_settings() {
        let (dir, input, output) = fixture(doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.ImageItem, YukkuriMovieMaker",
            "FilePath":"still.png",
            "VideoEffects":[
                {"$type":"YukkuriMovieMaker.Project.Effects.CropEffect, YukkuriMovieMaker",
                 "Left":{"AnimationType":"なし","Values":[{"Value":17.25}],"Span":0},
                 "Bottom":{"AnimationType":"なし","Values":[{"Value":8.5}],"Span":0}},
                {"$type":"YukkuriMovieMaker.Project.Effects.GammaCorrectionEffect, YukkuriMovieMaker",
                 "Gamma":{"AnimationType":"なし","Values":[{"Value":1.7}],"Span":0},
                 "Red":{"AnimationType":"なし","Values":[{"Value":0.8}],"Span":0}},
                {"$type":"YukkuriMovieMaker.Project.Effects.SharpenEffect, YukkuriMovieMaker",
                 "Sharpness":{"AnimationType":"なし","Values":[{"Value":2.5}],"Span":0},
                 "Threshold":{"AnimationType":"なし","Values":[{"Value":12.0}],"Span":0}}
            ]
        }])), true);
        let project = import(&input, &output).unwrap();
        assert_eq!(project.tracks[0].clips[0].effects, [
            crate::document::ClipEffect::Crop { left: 17.25, right: 0., top: 0., bottom: 8.5, center: true },
            crate::document::ClipEffect::Gamma { gamma: 1.7, red: 0.8, green: 1.0, blue: 1.0 },
            crate::document::ClipEffect::Sharpen { sharpness: 2.5, threshold: 12.0 },
        ]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_layer_settings_and_preserves_sparse_scene_local_indices() {
        let text_type = "YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker";
        let mut source = doc(json!([{"$type":text_type,"Text":"main","Layer":3}]));
        source["Timelines"][0]["LayerSettings"] = json!({"Items":[
            {"Layer":5,"Label":"","Color":"#00010203","IsHidden":true,"Volume":0},
            {"Layer":3,"Label":null,"Color":"#80AABBCC","IsHidden":null,"Volume":12.5}
        ]});
        source["Timelines"].as_array_mut().unwrap().push(json!({
            "ID":"00000000-0000-0000-0000-000000000002","Name":"Nested",
            "VideoInfo":{"Width":1280,"Height":720,"FPS":24},
            "LayerSettings":{"Items":[{"Layer":2,"Label":"Nested layer","Volume":10000}]},
            "Items":[{"$type":text_type,"Text":"nested","Layer":0}]
        }));
        let project = import_value(&source, Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        assert_eq!(project.tracks.len(), 6);
        assert_eq!((project.tracks[0].color_argb, project.tracks[0].volume), (DEFAULT_TRACK_COLOR, 100.0));
        assert!(matches!(project.tracks[0].kind, TrackKind::Mixed));
        assert!(matches!(project.tracks[3].kind, TrackKind::Text));
        assert!(project.tracks[3].name.is_empty());
        assert_eq!((project.tracks[3].color_argb, project.tracks[3].volume), (0x80aa_bbcc, 12.5));
        assert_eq!((project.tracks[5].color_argb, project.tracks[5].volume), (0x0001_0203, 0.0));
        assert_eq!(project.additional_scenes[0].tracks[2].volume, 10_000.0);
        assert_eq!(project.tracks[5].name, "");
        assert!(!project.tracks[5].visible);
        let nested = &project.additional_scenes[0];
        assert_eq!(nested.tracks.len(), 3);
        assert_eq!(nested.tracks[0].clips[0].name, "nested");
        assert!(matches!(nested.tracks[1].kind, TrackKind::Mixed));
        assert_eq!(nested.tracks[2].name, "Nested layer");
    }

    #[test]
    fn rejects_invalid_layer_settings_and_out_of_range_clip_layers() {
        let base = doc(json!([]));
        let read = |settings: Value| {
            let mut value = base.clone();
            value["Timelines"][0]["LayerSettings"] = settings;
            import_value(&value, Path::new("edit.ymmp"), Path::new("out.svvm"))
        };
        assert!(read(Value::Null).is_ok());
        for settings in [
            json!({"Items":[{"Layer":0},{"Layer":0}]}),
            json!({"Items":[{"Layer":1000}]}),
            json!({"Items":[{"Layer":0,"Color":true}]}),
            json!({"Items":[{"Layer":0,"Volume":"50"}]}),
            json!({"Items":[{"Layer":0,"Volume":-0.1}]}),
            json!({"Items":[{"Layer":0,"Volume":10000.1}]}),
            json!({"Items":[{"Layer":0,"Extra":true}]}),
            json!({"Items":[{"Layer":0.5}]}),
            json!([]),
            json!({"Items":{}}),
        ] {
            assert!(read(settings).is_err());
        }
        let invalid_clip = doc(json!([{"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Text":"bad","Layer":1000}]));
        assert!(import_value(&invalid_clip, Path::new("edit.ymmp"), Path::new("out.svvm"))
            .unwrap_err().contains("Layer must be an integer from 0 to 999"));
    }

    #[test]
    fn resolves_moved_windows_project_media_and_portable_paths() {
        let dir = std::env::temp_dir().join(format!("svvm-ymmp-path-{}", SystemTime::now()
            .duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(dir.join("素材")).unwrap();
        let media = dir.join("素材/still.png");
        fs::write(&media, b"fixture").unwrap();

        let resolved = resolve_media(
            &dir,
            r"C:\old\project\素材\still.png",
            Some(r"C:\old\project\edit.ymmp"),
            Path::new("edit.ymmp"),
            Path::new(""),
            false,
        ).unwrap();
        assert_eq!(resolved, media.canonicalize().unwrap());
        assert_eq!(resolve_media(&dir, "c:/素材/still.png", Some(r"C:\edit.ymmp"),
            Path::new("edit.ymmp"), Path::new(""), false).unwrap(), resolved);
        for path in ["C:/old/project2/素材/still.png", "C:/old/project/../素材/still.png", "D:/old/project/素材/still.png"] {
            assert!(resolve_media(&dir, path, Some("C:/old/project/edit.ymmp"),
                Path::new("edit.ymmp"), Path::new(""), false).is_err());
        }

        let portable = format!("{}素材\\still.png", crate::ymmp_export::PORTABLE_ROOT);
        assert_eq!(
            resolve_media(&dir, &portable, None, Path::new("edit.ymmp"), Path::new(""), false).unwrap(),
            media.canonicalize().unwrap(),
        );
        assert!(resolve_media(
            &dir,
            r"C:\old\outside\still.png",
            Some(r"C:\old\project\edit.ymmp"),
            Path::new("edit.ymmp"),
            Path::new(""),
            false,
        ).is_err());
        assert!(resolve_media(&dir, "../still.png", None, Path::new("edit.ymmp"), Path::new(""), false).is_err());
        fs::remove_dir_all(dir).unwrap();

        let mut moved_doc = doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.ImageItem, YukkuriMovieMaker",
            "Layer":0,"FilePath":r"C:\old\project\素材\still.png"
        }]));
        moved_doc["FilePath"] = json!(r"C:\old\project\edit.ymmp");
        let (dir, input, output) = fixture(moved_doc, false);
        fs::create_dir_all(dir.join("素材")).unwrap();
        fs::write(dir.join("素材/still.png"), b"fixture").unwrap();
        let project = import(&input, &output).unwrap();
        assert_eq!(
            project.tracks[0].clips[0].source.as_deref(),
            Some(dir.join("素材/still.png").canonicalize().unwrap().to_str().unwrap()),
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_static_text_and_project_relative_image() {
        let (dir, input, output) = fixture(doc(json!([
            {"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker","Layer":1,"Frame":12,"Length":45,"Text":"Hello","X":{"Values":[{"Frame":0,"Value":25.0}]},"Zoom":{"Values":[{"Frame":0,"Value":125.0}]},"Opacity":{"Values":[{"Frame":0,"Value":80.0}] }},
            {"$type":"YukkuriMovieMaker.Project.Items.ImageItem, YukkuriMovieMaker","Layer":2,"Frame":0,"Length":60,"FilePath":"素材\\still.png"}
        ])), true);
        let media = dir.join("素材/still.png");
        fs::create_dir(media.parent().unwrap()).unwrap();
        fs::rename(dir.join("still.png"), &media).unwrap();
        let project = import(&input, &output).unwrap();
        assert_eq!((project.width, project.height, project.frame_rate_num), (1920, 1080, 30));
        let text = &project.tracks[1].clips[0];
        assert_eq!((text.start_frame, text.duration_frames, text.scale, text.position_x, text.opacity),
            (12, 45, 125.0, 25.0, 80.0));
        assert_eq!(text.name, "Hello");
        let image = &project.tracks[2].clips[0];
        assert_eq!(image.name, "still.png");
        assert_eq!(image.source.as_deref(), Some(media.canonicalize().unwrap().to_str().unwrap()));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn roundtrips_text_font_color_and_rejects_invalid_values() {
        let (dir, _input, output) = fixture(doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
            "Layer":0,"Text":"colored","FontColor":{"A":128,"R":17,"G":34,"B":51}
        }])), false);
        let project = import_value(
            &doc(json!([{
                "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
                "Layer":0,"Text":"colored","FontColor":{"A":128,"R":17,"G":34,"B":51}
            }])),
            &dir.join("edit.ymmp"),
            &output,
        ).unwrap();
        let style = project.tracks[0].clips[0].text_style.as_ref().unwrap();
        assert_eq!((style.fill, style.fill_alpha), (0x112233, 128));
        let exported = dir.join("roundtrip.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        assert_eq!(saved["Timelines"][0]["Items"][0]["FontColor"], "#80112233");
        let roundtrip = import(&exported, &output).unwrap();
        let style = roundtrip.tracks[0].clips[0].text_style.as_ref().unwrap();
        assert_eq!((style.fill, style.fill_alpha), (0x112233, 128));

        for color in [Value::Null, json!("#xyz")] {
            let invalid = doc(json!([{
                "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
                "Layer":0,"Text":"bad","FontColor":color
            }]));
            assert!(import_value(&invalid, &dir.join("edit.ymmp"), &output)
                .unwrap_err().contains("invalid FontColor"));
        }
        let default = import_value(
            &doc(json!([{
                "$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker",
                "Layer":0,"Text":"default"
            }])),
            &dir.join("edit.ymmp"),
            &output,
        ).unwrap();
        let style = default.tracks[0].clips[0].text_style.as_ref().unwrap();
        assert_eq!((style.fill, style.fill_alpha), (0xffffff, 255));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_multiple_timelines_in_original_order_and_keeps_each_settings() {
        let mut multi = doc(json!([{"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker","Text":"root","Layer":2}]));
        multi["Timelines"][0]["Name"] = json!("Opening");
        multi["Timelines"].as_array_mut().unwrap().push(json!({
            "ID":"00000000-0000-0000-0000-000000000002",
            "Name":"Closing","VideoInfo":{"Width":1280,"Height":720,"FPS":24},
            "Items":[{"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker","Text":"end","Layer":3}]
        }));
        let (dir, input, output) = fixture(multi, false);
        let project = import(&input, &output).unwrap();
        assert_eq!(project.title, "Opening");
        assert_eq!(project.additional_scenes[0].title, "Closing");
        assert_eq!((project.width, project.height, project.frame_rate_num), (1920, 1080, 30));
        assert_eq!((project.additional_scenes[0].width, project.additional_scenes[0].height,
            project.additional_scenes[0].frame_rate_num), (1280, 720, 24));
        assert_eq!(project.additional_scenes[0].tracks[3].clips[0].name, "end");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_sceneitem_by_id_and_keeps_transparent_or_colored_backgrounds() {
        let mut value = doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.SceneItem, YukkuriMovieMaker",
            "SceneId":"00000000-0000-0000-0000-000000000002","Frame":9,"Length":30,"Layer":1,
            "Volume":{"Values":[{"Frame":0,"Value":75.0}]},
            "Pan":{"Values":[{"Frame":0,"Value":-12.5}]},
            "AudioEffects":[
                {"$type":"YukkuriMovieMaker.Project.Effects.Audio.VolumeEffect, YukkuriMovieMaker",
                 "Volume":{"Values":[{"Value":125.0}]}},
                {"$type":"YukkuriMovieMaker.Project.Effects.Audio.PanEffect, YukkuriMovieMaker",
                 "Pan":{"Values":[{"Value":40.0}]}}
            ]
        }]));
        value["Timelines"][0]["VideoInfo"]["BackgroundColor"] = json!("#FF102030");
        value["Timelines"].as_array_mut().unwrap().push(json!({
            "ID":"00000000-0000-0000-0000-000000000002","Name":"Nested",
            "VideoInfo":{"Width":1280,"Height":720,"FPS":24},
            "Items":[]
        }));
        assert_eq!(inspect_value(&value).unwrap()["scenes"][0]["supported_effect_count"], 2);
        let (dir, input, output) = fixture(value, false);
        let project = import(&input, &output).unwrap();
        let clip = &project.tracks[1].clips[0];
        assert_eq!(clip.scene_ref, Some(1));
        assert_eq!(clip.source, None);
        assert!(matches!(clip.kind, ClipKind::Video));
        assert_eq!(clip.sound, ClipAudio { volume: 75.0, pan: -12.5 });
        assert_eq!(clip.effects, [
            crate::document::ClipEffect::Volume { percent: 125.0 },
            crate::document::ClipEffect::Pan { amount: 0.4 },
        ]);
        assert_eq!(project.background_argb, 0xff10_2030);
        assert_eq!(project.additional_scenes[0].background_argb, 0);
        fs::remove_dir_all(dir).unwrap();

        let mut legacy = doc(json!([]));
        legacy["Timelines"][0]["VideoInfo"]["BackgroundColor"] = json!({"A":128,"R":0,"G":255,"B":17});
        let read = |value: &Value| import_value(value, Path::new("edit.ymmp"), Path::new("out.svvm"));
        assert_eq!(read(&legacy).unwrap().background_argb, 0x8000_ff11);
        legacy["Timelines"][0]["VideoInfo"]["BackgroundColor"] = json!("#+0010203");
        assert!(read(&legacy).unwrap_err().contains("invalid BackgroundColor"));
    }

    #[test]
    fn imports_frame_aligned_scene_content_offset_and_rejects_subframe_video_offset() {
        let mut value = doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.SceneItem, YukkuriMovieMaker",
            "SceneId":"00000000-0000-0000-0000-000000000002",
            "ContentOffset":"00:00:00.0333333","Layer":1
        }]));
        value["Timelines"].as_array_mut().unwrap().push(json!({
            "ID":"00000000-0000-0000-0000-000000000002","Name":"Nested",
            "VideoInfo":{"Width":1280,"Height":720,"FPS":24},"Items":[]
        }));
        let project = import_value(&value, Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        assert_eq!(project.tracks[1].clips[0].source_start_frame, 1);

        let (dir, input, output) = fixture(doc(json!([{
            "$type":"YukkuriMovieMaker.Project.Items.VideoItem, YukkuriMovieMaker",
            "FilePath":"still.png","ContentOffset":"00:00:00.0166667"
        }])), true);
        assert!(import(&input, &output).unwrap_err().contains("not aligned to a timeline frame"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_nonzero_image_and_text_content_offsets() {
        for kind in ["ImageItem", "TextItem"] {
            let item = if kind == "TextItem" {
                json!({"$type":format!("YukkuriMovieMaker.Project.Items.{kind}, YukkuriMovieMaker"),"Text":"text","ContentOffset":"00:00:00.0333333"})
            } else {
                json!({"$type":format!("YukkuriMovieMaker.Project.Items.{kind}, YukkuriMovieMaker"),"FilePath":"still.png","ContentOffset":"00:00:00.0333333"})
            };
            let value = doc(json!([item]));
            assert!(import_value(&value, Path::new("edit.ymmp"), Path::new("out.svvm"))
                .unwrap_err().contains("nonzero ContentOffset"));
        }
    }
    #[test]
    fn rejects_unsupported_content_in_later_timeline() {
        let mut multi = doc(json!([]));
        multi["Timelines"].as_array_mut().unwrap().push(json!({
            "ID":"00000000-0000-0000-0000-000000000004",
            "Name":"Bad","VideoInfo":{"Width":1920,"Height":1080,"FPS":60},
            "Items":[{"$type":"YukkuriMovieMaker.Project.Items.SceneItem, YukkuriMovieMaker","SceneId":"missing"}]
        }));
        let (dir, input, output) = fixture(multi, false);
        assert!(import(&input, &output).unwrap_err().contains("SceneId references a missing"));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn refuses_unsupported_settings_and_missing_media() {
        let effects = doc(json!([
            {"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker","Text":"x","VideoEffects":[{"$type":"SomeEffect"}]}
        ]));
        let (dir, input, output) = fixture(effects, false);
        assert!(import(&input, &output).unwrap_err().contains("VideoEffects"));
        let animated = doc(json!([{"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker","Text":"x","X":{"Values":[{"Frame":0,"Value":0.0},{"Frame":20,"Value":10.0}]}}]));
        assert!(import_value(&animated, &input, &output).unwrap_err().contains("nonzero-frame Values without a supported AnimationType"));
        let mut multi = doc(json!([]));
        multi["Timelines"].as_array_mut().unwrap().push(json!({"ID":"00000000-0000-0000-0000-000000000005","Items":[]}));
        assert!(import_value(&multi, &input, &output).unwrap_err().contains("VideoInfo"));
        let missing = doc(json!([
            {"$type":"YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker","FilePath":"missing.wav"}
        ]));
        assert!(import_value(&missing, &input, &output).unwrap_err().contains("missing or ambiguous"));
        fs::remove_dir_all(dir).unwrap();
    }


    #[test]
    fn imports_group_memberships_across_layers_and_rejects_malformed_values() {
        let text_type = "YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker";
        let project = import_value(&doc(json!([
            {"$type":text_type,"Text":"negative","Layer":0,"Group":-23},
            {"$type":text_type,"Text":"same group","Layer":1,"Group":-23},
            {"$type":text_type,"Text":"positive","Layer":2,"Group":7},
            {"$type":text_type,"Text":"zero","Layer":3,"Group":0},
            {"$type":text_type,"Text":"missing","Layer":4}
        ])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        let groups: Vec<_> = project.tracks.iter()
            .map(|track| track.clips[0].group_id).collect();
        assert_eq!(groups[0], groups[1]);
        assert_ne!(groups[0], groups[2]);
        assert!(groups[0].is_some_and(|group| group > 0));
        assert!(groups[2].is_some_and(|group| group > 0));
        assert_eq!(&groups[3..], &[None, None]);

        for invalid in [json!(null), json!("1"), json!(2147483648_i64), json!(-2147483649_i64)] {
            let item = json!({"$type":text_type,"Text":"invalid","Group":invalid});
            assert!(import_value(&doc(json!([item])), Path::new("edit.ymmp"), Path::new("out.svvm"))
                .unwrap_err().contains("invalid Group"));
        }
    }

    #[test]
    fn imports_nullable_clip_details_and_rejects_wrong_types() {
        let text_type = "YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker";
        let project = import_value(&doc(json!([
            {"$type":text_type,"Text":"hidden","IsHidden":true,"IsAlwaysOnTop":true,"Remark":"first\nsecond"},
            {"$type":text_type,"Text":"nulls","IsHidden":null,"IsAlwaysOnTop":null,"Remark":null},
            {"$type":text_type,"Text":"absent"}
        ])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        let clips = &project.tracks[0].clips;
        assert!(clips[0].hidden);
        assert!(clips[0].always_on_top);
        assert_eq!(clips[0].remark, "first\nsecond");
        assert!(!clips[1].hidden);
        assert!(!clips[1].always_on_top);
        assert_eq!(clips[1].remark, "");
        assert!(!clips[2].hidden);
        assert!(!clips[2].always_on_top);
        assert_eq!(clips[2].remark, "");

        for (field, invalid) in [("IsHidden", json!("true")), ("Remark", json!(1))] {
            let mut item = json!({"$type":text_type,"Text":"x"});
            item[field] = invalid;
            assert!(import_value(&doc(json!([item])), Path::new("edit.ymmp"), Path::new("out.svvm"))
                .unwrap_err().contains(&format!("invalid {field}")));
        }

    }
    #[test]
    fn imports_clipping_and_rejects_unsupported_layer_controls() {
        let text_type = "YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker";
        let mut source = doc(json!([
            {"$type":text_type,"Text":"clipped","IsClippingWithObjectAbove":true},
            {"$type":text_type,"Text":"normal","IsClippingWithObjectAbove":false}
        ]));
        let project = import_value(&source, Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        assert!(project.tracks[0].clips[0].clipping);
        assert!(!project.tracks[0].clips[1].clipping);

        for value in [json!(null), json!(false)] {
            source["Timelines"][0]["Items"][0]["IsClippingWithObjectAbove"] = value;
            assert!(!import_value(&source, Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap()
                .tracks[0].clips[0].clipping);
        }
        source["Timelines"][0]["Items"][0]["IsClippingWithObjectAbove"] = json!("true");
        assert!(import_value(&source, Path::new("edit.ymmp"), Path::new("out.svvm"))
            .unwrap_err().contains("invalid IsClippingWithObjectAbove"));

        for (value, expected) in [(json!(3), crate::blend::Blend::Multiply), (json!("Screen"), crate::blend::Blend::Screen)] {
            let item = json!({"$type":text_type,"Text":"blend","Blend":value});
            let project = import_value(&doc(json!([item])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
            assert_eq!(project.tracks[0].clips[0].blend, expected);
        }
        let unknown = json!({"$type":text_type,"Text":"unknown","Blend":"UnknownBlend"});
        assert!(import_value(&doc(json!([unknown])), Path::new("edit.ymmp"), Path::new("out.svvm"))
            .unwrap_err().contains("unsupported Blend"));
        for ordered in [false, true] {
            let item = json!({"$type":text_type,"Text":"depth","IsZOrderEnabled":ordered,
                "Z":{"AnimationType":"なし","Values":[{"Value":-42.5}]}});
            let project = import_value(&doc(json!([item])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
            let depth = project.tracks[0].clips[0].depth;
            assert_eq!((depth.z, depth.ordered), (-42.5, ordered));
        }
        let item = json!({"$type":text_type,"Text":"3D","Z":125.0,
            "_useD3D11DepthSort":true,"_disableD3D11Lighting":true});
        let project = import_value(&doc(json!([item])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert!(clip.depth_test && clip.unlit && !clip.depth.ordered);
        assert_eq!(clip.draw_z(0), 125.);
        let item = json!({"$type":text_type,"Text":"animated depth","Length":10,"KeyFrames":{"Frames":[4]},
            "Z":{"AnimationType":"直線移動","Values":[{"Value":-42.5},{"Value":10.0},{"Value":25.0}]}});
        let project = import_value(&doc(json!([item])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        assert_eq!(project.tracks[0].clips[0].z_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(0, -42.5), (4, 10.0), (10, 25.0)]);
        let item = json!({"$type":text_type,"Text":"invalid depth","Z":100001});
        assert!(import_value(&doc(json!([item])), Path::new("edit.ymmp"), Path::new("out.svvm"))
            .unwrap_err().contains("Z"));

        for audio in [
            json!({"$type":"YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker",
                "FilePath":"still.png","IsClippingWithObjectAbove":true}),
            json!({"$type":"YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker",
                "FilePath":"still.png","IsAlwaysOnTop":true}),
            json!({"$type":"YukkuriMovieMaker.Project.Items.AudioItem, YukkuriMovieMaker",
                "FilePath":"still.png","IsZOrderEnabled":true,"Z":-1.0}),
        ] {
            let value = doc(json!([audio]));
            assert!(import_value(&value, Path::new("edit.ymmp"), Path::new("out.svvm")).is_err());
        }
    }
    #[test]
    fn ymmp_roundtrips_animated_playback_rate_and_split_offsets() {
        let mut item = json!({
            "$type":"YukkuriMovieMaker.Project.Items.VideoItem, YukkuriMovieMaker",
            "FilePath":"still.png","Length":20,"KeyFrames":{"Frames":[10]},
            "PlaybackRate2":{"AnimationType":"直線移動","Values":[{"Value":100.0},{"Value":150.0},{"Value":0.0}]},
            "SVVMSpeedOffset":0.25,"SVVMSpeedReverse":true
        });
        let (dir, input, output) = fixture(doc(json!([item.take()])), true);
        let project = import(&input, &output).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!(clip.speed_keyframes.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(0, 100.), (10, 150.), (20, 0.)]);
        assert_eq!(clip.speed_offset, 0.25);
        assert_eq!(clip.speed_reverse, Some(true));

        let ymmp = dir.join("animated-roundtrip.ymmp");
        crate::ymmp_export::write(&project, &ymmp).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&ymmp).unwrap()).unwrap();
        let encoded = &saved["Timelines"][0]["Items"][0];
        assert_eq!(encoded["PlaybackRate2"]["AnimationType"], "直線移動");
        assert_eq!(encoded["PlaybackRate2"]["Values"][1]["Value"], 150.0);
        assert_eq!(encoded["SVVMSpeedOffset"], 0.25);
        assert_eq!(encoded["SVVMSpeedReverse"], true);

        let imported = import(&ymmp, &output).unwrap();
        let clip = &imported.tracks[0].clips[0];
        assert_eq!(clip.speed_keyframes, project.tracks[0].clips[0].speed_keyframes);
        assert_eq!(clip.source_start_frame, 0);
        assert_eq!(clip.speed_offset, 0.25);
        assert_eq!(clip.speed_reverse, Some(true));
    }

    #[test]
    fn imports_and_roundtrips_direct_media_playback_and_rejects_unsupported_rates() {
        let media_item = |kind: &str, layer: u64| json!({
            "$type":format!("YukkuriMovieMaker.Project.Items.{kind}, YukkuriMovieMaker"),
            "FilePath":"still.png","Layer":layer
        });
        let mut video = media_item("VideoItem", 0);
        video["IsLooped"] = json!(true);
        video["PlaybackRate"] = json!(100.0);
        video["PlaybackRate2"] = json!({"AnimationType":"なし","Values":[{"Value":-125.0}]});
        video["PlaybackRateAudioProcessingMode"] = json!("Sola");
        let mut audio = media_item("AudioItem", 1);
        audio["PlaybackRate2"] = json!(75.0);
        audio["PlaybackRateAudioProcessingMode"] = json!({"Values":[{"Value":1}]});
        let (dir, input, output) = fixture(doc(json!([video, audio])), true);
        let project = import(&input, &output).unwrap();
        assert_eq!(project.tracks[0].clips[0].playback, crate::document::ClipPlayback { percent: -125.0, preserve_pitch: true, looped: true });
        assert_eq!(project.tracks[1].clips[0].playback, crate::document::ClipPlayback { percent: 75.0, preserve_pitch: true, looped: false });
        let ymmp = dir.join("roundtrip.ymmp");
        crate::ymmp_export::write(&project, &ymmp).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&ymmp).unwrap()).unwrap();
        let video_item = &saved["Timelines"][0]["Items"][0];
        assert_eq!(video_item["IsLooped"], true);
        assert_eq!(video_item["PlaybackRate2"]["Values"][0]["Value"], -125.0);
        assert_eq!(video_item["PlaybackRateAudioProcessingMode"], 1);
        let imported = import(&ymmp, &output).unwrap();
        assert_eq!(imported.tracks[0].clips[0].playback, project.tracks[0].clips[0].playback);
        assert_eq!(imported.tracks[1].clips[0].playback, project.tracks[1].clips[0].playback);

        let mut invalid = Vec::new();
        for value in [json!(0), json!(0.1), json!(-0.1), json!(500), json!(-500), json!(100000), json!(-100000)] {
            let mut item = media_item("VideoItem", 0);
            item["PlaybackRate2"] = value.clone();
            assert_eq!(parse_playback(&item, "VideoItem", "test", &[], 0, 1, 30).unwrap().0.percent, value.as_f64().unwrap() as f32);
        }
        for value in [json!(0.01), json!(-0.01), json!(100001), json!(-100001)] {
            let mut item = media_item("VideoItem", 0);
            item["PlaybackRate2"] = value;
            invalid.push(item);
        }
        let mut animated_invalid = media_item("VideoItem", 0);
        animated_invalid["Length"] = json!(20);
        animated_invalid["KeyFrames"] = json!({"Frames":[10]});
        animated_invalid["PlaybackRate2"] = json!({"AnimationType":"直線移動","Values":[{"Value":100.0},{"Value":0.01},{"Value":100.0}]});
        invalid.push(animated_invalid);
        let mut animated_image = media_item("ImageItem", 0);
        animated_image["Length"] = json!(20);
        animated_image["KeyFrames"] = json!({"Frames":[10]});
        animated_image["PlaybackRate2"] = json!({"AnimationType":"直線移動","Values":[{"Value":100.0},{"Value":125.0},{"Value":100.0}]});
        invalid.push(animated_image);
        let mut conflict = media_item("VideoItem", 0);
        conflict["PlaybackRate"] = json!(125.0);
        conflict["PlaybackRate2"] = json!(150.0);
        invalid.push(conflict);
        let mut image = media_item("ImageItem", 0);
        image["PlaybackRate2"] = json!(125.0);
        invalid.push(image);
        let mut mode = media_item("VideoItem", 0);
        mode["PlaybackRateAudioProcessingMode"] = json!("Unknown");
        invalid.push(mode);
        let mut invalid_loop = media_item("VideoItem", 0);
        invalid_loop["IsLooped"] = json!("true");
        invalid.push(invalid_loop);
        let scene = json!({
            "$type":"YukkuriMovieMaker.Project.Items.SceneItem, YukkuriMovieMaker",
            "SceneId":"00000000-0000-0000-0000-000000000002","IsLooped":true
        });
        let mut scene_doc = doc(json!([scene]));
        scene_doc["Timelines"].as_array_mut().unwrap().push(json!({
            "ID":"00000000-0000-0000-0000-000000000002","Name":"Nested",
            "VideoInfo":{"Width":1920,"Height":1080,"FPS":30},"Items":[]
        }));
        let looping = import_value(&scene_doc, &input, &output).unwrap();
        assert!(looping.tracks[0].clips[0].playback.looped);
        for item in invalid {
            assert!(import_value(&doc(json!([item])), &input, &output).is_err());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
 

fn inspect_value(root: &Value) -> Result<Value, String> {
    let timelines = if let Some(timelines) = root.get("Timelines").and_then(Value::as_array) {
        timelines.as_slice()
    } else if let Some(timeline) = root.get("Timeline").filter(|timeline| timeline.is_object()) {
        std::slice::from_ref(timeline)
    } else {
        return Err("unrecognized YMMP root: expected Timeline object or Timelines array".into());
    };
    let mut scenes = Vec::new();
    let mut all_unknown = Vec::new();
    for (scene_index, timeline) in timelines.iter().enumerate() {
        let items = timeline.get("Items").and_then(Value::as_array).ok_or_else(|| format!("Timeline[{scene_index}] has no Items array"))?;
        let fps = timeline.get("VideoInfo").and_then(|video| video.get("FPS")).and_then(Value::as_u64)
            .and_then(|fps| u32::try_from(fps).ok()).filter(|&fps| fps > 0).unwrap_or(30);
        let mut layers = serde_json::Map::new();
        let mut kinds = serde_json::Map::new();
        let mut unknown = Vec::new();
        let mut supported_effects = 0;
        let mut unsupported_effects = Vec::new();
        let mut unsupported_items = Vec::new();
        for (item_index, item) in items.iter().enumerate() {
            let layer = item.get("Layer").and_then(Value::as_i64).unwrap_or(0).to_string();
            let layer_count = layers.get(&layer).and_then(Value::as_u64).unwrap_or(0) + 1;
            layers.insert(layer, json!(layer_count));
            let kind = item.get("$type").or_else(|| item.get("Type")).or_else(|| item.get("type")).and_then(Value::as_str).unwrap_or("unknown");
            let kind_count = kinds.get(kind).and_then(Value::as_u64).unwrap_or(0) + 1;
            kinds.insert(kind.to_owned(), json!(kind_count));
            let classification = item_classification(kind);
            if classification == "supported" && type_name(item) == Some("TransitionItem") {
                let label = format!("Timeline {scene_index} item {item_index}");
                let result = (|| {
                    let start = nonnegative(item, "Frame", 0, &label)?;
                    let duration = positive_default(item, "Length", 1, &label)?;
                    let markers = crate::ymmp_animation::parse_markers(item.get("KeyFrames"), duration)?;
                    decode_transition(item, &label, &markers, start, duration, fps).map(|_| ())
                })();
                if let Err(error) = result {
                    let loc = json!({"timeline": scene_index, "item": item_index, "type": kind, "classification":"unsupported", "error":error});
                    unknown.push(loc.clone());
                    all_unknown.push(loc.clone());
                    unsupported_items.push(loc);
                    continue;
                }
            }
            if classification != "supported" {
                let loc = json!({"timeline": scene_index, "item": item_index, "type": kind, "classification": classification});
                unknown.push(loc.clone());
                all_unknown.push(loc.clone());
                unsupported_items.push(loc);
                continue;
            }
            if matches!(type_name(item), Some("TextItem" | "VoiceItem")) {
                let label = format!("Timeline {scene_index} item {item_index}");
                let text = if type_name(item) == Some("TextItem") {
                    item.get("Text").and_then(Value::as_str).unwrap_or("")
                } else {
                    item.get("Serif").and_then(Value::as_str).unwrap_or("")
                };
                let result = reject_unmapped_settings(item, type_name(item).unwrap(), &label)
                    .and_then(|()| parse_decorations(item, text, &label).map(|_| ()))
                    .and_then(|()| {
                        if type_name(item) == Some("VoiceItem")
                            && item.get("VoiceParameter").is_some_and(|value| !value.is_null())
                            && crate::ymmp_voice::speaker(item)?.is_none()
                        {
                            Err("unsupported VoiceItem voice parameter".into())
                        } else {
                            Ok(())
                        }
                    });
                if let Err(error) = result {
                    let loc = json!({"timeline": scene_index, "item": item_index, "type": kind, "classification":"unsupported", "error":error});
                    unknown.push(loc.clone());
                    all_unknown.push(loc.clone());
                    unsupported_items.push(loc);
                }
            }
            if matches!(type_name(item), Some("ShapeItem" | "EffectItem"))
                && (item.get("ShapeType").is_some() || item.get("ShapeType2").is_some() || item.get("ShapeParameter").is_some())
                && !(type_name(item) == Some("ShapeItem") && is_timer_shape(item, "inspection").unwrap_or(true))
            {
                let label = format!("Timeline {scene_index} item {item_index}");
                let result = (|| {
                    let start = nonnegative(item, "Frame", 0, &label)?;
                    let duration = positive_default(item, "Length", 1, &label)?;
                    let markers = crate::ymmp_animation::parse_markers(item.get("KeyFrames"), duration)?;
                    let canvas = [("Width", 1920), ("Height", 1080)].map(|(key, default)|
                        timeline["VideoInfo"][key].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(default));
                    if type_name(item) == Some("ShapeItem")
                        && is_iyahon_shape_plugin(item.get("ShapeType2").unwrap_or(&Value::Null))
                    {
                        opaque_iyahon_shape(item, &label).map(|_| ())
                    } else {
                        parse_shape(item, &label, canvas, &markers, start, duration, fps, &mut ShapeChannels::default())
                            .map(|_| ())
                    }
                })();
                if let Err(error) = result {
                    let loc = json!({"timeline":scene_index,"item":item_index,"type":kind,"classification":"unsupported","error":error});
                    unknown.push(loc.clone());
                    all_unknown.push(loc.clone());
                    unsupported_items.push(loc);
                }
            }
            if kind == "ShapeItem" && claims_timer_shape(item) {
                let result = parse_timer(item, &format!("Timeline {scene_index} item {item_index}"));
                if let Err(error) = result {
                    let loc = json!({"timeline":scene_index,"item":item_index,"type":kind,"classification":"unsupported","error":error});
                    unknown.push(loc.clone());
                    all_unknown.push(loc.clone());
                    unsupported_items.push(loc);
                }
            }
            match inspect_effects(item, fps) {
                Ok(count) => supported_effects += count,
                Err(error) => unsupported_effects.push(json!({
                    "timeline": scene_index, "item": item_index, "type": kind, "error": error
                })),
            }
        }
        scenes.push(json!({"index": scene_index, "id": timeline.get("ID"), "name": timeline.get("Name"), "item_count": items.len(), "layers": layers, "kinds": kinds, "supported_effect_count": supported_effects, "unsupported_effects": unsupported_effects, "unsupported_items": unsupported_items, "unsupported_or_unknown": unknown}));
    }
    let unsupported_effects = scenes.iter().flat_map(|scene| {
        scene["unsupported_effects"].as_array().into_iter().flatten().cloned()
    }).collect::<Vec<_>>();
    let unsupported_items = scenes.iter().flat_map(|scene| {
        scene["unsupported_items"].as_array().into_iter().flatten().cloned()
    }).collect::<Vec<_>>();
    let dropped_project_settings: Vec<&str> = Vec::new();

    Ok(json!({"format":"ymmp","read_only":true,"scene_count":scenes.len(),"scenes":scenes,"unsupported_or_unknown":all_unknown,"unsupported_effects":unsupported_effects,"unsupported_items":unsupported_items,"dropped_project_settings":dropped_project_settings,"aquestalk":"unknown (not confirmed by source tags)"}))
}

fn known_type(t: &str) -> bool {
    let mut fields = t.split(',').map(str::trim);
    let Some(name) = fields
        .next()
        .and_then(|name| name.strip_prefix("YukkuriMovieMaker.Project.Items."))
    else {
        return false;
    };
    fields.next().is_none_or(|assembly| assembly == "YukkuriMovieMaker")
        && matches!(
            name,
            "AudioItem" | "EffectItem" | "FrameBufferItem" | "GroupItem" | "ImageItem"
                | "SceneItem" | "ShapeItem" | "TachieFaceItem" | "TachieItem" | "TextItem"
                | "TransitionItem" | "VideoItem" | "VoiceItem"
        )
}
fn item_classification(t: &str) -> &'static str {
    if !known_type(t) {
        "unknown"
    } else if matches!(
        t.split(',').next().unwrap_or("").trim().strip_prefix("YukkuriMovieMaker.Project.Items."),
        Some("TextItem" | "ImageItem" | "VideoItem" | "AudioItem" | "SceneItem" | "ShapeItem" | "TransitionItem" | "FrameBufferItem" | "GroupItem" | "EffectItem" | "TachieItem" | "TachieFaceItem" | "VoiceItem")
    ) {
        "supported"
    } else {
        "known_unsupported"
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use super::import_tests::doc;
    #[test]
    fn scene_playback_accepts_static_rates_and_animated_curves() {
        let item = json!({"IsLooped":true,"PlaybackRate2":{"Values":[{"Value":125.5}]},"PlaybackRateAudioProcessingMode":1});
        let playback = parse_playback(&item, "SceneItem", "scene", &[], 0, 20, 30).unwrap().0;
        assert_eq!(playback.percent, 125.5);
        assert!(playback.preserve_pitch);
        assert!(playback.looped);

        let item = json!({"PlaybackRate2":{"Values":[{"Value":0.0}]}});
        assert_eq!(parse_playback(&item, "SceneItem", "scene", &[], 0, 20, 30).unwrap().0.percent, 0.);
        let item = json!({"PlaybackRate2":{"Values":[{"Value":-25.0}]}});
        assert_eq!(parse_playback(&item, "SceneItem", "scene", &[], 0, 20, 30).unwrap().0.percent, -25.);
        let item = json!({"KeyFrames":{"Frames":[10]},"PlaybackRate2":{"AnimationType":"直線移動","Values":[{"Value":100.0},{"Value":150.0},{"Value":-50.0}]}});
        let (_, keys) = parse_playback(&item, "SceneItem", "scene", &[10], 0, 20, 30).unwrap();
        assert_eq!(keys.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(0, 100.), (10, 150.), (20, -50.)]);
    }

    #[test]
    fn line_style_import_accepts_static_enum_and_pattern_values() {
        assert_eq!(parse_line_style(&json!({}), "line").unwrap().dash_pattern.to_string(), "10,2,1,2");
        let style = parse_line_style(&json!({
            "DashStyle":"DashDot",
            "DashPattern":"4,2,1,2",
            "DashOffset":{"AnimationType":"なし","Values":[{"Value":-25.0}]},
            "LengthRate":{"AnimationType":"なし","Values":[{"Value":125.0}]},
            "StartCap":"Triangle", "EndCap":1, "DashCap":0
        }), "line").unwrap();
        assert_eq!(style.dash_style, crate::document::LineDashStyle::DashDot);
        assert_eq!(style.dash_pattern.to_string(), "4,2,1,2");
        assert_eq!(style.dash_offset, -25.0);
        assert_eq!(style.length_rate, 125.0);
        assert_eq!(style.start_cap, crate::document::LineCap::Triangle);
        assert_eq!(style.end_cap, crate::document::LineCap::Square);
        assert_eq!(style.dash_cap, crate::document::LineCap::Flat);

        for value in [
            json!({"DashStyle":"Unknown"}),
            json!({"DashOffset":100001}),
            json!({"LengthRate":100001}),
            json!({"DashPattern":"0,0"}),
            json!({"DashPattern":{"AnimationType":"直線移動","Values":[{"Value":"1,1"},{"Value":"2,2"}]}}),
        ] {
            assert!(parse_line_style(&value, "line").is_err());
        }
        assert!(parse_line_style(&json!({"LineType":"CubicBezier","LineJoin":"MiterOrBevel","MiterLimit":101}), "line").is_ok());
    }

    #[test]
    fn static_dash_pattern_animation_roundtrips() {
        let source = json!({
            "$type":"YukkuriMovieMaker.Project.Items.ShapeItem, YukkuriMovieMaker",
            "ShapeType2":"YukkuriMovieMaker.Shape.LineShapePlugin, YukkuriMovieMaker",
            "ShapeParameter":{
                "$type":"YukkuriMovieMaker.Shape.LineShapeParameter, YukkuriMovieMaker",
                "SizeMode":"WidthHeight",
                "Width":{"Values":[{"Value":120.0}]},
                "Height":{"Values":[{"Value":20.0}]},
                "Brush":{
                    "Type":"YukkuriMovieMaker.Plugin.Brush.SolidColorBrushPlugin, YukkuriMovieMaker",
                    "Parameter":{
                        "$type":"YukkuriMovieMaker.Plugin.Brush.SolidColorBrushParameter, YukkuriMovieMaker",
                        "Color":"#FF123456"
                    }
                },
                "DashStyle":"Custom",
                "DashPattern":{"AnimationType":"なし","Values":[{"Value":"4,2,1,2"}]}
            }
        });
        let (dir, input, output) = super::import_tests::fixture(doc(json!([source])), false);
        let project = import(&input, &output).unwrap();
        let style = project.tracks[0].clips[0].shape.as_ref().unwrap().line_style;
        assert_eq!(style.dash_pattern.to_string(), "4,2,1,2");

        let exported = dir.join("line-pattern.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        assert_eq!(saved["Timelines"][0]["Items"][0]["ShapeParameter"]["DashPattern"], "4,2,1,2");
        let restored = import(&exported, &output).unwrap();
        assert_eq!(restored.tracks[0].clips[0].shape.as_ref().unwrap().line_style, style);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn line_path_import_keeps_animated_points_and_miter() {
        let parameter = json!({
            "LineType":"CubicBezier", "LineJoin":"Bevel", "IsClosed":true,
            "MiterLimit":{"AnimationType":1,"Values":[{"Value":50.0},{"Value":150.0},{"Value":200.0}]},
            "FillBrush":{"Type":"YukkuriMovieMaker.Plugin.Brush.SolidColorBrushPlugin, YukkuriMovieMaker",
                "Parameter":{"$type":"YukkuriMovieMaker.Plugin.Brush.SolidColorBrushParameter, YukkuriMovieMaker","Color":"#FF123456"}},
            "Points":[
                {"X":{"AnimationType":1,"Values":[{"Value":-50.0},{"Value":0.0},{"Value":50.0}]},
                 "Y":{"Values":[{"Value":0.0}]}},
                {"X":{"Values":[{"Value":50.0}]},"Y":{"Values":[{"Value":100.0}]}}
            ]
        });
        let markers = [10];
        let path = decode_line_path(&parameter, &markers, 2, 20, 30, 100.0, "line").unwrap().unwrap();
        assert_eq!(path.kind, crate::document::LineKind::CubicBezier);
        assert_eq!(path.join, crate::document::LineJoin::Bevel);
        assert!(path.closed);
        assert_eq!(path.fill_argb, 0xff12_3456);
        assert_eq!(path.miter_keys.iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(2, 50.0), (12, 150.0), (22, 200.0)]);
        assert_eq!(path.points[0].channels[0].iter().map(|key| (key.frame, key.value)).collect::<Vec<_>>(),
            [(2, -50.0), (12, 0.0), (22, 50.0)]);
        for bad in [json!({"Points":[{"X":0}]}), json!({"LineJoin":4}), json!({"LineType":3}),
            json!({"Points":[{"X":1},{"Length1":-1}]}), json!({"IsClosed":1}), json!({"MiterLimit":-1})] {
            assert!(decode_line_path(&bad, &[], 0, 20, 30, 100., "line").is_err(), "{bad}");
        }
    }
    #[test]
    fn imports_project_settings_and_clamps_stale_selection() {
        let timeline = |id| json!({"ID":id,"VideoInfo":{"Width":1920,"Height":1080,"FPS":30},"Items":[]});
        let mut root = json!({"Timelines":[timeline("one"),timeline("two")],"SelectedTimelineIndex":1});
        root["LayoutXml"] = json!("<layout/>");
        root["ToolStates"] = json!({"timeline":{"Title":"Timeline","SavedState":"{}"}});
        root["Characters"] = json!([{"Name":"Alice"}]);
        root["CollapsedGroups"] = json!(["Group"]);
        let project = import_value(&root, Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        assert_eq!(project.selected_timeline_index, 1);
        assert_eq!(project.layout_xml.as_deref(), Some("<layout/>"));
        assert_eq!(project.tool_states, root.get("ToolStates").cloned());
        assert_eq!(project.characters, root.get("Characters").cloned());
        assert_eq!(project.collapsed_groups, vec!["Group".to_owned()]);
        root["SelectedTimelineIndex"] = json!(99);
        assert_eq!(import_value(&root, Path::new("edit.ymmp"), Path::new("out.svvm"))
            .unwrap().selected_timeline_index, 1);
        root["LayoutXml"] = json!({"$type":"untrusted"});
        assert!(import_value(&root, Path::new("edit.ymmp"), Path::new("out.svvm"))
            .unwrap_err().contains("LayoutXml must be a string"));
    }

    #[test]
    fn inspects_synthetic_legacy_timeline_and_unknown_plugin() {
        let doc = json!({"Timeline":{"ID":"scene-a","Name":"Main","Items":[
            {"$type":"YukkuriMovieMaker.Project.Items.VideoItem, YukkuriMovieMaker","Layer":2,"ID":"v1"},
            {"$type":"ThirdParty.FancyItem, Plugin","Layer":2,"ID":"p1"}
        ]}});
        let report = inspect_value(&doc).unwrap();
        assert_eq!(report["scene_count"], 1);
        assert_eq!(report["scenes"][0]["item_count"], 2);
        assert_eq!(report["scenes"][0]["layers"]["2"], 2);
        assert_eq!(report["unsupported_or_unknown"][0]["item"], 1);
        assert_eq!(report["aquestalk"], "unknown (not confirmed by source tags)");
    }
    #[test]
    fn inspection_reports_supported_and_unsupported_effects_without_importing() {
        let report = inspect_value(&json!({"Timeline":{"Items":[
            {"$type":"YukkuriMovieMaker.Project.Items.VideoItem, YukkuriMovieMaker",
             "VideoEffects":[{"$type":"YukkuriMovieMaker.Project.Effects.SharpenEffect, YukkuriMovieMaker",
                 "Sharpness":{"AnimationType":"なし","Values":[{"Value":2.0}],"Span":0}}]},
            {"$type":"YukkuriMovieMaker.Project.Items.VideoItem, YukkuriMovieMaker",
             "VideoEffects":[{"$type":"ThirdParty.Effect, Plugin"}]}
        ]}})).unwrap();
        assert_eq!(report["scenes"][0]["supported_effect_count"], 1);
        assert_eq!(report["unsupported_effects"][0]["item"], 1);
        assert!(report["unsupported_effects"][0]["error"].as_str().unwrap().contains("unsupported effect type"));
    }
    #[test]
    fn inspection_uses_timeline_fps_for_animation_spans() {
        let timeline = |fps| json!({"VideoInfo":{"FPS":fps},"Items":[
            {"$type":"YukkuriMovieMaker.Project.Items.VideoItem, YukkuriMovieMaker","Length":10,
             "VideoEffects":[{"$type":"YukkuriMovieMaker.Project.Effects.OpacityEffect, YukkuriMovieMaker",
                 "Opacity":{"AnimationType":6,"Span":1e307,"Values":[{"Value":0},{"Value":100}]}}]}
        ]});
        let report = inspect_value(&json!({"Timeline":timeline(1)})).unwrap();
        assert_eq!(report["scenes"][0]["supported_effect_count"], 1);
        let report = inspect_value(&json!({"Timeline":timeline(30)})).unwrap();
        assert_eq!(report["unsupported_effects"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn voice_and_caption_have_independent_motion_effects_and_fades() {
        let voice = json!({"$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker",
            "Serif":"caption", "Layer":0,"Frame":5,"Length":20,"JimakuVisibility":3,
            "JimakuX":{"AnimationType":1,"Values":[{"Value":-90},{"Value":90}]},
            "JimakuZoom":150,"JimakuFadeIn":0.1,"VoiceFadeIn":0.2,"JimakuIsAlwaysOnTop":true,
            "JimakuVideoEffects":[{"$type":"YukkuriMovieMaker.Project.Effects.OpacityEffect, YukkuriMovieMaker",
                "Opacity":{"Values":[{"Value":50}]}}]});
        let project = import_value(&doc(json!([voice])), Path::new("edit.ymmp"), Path::new("out.json")).unwrap();
        let audio = &project.tracks[0].clips[0];
        let text = &project.tracks[1].clips[0];
        assert_eq!(audio.fade.in_seconds, 0.2);
        assert!(audio.effects.is_empty() && audio.position_x_keyframes.is_empty());
        assert_eq!(text.value_at(crate::document::TransformProperty::PositionX, 10), -45.);
        assert_eq!((text.scale, text.fade.in_seconds, text.always_on_top, text.effects.len()), (150., 0.1, true, 1));
    }

    #[test]
    fn imports_voiceitem_audio_transforms() {
        let voice = json!({
            "$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker",
            "CharacterName":"話者","Serif":"音声","Length":20,"X":12.0,
            "Rotation":{"AnimationType":1,"Values":[{"Value":0.0},{"Value":45.0}]}
        });
        let project = import_value(&doc(json!([voice])), Path::new("edit.ymmp"), Path::new("out.json")).unwrap();
        let audio = &project.tracks[0].clips[0];
        assert_eq!(audio.position_x, 12.0);
        assert_eq!(audio.value_at(crate::document::TransformProperty::Rotation, 10), 22.5);
    }

    #[test]
    fn voiceitem_audio_settings_do_not_leak_into_separate_caption() {
        let voice = json!({
            "$type":"YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker",
            "Serif":"caption", "JimakuVisibility":3,
            "Volume":75.0,"Pan":-25.0,"JimakuX":40.0,
            "CharacterName":"A","Length":20,
            "VoiceParameter":{"$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker","StyleID":3},
            "PlaybackRate2":{"AnimationType":"直線移動","Values":[{"Value":100.0},{"Value":0.0}]}
        });
        let project = import_value(&doc(json!([voice])), Path::new("edit.ymmp"), Path::new("out.json")).unwrap();
        let audio = &project.tracks[0].clips[0];
        let caption = &project.tracks[1].clips[0];
        assert_eq!((audio.sound.volume, audio.sound.pan), (75.0, -25.0));
        assert_eq!(audio.value_at(crate::document::TransformProperty::Speed, 10), 50.);
        assert!(!crate::speed::animated(caption));
        assert_eq!((caption.sound.volume, caption.sound.pan), (100.0, 0.0));
        assert_eq!(caption.position_x, 40.0);
    }
    #[test]
    fn voice_face_metadata_imports_and_does_not_leak_to_caption() {
        let voice_type = "YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker";
        let parameter_type = "YukkuriMovieMaker.Plugin.Tachie.SimpleTachie.FaceParameter, YukkuriMovieMaker.Plugin.Tachie.SimpleTachie";
        let effect = json!({
            "$type":"YukkuriMovieMaker.Project.Effects.OpacityEffect, YukkuriMovieMaker",
            "Opacity":{"AnimationType":1,"Values":[{"Value":25.0},{"Value":100.0}]}
        });
        let face = json!({
            "$type":voice_type, "Serif":"caption", "JimakuVisibility":3, "Frame":0, "Length":20,
            "TachieFaceParameter":{"$type":parameter_type,"Face":"still.png"},
            "TachieFaceEffects":[effect]
        });
        let effect_only = json!({
            "$type":voice_type, "Serif":"effects", "Frame":20, "Length":20,
            "TachieFaceEffects":[effect]
        });
        let plugin = json!({
            "$type":voice_type, "Serif":"existing voice", "Frame":40, "Length":20,
            "TachieFaceParameter":{"$type":"ThirdParty.FaceParameter, Plugin","Face":"still.png"}
        });
        let mut items = json!([face, effect_only, plugin]);
        for item in items.as_array_mut().unwrap() {
            item["CharacterName"] = json!("A");
            item["VoiceParameter"] = json!({
                "$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker","StyleID":3
            });
        }
        let (dir, input, output) = super::import_tests::fixture(doc(items), true);
        let project = import(&input, &output).unwrap();
        let clips = project.tracks.iter().flat_map(|track| &track.clips).collect::<Vec<_>>();
        let voiced = clips.iter().filter(|clip| matches!(clip.kind, ClipKind::Audio)).collect::<Vec<_>>();
        assert_eq!(voiced.len(), 3);
        assert!(voiced[0].voice_face.as_ref().unwrap().source.as_deref().unwrap().ends_with("still.png"));
        assert_eq!(voiced[0].voice_face.as_ref().unwrap().effects.len(), 1);
        assert!(matches!(
            voiced[0].voice_face.as_ref().unwrap().effects[0].base(),
            crate::document::ClipEffect::AnimatedOpacity { .. }
        ));
        assert_eq!(voiced[1].voice_face.as_ref().unwrap().source, None);
        assert_eq!(voiced[1].voice_face.as_ref().unwrap().effects.len(), 1);
        assert!(voiced[2].voice_face.is_none());
        let caption = clips.iter().find(|clip| matches!(clip.kind, ClipKind::Text)).unwrap();
        assert!(caption.voice_face.is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn restores_voice_caption_layers_and_separates_overlaps() {
        let voice_type = "YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker";
        let text_type = "YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker";
        let import = |items| import_value(&doc(json!(items)), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        let caption_layers = |project: &Project| {
            project.tracks.iter().filter(|track| track.clips.iter().any(|clip| {
                matches!(clip.kind, crate::document::ClipKind::Text)
            })).map(|track| (track.id - 1) as i64).collect::<Vec<_>>()
        };

        let restored = import(vec![json!({"$type":voice_type,"Serif":"text","Layer":0,
            "Frame":0,"Length":10,"SVVMCaptionLayer":7})]);
        assert_eq!(caption_layers(&restored), [7]);

        let stale = import(vec![
            json!({"$type":voice_type,"Serif":"text","Layer":0,"Frame":0,"Length":10,"SVVMCaptionLayer":7}),
            json!({"$type":text_type,"Text":"overlap","Layer":7,"Frame":5,"Length":10}),
        ]);
        assert_eq!(caption_layers(&stale), [1, 7]);
        assert_eq!(stale.tracks[1].clips[0].name, "text");
        assert_eq!(stale.tracks[7].clips[0].name, "overlap");
        let reusable = import(vec![
            json!({"$type":voice_type,"Serif":"first","Layer":0,"Frame":0,"Length":10,"SVVMCaptionLayer":7}),
            json!({"$type":voice_type,"Serif":"second","Layer":0,"Frame":10,"Length":10,"SVVMCaptionLayer":7}),
        ]);
        assert_eq!(caption_layers(&reusable), [7]);

        let out_of_range = import(vec![json!({"$type":voice_type,"Serif":"text","Layer":0,
            "Frame":0,"Length":10,"SVVMCaptionLayer":1000})]);
        assert_eq!(caption_layers(&out_of_range), [1]);

        let simultaneous = import(vec![
            json!({"$type":voice_type,"Serif":"first","Layer":0,"Frame":0,"Length":10}),
            json!({"$type":voice_type,"Serif":"second","Layer":0,"Frame":5,"Length":10}),
        ]);
        assert_eq!(caption_layers(&simultaneous), [1, 2]);
    }

    #[test]
    fn imports_voiceitem_dialogue_caption_character_and_missing_media() {
        let voice_type = "YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker";
        let voice = json!({
            "$type":voice_type, "CharacterName":"ずんだもん", "Serif":"こんにちは",
            "Hatsuon":"コンニチハ", "Frame":3, "Length":20, "Layer":0,
            "VoiceParameter":{"$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker",
                "StyleID":3,"Speed":125,"Pitch":110.0,"Intonation":80.0}
        });
        let mut root = doc(json!([voice]));
        root["Characters"] = json!([{"Name":"ずんだもん","Font":"Noto Sans CJK JP","FontSize":40,
            "IsJimakuVisible":true,"X":140.0,"Y":220.0}]);
        let project = import_value(&root, Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        let audio = project.tracks.iter().flat_map(|track| &track.clips)
            .find(|clip| clip.voice.is_some()).unwrap();
        let caption = project.tracks.iter().flat_map(|track| &track.clips)
            .find(|clip| matches!(clip.kind, crate::document::ClipKind::Text)).unwrap();
        assert_ne!(
            project.tracks.iter().find(|track| track.clips.iter().any(|clip| clip.id == audio.id)).unwrap().id,
            project.tracks.iter().find(|track| track.clips.iter().any(|clip| clip.id == caption.id)).unwrap().id,
        );
        assert!(audio.source.is_none());
        assert_eq!(crate::regenerate::editor_pair(&project, audio).unwrap().1.id, caption.id);
        let line = audio.voice.as_ref().unwrap();
        assert_eq!((line.character.as_str(), line.text.as_str(), line.spoken_text.as_str(), line.speaker),
            ("ずんだもん", "こんにちは", "コンニチハ", 3));
        assert!(line.custom_reading);
        assert_eq!(line.tuning.unwrap().speed, Some(1.25));
        assert_eq!(caption.position_x, 140.0);
        assert_eq!(caption.position_y, 220.0);
        assert_eq!(caption.text_style.as_ref().unwrap().font_family, "Noto Sans CJK JP");
        assert_eq!(project.characters, root.get("Characters").cloned());
        assert_eq!(project.voice_characters["ずんだもん"].settings().0, 3);
        assert_eq!(item_classification(voice_type), "supported");
        project.validate().unwrap();
    }

    #[test]
    fn hidden_voice_caption_stays_editable_beside_independent_same_time_text() {
        let voice_type = "YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker";
        let text_type = "YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker";
        let project = import_value(&doc(json!([
            {"$type":voice_type,"Serif":"same","JimakuVisibility":2,"Layer":0,"Frame":0,"Length":10},
            {"$type":text_type,"Text":"same","Layer":1,"Frame":0,"Length":10}
        ])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        let texts = project.tracks.iter().flat_map(|track| &track.clips)
            .filter(|clip| matches!(clip.kind, crate::document::ClipKind::Text)).collect::<Vec<_>>();
        assert_eq!(texts.len(), 2);
        assert_eq!(texts.iter().filter(|clip| clip.hidden).count(), 1);
    }

    #[test]
    fn voiceitem_with_hidden_companion_caption_imports_no_duplicate_text() {
        let voice_type = "YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker";
        let text_type = "YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker";
        let project = import_value(&doc(json!([
            {"$type":voice_type,"CharacterName":"話者","Serif":"重複しない","JimakuVisibility":2,"Layer":0,"Frame":0,"Length":1,"Group":7},
            {"$type":text_type,"Text":"重複しない","Layer":1,"Frame":0,"Length":1,"Group":7}
        ])), Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        assert_eq!(project.tracks.iter().map(|track| track.clips.len()).sum::<usize>(), 2);
        assert_eq!(project.tracks.iter().flat_map(|track| &track.clips)
            .filter(|clip| matches!(clip.kind, crate::document::ClipKind::Text)).count(), 1);
    }

    #[test]
    fn voice_profiles_merge_across_scenes_without_invalid_scene_state() {
        let voice_type = "YukkuriMovieMaker.Project.Items.VoiceItem, YukkuriMovieMaker";
        let voice = |style| json!({
            "$type":voice_type, "CharacterName":"ずんだもん", "Serif":"声",
            "VoiceParameter":{"$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker",
                "StyleID":style,"Speed":100,"Pitch":100.0,"Intonation":100.0}
        });
        let mut root = doc(json!([voice(3)]));
        root["Timelines"].as_array_mut().unwrap().push(json!({
            "ID":"00000000-0000-0000-0000-000000000002","Name":"Second",
            "VideoInfo":{"Width":1920,"Height":1080,"FPS":30},"Items":[voice(4)]
        }));
        let project = import_value(&root, Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        assert!(project.voice_characters.get("ずんだもん").is_none());
        assert!(project.additional_scenes[0].voice_characters.is_empty());
        let line = project.additional_scenes[0].tracks.iter().flat_map(|track| &track.clips)
            .find_map(|clip| clip.voice.as_ref()).unwrap();
        assert_eq!(line.speaker, 4);
        assert_eq!(line.tuning.unwrap().speed, Some(1.0));
        root["Characters"] = json!([{"Name":"ずんだもん","Voice":{"API":"voicevox","Arg":"3"},
            "VoiceParameter":{"$type":"YukkuriMovieMaker.Voice.VOICEVOXVoiceParameter, YukkuriMovieMaker",
                "StyleID":3,"Speed":150}}]);
        let explicit = import_value(&root, Path::new("edit.ymmp"), Path::new("out.svvm")).unwrap();
        assert_eq!(explicit.voice_characters["ずんだもん"].settings().1.speed, Some(1.5));
        let item = explicit.tracks.iter().flat_map(|track| &track.clips).find_map(|c| c.voice.as_ref()).unwrap();
        assert_eq!(item.custom_tuning.speed, Some(1.));
        project.validate().unwrap();
    }

    #[test]
    fn roundtrips_iyahon_shape_parameters_with_unknown_nested_fields() {
        let shape_type = "Iyahon_D3D11Renderer_Core.Lighting.D3DEnvironmentShapePlugin, Iyahon_D3D11Renderer_Core, Version=1.0.0.0, Culture=neutral, PublicKeyToken=null";
        let parameter = json!({
            "$type":"Iyahon_D3D11Renderer_Core.Lighting.D3DEnvironmentShapeParameter, Iyahon_D3D11Renderer_Core",
            "UseBlenderAxis":true,
            "EnvironmentRotation":{"AnimationType":"直線移動","Values":[{"Value":0.0},{"Value":45.0}]},
            "UnknownNested":{"Keep":[1,{"$type":"Nested.Type, Plugin","Flag":true}],"Text":"a"},
            "FutureField":null
        });
        let source = json!({
            "$type":"YukkuriMovieMaker.Project.Items.ShapeItem, YukkuriMovieMaker",
            "ShapeType2":shape_type,
            "ShapeParameter":parameter.clone(),
            "Layer":0,"Frame":3,"Length":10,"X":25.0,"Zoom":150.0,"Opacity":80.0,
            "Remark":"controls"
        });
        let (dir, input, output) = super::import_tests::fixture(doc(json!([source])), false);
        let project = import(&input, &output).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert!(clip.shape.is_none(), "Iyahon shapes must stay opaque and unrendered");
        let opaque = clip.ymmp_opaque.as_ref().unwrap();
        let shape = opaque.shape.as_ref().unwrap();
        assert_eq!(shape.shape_type2, shape_type);
        assert_eq!(shape.shape_parameter, parameter);
        assert_eq!((clip.position_x, clip.scale, clip.opacity), (25.0, 150.0, 80.0));
        let report = inspect(&input).unwrap();
        assert!(report["unsupported_or_unknown"].as_array().unwrap().is_empty());
        let exported = dir.join("shape.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        let saved_item = &saved["Timelines"][0]["Items"][0];
        assert_eq!(saved_item["ShapeType2"], shape_type);
        assert_eq!(saved_item["ShapeParameter"], parameter);
        let restored = import(&exported, &output).unwrap();
        let restored_clip = &restored.tracks[0].clips[0];
        assert_eq!(restored_clip.ymmp_opaque, clip.ymmp_opaque);
        assert_eq!((restored_clip.position_x, restored_clip.scale, restored_clip.opacity),
            (25.0, 150.0, 80.0));
        assert_eq!(restored_clip.remark, "controls");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn roundtrips_iyahon_video_effects_in_order_with_normal_controls() {
        let iyahon_a = json!({
            "$type":"Iyahon_D3D11Renderer_Core.D3DEffect.Effects.CubeD3DVideoEffect, Iyahon_D3D11Renderer_Core",
            "DepthScale":{"AnimationType":"直線移動","Values":[{"Value":100.0},{"Value":250.0}]},
            "LightIntensity":{"AnimationType":"なし","Values":[{"Value":0.75}],"Span":0},
            "Modifiers":[{"$type":"Iyahon_D3D11Renderer_Core.D3DEffect.Modifiers.TwistModifier, Iyahon_D3D11Renderer_Core","UnknownNested":{"Angle":45.0}}],
            "IsEnabled":false,"Remark":"native one"
        });
        let iyahon_b = json!({
            "$type":"Iyahon_D3D11Renderer_Core.CameraPath.D3DCameraPathVideoEffect, Iyahon_D3D11Renderer_Core",
            "Keyframes":[{"Frame":0,"UnknownField":[1,2,3]}],
            "FutureNested":{"$type":"Nested, Plugin","Flag":true}
        });
        let normal_gamma = json!({
            "$type":"YukkuriMovieMaker.Project.Effects.GammaCorrectionEffect, YukkuriMovieMaker",
            "Gamma":{"AnimationType":"なし","Values":[{"Value":1.5}]},
            "Red":{"AnimationType":"なし","Values":[{"Value":0.8_f32}]},
            "Green":{"AnimationType":"なし","Values":[{"Value":1.0}]},
            "Blue":{"AnimationType":"なし","Values":[{"Value":1.0}]},
            "IsEnabled":false,"Remark":"normal control"
        });
        let normal_invert = json!({"$type":"YukkuriMovieMaker.Project.Effects.InvertEffect, YukkuriMovieMaker"});
        let source = json!({
            "$type":"YukkuriMovieMaker.Project.Items.ImageItem, YukkuriMovieMaker",
            "FilePath":"still.png",
            "VideoEffects":[iyahon_a.clone(), normal_gamma.clone(), iyahon_b.clone(), normal_invert.clone()]
        });
        let (dir, input, output) = super::import_tests::fixture(doc(json!([source])), true);
        let project = import(&input, &output).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!(clip.effects.len(), 2);
        assert_eq!(clip.effects[0].remark(), "normal control");
        assert!(!clip.effects[0].enabled());
        assert_eq!(clip.effects[1], crate::document::ClipEffect::Invert);
        let opaque = &clip.ymmp_opaque.as_ref().unwrap().effects;
        assert_eq!(opaque.len(), 2);
        assert_eq!((opaque[0].field.as_str(), opaque[0].normal_before), ("VideoEffects", 0));
        assert_eq!((opaque[1].field.as_str(), opaque[1].normal_before), ("VideoEffects", 1));
        let exported = dir.join("effects.ymmp");
        crate::ymmp_export::write(&project, &exported).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&exported).unwrap()).unwrap();
        assert_eq!(saved["Timelines"][0]["Items"][0]["VideoEffects"],
            json!([iyahon_a, normal_gamma, iyahon_b, normal_invert]));
        let restored = import(&exported, &output).unwrap();
        let restored_clip = &restored.tracks[0].clips[0];
        assert_eq!(restored_clip.ymmp_opaque, clip.ymmp_opaque);
        assert_eq!(restored_clip.effects, clip.effects);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_unknown_root_shape() {
        assert!(inspect_value(&json!({"Project":{}})).is_err());
    }
    #[test]
    fn inspection_distinguishes_supported_items_unknown_types_and_unsupported_settings() {
        let types = [
            "EffectItem", "FrameBufferItem", "GroupItem", "TachieFaceItem", "TachieItem",
        ];
        let items = types.iter().map(|name| json!({"$type": format!("YukkuriMovieMaker.Project.Items.{name}, YukkuriMovieMaker")})).chain([
            json!({"$type":"ThirdParty.FancyItem, Plugin"}),
            json!({"$type":"YukkuriMovieMaker.Project.Items.TextItem, YukkuriMovieMaker","Decorations":[{}]}),
            json!({"$type":"YukkuriMovieMaker.Project.Items.TransitionItem, YukkuriMovieMaker","TransitionType":"other"}),
        ]).collect::<Vec<_>>();
        let report = inspect_value(&json!({"LayoutXml":"<layout/>","Characters":[],"ToolStates":{},"SelectedTimelineIndex":0,"CollapsedGroups":[],"Timeline":{"Items":items}})).unwrap();
        let classifications = report["unsupported_or_unknown"].as_array().unwrap().iter()
            .map(|item| item["classification"].as_str().unwrap()).collect::<Vec<_>>();
        assert_eq!(classifications, ["unknown", "unsupported", "unsupported"]);
        assert_eq!(report["unsupported_items"].as_array().unwrap().len(), 3);
        assert_eq!(report["scenes"][0]["unsupported_items"][1]["classification"], "unsupported");
        assert_eq!(report["dropped_project_settings"], json!([]));
    }
}
