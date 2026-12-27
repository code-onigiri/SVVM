use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag, input] if flag == "--detect-cuts" => {
            let report = crate::auto_sfx::detect_cuts(&Project::load(Path::new(input))?, &Default::default())?;
            println!("{}", serde_json::to_string(&report).map_err(|e| e.to_string())?);
        }
        [flag, input] if flag == "--suggest-sfx" => {
            let report = crate::auto_sfx::propose(&Project::load(Path::new(input))?);
            println!("{}", serde_json::to_string(&report).map_err(|e| e.to_string())?);
        }
        [flag, input, output, sound, frames @ ..] if flag == "--apply-sfx" && !frames.is_empty() => {
            let mut project = Project::load(Path::new(input))?;
            let frames = frames.iter().map(|f| number(f, "frame")).collect::<Result<Vec<_>, _>>()?;
            crate::auto_sfx::apply(&mut project, Path::new(sound), &frames)?;
            project.save(Path::new(output))?;
        }
        [flag, input, output, id, property, expr] if flag == "--bake-motion" => {
            let mut project = Project::load(Path::new(input))?;
            crate::numeric_motion::bake(&mut project, number(id, "clip")?, property.to_str().ok_or("Invalid property")?,
                expr.to_str().ok_or("Invalid expression")?)?;
            project.save(Path::new(output))?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
