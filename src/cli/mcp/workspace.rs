use super::*;
use std::path::Component;

// Direct MCP arguments are relative names. Native projects also store absolute paths.
fn scoped(root: &Path, file: &Path, directory: bool, internal: bool) -> Result<PathBuf, String> {
    let invalid = || {
        format!(
            "Expected a local workspace {}: {}",
            if directory { "directory" } else { "file" },
            file.display()
        )
    };
    let relative = if internal && file.is_absolute() {
        file.strip_prefix(root).map_err(|_| invalid())?
    } else {
        file
    };
    let mut path = root.to_owned();
    for part in relative.components() {
        if internal && part == Component::CurDir {
            continue;
        }
        let Component::Normal(name) = part else {
            return Err(invalid());
        };
        if name.as_encoded_bytes().starts_with(b".")
            && !(internal && name.as_encoded_bytes().starts_with(b".svvm-voice-cache-"))
        {
            return Err(invalid());
        }
        path.push(name);
        let meta = path.symlink_metadata().map_err(|_| invalid())?;
        if !(meta.is_file() || meta.is_dir()) {
            return Err(invalid());
        }
    }
    if (directory && path.is_dir()) || (!directory && path.is_file()) {
        Ok(path)
    } else {
        Err(invalid())
    }
}

pub(super) fn input(root: &Path, name: &str) -> Result<PathBuf, String> {
    scoped(root, Path::new(name), false, false)
}

pub(super) fn directory(root: &Path, name: &str) -> Result<PathBuf, String> {
    scoped(root, Path::new(name), true, false)
}

pub(super) fn check_media(root: &Path, project: &mut Project) -> Result<(), String> {
    let check = |path: &str| scoped(root, Path::new(path), false, true).map(|_| ());
    for profile in project.voice_characters.values_mut() {
        if let document::VoiceProfile::Configured { portrait, defaults, .. } = profile {
            if let Some(dir) = portrait {
                let folder = scoped(root, Path::new(dir), true, true)?;
                for file in crate::lipsync::pose_files() {
                    let pose = crate::lipsync::pose_path(&folder, file);
                    if pose.symlink_metadata().is_ok() {
                        scoped(root, &pose, false, true)?;
                    }
                }
            }
            if let Some(defaults) = defaults {
                defaults.map_paths(|path| check(path))?;
            }
        }
    }
    for track in project
        .tracks
        .iter()
        .chain(project.additional_scenes.iter().flat_map(|s| &s.tracks))
    {
        for clip in &track.clips {
            if let Some(source) = clip.source.as_deref()
                && !matches!(clip.kind, ClipKind::Text)
                && crate::svg_shape::embedded_source(source).is_none()
            {
                check(crate::svg_shape::file_source(source).unwrap_or(source))?;
            }
            if let Some(path) = &clip.transition_rule_file {
                check(path)?;
            }
            if let Some(path) = clip.voice_face.as_ref().and_then(|f| f.source.as_ref()) {
                check(path)?;
            }
            for effect in clip.all_effects() {
                if let document::ClipEffect::Standard(data) = effect.base()
                    && data.entry.spec.file
                    && !data.text.is_empty()
                {
                    check(&data.text)?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn files(root: &Path, args: &Value) -> Result<Value, String> {
    let folder = match args["folder"].as_str() {
        Some(name) => directory(root, name)?,
        None => root.to_owned(),
    };
    let mut files = Vec::new();
    for entry in fs::read_dir(folder).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if !kind.is_file() && !kind.is_dir() {
            continue;
        }
        let path = entry.path();
        if let Some(name) = path.strip_prefix(root).unwrap().to_str() {
            files.push(if kind.is_dir() { format!("{name}/") } else { name.into() });
        }
    }
    files.sort_unstable();
    Ok(json!({"files":files}))
}
