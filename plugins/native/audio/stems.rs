use crate::{
    audio::wav_command,
    document::Project,
    export::TemporaryAssets,
    export_range::{FrameRange, scene_frames},
};
use serde_json::json;
use std::{fs, io::{self, Read, Seek, SeekFrom}, path::Path};

// Solo after group routing: composite intervals belong to the controller track, not
// to its individual members. A referenced scene stays intact inside its parent stem.
const SIDECHAIN: &str = "Solo renders: other tracks in the selected scene are muted, so neither explicit track nor voice ducking receives their signals. Nested scenes retain normal renderer routing within each solo. Stems may not sum to the master.";

fn scene_mut(project: &mut Project, index: usize) -> &mut Project {
    if index == 0 { project } else { &mut project.additional_scenes[index - 1] }
}

pub(crate) fn export(project: &Project, scene: usize, folder: &Path) -> Result<String, String> {
    if folder.file_name().is_none() || folder.try_exists().map_err(|e| e.to_string())? {
        return Err("Choose a new folder for the audio stems".into());
    }
    project.validate()?;
    let timeline = project.scene(scene).ok_or_else(|| format!("Scene index {scene} is out of range"))?;
    let end = scene_frames(timeline);
    let rate = timeline.audio_sample_rate;
    let samples = FrameRange { start: 0, end }.samples(timeline, rate)?.end;
    if samples > (u64::from(u32::MAX) - 4096) / 4 {
        return Err("Audio stems exceed the 4 GiB WAV limit".into());
    }
    let mut solo = crate::scene_render::audio_groups(project)?.into_owned();
    let root = scene_mut(&mut solo, scene);
    let mut layers = Vec::new();
    for (index, track) in root.tracks.iter_mut().enumerate() {
        if track.visible && !track.muted && track.clips.iter().any(|c| {
            !c.hidden && c.playback.percent != 0. && (c.has_waveform_source() || c.voice.is_some())
        }) {
            layers.push(index);
        }
        track.muted = true;
    }
    let stage = TemporaryAssets::create(folder)?;
    let output = stage.0.join("stems");
    fs::create_dir(&output).map_err(|e| e.to_string())?;
    let mut stems = Vec::new();
    for index in layers {
        let track = &timeline.tracks[index];
        let file = format!("track-{:04}.wav", index + 1);
        let path = output.join(&file);
        scene_mut(&mut solo, scene).tracks[index].muted = false;
        let mut render = wav_command(&solo, scene, None)?;
        scene_mut(&mut solo, scene).tracks[index].muted = true;
        let result = render.arg(&path).output().map_err(|e| format!("Cannot run ffmpeg: {e}"))?;
        if !result.status.success() {
            return Err(format!("{file}: {}", String::from_utf8_lossy(&result.stderr)));
        }
        if !audible(&path, samples).map_err(|e| format!("{file}: {e}"))? {
            fs::remove_file(path).map_err(|e| e.to_string())?;
            continue;
        }
        stems.push(json!({
            "file": file, "track_index": index, "track_id": track.id, "name": track.name,
            "duck_from": track.audio.duck_from, "duck_voices": track.audio.duck_voices,
            "duck_amount_db": track.audio.duck_amount_db,
        }));
    }
    if stems.is_empty() { return Err("Scene has no audible tracks".into()); }
    let count = stems.len();
    let metadata = json!({
        "scene": scene, "title": timeline.title, "start_frame": 0, "end_frame_exclusive": end,
        "frame_rate_num": timeline.frame_rate_num, "frame_rate_den": timeline.frame_rate_den,
        "sample_rate": rate, "samples_per_channel": samples, "channels": 2, "codec": "pcm_s16le",
        "sidechain": SIDECHAIN, "stems": stems,
    });
    fs::write(output.join("stems.json"), serde_json::to_vec_pretty(&metadata).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    publish(&output, folder).map_err(|e| format!("Cannot publish stems to {}: {e}", folder.display()))?;
    Ok(format!("Exported {count} audio stems to {}", folder.display()))
}

// The strict WAV renderer writes interleaved s16 stereo, with data as its last
// chunk. Verify the entire length before looking for the first nonzero sample.
fn audible(path: &Path, samples: u64) -> io::Result<bool> {
    let mut wav = fs::File::open(path)?;
    let bytes = samples * 4;
    wav.seek(SeekFrom::End(-((bytes + 8) as i64)))?;
    let mut header = [0; 8];
    wav.read_exact(&mut header)?;
    if &header[..4] != b"data" || header[4..] != (bytes as u32).to_le_bytes() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Unexpected WAV sample count"));
    }
    let mut block = [0; 32768];
    loop {
        let n = wav.read(&mut block)?;
        if n == 0 { return Ok(false); }
        if block[..n].iter().any(|&b| b != 0) { return Ok(true); }
    }
}

// A check followed by std::fs::rename can overwrite a concurrently created empty
// directory on Unix. Publish the complete directory with one exclusive rename.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn publish(from: &Path, to: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both paths remain live and NUL terminated through the syscall.
    let result = unsafe {
        #[cfg(target_os = "linux")]
        { libc::renameat2(libc::AT_FDCWD, from.as_ptr(), libc::AT_FDCWD, to.as_ptr(), libc::RENAME_NOREPLACE) }
        #[cfg(target_os = "macos")]
        { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) }
    };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(windows)]
fn publish(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn publish(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "Exclusive directory rename unavailable"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Clip, ClipKind, TrackKind, clip, track};

    #[test]
    fn stems_align_to_visual_tail_skip_silence_and_roll_back_failed_export() {
        let temp = TemporaryAssets::create(&std::env::temp_dir().join("stems-test")).unwrap();
        let source = temp.0.join("tone.wav");
        assert!(std::process::Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
            "aevalsrc=0.2|0.2:s=48000:d=0.3"]).arg(&source).status().unwrap().success());
        let sound = |id, start| Clip { source: Some(source.to_string_lossy().into_owned()),
            ..clip(id, "tone", start, 3, ClipKind::Audio) };
        let mut child = Project::sample();
        child.frame_rate_num = 30;
        child.frame_rate_den = 1;
        child.audio_sample_rate = 48000;
        child.tracks = vec![
            track(10, "../same", TrackKind::Audio, vec![sound(1, 0)]),
            track(20, "silent", TrackKind::Audio, vec![sound(2, 0)]),
            track(30, "../same", TrackKind::Audio, vec![sound(3, 3)]),
            track(40, "title", TrackKind::Text, vec![clip(4, "title", 0, 9, ClipKind::Text)]),
        ];
        child.tracks[0].clips[0].duration_frames = 6;
        child.tracks[1].volume = 0.;
        child.tracks[2].audio.duck_from = Some(10);
        // Trigger audio projection without changing the audible tracks.
        let mut group = clip(5, "bus", 0, 6, ClipKind::Image);
        group.layer_item = Some(crate::document::LayerItem::Group {
            range: 1, group_only: false, composite: false, audio_composite: true, center: "ScreenCenter".into(),
        });
        group.effects.push(crate::document::ClipEffect::Compressor {
            ratio: 4., threshold_db: -12., makeup_gain_db: 0., attack: 0.01, release: 0.12, min_amplitude_db: -120.,
        });
        child.tracks.insert(3, track(50, "bus", TrackKind::Mixed, vec![group]));
        let mut project = Project::sample();
        project.additional_scenes = vec![child];
        let folder = temp.0.join("stems");
        export(&project, 1, &folder).unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&fs::read(folder.join("stems.json")).unwrap()).unwrap();
        assert_eq!(manifest["samples_per_channel"], 14400);
        assert_eq!(manifest["stems"][1]["track_id"], 30);
        assert!(!folder.join("track-0002.wav").exists());
        for (file, frame) in [("track-0001.wav", 0), ("track-0003.wav", 3)] {
            let data = fs::read(folder.join(file)).unwrap();
            let pcm = &data[data.len() - 14400 * 4..];
            assert_eq!(pcm.iter().position(|&b| b != 0), Some(frame * 1600 * 4));
            // Both overlap at frame 5; no bleed or cross-stem ducking.
            let pos = 5 * 1600 * 4;
            assert!((6500..6600).contains(&i16::from_le_bytes([pcm[pos], pcm[pos + 1]])));
            assert!(pcm[6 * 1600 * 4..].iter().all(|&b| b == 0));
        }
        assert!(export(&project, 1, &folder).is_err());
        let failed = temp.0.join("failed");
        project.additional_scenes[0].tracks[2].clips[0].source = Some(temp.0.join("missing.wav").to_string_lossy().into_owned());
        assert!(export(&project, 1, &failed).is_err());
        assert!(!failed.exists());
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 2);
        fs::create_dir(&failed).unwrap();
        assert!(publish(&folder, &failed).is_err());
        assert!(folder.join("stems.json").is_file());
    }
}
