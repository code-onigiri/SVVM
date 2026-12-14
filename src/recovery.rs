use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static SESSION_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
pub struct RecoveryEntry {
    pub path: PathBuf,
    pub label: String,
}

pub fn legacy_path() -> PathBuf {
    state_directory().join("autosave.json")
}

pub fn snapshot_path(key: &str, generation: u64) -> PathBuf {
    state_directory()
        .join("recoveries")
        .join(format!("{key}-{generation}.json"))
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
                if let Some(stem) = path.file_stem() {
                    entries.push(RecoveryEntry {
                        label: stem.to_string_lossy().into_owned(),
                        path,
                    });
                }
            }
        }
    }
    let legacy = legacy_path();
    if legacy.is_file() {
        entries.push(RecoveryEntry {
            path: legacy,
            label: "legacy autosave".into(),
        });
    }
    entries.sort_by(|left, right| left.label.cmp(&right.label));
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
    fn stale_save_completion_cannot_mark_new_revision_saved() {
        assert!(!is_current(3, 4));
        assert!(is_current(4, 4));
    }
}
