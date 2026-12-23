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
        "Set project character profiles from a workspace-scoped JSON file.",
        &["project", "output", "profile_path"],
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
        "svvm_generate_scenario",
        "Generate linked speech and captions from a scenario file using configured project profiles.",
        &["project", "output", "script", "frame", "profile_path?"],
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

fn load_profiles(
    root: &Path,
    project: &Project,
    file: &str,
) -> Result<std::collections::BTreeMap<String, document::VoiceProfile>, String> {
    let path = input(root, file)?;
    let profiles = scenario::speakers(&path)?;
    let mut checked = project.clone();
    checked.voice_characters = profiles.clone();
    check_media(root, &mut checked)?;
    Ok(profiles)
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
            let profiles = load_profiles(root, project, text(args, "profile_path"))?;
            check_profiles(&profiles)?;
            project.voice_characters = profiles;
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
        "svvm_generate_scenario" => {
            let profiles = if let Some(file) = args.get("profile_path").and_then(Value::as_str) {
                load_profiles(root, project, file)?
            } else {
                project.voice_characters.clone()
            };
            if profiles.is_empty() {
                return Err("Configure voice profiles or provide profile_path".into());
            }
            check_profiles(&profiles)?;
            let script = input(root, text(args, "script"))?;
            let dir = generated_dir(root)?;
            let prepared = scenario::prepare(
                scenario::Placement::new(project)?,
                &script,
                &profiles,
                number(args, "frame"),
                &dir,
            )?;
            project.voice_characters = profiles;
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
