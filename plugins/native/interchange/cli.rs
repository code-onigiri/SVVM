use super::*;

pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag, input] if flag == "--inspect-ymmp" => {
            let report = ymmp::inspect(Path::new(input))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
            );
        }
        [flag, input] if matches!(flag.to_str(), Some("--inspect-exo" | "--inspect-aviutl" | "--inspect-aup" | "--inspect-aup2")) => {
            println!("{}", serde_json::to_string_pretty(&crate::exo::inspect_file(Path::new(input))?)
                .map_err(|error| error.to_string())?);
        }
        [flag, input] if flag == "--inspect-object" => {
            println!("{}", crate::exo::alias::inspect(Path::new(input))?);
        }
        [flag, input, output] if flag == "--export-exo2" => {
            let project = Project::load(Path::new(input))?;
            crate::exo::export_v2(&project, Path::new(output))?;
        }
        [flag, input, output] if flag == "--export-aup2" => {
            crate::exo::export_aup2(&Project::load(Path::new(input))?, Path::new(output))?;
        }
        [flag, input, output, id, text] if flag == "--set-aviutl-text" => {
            crate::exo::patch_text(Path::new(input), Path::new(output), number(id, "id")?, text.to_str().ok_or("Invalid text")?)?;
        }
        [flag, input, filter, output, trust] if flag == "--render-aviutl-filter" && trust == "--trust-filter" => {
            crate::exo::dll::render(Path::new(input), Path::new(filter), Path::new(output))?;
        }
        [flag, input, output, clip, script, params, trust] if flag == "--apply-aviutl-script" && trust == "--trust-script" => {
            let mut project = Project::load(Path::new(input))?;
            let id = number(clip, "clip id")?;
            let params: serde_json::Value = serde_json::from_slice(&fs::read(params).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            crate::exo::script::apply(&mut project, id, Path::new(script), &params)?;
            save_new_project(&project, Path::new(output))?;
        }
        [flag, input, output] if flag == "--export-object" => {
            let project = Project::load(Path::new(input))?;
            crate::exo::alias::export(&project, Path::new(output))?;
        }
        [flag, input, output] if flag == "--export-exo" => {
            crate::exo::export(&Project::load(Path::new(input))?, Path::new(output))?;
        }
        [flag, input, labels, output] if flag == "--import-labels" => {
            let mut project = Project::load(Path::new(input))?;
            crate::labels::import(&mut project, Path::new(labels))?;
            project.save(Path::new(output))?;
        }
        [flag, input, output] if flag == "--export-labels" => {
            crate::labels::export(&Project::load(Path::new(input))?, Path::new(output))?;
        }
        [flag, input, output, scene, item, text] if flag == "--set-ymmp-text" => {
            let scene = usize::try_from(number(scene, "scene index")?).map_err(|_| "Scene index is too large")?;
            let item = usize::try_from(number(item, "item index")?).map_err(|_| "Item index is too large")?;
            let text = text.to_str().ok_or("Text must be valid UTF-8")?;
            ymmp_patch::set_text(Path::new(input), Path::new(output), scene, item, text)?;
        }
        [flag, input, script, output, directory] if flag == "--add-ymmp-voices" => {
            let mut project = Project::load(Path::new(input))?;
            let output = Path::new(output);
            if !output.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")) {
                return Err("Choose a .json output for the native project".into());
            }
            let prepared = scenario::prepare_ymmp(scenario::Placement::new(&project)?, Path::new(script),
                &project.voice_characters, Path::new(directory))?;
            save_scenario(&mut project, prepared, output)?;
        }
        [flag, input, output, option] if flag == "--export-ymmp" && option == "--bundle-media" => {
            ymmp_export::write_bundle(Project::load(Path::new(input))?, Path::new(output))?;
        }
        [flag, input, output] if flag == "--export-ymmp" => {
            ymmp_export::write(&Project::load(Path::new(input))?, Path::new(output))?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
