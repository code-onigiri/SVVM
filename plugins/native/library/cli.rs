use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag, source, time, output] if flag == "--thumbnail" => {
            let seconds = time.to_str().and_then(|text| text.parse::<f64>().ok())
                .filter(|value| value.is_finite() && *value >= 0.0)
                .ok_or("Thumbnail time must be a non-negative finite number")?;
            let output = Path::new(output);
            if output.extension().is_none_or(|extension| extension != "png") {
                return Err("Choose a .png destination".into());
            }
            thumbnail::write(Path::new(source), seconds, output)?;
        }
        [flag, input, output, clips @ ..] if flag == "--save-template" && !clips.is_empty() => {
            let project = Project::load(Path::new(input))?;
            let selection = clips.iter().map(|id| number(id, "clip ID")).collect::<Result<BTreeSet<_>, _>>()?;
            Template::capture(&project, &selection)?.save(Path::new(output))?;
        }
        [flag, input, output, scene] if flag == "--save-scene-template" => {
            let output = Path::new(output);
            if output.extension().is_none_or(|extension| extension != "svvms") {
                return Err("Choose a .svvms destination".into());
            }
            if fs::symlink_metadata(output).is_ok() {
                return Err("The scene template destination already exists".into());
            }
            let project = Project::load(Path::new(input))?;
            let template = crate::scene_template::capture(&project, 0, scene_index(scene)?)?;
            crate::scene_template::save(template, output)?;
        }
        [flag, input, template, output] if flag == "--insert-scene-template" => {
            let output = Path::new(output);
            if output.extension().is_none_or(|extension| extension != "json") {
                return Err("Choose a .json project destination".into());
            }
            if fs::symlink_metadata(output).is_ok() {
                return Err("The project destination already exists".into());
            }
            let mut project = Project::load(Path::new(input))?;
            crate::restore_active_scene(&mut project);
            let template = crate::scene_template::load(Path::new(template))?;
            crate::insert_scene_template(&mut project, &mut crate::document::History::default(), template)?;
            crate::project_for_save(&project, project.selected_timeline_index).save(output)?;
        }
        [flag, input, path, output, clips @ ..] if flag == "--apply-template-effects" && !clips.is_empty() => {
            let mut project = Project::load(Path::new(input))?;
            let (side, clips) = match clips {
                [flag, rest @ ..] if flag == "--after" => (crate::document::TransitionSide::After, rest),
                _ => (crate::document::TransitionSide::Before, clips),
            };
            let selection = clips.iter().map(|id| number(id, "clip ID")).collect::<Result<BTreeSet<_>, _>>()?;
            let effects = Template::read(Path::new(path))?.effects(&project, side)?;
            effects.paste(&mut project, &mut Default::default(), &selection, side, true)?;
            project.save(Path::new(output))?;
        }
        [flag, input, path, output, frame] if flag == "--insert-template" => {
            let mut project = Project::load(Path::new(input))?;
            let tracks = Template::load(Path::new(path))?.place(&project, number(frame, "frame")?)?;
            project.execute(EditCommand::AddTracks { tracks })?;
            project.save(Path::new(output))?;
        }
        [flag, input] if flag == "--media-usage" => {
            let project = Project::load(Path::new(input))?;
            println!("{}", serde_json::Value::Array(relink::usage(&project)));
        }
        [flag, input, output, id, new] if flag == "--relink-id" => {
            let mut project = Project::load(Path::new(input))?;
            let count = relink::replace_id(&mut project, id.to_str().ok_or("Invalid asset ID")?, Path::new(new))?;
            project.save(Path::new(output))?;
            println!("Relinked {count} clips");
        }
        [flag, input, output, old, new] if flag == "--relink-media" => {
            let mut project = Project::load(Path::new(input))?;
            let count = relink::replace(&mut project, Path::new(old), Path::new(new))?;
            project.save(Path::new(output))?;
            println!("Relinked {count} clips");
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
