use super::*;
use crate::document::{self, ClipKind, EditCommand, PortraitClip, PortraitRole, Shape, TransitionStyle};
use svvm_core::animation::InterpolationMode;
use serde_json::Value;
use std::path::Path;

pub(super) fn register(list: &mut Vec<Value>) {
    add(
        list,
        "svvm_media_probe",
        "Probe a workspace media file for type, duration, dimensions and audio_stream_count.",
        &["source"],
    );
    add(
        list,
        "svvm_add_media",
        "Add an image, video or audio clip. Use media_kind=audio to import only sound from a recording.",
        &[
            "project",
            "output",
            "scene?",
            "source",
            "media_kind",
            "audio_track_index?",
            "track_id",
            "frame",
            "duration",
        ],
    );
    add(
        list,
        "svvm_relink_media",
        "Relink every clip using a workspace media file to another workspace file.",
        &["project", "output", "old_source", "new_source"],
    );
    add(
        list,
        "svvm_add_shape",
        "Add a shape. Example settings: {\"kind\":\"ellipse\",\"width\":120,\"height\":80,\"color_argb\":4294901760}.",
        &[
            "project", "output", "scene?", "track_id", "frame", "duration", "settings",
        ],
    );
    add(
        list,
        "svvm_set_text_style",
        "Replace a caption style. Example settings: {\"font_size\":48,\"fill\":16777215,\"outline_width\":2,\"outer_outline\":{\"width\":3,\"color_argb\":4294967295},\"drop_shadow\":{\"x\":4,\"y\":4,\"blur\":3,\"color_argb\":2566914048}}. Omitted fields reset to defaults.",
        &["project", "output", "scene?", "clip_id", "settings"],
    );
    add(
        list,
        "svvm_clear_text_style",
        "Clear a text clip's explicit text style.",
        &["project", "output", "scene?", "clip_id"],
    );
    add(
        list,
        "svvm_add_portrait",
        "Add a portrait image clip with character and role metadata.",
        &[
            "project",
            "output",
            "scene?",
            "track_id",
            "frame",
            "duration",
            "source",
            "character",
            "role",
        ],
    );
    add(
        list,
        "svvm_add_mouth_animation",
        "Generate mouth poses for an audio clip, optionally with blinking images.",
        &[
            "project",
            "output",
            "scene?",
            "clip_id",
            "closed_image",
            "open_image",
            "x",
            "threshold",
            "blink_closed?",
            "blink_open?",
            "blink_interval?",
            "blink_duration?",
        ],
    );
    add(
        list,
        "svvm_add_transition",
        "Add a transition. Use easing 'linear' and settings {} for a fade, or {\"push\":{\"angle\":90}}.",
        &[
            "project", "output", "scene?", "track_id", "frame", "duration", "easing", "settings",
        ],
    );
    add(
        list,
        "svvm_set_transition",
        "Set easing and native transition style on an existing transition clip.",
        &["project", "output", "scene?", "clip_id", "easing", "settings"],
    );
}

fn deserialize<T: serde::de::DeserializeOwned>(value: &Value, label: &str) -> Result<T, String> {
    serde_json::from_value(value.clone()).map_err(|error| format!("Invalid {label}: {error}"))
}

fn shape(args: &Value) -> Result<Shape, String> {
    // Only MCP is strict. Let Shape consume its own fields, including defaults
    // omitted by serialization, and reject any keys left over.
    #[derive(serde::Deserialize)]
    struct Settings {
        #[serde(flatten)]
        shape: Shape,
        #[serde(flatten)]
        unknown: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
    }
    let settings = args.get("settings").ok_or("Missing settings")?;
    let settings = settings.as_object().ok_or("Expected shape settings object")?;
    let mut merged = serde_json::to_value(Shape::default()).map_err(|error| error.to_string())?;
    merged.as_object_mut().unwrap().extend(settings.clone());
    let Settings { shape: result, unknown } = serde_json::from_value(merged)
        .map_err(|error| format!("Invalid shape: {error}"))?;
    if let Some(key) = unknown.keys().next() {
        return Err(format!("Unknown shape setting: {key}"));
    }
    if !result.validate() {
        return Err("Invalid shape settings".into());
    }
    Ok(result)
}

fn transition(args: &Value) -> Result<(InterpolationMode, TransitionStyle), String> {
    let easing: InterpolationMode = deserialize(&args["easing"], "transition easing")?;
    if !easing.is_transition_easing() {
        return Err("Invalid transition easing".into());
    }
    let settings = args.get("settings").ok_or("Missing settings")?;
    let style: TransitionStyle = if settings.as_object().is_some_and(|s| s.is_empty()) {
        TransitionStyle::Fade
    } else {
        deserialize(settings, "transition settings")?
    };
    if !style.valid() {
        return Err("Invalid transition settings".into());
    }
    Ok((easing, style))
}

fn media_kind(value: &str) -> Result<ClipKind, String> {
    match value {
        "image" => Ok(ClipKind::Image),
        "video" => Ok(ClipKind::Video),
        "audio" => Ok(ClipKind::Audio),
        _ => Err("media_kind must be image, video or audio".into()),
    }
}

fn find_clip(project: &mut Project, clip_id: u64) -> Result<&mut document::Clip, String> {
    project
        .tracks
        .iter_mut()
        .flat_map(|track| &mut track.clips)
        .find(|clip| clip.id == clip_id)
        .ok_or_else(|| format!("Clip {clip_id} not found"))
}

pub(super) fn call(name: &str, root: &Path, args: &Value, project: &mut Project) -> Result<Value, String> {
    match name {
        "svvm_media_probe" => {
            let path = input(root, text(args, "source"))?;
            let (kind, info) = svvm_renderer::import_info(&path)?;
            Ok(serde_json::json!({"kind":kind,"duration_seconds":info.duration,
                "dimensions":info.dimensions,"audio_stream_count":info.audio_streams}))
        }
        "svvm_add_media" => {
            let source = input(root, text(args, "source"))?;
            let kind = media_kind(text(args, "media_kind"))?;
            let (probed, info) = svvm_renderer::import_info(&source)?;
            let compatible = match kind {
                ClipKind::Audio => info.audio_streams > 0,
                ClipKind::Image => matches!(probed, ClipKind::Image),
                ClipKind::Video => matches!(probed, ClipKind::Video),
                ClipKind::Text => false,
            };
            if !compatible { return Err("media_kind does not match the file".into()); }
            let audio_track_index = audio_track_index(args, info.audio_streams)?;
            let scene = scene_mut(project, args)?;
            let track_id = number(args, "track_id");
            let track = scene
                .tracks
                .iter()
                .find(|track| track.id == track_id)
                .ok_or("Track not found")?;
            if !track.kind.accepts(kind) {
                return Err("Track does not accept this media kind".into());
            }
            let id = next_clip_id(scene)?;
            let path = source.as_path();
            let source_name = path.to_string_lossy().into_owned();
            let duration = number(args, "duration");
            let clip = document::clip(
                id,
                path.file_stem().unwrap_or_default().to_string_lossy(),
                number(args, "frame"),
                duration,
                kind,
            );
            let clip = document::Clip {
                source: Some(source_name),
                audio_track_index,
                ..clip
            };
            scene.execute(EditCommand::AddClip { track_id, clip })?;
            Ok(serde_json::json!({"clip_id":id}))
        }
        "svvm_relink_media" => {
            let new = input(root, text(args, "new_source"))?;
            let old = Path::new(text(args, "old_source"));
            let count = crate::relink::replace(project, old, &new)?;
            Ok(serde_json::json!({"relinked":count}))
        }
        "svvm_add_shape" => {
            let geometry = shape(args)?;
            let scene = scene_mut(project, args)?;
            let track_id = number(args, "track_id");
            if !scene
                .tracks
                .iter()
                .any(|track| track.id == track_id && track.kind.accepts(ClipKind::Image))
            {
                return Err("Track not found or does not accept shapes".into());
            }
            let id = next_clip_id(scene)?;
            let clip = document::Clip {
                shape: Some(geometry),
                ..document::clip(
                    id,
                    "Shape",
                    number(args, "frame"),
                    number(args, "duration"),
                    ClipKind::Image,
                )
            };
            scene.execute(EditCommand::AddClip { track_id, clip })?;
            Ok(serde_json::json!({"clip_id":id}))
        }
        "svvm_set_text_style" | "svvm_clear_text_style" => {
            let clip_id = number(args, "clip_id");
            let style = if name == "svvm_clear_text_style" {
                None
            } else {
                Some(deserialize(&args["settings"], "text style")?)
            };
            let scene = scene_mut(project, args)?;
            if !matches!(find_clip(scene, clip_id)?.kind, ClipKind::Text) {
                return Err("Clip is not text".into());
            }
            scene.execute(EditCommand::ReplaceItemFields {
                changes: vec![(clip_id, document::ItemReplacement::CaptionStyle(style))],
            })?;
            Ok(serde_json::json!({"clip_id":clip_id}))
        }
        "svvm_add_portrait" => {
            let source = input(root, text(args, "source"))?;
            let role: PortraitRole = deserialize(&Value::String(text(args, "role").into()), "portrait role")?;
            let scene = scene_mut(project, args)?;
            let track_id = number(args, "track_id");
            if !scene
                .tracks
                .iter()
                .any(|track| track.id == track_id && track.kind.accepts(ClipKind::Image))
            {
                return Err("Track not found or does not accept portraits".into());
            }
            let character = text(args, "character");
            let id = next_clip_id(scene)?;
            let clip = document::Clip {
                source: Some(crate::portrait::read(&source)?),
                portrait: Some(PortraitClip {
                    character: character.into(),
                    role,
                    hide_when_no_speech: false,
                }),
                ..document::clip(
                    id,
                    character,
                    number(args, "frame"),
                    number(args, "duration"),
                    ClipKind::Image,
                )
            };
            scene.execute(EditCommand::AddClip { track_id, clip })?;
            Ok(serde_json::json!({"clip_id":id}))
        }
        "svvm_add_mouth_animation" => {
            let closed = input(root, text(args, "closed_image"))?;
            let open = input(root, text(args, "open_image"))?;
            let blink_closed = args.get("blink_closed").and_then(Value::as_str);
            let blink_open = args.get("blink_open").and_then(Value::as_str);
            let blink = match (blink_closed, blink_open) {
                (None, None) if args.get("blink_interval").is_none() && args.get("blink_duration").is_none() => {
                    None
                }
                (Some(closed), Some(open)) => Some(crate::lipsync::Blink {
                    closed_mouth: input(root, closed)?,
                    open_mouth: input(root, open)?,
                    interval_seconds: args["blink_interval"].as_f64().ok_or("Missing blink_interval")?,
                    duration_seconds: args["blink_duration"].as_f64().ok_or("Missing blink_duration")?,
                }),
                _ => return Err("Provide both blink images and both blink timings, or none".into()),
            };
            let scene = scene_mut(project, args)?;
            let (placement, group) = crate::lipsync::Placement::new(scene, number(args, "clip_id"))?;
            let track = crate::lipsync::prepare(
                (placement, group),
                &closed,
                &open,
                args["x"].as_f64().ok_or("Missing x")? as f32,
                args["threshold"].as_f64().ok_or("Missing threshold")? as f32,
                blink,
            )?;
            let track_id = track.id;
            let ids = track.clips.iter().map(|clip| clip.id).collect::<Vec<_>>();
            scene.execute(EditCommand::AddTracks { tracks: vec![track] })?;
            Ok(serde_json::json!({"track_id":track_id,"clip_ids":ids}))
        }
        "svvm_add_transition" => {
            let (easing, style) = transition(args)?;
            let scene = scene_mut(project, args)?;
            let track_id = number(args, "track_id");
            if !scene
                .tracks
                .iter()
                .any(|track| track.id == track_id && track.kind.accepts(ClipKind::Image))
            {
                return Err("Track not found or does not accept transitions".into());
            }
            let id = next_clip_id(scene)?;
            let clip = document::Clip {
                transition: Some(easing),
                transition_style: style,
                ..document::clip(
                    id,
                    "Transition",
                    number(args, "frame"),
                    number(args, "duration"),
                    ClipKind::Image,
                )
            };
            scene.execute(EditCommand::AddClip { track_id, clip })?;
            Ok(serde_json::json!({"clip_id":id}))
        }
        "svvm_set_transition" => {
            let (easing, style) = transition(args)?;
            scene_mut(project, args)?.execute(EditCommand::SetClipTransition {
                clip_id: number(args, "clip_id"),
                transition: easing,
                style,
            })?;
            Ok(serde_json::json!({"clip_id":number(args, "clip_id")}))
        }
        _ => Err("Unknown visual tool".into()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_settings_inherit_native_defaults_and_reject_unknown_fields() {
        let args = serde_json::json!({"settings":{"kind":"ellipse","color_argb":4294901760u32}});
        let parsed = shape(&args).unwrap();
        assert_eq!(parsed.kind, document::ShapeKind::Ellipse);
        assert_eq!(parsed.color_argb, 0xffff0000);
        assert_eq!(parsed.width, 100.);
        assert!(shape(&serde_json::json!({"settings":{"kind":"rectangle","typo":1}})).is_err());
    }

    #[test]
    fn shape_settings_accept_serde_suppressed_fields() {
        let stroke = shape(&serde_json::json!({"settings":{
            "kind":"rectangle","stroke_thickness":3.5
        }})).unwrap();
        assert_eq!(stroke.stroke_thickness, Some(3.5));

        let spectrum = shape(&serde_json::json!({"settings":{
            "kind":"audio_spectrum","audio_spectrum_volume":250.0,
            "audio_spectrum_frequency_resolution":64.0,
            "audio_spectrum_edge_only":true
        }})).unwrap();
        assert_eq!(spectrum.audio_spectrum_volume, 250.0);
        assert_eq!(spectrum.audio_spectrum_frequency_resolution, 64.0);
        assert!(spectrum.audio_spectrum_edge_only);
    }

    #[test]
    fn shape_settings_reject_invalid_values() {
        assert!(shape(&serde_json::json!({"settings":{
            "kind":"rectangle","stroke_thickness":-1.0
        }})).is_err());
        assert!(shape(&serde_json::json!({"settings":{
            "kind":"audio_spectrum","audio_spectrum_volume":-1.0
        }})).is_err());
        assert!(shape(&serde_json::json!({"settings":{
            "kind":"audio_spectrum","audio_spectrum_volume":"loud"
        }})).is_err());
    }
}
