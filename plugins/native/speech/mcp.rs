use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

static AUDIO_DIR_ID: AtomicU64 = AtomicU64::new(0);

pub(super) fn register(list: &mut Vec<Value>) {
    add(
        list,
        "svvm_voicevox_speakers",
        "List installed speakers and talk styles for an engine.",
        &["engine?"],
    );
    add(
        list,
        "svvm_import_zundamon",
        "Convert a layered portrait PSD or ZIP (Mouth/口 group, optional Eyes/目, or Zundamon 2.3) to mouth/blink images and a profile_path for svvm_set_voice_profiles. Requires zundamon on PATH.",
        &["source"],
    );
    add(
        list,
        "svvm_set_voice_profiles",
        "Replace character profiles with either an inline profiles map or a workspace JSON profile_path.",
        &["project", "output", "profile_path?", "profiles?"],
    );
    add(
        list,
        "svvm_set_pronunciation",
        "Add or replace one project-wide pronunciation mapping.",
        &["project", "output", "term", "reading"],
    );
    add(
        list,
        "svvm_synthesize_dialogue",
        "Generate audio and a linked caption using a configured character or explicit source and style.",
        &[
            "project",
            "output",
            "character",
            "text",
            "frame",
            "style_id?",
            "source?",
            "reading?",
        ],
    );
    add(
        list,
        "svvm_write_scenario",
        "Save ordered character/text lines as a new .csv or .tsv scenario for editing. Does not synthesize audio.",
        &["output", "lines"],
    );
    add(
        list,
        "svvm_check_scenario",
        "Check a script file or inline lines against the project cast without synthesis. Shows pronunciation substitutions and missing speakers. Optionally replace cast with profiles or profile_path for this check.",
        &["project", "script?", "lines?", "profile_path?", "profiles?"],
    );
    add(
        list,
        "svvm_generate_scenario",
        "Generate linked voices, captions and configured portraits in order. Supply either script or inline lines. Uses project cast unless replaced with profiles or profile_path. Check first with svvm_check_scenario.",
        &["project", "output", "script?", "lines?", "frame", "profile_path?", "profiles?"],
    );
    add(
        list,
        "svvm_get_dialogue",
        "Read dialogue in timeline order with clip IDs for svvm_regenerate_dialogue, frame timing, speaker styles, text and readings.",
        &["project", "scene?", "character?"],
    );
    add(
        list,
        "svvm_regenerate_dialogue",
        "Regenerate a dialogue clip and its linked caption; optional tuning overrides are JSON.",
        &[
            "project",
            "output",
            "clip_id",
            "text?",
            "reading?",
            "style_id?",
            "character?",
            "tuning?",
            "ripple?",
        ],
    );
    add(
        list,
        "svvm_add_recorded_voice",
        "Add one recorded audio file with a caption from its .txt sidecar or filename.",
        &["project", "output", "character", "audio", "frame"],
    );
    add(
        list,
        "svvm_read_scenario",
        "Parse a scenario file into character and dialogue rows.",
        &["script"],
    );
}

fn generated_dir(root: &Path) -> Result<PathBuf, String> {
    for _ in 0..100 {
        let id = AUDIO_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let path = root.join(format!("generated-speech-{}-{id}", std::process::id()));
        if !path.exists() {
            return Ok(path);
        }
    }
    Err("Could not allocate a unique generated audio directory".into())
}

fn load_profiles(root: &Path, project: &mut Project, args: &Value) -> Result<(), String> {
    match (args.get("profile_path"), args.get("profiles")) {
        (Some(_), None) => project.voice_characters = scenario::speakers(&input(root, text(args, "profile_path"))?)?,
        (None, Some(profiles)) => {
            project.voice_characters = serde::Deserialize::deserialize(profiles)
                .map_err(|e| format!("Invalid profiles: {e}"))?;
            for profile in project.voice_characters.values_mut() {
                if let document::VoiceProfile::Configured { portrait: Some(folder), .. } = profile {
                    *folder = workspace::directory(root, folder)?.to_str().ok_or("Expected UTF-8 path")?.into();
                }
            }
            document::validate_characters(&project.voice_characters)?;
        }
        _ => return Err("Provide exactly one of profiles or profile_path".into()),
    }
    check_media(root, project)
}

fn scenario_lines(root: &Path, args: &Value) -> Result<Vec<scenario::Line>, String> {
    match (args.get("script"), args["lines"].as_array()) {
        (Some(_), None) => scenario::read(&input(root, text(args, "script"))?),
        (None, Some(lines)) => Ok(lines.iter().map(|line| scenario::Line {
            character: text(line, "character").into(),
            text: text(line, "text").into(),
        }).collect()),
        _ => Err("Provide exactly one of script or lines".into()),
    }
}

fn plugin_voice_opted_in() -> bool {
    std::env::var("SVVM_MCP_PLUGINS").as_deref() == Ok("1")
}

fn require_plugin_voice() -> Result<(), String> {
    plugin_voice_opted_in().then_some(()).ok_or_else(|| "Plugin speech requires SVVM_MCP_PLUGINS=1".into())
}

fn check_source(source: &voice::Source) -> Result<(), String> {
    if source.engine == voice::Engine::Plugin {
        require_plugin_voice()?;
        require_exposed(&source.model, "voice")?;
    }
    Ok(())
}

fn check_profiles(profiles: &std::collections::BTreeMap<String, document::VoiceProfile>) -> Result<(), String> {
    for profile in profiles.values() { check_source(profile.source())?; }
    Ok(())
}

pub(super) fn call(name: &str, root: &Path, args: &Value, project: &mut Project) -> Result<Value, String> {
    match name {
        "svvm_import_zundamon" => {
            let folder = crate::portrait::import_zundamon(&input(root, text(args, "source"))?, root)?;
            let folder = folder.strip_prefix(root).map_err(|e| e.to_string())?;
            Ok(json!({"folder":folder,"profile_path":folder.join("speakers.json")}))
        }
        "svvm_voicevox_speakers" => {
            let engine = args
                .get("engine")
                .map(|value| {
                    serde_json::from_value::<voice::Engine>(value.clone())
                        .map_err(|e| format!("Invalid engine: {e}"))
                })
                .transpose()?
                .unwrap_or_default();
            if engine == voice::Engine::Plugin {
                require_plugin_voice()?;
                // The speaker query invokes every enabled provider.
                for plugin in crate::plugins::registry::list()?.iter().filter(|p| p.enabled && p.manifest.voice) {
                    require_exposed(&plugin.manifest.plugin.id, "voice")?;
                }
            }
            Ok(json!({"speakers":voice::speakers(engine)?}))
        }
        "svvm_set_voice_profiles" => {
            load_profiles(root, project, args)?;
            check_profiles(&project.voice_characters)?;
            Ok(json!({"characters":project.voice_characters.keys().collect::<Vec<_>>() }))
        }
        "svvm_set_pronunciation" => {
            let term = text(args, "term").trim();
            let reading = text(args, "reading").trim();
            if term.is_empty() || reading.is_empty() || !document::valid_pronunciation_value(reading) {
                return Err("term and reading must be nonempty; reading cannot contain control characters".into());
            }
            project.pronunciation.insert(term.to_owned(), reading.to_owned());
            Ok(json!({"term":term,"reading":reading}))
        }
        "svvm_synthesize_dialogue" => {
            let character = text(args, "character");
            let style = args
                .get("style_id")
                .map(|value| {
                    value
                        .as_u64()
                        .ok_or("style_id must be a nonnegative integer")
                        .and_then(|id| u32::try_from(id).map_err(|_| "style_id exceeds u32"))
                })
                .transpose()?;
            let source = args
                .get("source")
                .map(|value| {
                    let source = serde_json::from_value::<voice::Source>(value.clone())
                        .map_err(|e| format!("Invalid source: {e}"))?;
                    source.validate()?;
                    Ok::<_, String>(source)
                })
                .transpose()?;
            let existing = project.voice_characters.get(character);
            if existing.is_none() && style.is_none() {
                return Err(format!(
                    "No voice profile configured for {character:?}; provide style_id"
                ));
            }
            if let Some(source) = source.as_ref().or_else(|| existing.map(document::VoiceProfile::source)) {
                check_source(source)?;
            }
            let profile = match existing {
                Some(profile) if source.is_none() && style.is_none() => profile.clone(),
                _ => document::VoiceProfile::Configured {
                    source: source.unwrap_or_else(|| existing.map(|p| p.source().clone()).unwrap_or_default()),
                    style: style.unwrap_or_else(|| existing.map(|p| p.settings().0).unwrap_or_default()),
                    tuning: existing.map(|p| p.settings().1).unwrap_or_default(),
                    portrait: existing.and_then(|p| p.portrait()).map(str::to_owned),
                    defaults: existing.and_then(|p| p.defaults()).cloned().map(Box::new),
                },
            };
            let dir = generated_dir(root)?;
            let prepared = scenario::prepare_dialogue(
                scenario::Placement::new(project)?,
                character.into(),
                text(args, "text").into(),
                profile,
                args["reading"].as_str().map(str::to_owned),
                number(args, "frame"),
                &dir,
            )?;
            place(project, prepared, &dir)
        }
        "svvm_write_scenario" => {
            let lines = scenario_lines(root, args)?;
            publish(&root.join(text(args, "output")), |file| scenario::write(file, &lines))
        }
        "svvm_get_dialogue" => {
            let scene = scene_mut(project, args)?;
            let mut captions = std::collections::HashMap::<u64, Vec<u64>>::new();
            for clip in scene.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.is_caption()) {
                if let Some(group) = clip.group_id {
                    captions.entry(group).or_default().push(clip.id);
                }
            }
            let mut clips: Vec<_> = scene.tracks.iter().flat_map(|t| &t.clips)
                .filter_map(|clip| Some((clip, clip.voice.as_ref()?)))
                .filter(|(_, voice)| args["character"].as_str().is_none_or(|c| c == voice.character))
                .collect();
            clips.sort_unstable_by_key(|(clip, _)| (clip.start_frame, clip.id));
            let lines = clips.into_iter().map(|(clip, voice)| json!({
                "clip_id":clip.id,"group_id":clip.group_id,"frame":clip.start_frame,"duration":clip.duration_frames,
                "caption_ids":clip.group_id.and_then(|id| captions.get(&id)).map(Vec::as_slice).unwrap_or_default(),
                "character":voice.character,"text":voice.text,"reading":voice.spoken_text,
                "locked":clip.preview_locked,
                "face_image":clip.voice_face.as_ref().and_then(|face| face.source.as_deref())
                    .and_then(|path| std::path::Path::new(path).file_name()).and_then(|name| name.to_str()),
                "style_id":voice.speaker,"source":voice.source,"custom_reading":voice.custom_reading
            })).collect::<Vec<_>>();
            Ok(json!({"lines":lines,"profiles":project.voice_characters}))
        }
        "svvm_check_scenario" | "svvm_generate_scenario" => {
            let lines = scenario_lines(root, args)?;
            if lines.is_empty() {
                return Err("Script has no dialogue".into());
            }
            if args.get("profile_path").is_some() || args.get("profiles").is_some() {
                load_profiles(root, project, args)?;
            }
            let profiles = &project.voice_characters;
            if name == "svvm_check_scenario" {
                let mut missing = std::collections::BTreeSet::new();
                let mut rows = Vec::with_capacity(lines.len());
                for (i, line) in lines.iter().enumerate() {
                    if line.text.trim().is_empty() {
                        return Err(format!("Scenario row {}: empty dialogue", i + 1));
                    }
                    if !profiles.contains_key(&line.character) {
                        missing.insert(&line.character);
                    }
                    rows.push(json!({"row":i+1,"character":line.character,"text":line.text,
                        "reading":scenario::spoken_text(&line.text, &project.pronunciation)}));
                }
                let mut result = json!({"missing_characters":missing,
                    "characters":profiles.keys().collect::<Vec<_>>(),"line_count":lines.len()});
                result["lines"] = Value::Array(rows);
                return Ok(result);
            }
            if profiles.is_empty() {
                return Err("Configure voice profiles or provide profiles or profile_path".into());
            }
            check_profiles(profiles)?;
            let dir = generated_dir(root)?;
            let prepared = scenario::prepare_draft(
                scenario::Placement::new(project)?,
                lines,
                profiles,
                number(args, "frame"),
                &dir,
            )?;
            place(project, prepared, &dir)
        }
        "svvm_regenerate_dialogue" => {
            let clip_id = number(args, "clip_id");
            let reading = args.get("reading").and_then(Value::as_str);
            let text_override = args.get("text").and_then(Value::as_str);
            let tuning = args
                .get("tuning")
                .cloned()
                .map(serde_json::from_value::<voice::VoiceTuning>)
                .transpose()
                .map_err(|e| format!("Invalid tuning: {e}"))?;
            let style = args.get("style_id").and_then(Value::as_u64).map(|id| id.to_string());
            let character = args.get("character").and_then(Value::as_str);
            let line = project.tracks.iter().flat_map(|track| &track.clips).find(|clip| clip.id == clip_id)
                .and_then(|clip| clip.voice.as_ref()).ok_or("Dialogue clip not found")?;
            let source = character.and_then(|name| project.voice_characters.get(name))
                .map(document::VoiceProfile::source).unwrap_or(&line.source);
            check_source(source)?;
            let retake = scenario::Retake::new(project, clip_id, reading, tuning, style.as_deref(), character)?;
            let text = text_override.unwrap_or_else(|| {
                project
                    .tracks
                    .iter()
                    .flat_map(|track| &track.clips)
                    .find(|clip| clip.id == clip_id)
                    .map_or("", |clip| clip.voice.as_ref().map_or("", |line| line.text.as_str()))
            });
            let dir = generated_dir(root)?;
            let mut prepared = retake.synthesize(text.to_owned(), &dir)?;
            let ripple = args.get("ripple").and_then(Value::as_bool).unwrap_or(false);
            project.execute(prepared.retake(project, clip_id, ripple)?)?;
            prepared.keep_audio();
            Ok(
                json!({"clip_id":clip_id,"generated_audio_directory":dir.strip_prefix(root).unwrap().to_string_lossy()}),
            )
        }
        "svvm_add_recorded_voice" => {
            let audio = input(root, text(args, "audio"))?;
            let profile = project
                .voice_characters
                .get(text(args, "character"))
                .cloned()
                .ok_or_else(|| format!("No voice profile configured for {:?}", text(args, "character")))?;
            let mut tracks = scenario::recorded::prepare(
                scenario::Placement::new(project)?,
                text(args, "character").to_owned(),
                profile,
                vec![audio],
                number(args, "frame"),
            )?;
            scenario::link_dialogue(project, &mut tracks)?;
            crate::dialogue::place_tracks(project, &mut Default::default(), tracks, false, 0)?;
            Ok(json!({"character":text(args,"character")}))
        }
        "svvm_read_scenario" => {
            let script = input(root, text(args, "script"))?;
            let lines = scenario::read(&script)?;
            Ok(
                json!({"lines":lines.into_iter().map(|line| json!({"character":line.character,"text":line.text})).collect::<Vec<_>>()}),
            )
        }
        _ => Err(format!("Unknown speech tool {name}")),
    }
}

fn place(project: &mut Project, mut prepared: scenario::PreparedScenario, dir: &Path) -> Result<Value, String> {
    let tracks = prepared.take_tracks(project)?;
    let voices: Vec<_> = tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter_map(|c| c.voice.as_ref().map(|_| c.id))
        .collect();
    crate::dialogue::place_tracks(project, &mut Default::default(), tracks, false, 0)?;
    prepared.keep_audio();
    Ok(json!({"generated_audio_directory":dir.file_name().and_then(|s|s.to_str()),"voice_ids":voices}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_speech_listing_requires_mcp_opt_in() {
        if plugin_voice_opted_in() {
            return;
        }
        let error = call(
            "svvm_voicevox_speakers",
            Path::new("."),
            &json!({"engine":"plugin"}),
            &mut blank(),
        ).unwrap_err();
        assert!(error.contains("SVVM_MCP_PLUGINS=1"));
    }

    #[test]
    fn rejects_unknown_engine_before_network_access() {
        let error = call(
            "svvm_voicevox_speakers",
            Path::new("."),
            &json!({"engine":"not_an_engine"}),
            &mut blank(),
        )
        .unwrap_err();
        assert!(error.contains("Invalid engine"));
    }

    #[test]
    fn explicit_source_requires_valid_source_data() {
        let error = call(
            "svvm_synthesize_dialogue",
            Path::new("."),
            &json!({
                "character":"speaker",
                "text":"hello",
                "frame":0,
                "style_id":0,
                "source":{"engine":"unknown","model":"","voice":""}
            }),
            &mut blank(),
        )
        .unwrap_err();
        assert!(error.contains("Invalid source"));
    }

    #[test]
    fn generated_audio_directories_are_distinct_and_workspace_relative() {
        let root = std::env::temp_dir().join(format!("svvm-mcp-speech-test-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let first = generated_dir(&root).unwrap();
        let second = generated_dir(&root).unwrap();
        assert_ne!(first, second);
        assert!(first.strip_prefix(&root).is_ok());
        assert!(!first.file_name().unwrap().to_string_lossy().starts_with('.'));
        fs::remove_dir_all(root).unwrap();
    }
}
