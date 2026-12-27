use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag, input, output, id, config] if flag == "--letter-motion" => {
            let mut project = Project::load(Path::new(input))?;
            crate::letter_motion::apply(&mut project, number(id, "clip")?, Path::new(config))?;
            project.save(Path::new(output))?;
        }
        [flag, input, output] if flag == "--export-srt" => {
            subtitles::write(&Project::load(Path::new(input))?, Path::new(output))?;
        }
        [flag, input, subtitles, output] if flag == "--import-srt" => {
            let mut project = Project::load(Path::new(input))?;
            let path = Path::new(subtitles);
            let cues = subtitles::read(path, project.frame_rate_num, project.frame_rate_den)?;
            let tracks = subtitles::import_tracks(&project, cues, path)?;
            project.execute(EditCommand::AddTracks { tracks })?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, style] if flag == "--set-text-style" => {
            let style = fs::read(style).map_err(|error| format!("Could not read text style: {error}"))?;
            let style = serde_json::from_slice(&style).map_err(|error| format!("Invalid text style: {error}"))?;
            set_text_style(input, output, clip, Some(style))?;
        }
        [flag, input, output, clip] if flag == "--clear-text-style" => {
            set_text_style(input, output, clip, None)?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
