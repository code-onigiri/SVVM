use crate::{document::VoiceProfile, scenario::{Placement, recorded}};
use std::{collections::HashSet, fs, path::{Path, PathBuf}, thread, time::{Duration, Instant, SystemTime}};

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
            if seen.contains(&input) { continue; }
            let destination = unique_destination(output, &input);
            if destination.symlink_metadata().is_ok() { seen.insert(input); continue; }
            if let Some(stamp) = snapshot(&input, character.is_some()) {
                batch.push((input, destination, stamp));
            }
        }
        if !batch.is_empty() { thread::sleep(Duration::from_millis(200)); }
        for (input, destination, stamp) in batch {
            if stop.load(Acquire) { break; }
            let unchanged = || snapshot(&input, character.is_some()).as_ref() == Some(&stamp);
            if !unchanged() { continue; }
            let project = if let Some(character) = character {
                let mut project = crate::workspace::with_characters(crate::empty_timeline(
                    "Recording".into(), [1920, 1080], [30, 1], 0xff000000, 48000));
                let profile = project.voice_characters.remove(character).unwrap_or(VoiceProfile::Style(0));
                project.voice_characters.clear();
                let placement = Placement::new(&project)?;
                crate::voice::duration_frames(&input, 30, 1)
                    .and_then(|_| match &stamp.lab {
                        Some((path, _)) if profile.portrait().is_none() => recorded::validate_lab(path),
                        _ => Ok(()),
                    })
                    .and_then(|_| recorded::prepare(placement, character.to_owned(), profile.clone(), vec![input.clone()], 0))
                    .map(|tracks| {
                        project.tracks = tracks;
                        project.voice_characters.insert(character.to_owned(), profile);
                        for clip in project.tracks.iter_mut().flat_map(|t| &mut t.clips) { clip.group_id = Some(1); }
                        project
                    })
            } else {
                crate::obs::import(&input, &destination)
            };
            let project = match project {
                Ok(project) => project,
                Err(error) => {
                    eprintln!("{}: {error}", input.display());
                    continue;
                }
            };
            let temporary = crate::export::TemporaryAssets::create(&destination)?;
            let path = temporary.0.join("recording.json");
            project.save(&path)?;
            if stop.load(Acquire) || !unchanged() { continue; }
            if let Err(error) = fs::hard_link(path, &destination)
                && error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(error.to_string());
            }
            seen.insert(input);
        }
        if Instant::now() >= end { break; }
        thread::sleep(Duration::from_millis(250).min(end.saturating_duration_since(Instant::now())));
    }
    Ok(())
}

fn unique_destination(output: &Path, input: &Path) -> PathBuf {
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("recording");
    // Reserve space for "-<16 hex digits>.json" within Linux NAME_MAX, not 255 characters.
    let stem = &stem[..stem.floor_char_boundary(255 - 22)];
    let identity = input.to_string_lossy();
    let hash = identity.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
    output.join(format!("{stem}-{hash:016x}.json"))
}

fn eligible(path: &Path, speech: bool) -> bool {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if speech { extension.eq_ignore_ascii_case("wav") } else { extension.eq_ignore_ascii_case("mkv") || extension.eq_ignore_ascii_case("mp4") }
}

type Stamp = (u64, SystemTime);

#[derive(PartialEq)]
struct Snapshot {
    media: Stamp,
    caption: Option<(PathBuf, Stamp)>,
    lab: Option<(PathBuf, Stamp)>,
}

fn snapshot(path: &Path, speech: bool) -> Option<Snapshot> {
    let stamp = |path: &Path| {
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() == 0 { return None; }
        Some((meta.len(), meta.modified().ok()?))
    };
    let mut result = Snapshot { media: stamp(path)?, caption: None, lab: None };
    if speech {
        let caption = recorded::caption_path(path)?;
        let metadata = stamp(&caption)?;
        result.caption = Some((caption, metadata));
        if let Some(lab) = recorded::lab_path(path) {
            let metadata = stamp(&lab)?;
            result.lab = Some((lab, metadata));
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn watched_japanese_pair_preserves_source_and_deduplicates_long_names() {
        let temp = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("watch.json")).unwrap();
        let folder = temp.0.canonicalize().unwrap();
        let output = folder.join("projects");
        let stem = "ゆっくり".repeat(20);
        let input = folder.join(format!("{stem}甲.WAV"));
        let other = folder.join(format!("{stem}乙.WAV"));
        let destination = unique_destination(&output, &input);
        assert_ne!(destination, unique_destination(&output, &other));
        // 100 ms of 8 kHz mono PCM.
        let mut wav = b"RIFF\x64\x06\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x40\x06\0\0".to_vec();
        wav.resize(44 + 1600, 0);
        fs::write(&input, wav).unwrap();
        assert!(snapshot(&input, true).is_none());
        fs::write(input.with_extension("SRT"), "1\n00:00:00,000 --> 00:00:00,100\n仮字幕").unwrap();
        let previous = snapshot(&input, true).unwrap();
        fs::write(input.with_extension("TXT"), encoding_rs::SHIFT_JIS.encode("おはよう").0).unwrap();
        assert!(snapshot(&input, true).unwrap() != previous);
        fs::write(input.with_extension("LAB"), "\u{feff}0 1000000 a\n").unwrap();
        run(&folder, &output, Some("テスト霊夢"), 0).unwrap();
        fs::write(input.with_extension("TXT"), "上書きしない").unwrap();
        run(&folder, &output, Some("テスト霊夢"), 0).unwrap();
        let project = crate::document::Project::load(&destination).unwrap();
        let audio = &project.tracks[0].clips[0];
        assert_eq!(audio.source.as_deref(), input.to_str());
        assert_eq!(audio.voice.as_ref().unwrap().text, "おはよう");
        assert_eq!(project.tracks[1].clips[0].name, "おはよう");
    }

    #[test]
    fn filters_recordings_and_sidecars() {
        assert!(eligible(Path::new("capture.mkv"), false));
        assert!(!eligible(Path::new("capture.txt"), false));
        assert!(eligible(Path::new("voice.WAV"), true));
        assert!(!eligible(Path::new("voice.mp4"), true));
    }
}
