use crate::document::{clip, ClipKind, Project, TrackKind};
use serde_json::{json, Value};
use std::{path::Path, process::Command};

/// Return reviewable cue proposals. Applying is deliberately a separate, explicit step.
pub(crate) fn propose(project: &Project) -> Value {
    let mut proposals = Vec::new();
    for track in project.tracks.iter().filter(|t| t.visible) {
        for item in track.clips.iter().filter(|clip| !clip.hidden) {
            if matches!(item.kind, ClipKind::Video | ClipKind::Image) {
                proposals.push(json!({"kind":"cut", "frame":item.start_frame, "source_id":item.id}));
            }
            if item.voice.is_some() {
                proposals.push(json!({"kind":"voice", "frame":item.start_frame, "source_id":item.id}));
            }
            if item.portrait.is_some() {
                proposals.push(json!({"kind":"expression", "frame":item.start_frame, "source_id":item.id}));
            }
        }
    }
    json!({"proposals": proposals})
}

/// Detect source-video shot boundaries and map them through each clip's timeline placement and speed.
pub(crate) fn detect_cuts(project: &Project) -> Result<Value, String> {
    let mut proposals = Vec::new();
    for track in project.tracks.iter().filter(|track| track.visible) {
        for item in track.clips.iter().filter(|clip| !clip.hidden && matches!(clip.kind, ClipKind::Video)) {
            let Some(source) = item.source.as_deref() else { continue };
            let output = Command::new("ffmpeg").args(["-hide_banner", "-nostdin", "-nostats", "-protocol_whitelist", "file,pipe", "-i"])
                .arg(source).args(["-vf", "select='gt(scene,0.3)',showinfo", "-an", "-f", "null", "-"])
                .output().map_err(|error| format!("ffmpeg cut detection: {error}"))?;
            if !output.status.success() {
                return Err(format!("ffmpeg cut detection failed for {}: {}", source, String::from_utf8_lossy(&output.stderr).trim()));
            }
            let fps = f64::from(project.frame_rate_num) / f64::from(project.frame_rate_den);
            let cuts: Vec<_> = String::from_utf8_lossy(&output.stderr).lines()
                .filter_map(|line| line.split_once("pts_time:")?.1.split_whitespace().next()?.parse::<f64>().ok())
                .map(|pts| pts * fps).collect();
            if cuts.is_empty() { continue; }
            let length = crate::probe_import_media(Path::new(source))?.1.ok_or("動画の長さが不明です")? * fps;
            let map = crate::speed::Map::new(item)?;
            let mut previous = map.position(item, 0., length);
            for frame in 1..item.duration_frames {
                let current = map.position(item, frame as f64, length);
                let first = cuts.partition_point(|&v| v <= current.min(previous) + 1e-6);
                if let Some(&source_frame) = cuts.get(first).filter(|&&v| v <= current.max(previous) + 1e-6) {
                    proposals.push(json!({"kind":"cut", "frame":item.start_frame + frame, "source_id":item.id, "source_frame":source_frame}));
                }
                previous = current;
            }
        }
    }
    Ok(json!({"proposals": proposals}))
}

/// Add each confirmed cue on its own audio track. Reapplying same path and frame is safe.
pub(crate) fn apply(project: &mut Project, sound: &Path, frames: &[u64]) -> Result<(), String> {
    let sound = sound.canonicalize().map_err(|e| e.to_string())?;
    let duration = crate::voice::duration_frames(&sound, project.frame_rate_num, project.frame_rate_den)?;
    insert(project, sound.to_str().ok_or("Invalid audio path")?, frames, duration)
}

fn insert(project: &mut Project, source: &str, frames: &[u64], duration: u64) -> Result<(), String> {
    let mut selected = frames.to_vec();
    selected.sort_unstable();
    selected.dedup();
    if selected.is_empty() { return Ok(()); }
    let mut next_track_id = project.tracks.iter().map(|track| track.id).max().unwrap_or(0).checked_add(1)
        .ok_or_else(|| "Track ID space exhausted".to_owned())?;
    for frame in selected {
        if project.tracks.iter().flat_map(|t| &t.clips).any(|c| c.start_frame == frame && c.name == "Auto SFX" && c.source.as_deref() == Some(source)) { continue; }
        let mut item = clip(crate::cli::next_clip_id(project)?, "Auto SFX", frame, duration, ClipKind::Audio);
        item.source = Some(source.to_owned());
        let track_id = next_track_id;
        next_track_id = next_track_id.checked_add(1).ok_or_else(|| "Track ID space exhausted".to_owned())?;
        project.tracks.push(crate::document::track(track_id, "Auto SFX", TrackKind::Audio, vec![item]));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_is_idempotent_and_separates_cues() {
        let mut project = Project::sample();
        insert(&mut project, "cue.wav", &[4, 4, 20], 24).unwrap();
        let before = project.tracks.iter().flat_map(|track| &track.clips).filter(|item| item.source.as_deref() == Some("cue.wav")).count();
        insert(&mut project, "cue.wav", &[4, 20], 24).unwrap();
        let cues: Vec<_> = project.tracks.iter().flat_map(|track| &track.clips).filter(|item| item.source.as_deref() == Some("cue.wav")).collect();
        assert_eq!(before, 2);
        assert_eq!(cues.len(), 2);
        assert_ne!(cues[0].start_frame, cues[1].start_frame);
        assert!(propose(&project)["proposals"].is_array());
    }
}
