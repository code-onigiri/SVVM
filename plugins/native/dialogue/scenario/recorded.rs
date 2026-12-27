use super::Placement;
use crate::document::{Clip, ClipKind, Track, TrackKind, VoiceLine, VoiceProfile};
use std::path::{Path, PathBuf};

fn sidecar_path(audio: &Path, extensions: &[&str]) -> Option<PathBuf> {
    extensions.iter().map(|ext| audio.with_extension(ext)).find(|path| {
        !matches!(path.symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
    })
}

pub(crate) fn caption_path(audio: &Path) -> Option<PathBuf> {
    sidecar_path(audio, &["txt", "TXT", "srt", "SRT", "vtt", "VTT"])
}

pub(crate) fn lab_path(audio: &Path) -> Option<PathBuf> {
    sidecar_path(audio, &["lab", "LAB"])
}

pub(crate) fn prepare(
    placement: Placement,
    character: String,
    profile: VoiceProfile,
    paths: Vec<PathBuf>,
    frame: u64,
) -> Result<Vec<Track>, String> {
    if character.trim().is_empty() { return Err("Character must not be empty".into()); }
    if paths.is_empty() { return Err("Select at least one audio file".into()); }
    let Placement { width, height, fps_num, fps_den, audio_track_id, text_track_id, first_clip_id, .. } = placement;
    let (speaker, tuning) = profile.settings();
    let images = profile.portrait().map(|folder| {
        crate::lipsync::Images::from_directory(Path::new(folder), fps_num, fps_den)
            .map_err(|error| format!("{character} portrait ({folder}): {error}"))
    }).transpose()?;
    let count = u64::try_from(paths.len()).map_err(|_| "Too many audio files")?;
    let mut last_id = first_clip_id.checked_add(count.checked_mul(2).ok_or("Too many audio files")?)
        .and_then(|last| last.checked_sub(1)).ok_or("No clip IDs left")?;
    let mut audios = Vec::with_capacity(paths.len());
    let mut captions = Vec::with_capacity(paths.len());
    let mut portraits: Option<Track> = None;
    let mut current_frame = frame;

    for (index, path) in paths.into_iter().enumerate() {
        let source = path.canonicalize().map_err(|error| format!("{}: {error}", path.display()))?;
        let (kind, seconds, _) = crate::probe_import_media(&source)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if !matches!(kind, ClipKind::Audio) { return Err(format!("{} は音声ファイルではありません。", path.display())); }
        let seconds = seconds.ok_or_else(|| format!("{} has no valid duration", path.display()))?;
        let raw_frames = seconds * f64::from(fps_num) / f64::from(fps_den);
        if !raw_frames.is_finite() || raw_frames > u64::MAX as f64 { return Err("Audio duration exceeds the frame range".into()); }
        let source_frames = (raw_frames.ceil() as u64).max(1);
        let duration = super::dialogue_frames(source_frames, tuning.additional_time, fps_num, fps_den);
        let end_frame = current_frame.checked_add(duration).ok_or("Dialogue extends beyond the frame range")?;
        let text = sidecar_caption(&source)?;
        let audio_id = first_clip_id + index as u64 * 2;
        let spoken_text = crate::caption_tags::spoken(&text).into_owned();
        if spoken_text.trim().is_empty() { return Err("Caption text must not be empty".into()); }
        let mut caption = crate::document::clip(audio_id + 1, text.clone(), current_frame, duration, ClipKind::Text);
        crate::caption_layout::style_dialogue(&mut caption, width, height);
        let audio_name = format!("{character}（録音）");
        let audio = Clip {
            portrait: None,
            voice: Some(VoiceLine { source: profile.source().clone(), character: character.clone(), text, spoken_text, custom_reading: false,
            timed_duration: None, custom_tuning: Default::default(), speaker, custom_style: false,
            tuning: (tuning != Default::default()).then_some(tuning), pronounce: None }),
            recorded: true,
            source: Some(source.to_str().ok_or("Audio path must be valid UTF-8")?.to_owned()),
            ..crate::document::clip(audio_id, audio_name, current_frame, duration, ClipKind::Audio)
        };
        if let Some(images) = &images {
            let portrait_track_id = text_track_id.checked_add(1).ok_or("No track IDs left")?;
            let placement = crate::lipsync::Placement::for_audio(&audio, fps_num, fps_den, last_id, portrait_track_id)?;
            let intervals = lab_path(&source).as_deref().map(read_lab).transpose()?;
            let mut track = crate::lipsync::dialogue(placement, images, -(width as f32 / 4.).min(1920.),
                intervals, source_frames)?;
            last_id = track.clips.last().map_or(last_id, |clip| clip.id);
            if let Some(existing) = &mut portraits { existing.clips.append(&mut track.clips); }
            else { track.name = "Dialogue voices · 立ち絵".into(); portraits = Some(track); }
        }
        audios.push(audio);
        captions.push(caption);
        current_frame = end_frame;
    }

    let mut tracks = vec![
        crate::document::track(audio_track_id, "Dialogue voices", TrackKind::Audio, audios),
        crate::document::track(text_track_id, "Dialogue captions", TrackKind::Text, captions),
    ];
    tracks.extend(portraits);
    Ok(tracks)
}

pub(crate) fn sidecar_caption(audio: &Path) -> Result<String, String> {
    let Some(path) = caption_path(audio) else {
        return audio.file_stem().and_then(|stem| stem.to_str()).filter(|stem| !stem.trim().is_empty())
            .map(str::to_owned).ok_or_else(|| format!("{} has no usable filename stem", audio.display()));
    };
    let mut text = read_sidecar(&path)?;
    if crate::subtitles::supported(&path) {
        // Dialogue pairs one editable caption with each recording, not one clip per cue.
        text = crate::subtitles::parse_texts(&path, &text)?.join("\n");
        if text.trim().is_empty() { return Err(format!("{} contains no captions", path.display())); }
    }
    Ok(text)
}

pub(crate) fn validate_lab(path: &Path) -> Result<(), String> {
    read_lab(path).map(drop)
}

fn read_lab(path: &Path) -> Result<crate::lipsync::Intervals, String> {
    let text = read_sidecar(path)?;
    let malformed = || format!("{} contains malformed LAB data", path.display());
    if text.lines().any(|line| !line.trim().is_empty() && line.split_whitespace().count() != 3) {
        return Err(malformed());
    }
    crate::lipsync::lab_intervals(&text).ok_or_else(malformed)
}

fn read_sidecar(sidecar: &Path) -> Result<String, String> {
    let canonical = sidecar.canonicalize().map_err(|error| format!("{}: {error}", sidecar.display()))?;
    let directory = sidecar.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let directory = directory.canonicalize().map_err(|error| format!("{}: {error}", directory.display()))?;
    if canonical.parent() != Some(directory.as_path()) {
        return Err(format!("{} resolves outside the audio directory", sidecar.display()));
    }
    let mut text = crate::text_file::read(&canonical)?;
    text.truncate(text.trim_end_matches('\n').len());
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn japanese_sidecars_use_txt_then_srt_then_vtt_and_validate_lab() {
        let temp = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("recording.json")).unwrap();
        let audio = temp.0.join("001_霊夢.挨拶.WAV");
        fs::write(audio.with_extension("vtt"), "\u{feff}WEBVTT\n\n00:00.000 --> 00:01.000\n霊夢 &amp; 魔理沙").unwrap();
        assert_eq!(sidecar_caption(&audio).unwrap(), "霊夢 & 魔理沙");
        let srt = "1\r\n00:00:00,000 --> 00:00:01,000\r\nおはよう\r\n\r\n2\r\n00:00:01,000 --> 00:00:02,000\r\n魔理沙";
        fs::write(audio.with_extension("SRT"), encoding_rs::SHIFT_JIS.encode(srt).0).unwrap();
        assert_eq!(sidecar_caption(&audio).unwrap(), "おはよう\n魔理沙");
        fs::write(audio.with_extension("TXT"), encoding_rs::SHIFT_JIS.encode("霊夢\r\nただいま\r\n").0).unwrap();
        assert_eq!(sidecar_caption(&audio).unwrap(), "霊夢\nただいま");
        let lab = audio.with_extension("LAB");
        fs::write(&lab, "\u{feff}0 100 sil\r\n100 200 a\r\n").unwrap();
        validate_lab(&lab_path(&audio).unwrap()).unwrap();
        fs::write(&lab, "0 100 sil\n50 200 a").unwrap();
        assert!(validate_lab(&lab).is_err());
    }

    #[test]
    fn sidecar_caption_reads_bom_and_rejects_invalid_or_escaping_sidecars() {
        let root = std::env::temp_dir().join(format!("svvm-recorded-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root).unwrap();
        let audio = root.join("voice.wav");
        fs::write(&audio, b"").unwrap();
        let sidecar = root.join("voice.txt");
        fs::write(&sidecar, "\u{feff}  Hello\nworld  \r\n").unwrap();
        assert_eq!(sidecar_caption(&audio).unwrap(), "  Hello\nworld  ");
        fs::write(&sidecar, vec![b'x'; 1024 * 1024 + 1]).unwrap();
        assert!(sidecar_caption(&audio).is_err());
        fs::write(&sidecar, [0xff]).unwrap();
        assert!(sidecar_caption(&audio).is_err());
        fs::remove_file(&sidecar).unwrap();
        assert_eq!(sidecar_caption(&audio).unwrap(), "voice");
        let outside = root.with_extension("txt");
        fs::write(&outside, "outside").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, &sidecar).unwrap();
            assert!(sidecar_caption(&audio).is_err());
            fs::remove_file(&sidecar).unwrap();
        }
        fs::remove_file(outside).unwrap();
        fs::remove_file(audio).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
