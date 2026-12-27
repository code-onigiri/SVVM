use super::{parse_manifest, valid_id};
use crate::document::Project;
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path};

pub(crate) fn init(dir: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err(format!("invalid plugin id: {id}"));
    }
    fs::create_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let manifest = dir.join("plugin.toml");
    let toml = format!(r#"[plugin]
id = "{id}"
name = "{id}"
version = "0.1.0"
api_version = 2
capabilities = ["timeline.edit"]
permissions = ["lua"]

[[commands]]
id = "example"
name = "Example"
kind = "lua"
entry = "example.lua"

"#);
    fs::write(&manifest, toml).map_err(|e| format!("{}: {e}", manifest.display()))?;
    fs::write(dir.join("example.lua"), r#"local input = ...
return {steps = {{name = "svvm_add_text", arguments = {
    track_id = input.timeline.tracks[1].id, frame = input.frame,
    duration = 90, text = "Hello from SVVM"
}}}}
"#)
        .map_err(|e| format!("{}: {e}", dir.join("example.lua").display()))
}

pub(super) fn validate_standalone_entries(dir: &Path, manifest: &super::Manifest) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(file) = &manifest.plugin.preview
        && !dir.join(file).symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err(format!("Missing or invalid preview library: {file}"));
    }
    if let Some(file) = &manifest.plugin.frontend
        && !dir.join(file).symlink_metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) {
        return Err(format!("Missing or non-executable frontend: {file}"));
    }
    Ok(())
}

pub(crate) fn validate(dir: &Path) -> Result<Value, String> {
    let manifest_path = dir.join("plugin.toml");
    let text = fs::read_to_string(&manifest_path).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let manifest = parse_manifest(&text)?;
    if !valid_id(&manifest.plugin.id) {
        return Err(format!("invalid plugin id: {}", manifest.plugin.id));
    }
    validate_standalone_entries(dir, &manifest)?;
    let mut entries = std::collections::BTreeMap::new();
    for command in &manifest.commands {
        if let Some(previous) = entries.insert(command.entry.as_str(), command.kind.as_str())
            && (previous != "native" || command.kind != "native") {
            return Err(format!("duplicate entry: {}", command.entry));
        }
        let relative = Path::new(&command.entry);
        if relative.is_absolute() || relative.components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
            return Err(format!("invalid entry path: {}", command.entry));
        }
        let path = dir.join(relative);
        if !path.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
            return Err(format!("missing entry file: {}", path.display()));
        }
        #[cfg(unix)]
        if command.kind == "external" {
            use std::os::unix::fs::PermissionsExt;
            if path.metadata().map_err(|e| e.to_string())?.permissions().mode() & 0o111 == 0 {
                return Err(format!("not executable: {}", path.display()));
            }
        }
        if matches!(command.kind.as_str(), "shader" | "transition") {
            let source = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if source.trim().is_empty() {
                return Err(format!("empty shader entry: {}", path.display()));
            }
        }
    }
    let extensions = manifest.commands.iter().map(|cmd| json!({
        "id": cmd.id, "role": cmd.role(), "inputs": cmd.inputs, "layout": cmd.layout,
        "expose": manifest.plugin.api_version == 1 || cmd.expose
    })).collect::<Vec<_>>();
    Ok(json!({"valid": true, "id": manifest.plugin.id, "commands": manifest.commands.len(),
        "extensions":extensions, "frontend":manifest.plugin.frontend, "preview":manifest.plugin.preview, "inspector":manifest.inspector}))
}

pub(crate) fn doctor(project: &Project) -> Result<Value, String> {
    let plugins = super::registry::list()?;
    let mut missing = BTreeSet::new();
    let mut disabled = BTreeSet::new();
    let mut affected = Vec::new();
    for (scene, timeline) in std::iter::once(project).chain(&project.additional_scenes).enumerate() {
    for (track_index, track) in timeline.tracks.iter().enumerate() {
        for clip in &track.clips {
            let Some(effect) = &clip.plugin_effect else { continue; };
            for (row, (plugin, command, enabled)) in std::iter::once((&effect.plugin, &effect.command, effect.enabled))
                .chain(effect.stack.iter().map(|row| (&row.plugin, &row.command, row.enabled))).enumerate()
            {
                if !enabled { continue; }
                let available = plugins.iter().find(|p| p.manifest.plugin.id == *plugin);
                let issue = match available {
                    None => { missing.insert(plugin.clone()); Some("missing") },
                    Some(p) if !p.enabled => { disabled.insert(plugin.clone()); Some("disabled") },
                    Some(p) if !p.manifest.commands.iter().any(|c| c.id == *command && c.kind == "shader" && !c.generator) => {
                        missing.insert(format!("{plugin}:{command}")); Some("missing-command")
                    }
                    _ => None,
                };
                if let Some(issue) = issue {
                    affected.push(json!({"scene": scene, "track": track_index, "clip": clip.id, "start_frame": clip.start_frame,
                        "end_frame": clip.start_frame.saturating_add(clip.duration_frames), "plugin": plugin,
                        "command": command, "row": row, "issue": issue}));
                }
            }
        }
    }
    }
    Ok(json!({"missing": missing, "disabled": disabled, "affected": affected}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_reports_an_inspector_without_command_files() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        fs::write(dir.join("plugin.toml"), r#"
            [plugin]
            id = "org.example.inspector"
            name = "Inspector"
            version = "1.0.0"
            api_version = 3
            capabilities = ["ui.inspector"]
            permissions = []

            [inspector]
            id = "org.example.inspector"
            label = "Compact"
            layout = "stacked"
            top_left = true
            properties = ["z", "x"]
        "#).unwrap();
        let report = validate(dir).unwrap();
        assert_eq!(report["commands"], 0);
        assert_eq!(report["inspector"]["id"], "org.example.inspector");
        assert_eq!(report["inspector"]["properties"], json!(["z", "x"]));
    }

    #[test]
    fn initialized_sdk_plugin_validates_and_returns_a_timeline_edit() {
        let dir = std::env::temp_dir().join(format!("svvm-plugin-dev-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        init(&dir, "org.example.test").unwrap();
        let report = validate(&dir).unwrap();
        assert_eq!(report["valid"], true);
        assert_eq!(report["commands"], 1);
        let steps = super::super::lua::run(&dir.join("example.lua"), &json!({"timeline":{"tracks":[{"id":1}]},"frame":12})).unwrap();
        let mut project = Project::sample();
        project.tracks = vec![crate::document::Track::empty_layer(1)];
        crate::cli::plugin_edit(&dir, &mut project, 0, &steps["steps"]).unwrap();
        let caption = &project.tracks[0].clips[0];
        assert_eq!((caption.start_frame, caption.name.as_str()), (12, "Hello from SVVM"));
        assert!(init(&dir, "org.example.other").is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
