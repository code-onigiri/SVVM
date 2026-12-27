use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag, input, output, clip, track, offset, opts @ ..] if flag == "--matte" && (opts.is_empty() || opts == ["--invert"]) => {
            let mut project = Project::load(Path::new(input))?;
            let id = number(clip, "clip")?;
            let clip = project.tracks.iter_mut().flat_map(|t| &mut t.clips).find(|c| c.id == id).ok_or("Unknown clip")?;
            clip.matte = Some(scene_render::Matte {
                track_id: number(track, "track")?,
                offset: offset.to_str().and_then(|s| s.parse().ok()).ok_or("Invalid frame offset")?,
                invert: !opts.is_empty(),
            });
            project.validate()?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, clip, z, ordered] if flag == "--set-clip-depth" => {
            let mut project = Project::load(Path::new(input))?;
            project.execute(crate::document::display_command(&project, EditCommand::SetClipDepth {
                clip_id: number(clip, "clip ID")?,
                depth: crate::document::ClipDepth {
                    z: real(z, "Z")?,
                    ordered: ordered.to_str().and_then(|s| s.parse().ok()).ok_or("Z ordering must be true or false")?,
                },
            }))?;
            project.save(Path::new(output))?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
