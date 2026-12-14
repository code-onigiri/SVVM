use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 20;

pub(super) fn load() -> Vec<PathBuf> {
    config_path().map_or_else(Vec::new, |path| load_from(&path))
}

pub(super) fn remember(
    recent: &mut Vec<PathBuf>,
    paths: impl IntoIterator<Item = PathBuf>,
) -> io::Result<()> {
    let path = config_path().ok_or_else(|| io::Error::new(
        io::ErrorKind::NotFound, "neither XDG_CONFIG_HOME nor HOME is set",
    ))?;
    remember_to(recent, paths, &path)
}

fn remember_to(
    recent: &mut Vec<PathBuf>,
    paths: impl IntoIterator<Item = PathBuf>,
    file: &Path,
) -> io::Result<()> {
    let mut updated = Vec::with_capacity(LIMIT);
    for path in paths.into_iter().chain(recent.iter().cloned()) {
        if !updated.contains(&path) {
            updated.push(path);
            if updated.len() == LIMIT { break; }
        }
    }
    save_to(file, &updated)?;
    *recent = updated;
    Ok(())
}

fn load_from(path: &Path) -> Vec<PathBuf> {
    let Ok(bytes) = fs::read(path) else { return Vec::new() };
    let Ok(paths) = serde_json::from_slice::<Vec<PathBuf>>(&bytes) else { return Vec::new() };
    let mut recent = Vec::with_capacity(LIMIT);
    for path in paths {
        if !recent.contains(&path) {
            recent.push(path);
            if recent.len() == LIMIT { break; }
        }
    }
    recent
}

fn save_to(path: &Path, recent: &[PathBuf]) -> io::Result<()> {
    let contents = serde_json::to_vec_pretty(recent).map_err(io::Error::other)?;
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let (temporary, mut file) = loop {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".recent-media-{}-{timestamp}-{sequence}.tmp", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&temporary) {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let result = (|| {
        file.write_all(&contents)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    drop(file);
    if result.is_err() { let _ = fs::remove_file(temporary); }
    result
}

fn config_path() -> Option<PathBuf> {
    let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let root = xdg.or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(root.join("svvm/recent_media.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_new_paths_first_and_round_trips_bounded_unique_list() {
        let directory = std::env::temp_dir().join(format!(
            "svvm-recent-media-test-{}-{}", std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos(),
        ));
        let file = directory.join("recent.json");
        let old = (0..LIMIT).map(|i| PathBuf::from(format!("old-{i}"))).collect::<Vec<_>>();
        let added = vec![PathBuf::from("new"), PathBuf::from("old-2"), PathBuf::from("newer")];
        let mut recent = old.clone();
        save_to(&file, &old).unwrap();
        remember_to(&mut recent, added, &file).unwrap();

        let expected = vec![PathBuf::from("new"), PathBuf::from("old-2"), PathBuf::from("newer")]
            .into_iter().chain((0..LIMIT).filter(|i| *i != 2)
                .map(|i| PathBuf::from(format!("old-{i}"))))
            .take(LIMIT).collect::<Vec<_>>();
        let loaded = load_from(&file);
        assert_eq!(recent, expected);
        assert_eq!(recent, loaded);
        assert_eq!(recent.iter().filter(|path| **path == PathBuf::from("new")).count(), 1);
        let _ = fs::remove_dir_all(directory);
    }
}
