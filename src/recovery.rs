use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static SESSION_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
pub struct RecoveryEntry {
    pub path: PathBuf,
    modified: Option<std::time::SystemTime>,
    title: std::cell::OnceCell<String>,
}

impl RecoveryEntry {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { modified: path.metadata().and_then(|m| m.modified()).ok(), path, title: Default::default() }
    }

    pub fn label(&self) -> String {
        let title = self.title.get_or_init(|| {
            // Native saves write the title before any tracks. Never deserialize a
            // timeline just to populate the menu; older layouts use their filename.
            use std::io::Read;
            let mut header = [0; 1024];
            if let Ok(mut file) = std::fs::File::open(&self.path)
                && let Ok(n) = file.read(&mut header)
                && let Some((_, value)) = String::from_utf8_lossy(&header[..n]).split_once("\"title\":")
                && let Some(Ok(name)) = serde_json::Deserializer::from_str(value).into_iter::<String>().next()
                && !name.trim().is_empty()
            {
                return name.replace(['\n', '\r', '\t'], " ");
            }
            self.path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
        });
        let minutes = self.modified.and_then(|m| m.elapsed().ok()).map(|age| age.as_secs() / 60);
        let age = match minutes {
            None => return title.clone(),
            Some(0) => "たった今".into(),
            Some(n @ 1..60) => format!("{n}分前"),
            Some(n @ 60..1440) => format!("{}時間前", n / 60),
            Some(n) => format!("{}日前", n / 1440),
        };
        let revision = self.path.file_stem().and_then(|s| s.to_str())
            .and_then(|s| s.rsplit_once('-')).and_then(|(_, n)| n.parse::<u64>().ok());
        match revision {
            Some(n) => format!("{age}  #{n}  {title}"),
            None => format!("{age}  {title}"),
        }
    }
}

pub fn legacy_path() -> PathBuf {
    state_directory().join("autosave.json")
}

pub fn snapshot_path(key: &str, generation: u64) -> PathBuf {
    // Generation numbers restart when the application reopens a project.
    static SESSION: std::sync::LazyLock<String> = std::sync::LazyLock::new(new_session_key);
    let session = &*SESSION;
    state_directory()
        .join("recoveries")
        .join(format!("{key}-{session}-{generation}.json"))
}

// Keep unfinished snapshots out of list() and remove(). Only the editor
// can publish one, after checking that the document is still dirty and current.
pub(crate) fn stage(project: &crate::Project, target: &Path) -> Result<tempfile::TempPath, String> {
    use std::io::BufWriter;
    project.validate()?;
    let directory = target.parent().unwrap();
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let file = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer(&mut writer, project).map_err(|e| e.to_string())?;
    let file = writer.into_inner().map_err(|e| e.to_string())?;
    Ok(file.into_temp_path())
}

pub(crate) fn save(project: &crate::Project, key: &str, generation: u64) -> Result<(), String> {
    let target = snapshot_path(key, generation);
    stage(project, &target)
        .and_then(|path| path.persist(&target).map_err(|e| e.to_string()))
        .map_err(|error| format!(
            "編集内容は開いたままです。「ファイル → 名前を付けて保存」で別の場所に保存してください。\n\n復旧先: {}\n{error}",
            target.display()
        ))
}

pub fn key_for_path(path: Option<&Path>) -> String {
    let identity = path.map_or_else(|| "untitled".to_owned(), |path| {
        path.canonicalize()
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .into_owned()
    });
    key(&identity)
}

pub fn new_session_key() -> String {
    key(&format!(
        "untitled-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        SESSION_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ))
}

fn key(identity: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    identity.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

pub fn list() -> Vec<RecoveryEntry> {
    let mut entries = Vec::new();
    if let Ok(files) = std::fs::read_dir(state_directory().join("recoveries")) {
        for entry in files.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|extension| extension == "json") {
                entries.push(RecoveryEntry::new(path));
            }
        }
    }
    let legacy = legacy_path();
    if legacy.is_file() {
        entries.push(RecoveryEntry::new(legacy));
    }
    entries.sort_unstable_by(|a, b| b.modified.cmp(&a.modified).then_with(|| b.path.cmp(&a.path)));
    entries
}

pub fn remove(key: &str) -> std::io::Result<()> {
    let prefix = format!("{key}-");
    if let Ok(files) = std::fs::read_dir(state_directory().join("recoveries")) {
        for entry in files.flatten() {
            if entry.file_name().to_string_lossy().starts_with(&prefix) {
                std::fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(())
}

pub fn is_current(snapshot_generation: u64, current_generation: u64) -> bool {
    snapshot_generation == current_generation
}

fn state_directory() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .unwrap_or_else(std::env::temp_dir)
        .join("dynamic-aero2-gpui")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_recovery_keys_are_stable_and_separate() {
        let first = Path::new("/tmp/project-one.svvm.json");
        assert_eq!(key_for_path(Some(first)), key_for_path(Some(first)));
        assert_ne!(key_for_path(Some(first)), key_for_path(Some(Path::new("/tmp/project-two.svvm.json"))));
    }

    #[test]
    fn untitled_sessions_receive_distinct_recovery_keys() {
        assert_ne!(new_session_key(), new_session_key());
        assert_ne!(key_for_path(None), key_for_path(Some(Path::new("/tmp/project.svvm.json"))));
    }

    #[test]
    fn recovery_snapshots_are_versioned_without_overwriting() {
        let key = key_for_path(Some(Path::new("/tmp/project.svvm.json")));
        assert_ne!(snapshot_path(&key, 2), snapshot_path(&key, 3));
    }

    #[test]
    fn abandoned_autosave_cannot_replace_a_published_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("session-2.json");
        let mut project = crate::Project::sample();
        let stale = stage(&project, &target).unwrap();
        assert!(!target.exists());
        project.title = "newer edit".into();
        stage(&project, &target).unwrap().persist(&target).unwrap();
        drop(stale);
        assert_eq!(crate::Project::load(&target).unwrap().title, project.title);
        let bytes = std::fs::read(&target).unwrap();
        let pretty = serde_json::to_vec_pretty(&project).unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(), serde_json::from_slice::<serde_json::Value>(&pretty).unwrap());
        assert!(bytes.len() < pretty.len());
        assert!(RecoveryEntry::new(target.clone()).label().ends_with("#2  newer edit"));
        project.width = 0;
        assert!(stage(&project, &target).is_err());
        assert_eq!(std::fs::read(target).unwrap(), bytes);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn stale_save_completion_cannot_mark_new_revision_saved() {
        assert!(!is_current(3, 4));
        assert!(is_current(4, 4));
    }
}
