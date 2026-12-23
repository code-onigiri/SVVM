use crate::{document::VoiceProfile, scenario::Placement};
use std::{collections::HashSet, fs, path::Path, thread, time::{Duration, Instant, SystemTime}};

/// Watches a directory for completed OBS recordings or recorded speech sidecars.
pub(crate) fn run(folder: &Path, output: &Path, character: Option<&str>, seconds: u64) -> Result<(), String> {
    watch(folder, output, character, seconds, &std::sync::atomic::AtomicBool::default())
}

pub(super) fn watch(folder: &Path, output: &Path, character: Option<&str>, seconds: u64, stop: &std::sync::atomic::AtomicBool) -> Result<(), String> {
    use std::sync::atomic::Ordering::Acquire;
    if folder.symlink_metadata().map_err(|e| format!("{}: {e}", folder.display()))?.file_type().is_symlink()
        || !folder.is_dir() { return Err("Input must be a real directory".into()); }
    if output.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) { return Err("Output must not be a symlink".into()); }
    fs::create_dir_all(output).map_err(|e| format!("{}: {e}", output.display()))?;
    let folder = folder.canonicalize().map_err(|e| e.to_string())?;
    let end = Instant::now().checked_add(Duration::from_secs(seconds)).ok_or("Invalid watch duration")?;
    let mut seen = HashSet::new();
    while !stop.load(Acquire) {
        let mut files = fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?
            .filter_map(Result::ok).map(|e| e.path()).collect::<Vec<_>>();
        files.sort();
        let mut batch = Vec::new();
        for input in files {
            if !eligible(&input, character.is_some()) { continue; }
            let key = input.clone();
            if seen.contains(&key) { continue; }
            let destination = unique_destination(output, &key);
            if destination.symlink_metadata().is_ok() { seen.insert(key); continue; }
            if let Some(stamp) = snapshot(&input, character.is_some()) {
                batch.push((input, key, destination, stamp));
            }
        }
        if !batch.is_empty() { thread::sleep(Duration::from_millis(200)); }
        for (input, key, destination, stamp) in batch {
            if stop.load(Acquire) { break; }
            if snapshot(&input, character.is_some()) != Some(stamp) { continue; }
            if let Some(character) = character {
                if let Err(error) = crate::scenario::recorded::sidecar_caption(&input)
                    .and_then(|_| crate::voice::duration_frames(&input, 30, 1))
                    .and_then(|_| if stamp[2].is_some() { crate::scenario::recorded::validate_lab(&input.with_extension("lab")) } else { Ok(()) }) {
                    eprintln!("{}: {error}", input.display());
                    continue;
                }
                let mut project = crate::workspace::with_characters(crate::empty_timeline(
                    "Recording".into(), [1920, 1080], [30, 1], 0xff000000, 48000));
                let profile = project.voice_characters.remove(character).unwrap_or(VoiceProfile::Style(0));
                project.voice_characters.clear();
                let placement = Placement::new(&project)?;
                project.tracks = crate::scenario::recorded::prepare(placement, character.to_owned(), profile.clone(), vec![input.clone()], 0)?;
                project.voice_characters.insert(character.to_owned(), profile);
                for clip in project.tracks.iter_mut().flat_map(|t| &mut t.clips) { clip.group_id = Some(1); }
                // Registration happens only after WAV and sidecars pass stable-content checks.
                let temporary = crate::export::TemporaryAssets::create(&destination)?;
                let path = temporary.0.join("recording.json");
                project.save(&path)?;
                if stop.load(Acquire) || snapshot(&input, true) != Some(stamp) { continue; }
                fs::hard_link(path, &destination).map_err(|e| e.to_string())?;
            } else {
                let project = match crate::obs::import(&input, &destination) {
                    Ok(project) => project,
                    Err(error) => {
                        eprintln!("{}: {error}", input.display());
                        continue;
                    }
                };
                let temporary = crate::export::TemporaryAssets::create(&destination)?;
                let path = temporary.0.join("recording.json");
                project.save(&path)?;
                if stop.load(Acquire) || snapshot(&input, false) != Some(stamp) { continue; }
                fs::hard_link(path, &destination).map_err(|e| e.to_string())?;
            }
            seen.insert(key);
        }
        if Instant::now() >= end { break; }
        thread::sleep(Duration::from_millis(250).min(end.saturating_duration_since(Instant::now())));
    }
    Ok(())
}

fn unique_destination(output: &Path, input: &Path) -> std::path::PathBuf {
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("recording");
    let identity = input.to_string_lossy();
    let hash = identity.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
    output.join(format!("{stem}-{hash:016x}.json"))
}

fn eligible(path: &Path, speech: bool) -> bool {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if speech { extension.eq_ignore_ascii_case("wav") } else { extension.eq_ignore_ascii_case("mkv") || extension.eq_ignore_ascii_case("mp4") }
}

type Stamp = (u64, SystemTime);

fn snapshot(path: &Path, speech: bool) -> Option<[Option<Stamp>; 3]> {
    let stamp = |path: &Path| {
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() == 0 { return None; }
        Some((meta.len(), meta.modified().ok()?))
    };
    let mut result = [Some(stamp(path)?), None, None];
    if speech {
        result[1] = Some(stamp(&path.with_extension("txt"))?);
        let lab = path.with_extension("lab");
        if lab.symlink_metadata().is_ok() { result[2] = Some(stamp(&lab)?); }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_recordings_and_sidecars() {
        assert!(eligible(Path::new("capture.mkv"), false));
        assert!(!eligible(Path::new("capture.txt"), false));
        assert!(eligible(Path::new("voice.WAV"), true));
        assert!(!eligible(Path::new("voice.mp4"), true));
    }
}
