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

fn version_dir(id: &str, version: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err("invalid plugin id".into());
    }
    // Preserve existing hex paths up to the 255-byte component limit.
    let version = if version.len() <= 127 {
        version.as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>()
    } else {
        use sha2::{Digest, Sha256};
        format!("sha256-{:x}", Sha256::digest(version.as_bytes()))
    };
    Ok(data_dir()?.join(".versions").join(id).join(version))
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
    if plugin_dir(&manifest.plugin.id)? != dir
        && (enabled || version_dir(&manifest.plugin.id, &manifest.plugin.version)? != dir)
    {
        return Err("plugin id does not match its directory".into());
    }
    Ok(Plugin { dir, manifest, enabled })
}

pub(super) fn enabled(id: &str) -> Result<Plugin, String> {
    if super::safe_mode() {
        return Err("プラグインはセーフモードでは利用できません。".into());
    }
    if !read_enabled()?.get(id).copied().unwrap_or(false) {
        return Err(format!("プラグインが無効か、インストールされていません: {id}"));
    }
    let plugin = load_plugin(plugin_dir(id)?, true)?;
    if !plugin.manifest.plugin.dependencies.is_empty() && !dependencies_available(&plugin, &list()?) {
        return Err(format!("plugin dependencies are unavailable: {id}"));
    }
    Ok(plugin)
}

fn dependencies_available(plugin: &Plugin, installed: &[Plugin]) -> bool {
    fn visit(id: &str, installed: &[Plugin], visiting: &mut HashMap<String, bool>) -> bool {
        match visiting.get(id) {
            Some(false) => return false,
            Some(true) => return true,
            None => {}
        }
        let Some(plugin) = installed.iter().find(|p| p.manifest.plugin.id == id && p.enabled) else {
            return false;
        };
        visiting.insert(id.to_owned(), false);
        for dependency in &plugin.manifest.plugin.dependencies {
            if !visit(dependency, installed, visiting) {
                return false;
            }
        }
        visiting.insert(id.to_owned(), true);
        true
    }
    let mut visiting = HashMap::new();
    plugin.manifest.plugin.dependencies.iter().all(|id| visit(id, installed, &mut visiting))
}

pub(crate) fn list() -> Result<Vec<Plugin>, String> {
    list_with_preferences().map(|(plugins, _)| plugins)
}

pub(crate) fn list_with_preferences() -> Result<(Vec<Plugin>, HashMap<String, bool>), String> {
    let root = data_dir()?;
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), HashMap::new())),
        Err(e) => return Err(format!("plugin directory: {e}")),
    };
    let enabled = read_enabled()?;
    let safe_mode = super::safe_mode();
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
        if let Ok(plugin) = load_plugin(entry.path(), !safe_mode && enabled.get(&id).copied().unwrap_or(false)) {
            plugins.push(plugin);
        }
    }
    plugins.sort_by(|a, b| a.manifest.plugin.id.cmp(&b.manifest.plugin.id));
    let blocked: Vec<_> = plugins.iter().enumerate().filter_map(|(i, plugin)| {
        (plugin.enabled && !plugin.manifest.plugin.dependencies.is_empty() && !dependencies_available(plugin, &plugins)).then_some(i)
    }).collect();
    for index in blocked { plugins[index].enabled = false; }
    Ok((plugins, enabled))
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
        if staged.plugin.capabilities.iter().any(|capability| capability == "presets") {
            crate::preset_pack::validate_plugin(&temp)?;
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
        let had_target = target.exists();
        let previous_version = if had_target {
            Some(load_plugin(target.clone(), false)?.manifest.plugin.version)
        } else {
            None
        };
        let history = previous_version.as_deref().map(|version| version_dir(id, version)).transpose()?;
        if let Some(history) = &history {
            if let Some(parent) = history.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("plugin history: {e}"))?;
            }
            if history.exists() {
                remove_tree(history)?;
            }
        }
        publish(id, &temp, &target, history.as_deref())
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

pub(crate) fn versions(id: &str) -> Result<Vec<String>, String> {
    let current = load_plugin(plugin_dir(id)?, false)?.manifest.plugin.version;
    let path = data_dir()?.join(".versions").join(id);
    let mut versions = vec![current];
    let Ok(entries) = fs::read_dir(path) else { return Ok(versions) };
    for entry in entries {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        if let Ok(plugin) = load_plugin(entry.path(), false)
            && plugin.manifest.plugin.id == id
        {
            versions.push(plugin.manifest.plugin.version);
        }
    }
    versions.sort();
    versions.dedup();
    Ok(versions)
}

pub(crate) fn rollback(id: &str, version: &str) -> Result<Plugin, String> {
    let current = load_plugin(plugin_dir(id)?, false)?;
    if current.manifest.plugin.version == version {
        return Ok(current);
    }
    let source = version_dir(id, version)?;
    let archived = load_plugin(source.clone(), false)?;
    if archived.manifest.plugin.id != id || archived.manifest.plugin.version != version {
        return Err("plugin version archive mismatch".into());
    }
    let target = plugin_dir(id)?;
    let old = version_dir(id, &current.manifest.plugin.version)?;
    if let Some(parent) = old.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("plugin history: {e}"))?;
    }
    if old.exists() {
        remove_tree(&old)?;
    }
    publish(id, &source, &target, Some(&old))
}

fn publish(id: &str, staged: &Path, target: &Path, history: Option<&Path>) -> Result<Plugin, String> {
    let mut settings = read_enabled()?;
    let trusted = settings.get(id) == Some(&true);
    if let Some(old) = history {
        fs::rename(target, old).map_err(|e| format!("plugin archive: {e}"))?;
    }
    // The new executable must never inherit a grant, including on rollback.
    let mut published = false;
    let result = (|| {
        if trusted {
            settings.insert(id.to_owned(), false);
            write_enabled(&settings)?;
        }
        fs::rename(staged, target).map_err(|e| format!("plugin install: {e}"))?;
        published = true;
        load_plugin(target.to_owned(), false)
    })();
    if let Err(error) = &result {
        if published {
            fs::rename(target, staged).map_err(|e| format!("{error}; plugin staging restore: {e}"))?;
        }
        if let Some(old) = history {
            fs::rename(old, target).map_err(|e| format!("{error}; plugin restore: {e}"))?;
            if trusted {
                settings.insert(id.to_owned(), true);
                write_enabled(&settings)?;
            }
        }
    }
    result
}

pub(crate) fn set_enabled(id: &str, enabled: bool) -> Result<(), String> {
    if enabled && super::safe_mode() { return Err("セーフモードではプラグインを有効化できません。".into()); }
    let plugin = load_plugin(plugin_dir(id)?, enabled)?;
    if enabled && plugin.manifest.plugin.api_version == 2
        && !dependencies_available(&plugin, &list()?)
    {
        return Err(format!("plugin dependencies are unavailable: {id}"));
    }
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
    fn version_directory_encodes_path_components() {
        let safe = version_dir("org.svvm.demo", "1/../../bad").unwrap();
        assert!(safe.ends_with("312f2e2e2f2e2e2f626164"));
        assert!(version_dir("../escape", "1").is_err());
        let id = "org.svvm.demo";
        assert!(version_dir(id, &"a".repeat(127)).unwrap().ends_with("61".repeat(127)));
        let long = version_dir(id, &"a".repeat(128)).unwrap();
        assert_eq!(long.file_name().unwrap().len(), 71);
        assert_ne!(long, version_dir(id, &"a".repeat(129)).unwrap());
    }
    #[test]
    fn dependency_cycles_and_disabled_dependencies_are_unavailable() {
        let make = |id: &str, dependency: &str| Plugin {
            dir: PathBuf::new(),
            manifest: parse_manifest(&format!(r#"
[plugin]
id = "org.example.{id}"
name = "{id}"
version = "1"
api_version = 2
capabilities = ["timeline.edit"]
permissions = ["process"]
dependencies = ["org.example.{dependency}"]
[[commands]]
id = "run"
name = "Run"
kind = "external"
entry = "run"
"#)).unwrap(),
            enabled: true,
        };
        let a = make("a", "b");
        let b = make("b", "a");
        assert!(!dependencies_available(&a, &[a.clone(), b.clone()]));
        let disabled = Plugin { enabled: false, ..b };
        assert!(!dependencies_available(&a, &[a.clone(), disabled]));
    }


    #[test]
    fn commandless_preset_archive_installs_and_validates() {
        if std::env::var_os("SVVM_TEST_PRESET_REGISTRY").is_none() {
            let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("pack.svvmp")).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "plugins::registry::tests::commandless_preset_archive_installs_and_validates"])
                .env("SVVM_TEST_PRESET_REGISTRY", "1").env_remove("SVVM_SAFE_MODE")
                .env("XDG_CONFIG_HOME", &dir.0).env("XDG_DATA_HOME", &dir.0).status().unwrap();
            assert!(status.success());
            return;
        }
        let plugin = install_bytes(include_bytes!("../../plugins/dist/org.svvm.styles.svvmp"), None).unwrap();
        assert!(plugin.manifest.commands.is_empty());
        let id = &plugin.manifest.plugin.id;
        let looks = || crate::preset_pack::Library::load().unwrap().looks;
        assert_eq!(looks().len(), 3);
        set_enabled(id, true).unwrap();
        let selected = looks()[3].clone();
        uninstall(id).unwrap();
        assert_eq!(looks().len(), 3);
        assert_eq!(selected.name, "Midnight Neon");
        assert_eq!(selected.outline, "#55E7FF");
    }

    #[test]
    fn upgrade_and_rollback_require_fresh_trust() {
        // Never install into the developer's registry or change another test's environment.
        if std::env::var_os("SVVM_TEST_PLUGIN_REGISTRY").is_none() {
            let dir = std::env::temp_dir().join(crate::recovery::new_session_key());
            fs::create_dir(&dir).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "plugins::registry::tests::upgrade_and_rollback_require_fresh_trust"])
                .env("SVVM_TEST_PLUGIN_REGISTRY", "1")
                .env_remove("SVVM_SAFE_MODE")
                .env("XDG_CONFIG_HOME", &dir).env("XDG_DATA_HOME", &dir)
                .status().unwrap();
            fs::remove_dir_all(dir).unwrap();
            assert!(status.success());
            return;
        }
        let id = "org.svvm.glow";
        let bytes = include_bytes!("../../plugins/dist/org.svvm.glow.svvmp");
        let plugin = install_bytes(bytes, None).unwrap();
        let path = plugin.dir.join("plugin.toml");
        let manifest = fs::read_to_string(&path).unwrap();
        let previous = "a".repeat(256);
        fs::write(path, manifest.replace(&plugin.manifest.plugin.version, &previous)).unwrap();
        set_enabled(id, true).unwrap();
        let dependent = "org.example.dependent";
        let dir = plugin_dir(dependent).unwrap();
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("plugin.toml"), r#"
[plugin]
id = "org.example.dependent"
name = "Dependent"
version = "1"
api_version = 2
capabilities = ["timeline.edit"]
permissions = ["process"]
dependencies = ["org.svvm.glow"]
[[commands]]
id = "run"
name = "Run"
kind = "external"
entry = "run"
"#).unwrap();
        set_enabled(dependent, true).unwrap();
        let old = version_dir(id, &previous).unwrap();
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        assert!(publish(id, &plugin.dir.join("not-staged"), &plugin.dir, Some(&old)).is_err());
        assert_eq!(enabled(id).unwrap().manifest.plugin.version, previous);
        let updated = install_bytes(bytes, None).unwrap();
        assert!(enabled(id).is_err());
        assert!(versions(id).unwrap().contains(&previous));
        let (plugins, preferences) = list_with_preferences().unwrap();
        assert_eq!(preferences.get(dependent), Some(&true));
        assert!(!plugins.iter().find(|p| p.manifest.plugin.id == dependent).unwrap().enabled);
        set_enabled(dependent, false).unwrap();
        set_enabled(id, true).unwrap();
        assert_eq!(list_with_preferences().unwrap().1.get(dependent), Some(&false));
        assert!(enabled(dependent).is_err());
        assert_eq!(rollback(id, &previous).unwrap().manifest.plugin.version, previous);
        assert!(enabled(id).is_err());
        assert!(versions(id).unwrap().contains(&updated.manifest.plugin.version));
    }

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
