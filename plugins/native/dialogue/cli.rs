use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag, input, script, speakers, output, frame, directory] if flag == "--add-scenario" => {
            let mut project = Project::load(Path::new(input))?;
            let speakers = scenario::speakers(Path::new(speakers))?;
            let prepared = scenario::prepare(scenario::Placement::new(&project)?, Path::new(script), &speakers,
                number(frame, "frame")?, Path::new(directory))?;
            save_scenario(&mut project, prepared, Path::new(output))?;
        }
        [flag, input, script, output, frame, directory] if flag == "--add-project-scenario" => {
            let mut project = Project::load(Path::new(input))?;
            let prepared = scenario::prepare(scenario::Placement::new(&project)?, Path::new(script), &project.voice_characters,
                number(frame, "frame")?, Path::new(directory))?;
            save_scenario(&mut project, prepared, Path::new(output))?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
