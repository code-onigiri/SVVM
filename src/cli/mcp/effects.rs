use super::*;
use crate::document::{
    ClipAudio, ClipEcho, ClipEffect, ClipPlayback, InterpolationMode, Keyframe, TransformProperty,
};

pub(super) fn register(list: &mut Vec<Value>) {
    add(
        list,
        "svvm_list_effects",
        "List built-in and standard effect examples for svvm_add_effect. Optionally filter by ID or Japanese label.",
        &["query?"],
    );
    add(
        list,
        "svvm_set_effect_parameter",
        "Change a numeric effect parameter (zero-based). Supply interpolation to enable animation, or 'none' to freeze it at frame.",
        &[
            "project",
            "output",
            "scene?",
            "clip_id",
            "index",
            "parameter",
            "value",
            "frame",
            "interpolation?",
            "after?",
        ],
    );
    add(
        list,
        "svvm_get_effects",
        "List effects. For transitions use after=true to select the outgoing effect stack.",
        &["project", "scene?", "clip_id", "after?"],
    );
    add(
        list,
        "svvm_add_effect",
        "Add a built-in or standard effect from a native ClipEffect JSON object.",
        &["project", "output", "scene?", "clip_id", "effect", "after?"],
    );

    add(
        list,
        "svvm_edit_effect",
        "Replace an effect at its zero-based stack index.",
        &["project", "output", "scene?", "clip_id", "index", "effect", "after?"],
    );
    add(
        list,
        "svvm_remove_effect",
        "Remove an effect at its zero-based stack index.",
        &["project", "output", "scene?", "clip_id", "index", "after?"],
    );
    add(
        list,
        "svvm_reorder_effect",
        "Move an effect to a zero-based stack index.",
        &["project", "output", "scene?", "clip_id", "index", "to", "after?"],
    );
    add(
        list,
        "svvm_enable_effect",
        "Enable or disable an effect at its zero-based stack index.",
        &["project", "output", "scene?", "clip_id", "index", "enabled", "after?"],
    );
    add(
        list,
        "svvm_set_transform",
        "Set x, y, z, scale, rotation, opacity, volume, pan or speed.",
        &["project", "output", "scene?", "clip_id", "property", "value"],
    );
    add(
        list,
        "svvm_set_keyframe",
        "Set a transform keyframe with interpolation.",
        &[
            "project",
            "output",
            "scene?",
            "clip_id",
            "property",
            "frame",
            "value",
            "interpolation",
        ],
    );
    add(
        list,
        "svvm_remove_keyframe",
        "Remove a transform keyframe at a frame.",
        &["project", "output", "scene?", "clip_id", "property", "frame"],
    );
    add(
        list,
        "svvm_set_clip_audio",
        "Set clip volume and pan.",
        &["project", "output", "scene?", "clip_id", "volume", "pan"],
    );
    add(
        list,
        "svvm_set_clip_playback",
        "Set playback rate, pitch preservation, and looping.",
        &[
            "project",
            "output",
            "scene?",
            "clip_id",
            "value",
            "preserve_pitch",
            "looping",
        ],
    );
    add(
        list,
        "svvm_set_clip_fade",
        "Set audio fade-in and fade-out durations in seconds.",
        &["project", "output", "scene?", "clip_id", "fade_in", "fade_out"],
    );
    add(
        list,
        "svvm_set_clip_echo",
        "Set clip echo parameters.",
        &[
            "project",
            "output",
            "scene?",
            "clip_id",
            "enabled",
            "interval",
            "attenuation",
        ],
    );
    add(
        list,
        "svvm_set_audio_track",
        "Set the clip's audio track index.",
        &["project", "output", "scene?", "clip_id", "index"],
    );
    add(
        list,
        "svvm_set_source_offset",
        "Set a media clip's source offset in frames.",
        &["project", "output", "scene?", "clip_id", "frame"],
    );
}

fn clip_mut<'a>(project: &'a mut Project, args: &Value) -> Result<&'a mut crate::document::Clip, String> {
    let scene = scene_mut(project, args)?;
    scene
        .tracks
        .iter_mut()
        .find_map(|track| track.clips.iter_mut().find(|clip| clip.id == number(args, "clip_id")))
        .ok_or_else(|| format!("Clip {} not found", number(args, "clip_id")))
}
fn side(args: &Value) -> document::TransitionSide {
    if args["after"] == true {
        document::TransitionSide::After
    } else {
        document::TransitionSide::Before
    }
}

fn edit_effects(
    project: &mut Project,
    args: &Value,
    edit: impl FnOnce(&mut Vec<ClipEffect>) -> Result<(), String>,
) -> Result<(), String> {
    let clip = clip_mut(project, args)?;
    let mut effects = clip.effect_stack(side(args)).clone();
    edit(&mut effects)?;
    let command = clip.effect_command(side(args), effects);
    scene_mut(project, args)?.execute(command)?;
    Ok(())
}

fn effect_value(root: &Path, value: &Value) -> Result<ClipEffect, String> {
    if let Some(id) = value.get("standard").and_then(Value::as_str) {
        let entry = crate::standard::ENTRIES
            .iter()
            .find(|entry| entry.name == id)
            .ok_or_else(|| format!("Unknown standard effect: {id}"))?;
        let mut data = entry.create();
        let parameters = value
            .get("parameters")
            .and_then(Value::as_object)
            .ok_or("Standard effects require a parameters object")?;
        for (key, value) in parameters {
            if let Some(i) = entry.spec.params.iter().position(|p| p.key == key) {
                let p = entry.spec.params[i];
                let number = match p.kind {
                    crate::standard::Kind::Flag => value.as_bool().map(|v| v as u8 as f32),
                    crate::standard::Kind::Choice(names) => value
                        .as_str()
                        .and_then(|s| names.iter().position(|n| *n == s))
                        .map(|n| n as f32)
                        .or_else(|| value.as_u64().map(|n| n as f32)),
                    _ => value.as_f64().map(|v| v as f32),
                }
                .filter(|n| p.valid(*n))
                .ok_or_else(|| format!("Invalid {key} for {id}"))?;
                data.values[i] = number;
            } else if key == "Color" || key == "Color2" {
                let color = value
                    .as_str()
                    .and_then(crate::ymmp::parse_argb_hex)
                    .ok_or("Color must be #RRGGBB or #AARRGGBB")?;
                if key == "Color" {
                    data.color = Some(color);
                } else {
                    data.color2 = Some(color);
                }
            } else if entry.spec.text == Some(key.as_str()) {
                data.text = value
                    .as_str()
                    .ok_or_else(|| format!("{key} must be a string"))?
                    .to_owned();
            } else {
                return Err(format!("Unknown {id} parameter: {key}"));
            }
        }
        if entry.spec.file && !data.text.is_empty() {
            input(root, &data.text)?;
        }
        return Ok(ClipEffect::Standard(Box::new(data)));
    }
    serde_json::from_value(value.clone()).map_err(|e| format!("Invalid effect: {e}"))
}

fn property(name: &str) -> Result<TransformProperty, String> {
    match name {
        "scale" => Ok(TransformProperty::Scale),
        "x" => Ok(TransformProperty::PositionX),
        "y" => Ok(TransformProperty::PositionY),
        "z" => Ok(TransformProperty::PositionZ),
        "rotation" => Ok(TransformProperty::Rotation),
        "opacity" => Ok(TransformProperty::Opacity),
        "volume" => Ok(TransformProperty::Volume),
        "pan" => Ok(TransformProperty::Pan),
        "speed" => Ok(TransformProperty::Speed),
        _ => Err("Property must be scale, x, y, z, rotation, opacity, volume, pan, or speed".into()),
    }
}

fn interpolation(value: &str) -> Result<InterpolationMode, String> {
    match value {
        "linear" => Ok(InterpolationMode::Linear),
        "step" => Ok(InterpolationMode::Step),
        "spline" => Ok(InterpolationMode::Spline),
        "smoothstep" => Ok(InterpolationMode::Smoothstep),
        name => InterpolationMode::EASINGS
            .iter()
            .find(|e| e.3 == name)
            .map(|e| e.0)
            .ok_or_else(|| format!("Unknown interpolation: {name}")),
    }
}

pub(super) fn call(name: &str, root: &Path, args: &Value, project: &mut Project) -> Result<Value, String> {
    if name == "svvm_list_effects" {
        let query = args["query"].as_str().unwrap_or("").to_lowercase();
        let matches =
            |id: &str, label: &str| id.to_lowercase().contains(&query) || label.to_lowercase().contains(&query);
        let builtins = crate::effect_editor::builtin_effects()
            .filter_map(|effect| {
                let label = crate::effect_editor::label(effect);
                let example = json!(effect);
                matches(text(&example, "kind"), label).then(|| json!({"label":label,"example":example}))
            })
            .collect::<Vec<_>>();
        let entries = crate::standard::ENTRIES
            .iter()
            .filter(|entry| matches(&entry.name, entry.spec.label))
            .map(|entry| {
                let parameters: Vec<_> = entry
                    .spec
                    .params
                    .iter()
                    .map(|p| {
                        let mut data=json!({"name":p.key,"default":p.default,"min":p.min,"max":p.max});
                        match p.kind {
                            crate::standard::Kind::Flag=>data["default"]=json!(p.default!=0.),
                            crate::standard::Kind::Choice(names)=>data["choices"]=json!(names),
                            _=>{}
                        }
                        data
                    })
                    .collect();
                json!({"id":entry.name,"label":entry.spec.label,"parameters":parameters,"audio":entry.audio(),"text":entry.spec.text,"file":entry.spec.file,
                "example":{"standard":entry.name,"parameters":{}}})
            })
            .collect::<Vec<_>>();
        return Ok(json!({"standard_effects":entries,"built_in_effects":builtins}));
    }
    if name == "svvm_get_effects" {
        let clip = clip_mut(project, args)?;
        return serde_json::to_value(clip.effect_stack(side(args))).map_err(|e| e.to_string());
    }
    let clip_id = number(args, "clip_id");
    match name {
        "svvm_add_effect" => {
            let effect = effect_value(root, &args["effect"])?;
            edit_effects(project, args, |effects| {
                effects.push(effect);
                Ok(())
            })?;
        }
        "svvm_edit_effect" => {
            let effect = effect_value(root, &args["effect"])?;
            let index = usize::try_from(number(args, "index")).map_err(|_| "Effect index too large")?;
            edit_effects(project, args, |effects| {
                *effects.get_mut(index).ok_or("Effect index not found")? = effect;
                Ok(())
            })?;
        }
        "svvm_remove_effect" => {
            let index = usize::try_from(number(args, "index")).map_err(|_| "Effect index too large")?;
            edit_effects(project, args, |effects| {
                if index >= effects.len() {
                    return Err("Effect index not found".into());
                }
                effects.remove(index);
                Ok(())
            })?;
        }
        "svvm_reorder_effect" => {
            let index = usize::try_from(number(args, "index")).map_err(|_| "Effect index too large")?;
            let to = usize::try_from(number(args, "to")).map_err(|_| "Effect index too large")?;
            edit_effects(project, args, |effects| {
                if index >= effects.len() || to >= effects.len() {
                    return Err("Effect index not found".into());
                }
                let effect = effects.remove(index);
                effects.insert(to, effect);
                Ok(())
            })?;
        }
        "svvm_enable_effect" => {
            let index = usize::try_from(number(args, "index")).map_err(|_| "Effect index too large")?;
            let enabled = args["enabled"].as_bool().unwrap();
            edit_effects(project, args, |effects| {
                let effect = effects.get_mut(index).ok_or("Effect index not found")?;
                if let ClipEffect::Configured { enabled: state, .. } = effect {
                    *state = enabled;
                } else {
                    *effect = ClipEffect::Configured {
                        effect: Box::new(effect.clone()),
                        enabled,
                        remark: String::new(),
                    };
                }
                Ok(())
            })?;
        }
        "svvm_set_effect_parameter" => {
            let index = number(args, "index") as usize;
            let parameter = number(args, "parameter") as usize;
            let frame = number(args, "frame");
            let value = args["value"].as_f64().unwrap() as f32;
            let side = side(args);
            let clip = clip_mut(project, args)?;
            let effect = clip.effect_stack(side).get(index).ok_or("Effect index not found")?;
            if !(clip.start_frame..=clip.start_frame + clip.duration_frames).contains(&frame) {
                return Err("Frame outside clip".into());
            }
            let command = if let Some(mode) = args["interpolation"].as_str() {
                effect.channel_range(parameter).ok_or("Parameter cannot be animated")?;
                let mode = if mode == "none" {
                    None
                } else {
                    Some(interpolation(mode)?)
                };
                let mut effects =
                    crate::effect_editor::effect_animation_mode(clip, side, index, parameter, frame, mode);
                crate::effect_editor::set_parameter(&mut effects[index], parameter, value, frame)?;
                clip.effect_command(side, effects)
            } else {
                crate::effect_editor::change_value(clip, side, index, parameter, value, frame)?
            };
            scene_mut(project, args)?.execute(command)?;
        }
        "svvm_set_transform" => {
            let prop = property(text(args, "property"))?;
            let value = args["value"]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or("value must be finite")? as f32;
            scene_mut(project, args)?.execute(EditCommand::SetTransform {
                clip_id: Some(clip_id),
                property: prop,
                value,
            })?;
        }
        "svvm_set_keyframe" => {
            let prop = property(text(args, "property"))?;
            let frame = number(args, "frame");
            let value = args["value"]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or("value must be finite")? as f32;
            let mode = interpolation(text(args, "interpolation"))?;
            if !mode.valid() {
                return Err("Invalid interpolation".into());
            }
            let clip = clip_mut(project, args)?;
            let mut keys = clip.keyframes(prop).to_vec();
            match keys.binary_search_by_key(&frame, |k| k.frame) {
                Ok(i) => {
                    keys[i].value = value;
                    keys[i].interpolation = mode;
                }
                Err(i) => keys.insert(
                    i,
                    Keyframe {
                        frame,
                        value,
                        interpolation: mode,
                    },
                ),
            }
            scene_mut(project, args)?.execute(EditCommand::SetPropertyAnimation {
                clip_id,
                property: prop,
                keys,
                base: None,
            })?;
        }
        "svvm_remove_keyframe" => {
            let prop = property(text(args, "property"))?;
            let frame = number(args, "frame");
            let clip = clip_mut(project, args)?;
            let mut keys = clip.keyframes(prop).to_vec();
            let i = keys
                .binary_search_by_key(&frame, |k| k.frame)
                .map_err(|_| "Keyframe not found")?;
            keys.remove(i);
            scene_mut(project, args)?.execute(EditCommand::SetPropertyAnimation {
                clip_id,
                property: prop,
                keys,
                base: None,
            })?;
        }
        "svvm_set_clip_audio" => {
            let sound = ClipAudio {
                volume: args["volume"].as_f64().ok_or("Invalid volume")? as f32,
                pan: args["pan"].as_f64().ok_or("Invalid pan")? as f32,
            };
            if !sound.validate() {
                return Err("Invalid volume or pan range".into());
            }
            scene_mut(project, args)?.execute(EditCommand::SetClipAudio { clip_id, sound })?;
        }
        "svvm_set_clip_playback" => {
            let playback = ClipPlayback {
                percent: args["value"].as_f64().ok_or("Invalid playback rate")? as f32,
                preserve_pitch: args["preserve_pitch"].as_bool().unwrap(),
                looped: args["looping"].as_bool().unwrap(),
            };
            if !playback.validate() {
                return Err("Invalid playback rate".into());
            }
            scene_mut(project, args)?.execute(EditCommand::SetClipPlayback { clip_id, playback })?;
        }
        "svvm_set_clip_fade" => {
            let a = args["fade_in"]
                .as_f64()
                .filter(|n| n.is_finite() && *n >= 0.)
                .ok_or("Invalid fade_in")?;
            let b = args["fade_out"]
                .as_f64()
                .filter(|n| n.is_finite() && *n >= 0.)
                .ok_or("Invalid fade_out")?;
            let fade = crate::document::ClipFade {
                in_seconds: a as f32,
                out_seconds: b as f32,
            };
            if !fade.validate() {
                return Err("Invalid fade range".into());
            }
            scene_mut(project, args)?.execute(EditCommand::SetClipFade { clip_id, fade })?;
        }
        "svvm_set_clip_echo" => {
            let echo = ClipEcho {
                enabled: args["enabled"].as_bool().unwrap(),
                interval: args["interval"].as_f64().ok_or("Invalid interval")? as f32,
                attenuation: args["attenuation"].as_f64().ok_or("Invalid attenuation")? as f32,
            };
            if !echo.validate() {
                return Err("Invalid echo range".into());
            }
            scene_mut(project, args)?.execute(EditCommand::SetClipEcho { clip_id, echo })?;
        }
        "svvm_set_audio_track" => {
            scene_mut(project, args)?.execute(EditCommand::SetAudioTrackIndex {
                clip_id,
                index: usize::try_from(number(args, "index")).map_err(|_| "Audio track index too large")?,
            })?;
        }
        "svvm_set_source_offset" => {
            scene_mut(project, args)?.execute(EditCommand::SetClipSourceStart {
                clip_id,
                source_start_frame: number(args, "frame"),
            })?;
        }
        _ => return Err(format!("Unknown effects tool: {name}")),
    }
    Ok(json!({"clip_id":clip_id,"updated":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_effect_file_paths_outside_workspace() {
        let root = std::env::temp_dir();
        let entry = crate::standard::ENTRIES.iter().find(|e| e.spec.file).unwrap();
        let key = entry.spec.text.unwrap();
        let effect = json!({"standard":entry.name,"parameters":{(key):"../outside"}});
        assert!(effect_value(&root, &effect).unwrap_err().contains("workspace"));
    }
}
