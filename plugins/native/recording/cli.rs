use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag, folder, output, seconds, rest @ ..] if flag == "--watch-input" && rest.len() <= 1 => {
            crate::watch_input::run(Path::new(folder), Path::new(output),
                rest.first().map(|v| v.to_str().ok_or("Invalid character name")).transpose()?, number(seconds, "seconds")?)?;
        }
        [flag, input, output, frame, character, files @ ..] if flag == "--add-recorded-voice" && !files.is_empty() => {
            let mut project = Project::load(Path::new(input))?;
            let output = Path::new(output);
            if !output.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")) {
                return Err("Choose a .json output for the native project".into());
            }
            let name = character.to_str().ok_or("Character name must be UTF-8")?;
            let profile = project.voice_characters.get(name).ok_or("Unknown character")?.clone();
            let mut tracks = scenario::recorded::prepare(scenario::Placement::new(&project)?, name.into(), profile,
                files.iter().map(std::path::PathBuf::from).collect(), number(frame, "frame")?)?;
            scenario::link_dialogue(&project, &mut tracks)?;
            crate::dialogue::place_tracks(&mut project, &mut Default::default(), tracks, false, 0)?;
            project.save(output)?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
