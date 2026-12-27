use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag, input, output, config] if flag == "--generate-array" => {
            let mut project = Project::load(Path::new(input))?;
            crate::array_shapes::generate(&mut project, Path::new(config))?;
            project.save(Path::new(output))?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
