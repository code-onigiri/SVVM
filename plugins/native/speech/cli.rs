use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag, engine] if flag == "--list-speakers" => {
            let engine = engine.to_str().ok_or("Engine name must be UTF-8")?;
            let engine = serde_json::from_value(serde_json::Value::from(engine)).map_err(|e| e.to_string())?;
            println!("{}", serde_json::to_string_pretty(&voice::speakers(engine)?).map_err(|e| e.to_string())?);
        }
        [flag, input, output, frame, character, directory, text] if flag == "--add-dialogue" => {
            let mut project = Project::load(Path::new(input))?;
            let name = character.to_str().ok_or("Character name must be UTF-8")?;
            let profile = project.voice_characters.get(name).ok_or("Unknown character")?.clone();
            let text = text.to_str().ok_or("Dialogue must be valid UTF-8")?;
            let prepared = scenario::prepare_dialogue(scenario::Placement::new(&project)?, name.into(),
                text.into(), profile, None, number(frame, "frame")?, Path::new(directory))?;
            save_scenario(&mut project, prepared, Path::new(output))?;
        }
        [flag, input, output, frame, speaker, wav, text] if flag == "--add-voicevox" => {
            let mut project = Project::load(Path::new(input))?;
            let frame = number(frame, "frame")?;
            let speaker = u32::try_from(number(speaker, "VOICEVOX speaker ID")?)
                .map_err(|_| "Invalid VOICEVOX speaker ID")?;
            let text = text.to_str().ok_or("Dialogue must be valid UTF-8")?;
            let wav = Path::new(wav);
            let output = Path::new(output);
            add_voicevox(&mut project, frame, speaker, wav, text, output)?;
        }
        [flag, input, output, voice, directory, text, options @ ..] if flag == "--regenerate-dialogue" => {
            let mut ripple = false;
            let mut reading = None;
            let mut style = None;
            let mut tuning_fields = None;
            let mut timing_fields = None;
            let mut additional_time = None;
            let mut morphing_fields = None;
            let mut args = options.iter();
            while let Some(arg) = args.next() {
                if arg == "--ripple" && !ripple {
                    ripple = true;
                } else if arg == "--tuning" && tuning_fields.is_none() {
                    let mut fields = [""; 4];
                    for field in &mut fields {
                        *field = args.next().and_then(|value| value.to_str()).filter(|value| !value.starts_with("--"))
                            .ok_or("Expected --tuning SPEED PITCH INTONATION VOLUME")?;
                    }
                    tuning_fields = Some(fields);
                } else if arg == "--additional-time" && additional_time.is_none() {
                    additional_time = Some(args.next().and_then(|v| v.to_str()).filter(|v| !v.starts_with("--"))
                        .ok_or("Expected --additional-time SECONDS")?);
                } else if arg == "--timing" && timing_fields.is_none() {
                    let mut fields = [""; 3];
                    for field in &mut fields {
                        *field = args.next().and_then(|value| value.to_str()).filter(|value| !value.starts_with("--"))
                            .ok_or("Expected --timing PRE POST PAUSE")?;
                    }
                    timing_fields = Some(fields);
                } else if arg == "--morphing" && morphing_fields.is_none() {
                    let mut fields = [""; 2];
                    for field in &mut fields {
                        *field = args.next().and_then(|value| value.to_str()).filter(|value| !value.starts_with("--"))
                            .ok_or("Expected --morphing STYLE RATE")?;
                    }
                    morphing_fields = Some(fields);
                } else if arg == "--reading" && reading.is_none() {
                    reading = Some(args.next().and_then(|value| value.to_str()).filter(|value| !value.starts_with("--"))
                        .ok_or("Expected UTF-8 text after --reading")?);
                } else if arg == "--style" && style.is_none() {
                    style = Some(match args.next().and_then(|value| value.to_str()).filter(|value| !value.starts_with("--"))
                        .ok_or("Expected --style ID (or default)")? {
                        "default" => "",
                        value => value,
                    });
                } else {
                    return Err("Expected --reading READING, --style ID, --tuning SPEED PITCH INTONATION VOLUME, --timing PRE POST PAUSE, --additional-time SECONDS, --morphing STYLE RATE or --ripple once each".into());
                }
            }
            if Path::new(output).extension().is_none_or(|ext| ext != "json") {
                return Err("Choose a .json project destination".into());
            }
            let mut project = Project::load(Path::new(input))?;
            let id = number(voice, "voice clip ID")?;
            let text = text.to_str().ok_or("Dialogue must be valid UTF-8")?;
            let tuning = if tuning_fields.is_some() || timing_fields.is_some() || morphing_fields.is_some() || additional_time.is_some() {
                let (clip, _) = crate::regenerate::retake_sources(&project, id)?;
                let mut tuning = clip.voice.as_ref().ok_or("セリフの音声を指定してください。")?.custom_tuning;
                if let Some(fields) = tuning_fields {
                    let fields = voice::VoiceTuning::from_fields(fields)?;
                    tuning.speed = fields.speed;
                    tuning.pitch = fields.pitch;
                    tuning.intonation = fields.intonation;
                    tuning.volume = fields.volume;
                }
                if let Some(fields) = timing_fields {
                    tuning = tuning.with_timing(fields)?;
                }
                if let Some(seconds) = additional_time {
                    tuning = tuning.with_additional_time(seconds)?;
                }
                if let Some(fields) = morphing_fields {
                    tuning = tuning.with_morphing(fields)?;
                }
                Some(tuning)
            } else {
                None
            };
            let mut prepared = scenario::Retake::new(&project, id, reading, tuning, style, None)?.synthesize(text.to_owned(), Path::new(directory))?;
            project.execute(prepared.retake(&project, id, ripple)?)?;
            project.save(Path::new(output))?;
            prepared.keep_audio();
        }
        [flag, input, output, speakers] if flag == "--set-voice-characters" => {
            let mut project = Project::load(Path::new(input))?;
            project.voice_characters = scenario::speakers(Path::new(speakers))?;
            project.save(Path::new(output))?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
