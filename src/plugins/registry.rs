use super::{Manifest, Plugin, parse_manifest, valid_id};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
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

// Keep legacy boolean preferences, but never interpret one as native approval.
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(untagged, deny_unknown_fields)]
enum Grant {
    Enabled(bool),
    Native { manifest: String, entries: BTreeMap<String, String> },
}

// Installation runs off the UI thread. Don't let a stale settings snapshot undo a revocation.
static SETTINGS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn read_enabled() -> Result<HashMap<String, Grant>, String> {
    let path = config_file()?;
    if !path.is_absolute() || path.is_symlink() {
        return Err("unsafe plugin settings path".into());
    }
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("plugin settings: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(e) => Err(format!("plugin settings: {e}")),
    }
}

fn write_enabled(enabled: &HashMap<String, Grant>) -> Result<(), String> {
    let path = config_file()?;
    let bytes = serde_json::to_vec_pretty(enabled).map_err(|e| e.to_string())?;
    crate::workspace::Workspace::write_config(&path, &bytes).map_err(|e| format!("plugin settings: {e}"))
}

fn plugin_dir(id: &str) -> Result<PathBuf, String> {
    if super::bundled::contains(id) {
        return Err("標準プラグインは削除・置換できません。無効化してください。".into());
    }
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

fn native_files(manifest: &Manifest) -> impl Iterator<Item = &String> {
    manifest.commands.iter().filter(|cmd| cmd.kind == "native").map(|cmd| &cmd.entry)
        .chain(&manifest.plugin.frontend).chain(&manifest.plugin.preview)
}

pub(crate) fn native_entries(plugin: &Plugin) -> Result<BTreeMap<String, String>, String> {
    let mut entries = BTreeMap::new();
    for entry in native_files(&plugin.manifest) {
        if entries.is_empty() {
            let dir = plugin_dir(&plugin.manifest.plugin.id)?;
            if dir != plugin.dir || !dir.symlink_metadata().is_ok_and(|m| m.is_dir())
                || !dir.join("plugin.toml").symlink_metadata().is_ok_and(|m| m.is_file())
            {
                return Err("unsafe native plugin directory or manifest".into());
            }
        }
        if entries.contains_key(entry) {
            continue;
        }
        if entry.contains(['/', '\\', ':']) || !matches!(Path::new(entry).components().next(), Some(Component::Normal(_))) {
            return Err(format!("unsafe native entry: {entry}"));
        }
        let path = plugin.dir.join(entry);
        if !path.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE) {
            return Err(format!("invalid native entry: {entry}"));
        }
        let file = fs::File::open(path).map_err(|e| format!("{entry}: {e}"))?;
        let mut hash = Sha256::new();
        let size = std::io::copy(&mut file.take(MAX_FILE + 1), &mut hash).map_err(|e| format!("{entry}: {e}"))?;
        if size > MAX_FILE {
            return Err(format!("native entry is too large: {entry}"));
        }
        entries.insert(entry.clone(), format!("{:x}", hash.finalize()));
    }
    Ok(entries)
}

fn grant_for(plugin: &Plugin) -> Result<Grant, String> {
    let entries = native_entries(plugin)?;
    if entries.is_empty() {
        return Ok(Grant::Enabled(true));
    }
    let manifest = serde_json::to_vec(&plugin.manifest).map_err(|e| e.to_string())?;
    Ok(Grant::Native { manifest: format!("{:x}", Sha256::digest(manifest)), entries })
}

fn approved(plugin: &Plugin, grant: &Grant) -> bool {
    match grant {
        Grant::Enabled(on) => *on && native_files(&plugin.manifest).next().is_none(),
        Grant::Native { .. } => grant_for(plugin).is_ok_and(|current| &current == grant),
    }
}

fn verified(id: &str) -> Result<(Plugin, Grant), String> {
    if super::safe_mode() {
        return Err("プラグインはセーフモードでは利用できません。".into());
    }
    let grant = read_enabled()?.remove(id).unwrap_or_else(|| Grant::Enabled(super::bundled::contains(id)));
    if matches!(grant, Grant::Enabled(false)) {
        return Err(format!("プラグインが無効か、インストールされていません: {id}"));
    }
    let plugin = match super::bundled::get(id) {
        Some(plugin) => plugin.clone(),
        None => load_plugin(plugin_dir(id)?, true)?,
    };
    if !approved(&plugin, &grant) {
        return Err(format!("プラグインが無効か、再承認が必要です: {id}"));
    }
    if !plugin.manifest.plugin.dependencies.is_empty() && !dependencies_available(&plugin, &list()?) {
        return Err(format!("plugin dependencies are unavailable: {id}"));
    }
    Ok((plugin, grant))
}

pub(super) fn enabled(id: &str) -> Result<Plugin, String> {
    verified(id).map(|(plugin, _)| plugin).inspect_err(|_| super::worker::unload(id))
}

pub(crate) fn ensure_active(plugin: &Plugin) -> Result<(), String> {
    let current = enabled(&plugin.manifest.plugin.id)?;
    if plugin.enabled && current.dir == plugin.dir && current.manifest == plugin.manifest {
        Ok(())
    } else {
        Err("プラグインが変更されました。メニューを開き直してください。".into())
    }
}

pub(crate) fn stamp() -> Option<(u64, std::time::SystemTime)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = fs::symlink_metadata(config_file().ok()?).ok()?;
    Some((metadata.ino(), metadata.modified().ok()?))
}

pub(crate) fn refresh(changed: Option<&str>) -> Result<(Vec<Plugin>, HashMap<String, bool>), String> {
    let running = super::runtime::snapshot();
    let snapshot = list_with_preferences();
    super::runtime::reconcile(running, snapshot.as_ref().map(|(plugins, _)| plugins.as_slice()).unwrap_or_default(), changed);
    super::live::invalidate();
    crate::preview_queue::invalidate_cache();
    snapshot
}

#[cfg(test)]
pub(crate) fn isolated() -> bool {
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    if std::env::var("SVVM_ISOLATED_TEST").as_deref() == Ok(name) { return true; }
    let dir = tempfile::tempdir().unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name]).env("SVVM_ISOLATED_TEST", name).env_remove("SVVM_SAFE_MODE")
        .env("XDG_CONFIG_HOME", dir.path()).env("XDG_DATA_HOME", dir.path()).status().unwrap();
    assert!(status.success());
    false
}

#[cfg(test)]
pub(crate) fn fixture(manifest: &str) -> Plugin {
    let id = parse_manifest(manifest).unwrap().plugin.id;
    let dir = plugin_dir(&id).unwrap();
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("plugin.toml"), manifest).unwrap();
    set_enabled(&id, true).unwrap();
    enabled(&id).unwrap()
}

pub(crate) fn frontend(id: &str) -> Result<(tempfile::TempDir, PathBuf, impl Fn() -> bool + Send), String> {
    use std::os::unix::fs::PermissionsExt;
    let (plugin, grant) = verified(id)?;
    let entry = plugin.manifest.plugin.frontend.ok_or("Plugin has no UI frontend")?;
    let Grant::Native { entries, .. } = &grant else { return Err("UI frontend not approved".into()); };
    let (dir, image) = super::native::snapshot(&plugin.dir.join(&entry), entries.get(&entry).ok_or("Unapproved UI image")?)?;
    fs::set_permissions(&image, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    Ok((dir, image, move || verified(id).is_ok_and(|(_, current)| current == grant)))
}

pub(super) fn native_digest(plugin: &Plugin, command: &super::Command) -> Result<String, String> {
    let entry = (command.kind == "native" && plugin.manifest.commands.contains(command)).then_some(&command.entry);
    approved_digest(plugin, entry)
}

pub(super) fn preview_digest(plugin: &Plugin) -> Result<String, String> {
    approved_digest(plugin, plugin.manifest.plugin.preview.as_ref())
}

fn approved_digest(plugin: &Plugin, entry: Option<&String>) -> Result<String, String> {
    let id = &plugin.manifest.plugin.id;
    let (current, grant) = verified(id).inspect_err(|_| super::worker::unload(id))?;
    if plugin.enabled && plugin.dir == current.dir && plugin.manifest == current.manifest
        && let Grant::Native { mut entries, .. } = grant
        && let Some(digest) = entry.and_then(|entry| entries.remove(entry))
    {
        return Ok(digest);
    }
    Err(format!("ネイティブプラグインの再承認が必要です: {id}"))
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
        Ok(entries) => Some(entries),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("plugin directory: {e}")),
    };
    let settings = read_enabled()?;
    let safe_mode = super::safe_mode();
    let mut plugins = super::bundled::all().to_vec();
    let mut enabled = HashMap::new();
    for plugin in &mut plugins {
        let id = &plugin.manifest.plugin.id;
        let granted = settings.get(id).is_none_or(|grant| approved(plugin, grant));
        enabled.insert(id.clone(), granted);
        plugin.enabled = !safe_mode && granted;
    }
    for entry in entries.into_iter().flatten() {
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
        if let Ok(mut plugin) = load_plugin(entry.path(), false) {
            if let Some(grant) = settings.get(&id) {
                let granted = approved(&plugin, grant);
                enabled.insert(id, granted);
                plugin.enabled = !safe_mode && granted;
            }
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
        super::dev::validate_standalone_entries(&temp, &staged)?;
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
    super::dev::validate_standalone_entries(&source, &archived.manifest)?;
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
    let _lock = SETTINGS.lock().map_err(|e| e.to_string())?;
    let mut settings = read_enabled()?;
    let previous = settings.remove(id);
    if let Some(old) = history {
        fs::rename(target, old).map_err(|e| format!("plugin archive: {e}"))?;
    }
    // The new executable must never inherit a grant, including on rollback.
    let mut published = false;
    let result = (|| {
        if previous.is_some() {
            settings.insert(id.to_owned(), Grant::Enabled(false));
            write_enabled(&settings)?;
        }
        let _ = refresh(Some(id));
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
            if let Some(grant) = previous {
                settings.insert(id.to_owned(), grant);
                write_enabled(&settings)?;
            }
        }
    }
    result
}

pub(crate) fn set_enabled(id: &str, enabled: bool) -> Result<(), String> {
    update_enabled(id, enabled, None)
}

pub(crate) fn enable_confirmed(plugin: &Plugin, entries: &BTreeMap<String, String>) -> Result<(), String> {
    update_enabled(&plugin.manifest.plugin.id, true, Some((plugin, entries)))
}

fn update_enabled(id: &str, enabled: bool, confirmation: Option<(&Plugin, &BTreeMap<String, String>)>) -> Result<(), String> {
    let _lock = SETTINGS.lock().map_err(|e| e.to_string())?;
    if enabled && super::safe_mode() { return Err("セーフモードではプラグインを有効化できません。".into()); }
    let grant = if !super::bundled::contains(id) && enabled {
        let plugin = load_plugin(plugin_dir(id)?, true)?;
        if !plugin.manifest.plugin.dependencies.is_empty() && !dependencies_available(&plugin, &list()?) {
            return Err(format!("plugin dependencies are unavailable: {id}"));
        }
        let grant = grant_for(&plugin)?;
        if matches!(grant, Grant::Native { .. }) && confirmation.is_none() {
            return Err("ネイティブコードの実行には SHA-256 の確認が必要です。".into());
        }
        if let Some((shown, hashes)) = confirmation {
            let unchanged = match &grant {
                Grant::Enabled(_) => hashes.is_empty(),
                Grant::Native { entries, .. } => hashes == entries,
            };
            if !unchanged || shown.dir != plugin.dir || shown.manifest != plugin.manifest {
                return Err("承認中にプラグインが変更されました。再確認してください。".into());
            }
        }
        grant
    } else {
        if !valid_id(id) { return Err("invalid plugin id".into()); }
        Grant::Enabled(enabled)
    };
    let mut settings = read_enabled()?;
    settings.insert(id.to_owned(), grant);
    write_enabled(&settings)?;
    let _ = refresh(Some(id));
    Ok(())
}

pub(crate) fn uninstall(id: &str) -> Result<(), String> {
    let _lock = SETTINGS.lock().map_err(|e| e.to_string())?;
    let dir = plugin_dir(id)?;
    let meta = fs::symlink_metadata(&dir).map_err(|e| format!("plugin removal: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("refusing to remove an unsafe plugin path".into());
    }
    let mut settings = read_enabled()?;
    settings.remove(id);
    write_enabled(&settings)?;
    let _ = refresh(Some(id));
    remove_tree(&dir)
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
        let stale = enabled(dependent).unwrap();
        use super::super::runtime;
        let pending = runtime::Lease::start(&stale).unwrap();
        let previous_generation = runtime::snapshot();
        set_enabled(id, false).unwrap();
        assert!(ensure_active(&stale).is_err());
        let scan = runtime::snapshot();
        let disabled = list().unwrap();
        set_enabled(id, true).unwrap();
        assert!(pending.check(&stale).is_err());
        let fresh = runtime::Lease::start(&stale).unwrap();
        runtime::reconcile(scan, &disabled, None);
        runtime::reconcile(previous_generation, &disabled, Some(dependent));
        fresh.check(&stale).unwrap();
        let scan = runtime::snapshot();
        runtime::reconcile(scan, &disabled, None);
        assert!(fresh.cancelled());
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

    const PREVIEW: &str = r#"
[plugin]
id = "org.example.preview"
name = "Preview"
version = "1"
api_version = 3
capabilities = ["preview.render"]
permissions = ["native"]
preview = "engine.so"
"#;

    #[test]
    fn preview_requires_its_own_native_entry_and_api_three() {
        for invalid in [
            PREVIEW.replace("api_version = 3", "api_version = 2"),
            PREVIEW.replace("preview.render", "timeline.edit"),
            PREVIEW.replace("native", "process"),
            PREVIEW.replace("engine.so", "../engine.so"),
            PREVIEW.replace("preview = \"engine.so\"", ""),
            PREVIEW.replace("\"preview.render\"", "\"preview.render\", \"ui.frontend\"")
                .replace("\"native\"", "\"native\", \"process\"") + "frontend = \"engine.so\"",
            PREVIEW.replace("\"preview.render\"", "\"preview.render\", \"timeline.edit\"") + r#"
[[commands]]
id = "run"
name = "Run"
kind = "native"
entry = "engine.so"
"#,
        ] {
            assert!(parse_manifest(&invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn preview_static_requires_a_preview_engine() {
        let presets = PREVIEW.replace("preview.render", "presets").replace("preview = \"engine.so\"", "");
        assert!(parse_manifest(&presets).is_ok());
        assert!(parse_manifest(&format!("{presets}preview_static = true")).is_err());
        let example = include_str!("../../plugins/sdk-native/examples/solid_preview/plugin.toml");
        assert!(parse_manifest(example).unwrap().plugin.preview_static);
    }

    #[test]
    fn preview_static_preserves_legacy_trust_only_when_disabled() {
        let legacy = parse_manifest(PREVIEW).unwrap();
        assert!(!legacy.plugin.preview_static);
        assert!(serde_json::to_value(&legacy).unwrap()["plugin"].get("preview_static").is_none());
        let disabled = parse_manifest(&format!("{PREVIEW}preview_static = false")).unwrap();
        let enabled = parse_manifest(&format!("{PREVIEW}preview_static = true")).unwrap();
        let digest = |manifest: &Manifest| Sha256::digest(serde_json::to_vec(manifest).unwrap());
        assert_eq!(digest(&legacy), digest(&disabled));
        assert_ne!(digest(&legacy), digest(&enabled));
    }

    #[test]
    fn preview_only_install_requires_the_approved_library() {
        if !isolated() { return; }
        let install = |include_library| {
            let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            zip.start_file("plugin.toml", options).unwrap();
            zip.write_all(PREVIEW.as_bytes()).unwrap();
            if include_library {
                zip.start_file("engine.so", options).unwrap();
                zip.write_all(b"engine").unwrap();
            }
            install_bytes(&zip.finish().unwrap().into_inner(), None)
        };
        assert!(install(false).is_err());
        let installed = install(true).unwrap();
        let id = &installed.manifest.plugin.id;
        assert_eq!(super::super::dev::validate(&installed.dir).unwrap()["preview"], "engine.so");
        write_enabled(&HashMap::from([(id.clone(), Grant::Enabled(true))])).unwrap();
        assert!(enabled(id).is_err());
        assert!(set_enabled(id, true).is_err());
        let hashes = native_entries(&installed).unwrap();
        enable_confirmed(&installed, &hashes).unwrap();
        let plugin = enabled(id).unwrap();
        assert_eq!(preview_digest(&plugin).unwrap(), format!("{:x}", Sha256::digest(b"engine")));
        fs::write(plugin.dir.join("engine.so"), b"changed").unwrap();
        assert!(preview_digest(&plugin).is_err());
        assert!(enable_confirmed(&installed, &hashes).is_err());
    }

    #[test]
    fn native_trust_pins_manifest_and_every_entry() {
        if std::env::var_os("SVVM_TEST_NATIVE_REGISTRY").is_none() {
            let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("native.svvmp")).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "plugins::registry::tests::native_trust_pins_manifest_and_every_entry"])
                .env("SVVM_TEST_NATIVE_REGISTRY", "1").env_remove("SVVM_SAFE_MODE")
                .env("XDG_CONFIG_HOME", &dir.0).env("XDG_DATA_HOME", &dir.0).status().unwrap();
            assert!(status.success());
            return;
        }
        let id = "org.example.native";
        let install_version = |version: &str| {
            let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            zip.start_file("plugin.toml", options).unwrap();
            write!(zip, r#"
[plugin]
id = "{id}"
name = "Native"
version = "{version}"
api_version = 2
capabilities = ["timeline.edit"]
permissions = ["native"]
[[commands]]
id = "one"
name = "One"
kind = "native"
entry = "one.so"
[[commands]]
id = "two"
name = "Two"
kind = "native"
entry = "two.so"
"#).unwrap();
            for name in ["one.so", "two.so"] {
                zip.start_file(name, options).unwrap();
                zip.write_all(name.as_bytes()).unwrap();
            }
            install_bytes(&zip.finish().unwrap().into_inner(), None).unwrap()
        };
        let installed = install_version("1");
        assert!(enabled(id).is_err());
        write_enabled(&HashMap::from([(id.to_owned(), Grant::Enabled(true))])).unwrap();
        assert!(enabled(id).is_err());
        assert!(set_enabled(id, true).is_err());
        let shown = native_entries(&installed).unwrap();
        enable_confirmed(&installed, &shown).unwrap();
        let plugin = enabled(id).unwrap();
        let command = &plugin.manifest.commands[0];
        assert_eq!(native_digest(&plugin, command).unwrap(), format!("{:x}", Sha256::digest(b"one.so")));
        let second = plugin.dir.join("two.so");
        fs::write(&second, b"modified").unwrap();
        assert!(native_digest(&plugin, command).is_err());
        assert!(enable_confirmed(&plugin, &shown).is_err());
        let (plugins, preferences) = list_with_preferences().unwrap();
        assert!(!preferences[id]);
        assert!(!plugins.iter().find(|p| p.manifest.plugin.id == id).unwrap().enabled);
        #[cfg(unix)]
        {
            fs::remove_file(&second).unwrap();
            std::os::unix::fs::symlink("one.so", &second).unwrap();
            assert!(set_enabled(id, true).is_err());
            fs::remove_file(&second).unwrap();
        }
        fs::write(&second, b"two.so").unwrap();
        let path = plugin.dir.join("plugin.toml");
        let original = fs::read_to_string(&path).unwrap();
        let approve = || {
            let current = load_plugin(plugin.dir.clone(), false).unwrap();
            enable_confirmed(&current, &shown).unwrap();
        };
        fs::write(&path, original.replace("Native", "Changed")).unwrap();
        assert!(enabled(id).is_err());
        approve();
        assert!(native_digest(&plugin, command).is_err());
        set_enabled(id, false).unwrap();
        assert!(enabled(id).is_err());
        fs::write(path, original).unwrap();
        approve();
        install_version("2");
        assert!(enabled(id).is_err());
        approve();
        rollback(id, "1").unwrap();
        assert!(native_digest(&plugin, command).is_err());
        approve();
        uninstall(id).unwrap();
        assert!(!read_enabled().unwrap().contains_key(id));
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
