use super::{Manifest, Plugin, parse_manifest, valid_id};
use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Read, Write},
    path::{Component, Path, PathBuf},
};
use zip::ZipArchive;

const MAX_ARCHIVE: usize = 64 * 1024 * 1024;
const MAX_TOTAL: u64 = 128 * 1024 * 1024;
const MAX_FILE: u64 = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 1024;

fn data_dir() -> Result<PathBuf, String> {
    super::data_root().map(|root| root.join("plugins"))
}

fn config_file() -> Result<PathBuf, String> {
    crate::workspace::config_path()
        .map(|path| path.with_file_name("plugins.json"))
        .ok_or_else(|| "plugin settings path is unavailable".into())
}

fn read_enabled() -> Result<HashMap<String, bool>, String> {
    match fs::read(config_file()?) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("plugin settings: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(e) => Err(format!("plugin settings: {e}")),
    }
}

fn write_enabled(enabled: &HashMap<String, bool>) -> Result<(), String> {
    let path = config_file()?;
    let bytes = serde_json::to_vec_pretty(enabled).map_err(|e| e.to_string())?;
    crate::workspace::Workspace::write_config(&path, &bytes).map_err(|e| format!("plugin settings: {e}"))
}

fn plugin_dir(id: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err("invalid plugin id".into());
    }
    Ok(data_dir()?.join(id))
}

fn load_plugin(dir: PathBuf, enabled: bool) -> Result<Plugin, String> {
    if fs::symlink_metadata(&dir)
        .map_err(|e| format!("plugin directory: {e}"))?
        .file_type()
        .is_symlink()
    {
        return Err("plugin directory cannot be a symlink".into());
    }
    let manifest = fs::read_to_string(dir.join("plugin.toml")).map_err(|e| format!("plugin manifest: {e}"))?;
    let manifest = parse_manifest(&manifest)?;
    if plugin_dir(&manifest.plugin.id)? != dir {
        return Err("plugin id does not match its directory".into());
    }
    Ok(Plugin { dir, manifest, enabled })
}

pub(super) fn enabled(id: &str) -> Result<Plugin, String> {
    if !read_enabled()?.get(id).copied().unwrap_or(false) {
        return Err(format!("プラグインが無効か、インストールされていません: {id}"));
    }
    load_plugin(plugin_dir(id)?, true)
}

pub(crate) fn list() -> Result<Vec<Plugin>, String> {
    let root = data_dir()?;
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("plugin directory: {e}")),
    };
    let enabled = read_enabled()?;
    let mut plugins = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("plugin directory: {e}"))?;
        if !entry
            .file_type()
            .map_err(|e| format!("plugin directory: {e}"))?
            .is_dir()
        {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        if id.starts_with('.') {
            continue;
        }
        if let Ok(plugin) = load_plugin(entry.path(), enabled.get(&id).copied().unwrap_or(false)) {
            plugins.push(plugin);
        }
    }
    plugins.sort_by(|a, b| a.manifest.plugin.id.cmp(&b.manifest.plugin.id));
    Ok(plugins)
}

pub(crate) fn install(path: &Path) -> Result<Plugin, String> {
    let metadata = fs::metadata(path).map_err(|e| format!("plugin archive: {e}"))?;
    if metadata.len() > MAX_ARCHIVE as u64 {
        return Err("plugin archive is too large".into());
    }
    let bytes = fs::read(path).map_err(|e| format!("plugin archive: {e}"))?;
    install_bytes(&bytes, None)
}

pub(crate) fn install_bytes(bytes: &[u8], expected: Option<(&str, &str)>) -> Result<Plugin, String> {
    if bytes.len() > MAX_ARCHIVE {
        return Err("plugin archive is too large".into());
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("invalid plugin zip: {e}"))?;
    if archive.len() == 0 || archive.len() > MAX_ENTRIES {
        return Err("invalid plugin archive entry count".into());
    }
    let mut files = Vec::with_capacity(archive.len());
    let mut total = 0u64;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| format!("invalid plugin zip: {e}"))?;
        let name = file.name().to_owned();
        let path = Path::new(&name);
        if name.contains('\\')
            || path.is_absolute()
            || path.components().any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err("unsafe plugin archive path".into());
        }
        if let Some(mode) = file.unix_mode() {
            let kind = mode & 0o170000;
            if kind != 0 && kind != 0o100000 && kind != 0o040000 {
                return Err("plugin archive contains a symlink or special file".into());
            }
        }
        if file.size() > MAX_FILE {
            return Err("plugin archive file is too large".into());
        }
        total = total.checked_add(file.size()).ok_or("plugin archive is too large")?;
        if total > MAX_TOTAL {
            return Err("plugin archive is too large".into());
        }
        let mut data = Vec::with_capacity(file.size() as usize);
        if !file.is_dir() {
            (&mut file)
                .take(MAX_FILE + 1)
                .read_to_end(&mut data)
                .map_err(|e| format!("plugin archive read: {e}"))?;
            if data.len() as u64 != file.size() {
                return Err("invalid plugin archive file size".into());
            }
        }
        files.push((path.to_path_buf(), file.is_dir(), file.unix_mode().unwrap_or(0), data));
    }
    let manifest_data = files
        .iter()
        .find(|(path, dir, _, _)| !dir && path == Path::new("plugin.toml"))
        .ok_or("plugin.toml must be at archive root")?
        .3
        .as_slice();
    let text = std::str::from_utf8(manifest_data).map_err(|_| "plugin.toml is not UTF-8")?;
    let manifest: Manifest = parse_manifest(text)?;
    let id = &manifest.plugin.id;
    if !valid_id(id) {
        return Err("invalid plugin id".into());
    }
    if expected.is_some_and(|(expected_id, version)| id != expected_id || manifest.plugin.version != version) {
        return Err("downloaded plugin does not match catalog id and version".into());
    }
    let target = plugin_dir(id)?;
    let root = data_dir()?;
    fs::create_dir_all(&root).map_err(|e| format!("plugin directory: {e}"))?;
    if let Ok(meta) = fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err("existing plugin path is unsafe".into());
        }
    }
    let temp = root.join(format!(".{id}.install-{}", crate::recovery::new_session_key()));
    fs::create_dir(&temp).map_err(|e| format!("plugin staging directory: {e}"))?;
    let result = (|| {
        for (relative, is_dir, mode, data) in files {
            let output = temp.join(relative);
            if is_dir {
                fs::create_dir_all(&output).map_err(|e| format!("plugin extraction: {e}"))?;
            } else {
                if let Some(parent) = output.parent() {
                    fs::create_dir_all(parent).map_err(|e| format!("plugin extraction: {e}"))?;
                }
                let mut file = fs::File::create(&output).map_err(|e| format!("plugin extraction: {e}"))?;
                file.write_all(&data).map_err(|e| format!("plugin extraction: {e}"))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let executable = mode & 0o111 != 0;
                    fs::set_permissions(
                        &output,
                        fs::Permissions::from_mode(if executable { 0o755 } else { 0o644 }),
                    )
                    .map_err(|e| format!("plugin permissions: {e}"))?;
                }
            }
        }
        let staged = fs::read_to_string(temp.join("plugin.toml")).map_err(|e| format!("plugin manifest: {e}"))?;
        let staged = parse_manifest(&staged)?;
        if staged.plugin.id != manifest.plugin.id || staged.plugin.version != manifest.plugin.version {
            return Err("plugin manifest changed during install".into());
        }
        for command in &staged.commands {
            let entry = Path::new(&command.entry);
            if entry.as_os_str().is_empty()
                || command.entry.contains('\\')
                || entry.is_absolute()
                || entry.components().any(|part| !matches!(part, Component::Normal(_)))
                || (command.kind == "external" && entry.components().count() != 1)
            {
                return Err(format!("invalid entry path for plugin command {}", command.id));
            }
            let entry_path = temp.join(entry);
            let metadata = fs::symlink_metadata(&entry_path)
                .map_err(|e| format!("plugin command {} entry: {e}", command.id))?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(format!("plugin command {} entry is not a regular file", command.id));
            }
            if command.kind == "external" {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if metadata.permissions().mode() & 0o111 == 0 {
                        return Err(format!("plugin command {} entry is not executable", command.id));
                    }
                }
            }
        }
        let backup = root.join(format!(".{id}.backup-{}", crate::recovery::new_session_key()));
        let mut enabled = read_enabled()?;
        enabled.insert(id.clone(), false);
        write_enabled(&enabled)?;
        let had_target = target.exists();
        if had_target {
            fs::rename(&target, &backup).map_err(|e| format!("plugin upgrade: {e}"))?;
        }
        if let Err(e) = fs::rename(&temp, &target) {
            if had_target {
                let _ = fs::rename(&backup, &target);
            }
            return Err(format!("plugin install: {e}"));
        }
        if had_target {
            remove_tree(&backup)?;
        }
        load_plugin(target.clone(), false)
    })();
    if result.is_err() {
        let _ = remove_tree(&temp);
    }
    result
}

fn remove_tree(path: &Path) -> Result<(), String> {
    fn check(path: &Path) -> Result<(), String> {
        let meta = fs::symlink_metadata(path).map_err(|e| format!("plugin removal: {e}"))?;
        if meta.file_type().is_symlink() {
            return Err("refusing to remove a plugin symlink".into());
        }
        if meta.is_dir() {
            for entry in fs::read_dir(path).map_err(|e| format!("plugin removal: {e}"))? {
                check(&entry.map_err(|e| format!("plugin removal: {e}"))?.path())?;
            }
        }
        Ok(())
    }
    check(path)?;
    fs::remove_dir_all(path).map_err(|e| format!("plugin removal: {e}"))
}

pub(crate) fn set_enabled(id: &str, enabled: bool) -> Result<(), String> {
    let dir = plugin_dir(id)?;
    let _ = load_plugin(dir, enabled)?;
    let mut settings = read_enabled()?;
    settings.insert(id.to_owned(), enabled);
    write_enabled(&settings)
}

pub(crate) fn uninstall(id: &str) -> Result<(), String> {
    let dir = plugin_dir(id)?;
    let meta = fs::symlink_metadata(&dir).map_err(|e| format!("plugin removal: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("refusing to remove an unsafe plugin path".into());
    }
    remove_tree(&dir)?;
    let mut settings = read_enabled()?;
    settings.remove(id);
    write_enabled(&settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::ZipWriter;

    #[test]
    fn install_rejects_parent_paths_before_writing() {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(
            "../escape",
            zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(b"no").unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        assert!(
            install_bytes(&bytes, None)
                .unwrap_err()
                .contains("unsafe plugin archive path")
        );
    }
}
