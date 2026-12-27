use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag, ..] if matches!(flag.to_str(), Some("--spine-render" | "--spine-fixture")) => {
            return crate::spine::cli(arguments);
        }
        [flag, input, library, name] if flag == "--save-psd-expression" => {
            let path = Path::new(library);
            let mut expressions = if path.try_exists().map_err(|e| e.to_string())? {
                read_expressions(path)?
            } else { crate::psd::ExpressionLibrary::default() };
            expressions.save(name.to_str().ok_or("Invalid expression name")?, &Project::load(Path::new(input))?)?;
            save_expressions(path, &expressions)?;
        }
        [flag, input, library, name, output] if flag == "--apply-psd-expression" => {
            let mut project = Project::load(Path::new(input))?;
            read_expressions(Path::new(library))?.apply(name.to_str().ok_or("Invalid expression name")?, &mut project)?;
            project.save(Path::new(output))?;
        }
        [flag, library, layer, state] if flag == "--fix-psd-layer" => {
            let path = Path::new(library);
            let mut expressions = read_expressions(path)?;
            let fixed = match state.to_str() {
                Some("on") => true,
                Some("off") => false,
                _ => return Err("Expected on or off".into()),
            };
            expressions.set_manual(layer.to_str().ok_or("Invalid layer path")?, fixed);
            save_expressions(path, &expressions)?;
        }
        [flag, input, output, image, frame, duration, x] if flag == "--add-portrait" => {
            let mut project = Project::load(Path::new(input))?;
            let path = portrait::read(Path::new(image))?;
            let clip = Clip { portrait: None, source: Some(path),
            position_x: real(x, "X position")?,
            ..crate::document::clip(
                next_clip_id(&project)?, Path::new(image).file_stem().unwrap_or_default().to_string_lossy(),
                number(frame, "frame")?, number(duration, "duration")?, ClipKind::Image,
            ) };
            let id = next_track_id(&project)?;
            project.tracks.push(Track {
                id, name: "Portrait".into(), kind: TrackKind::Video,
                audio: Default::default(),
                visible: true, muted: false,
                color_argb: crate::document::DEFAULT_TRACK_COLOR,
                volume: 100.0,
                clips: vec![clip],
            });
            project.save(Path::new(output))?;
        }
        [flag, input, output, audio, closed, open, x, threshold, extra @ ..] if flag == "--add-mouth-animation" => {
            let blink = match extra {
                [] => None,
                [option, closed, open, interval, duration] if option == "--blink" => Some(lipsync::Blink {
                    closed_mouth: closed.into(),
                    open_mouth: open.into(),
                    interval_seconds: interval.to_str().and_then(|s| s.parse().ok()).ok_or("Invalid blink interval")?,
                    duration_seconds: duration.to_str().and_then(|s| s.parse().ok()).ok_or("Invalid blink duration")?,
                }),
                _ => return Err("Expected --blink CLOSED_BLINK OPEN_BLINK INTERVAL_SECONDS DURATION_SECONDS".into()),
            };
            let mut project = Project::load(Path::new(input))?;
            let placement = lipsync::Placement::new(&project, number(audio, "audio clip ID")?)?;
            let track = lipsync::prepare(
                placement,
                Path::new(closed),
                Path::new(open),
                real(x, "X position")?,
                real(threshold, "mouth threshold")?,
                blink,
            )?;
            project.execute(EditCommand::AddTracks { tracks: vec![track] })?;
            project.save(Path::new(output))?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
