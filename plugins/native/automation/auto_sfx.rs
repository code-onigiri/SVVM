use crate::document::{clip, Clip, ClipKind, Project, TrackKind};
use serde::Serialize;
use crate::detection_log::{self, CANCELLED};
use std::{path::Path, process::Command, sync::atomic::{AtomicBool, Ordering}};

#[derive(Serialize)]
pub(crate) struct Report {
    pub proposals: Vec<Cue>,
}

#[derive(Serialize)]
pub(crate) struct Cue {
    pub frame: u64,
    pub kind: &'static str,
    pub source_id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_frame: Option<f64>,
    #[serde(skip)]
    location: (usize, usize),
}

impl Cue {
    pub fn source<'a>(&self, project: &'a Project) -> Option<&'a Clip> {
        let (track, item) = self.location;
        project.tracks.get(track)?.clips.get(item).filter(|clip| clip.id == self.source_id)
    }
}

/// Return reviewable cue proposals. Applying is deliberately a separate, explicit step.
pub(crate) fn propose(project: &Project) -> Report {
    Report { proposals: cues(project).collect() }
}

pub(crate) fn cues(project: &Project) -> impl Iterator<Item = Cue> {
    project.tracks.iter().enumerate().filter(|(_, t)| t.visible).flat_map(|(layer, track)| {
        track.clips.iter().enumerate().filter(|(_, clip)| !clip.hidden).flat_map(move |(index, item)| {
            [
                matches!(item.kind, ClipKind::Video | ClipKind::Image).then_some("cut"),
                item.voice.is_some().then_some("voice"),
                item.portrait.is_some().then_some("expression"),
            ].into_iter().flatten().map(move |kind| Cue {
                frame: item.start_frame, kind, source_id: item.id, source_frame: None, location: (layer, index),
            })
        })
    })
}

fn source_cuts(source: &str, fps: f64, stop: &AtomicBool) -> Result<Vec<f64>, String> {
    let mut command = Command::new("ffmpeg");
    command.args(["-hide_banner", "-nostdin", "-nostats", "-protocol_whitelist", "file,pipe", "-i"])
        .arg(source).args(["-vf", "select='gt(scene,0.3)',showinfo", "-an", "-f", "null", "-"]);
    let mut cuts = Vec::new();
    detection_log::run(&mut command, stop, |line| {
        if let Some(pts) = line.split_once("pts_time:").and_then(|(_, tail)| tail.split_whitespace().next())
            .and_then(|s| s.parse::<f64>().ok())
        {
            cuts.push(pts * fps);
        }
        Ok(())
    }).map_err(|e| format!("ffmpeg cut detection failed for {source}: {e}"))?;
    Ok(cuts)
}

fn map_cuts(item: &Clip, cuts: &[f64], length: f64, stop: &AtomicBool,
            mut emit: impl FnMut(u64, f64)) -> Result<(), String> {
    if item.duration_frames < 2 { return Ok(()); }
    let map = crate::speed::Map::new(item)?;
    let position = |frame: u64| map.position(item, frame as f64, length) + 1e-6;
    let mut previous = position(0);
    if !item.playback.looped && item.speed_keyframes.is_empty() && item.playback.percent >= 0. {
        // Monotone: seek the first frame crossing each cut, keeping only the first cut per frame.
        let end = item.duration_frames - 1;
        let last = position(end);
        let mut frame = 0;
        for &cut in &cuts[cuts.partition_point(|&v| v <= previous)..] {
            if stop.load(Ordering::Relaxed) { return Err(CANCELLED.into()); }
            if cut > last { break; }
            if cut <= previous { continue; }
            let mut hi = end;
            while hi - frame > 1 {
                let mid = frame + (hi - frame) / 2;
                if position(mid) < cut { frame = mid; } else { hi = mid; }
            }
            frame = hi;
            previous = position(frame);
            emit(frame, cut);
        }
    } else {
        for frame in 1..item.duration_frames {
            if frame % 4096 == 0 && stop.load(Ordering::Acquire) { return Err(CANCELLED.into()); }
            let current = position(frame);
            let first = cuts.partition_point(|&v| v <= current.min(previous));
            if let Some(&cut) = cuts.get(first).filter(|&&v| v <= current.max(previous)) {
                emit(frame, cut);
            }
            previous = current;
        }
    }
    Ok(())
}

fn videos(project: &Project) -> impl Iterator<Item = ((usize, usize), &Clip)> {
    project.tracks.iter().enumerate().filter(|(_, track)| track.visible).flat_map(|(layer, track)| {
        track.clips.iter().enumerate()
            .filter(|(_, clip)| !clip.hidden && matches!(clip.kind, ClipKind::Video) && clip.source.is_some())
            .map(move |(index, clip)| ((layer, index), clip))
    })
}

pub(crate) fn detect_cuts(project: &Project, stop: &AtomicBool) -> Result<Report, String> {
    let fps = f64::from(project.frame_rate_num) / f64::from(project.frame_rate_den);
    detect_videos(videos(project), fps, stop)
}

// The editor keeps its project while the worker scans only the visible videos.
pub(crate) fn cut_job(project: &Project) -> impl FnOnce(&AtomicBool) -> Result<Report, String> + use<> {
    let fps = f64::from(project.frame_rate_num) / f64::from(project.frame_rate_den);
    let items: Vec<_> = videos(project).map(|(location, clip)| (location, clip.clone())).collect();
    move |stop| detect_videos(items.iter().map(|(location, clip)| (*location, clip)), fps, stop)
}

fn detect_videos<'a>(items: impl Iterator<Item = ((usize, usize), &'a Clip)>, fps: f64, stop: &AtomicBool) -> Result<Report, String> {
    use std::collections::{HashMap, hash_map::Entry};
    let mut sources = HashMap::new();
    let mut proposals = Vec::new();
    for (location, item) in items {
        let Some(source) = item.source.as_deref() else { continue };
        if stop.load(Ordering::Acquire) { return Err(CANCELLED.into()); }
        // Cache only source coordinates: trims and speed curves belong to the placement.
        let (cuts, length) = match sources.entry(source) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert((source_cuts(source, fps, stop)?, None)),
        };
        if cuts.is_empty() { continue; }
        // Only wrapping and end-relative origins depend on the source duration.
        if length.is_none() && (item.playback.looped || crate::speed::reverse(item)) {
            *length = Some(crate::probe_import_media(Path::new(source))?.1.ok_or("動画の長さが不明です")? * fps);
        }
        map_cuts(item, cuts, length.unwrap_or(0.), stop, |frame, source_frame| {
            proposals.push(Cue {
                kind: "cut", frame: item.start_frame + frame, source_id: item.id,
                source_frame: Some(source_frame), location,
            });
        })?;
    }
    Ok(Report { proposals })
}

/// Pack confirmed cues into as few new tracks as possible without overlapping audio.
pub(crate) fn apply(project: &mut Project, sound: &Path, frames: &[u64]) -> Result<(), String> {
    let sound = sound.canonicalize().map_err(|e| e.to_string())?;
    let duration = crate::voice::duration_frames(&sound, project.frame_rate_num, project.frame_rate_den)?;
    insert(project, sound.to_str().ok_or("Invalid audio path")?, frames, duration)
}

fn insert(project: &mut Project, source: &str, frames: &[u64], duration: u64) -> Result<(), String> {
    use std::collections::{BTreeSet, VecDeque};
    let mut selected = frames.iter().copied().collect::<BTreeSet<_>>();
    if selected.is_empty() { return Ok(()); }
    for item in project.tracks.iter().flat_map(|t| &t.clips) {
        if item.name == "Auto SFX" && item.source.as_deref() == Some(source) {
            selected.remove(&item.start_frame);
            if selected.is_empty() { return Ok(()); }
        }
    }
    selected.last().unwrap().checked_add(duration).ok_or("Cue exceeds timeline range")?;
    let first_id = crate::cli::next_clip_id(project)?;
    first_id.checked_add(selected.len() as u64 - 1).ok_or("No clip IDs left")?;
    let mut track_id = project.tracks.iter().map(|t| t.id).max().unwrap_or(0);
    let mut tracks = Vec::new();
    // Same sample, same duration: the earliest started track is also the first free.
    let mut queue = VecDeque::<(u64, usize)>::new();
    for (index, frame) in selected.into_iter().enumerate() {
        let row = if let Some((_, row)) = queue.pop_front_if(|(end, _)| *end <= frame) {
            row
        } else {
            track_id = track_id.checked_add(1).ok_or("Track ID space exhausted")?;
            tracks.push(crate::document::track(track_id, "Auto SFX", TrackKind::Audio, vec![]));
            tracks.len() - 1
        };
        let mut item = clip(first_id + index as u64, "Auto SFX", frame, duration, ClipKind::Audio);
        item.source = Some(source.to_owned());
        tracks[row].clips.push(item);
        queue.push_back((frame + duration, row));
    }
    project.tracks.extend(tracks);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_selection_keeps_original_indexes_and_skips_hidden_sources() {
        let mut p = Project::sample();
        let mut video = clip(3, "game", 30, 30, ClipKind::Video);
        video.source = Some("game.mkv".into());
        let mut hidden = video.clone();
        hidden.hidden = true;
        hidden.id = 2;
        let mut other = video.clone();
        other.id = 4;
        p.tracks = vec![
            crate::document::track(1, "off", TrackKind::Mixed, vec![other]),
            crate::document::track(2, "on", TrackKind::Mixed, vec![
                clip(1, "text", 0, 10, ClipKind::Text), hidden, video,
            ]),
        ];
        p.tracks[0].visible = false;
        assert_eq!(videos(&p).map(|(location, c)| (location, c.id)).collect::<Vec<_>>(), [((1, 2), 3)]);
        let job = cut_job(&p);
        p.tracks.clear();
        assert_eq!(job(&AtomicBool::new(true)).err().as_deref(), Some(CANCELLED));
        assert!(cut_job(&p)(&AtomicBool::new(false)).unwrap().proposals.is_empty());
    }

    #[test]
    fn trimmed_cuts_keep_the_first_crossing_and_exclude_the_end() {
        let mut video = clip(1, "shot", 18, 5, ClipKind::Video);
        video.source_start_frame = 2;
        let mapped = |item: &Clip| {
            let mut out = vec![];
            map_cuts(item, &[2., 2.5, 3., 4.0000001, 6., 7., 10., 12.], 12., &AtomicBool::new(false),
                |f, cut| out.push((f, cut))).unwrap();
            out
        };
        assert_eq!(mapped(&video), [(1, 2.5), (2, 4.0000001), (4, 6.)]);
        video.playback.percent = 200.;
        assert_eq!(mapped(&video), [(1, 2.5), (2, 6.), (3, 7.), (4, 10.)]);
        video.playback.percent = 50.;
        assert_eq!(mapped(&video), [(1, 2.5), (2, 3.), (4, 4.0000001)]);
        video.playback.percent = -100.;
        assert_eq!(mapped(&video), [(1, 10.), (4, 7.)]);
        video.playback.percent = 0.;
        assert!(mapped(&video).is_empty());
    }

    #[test]
    fn sorted_cues_reuse_layers_at_exact_end_and_overflow_is_atomic() {
        let mut project = Project::sample();
        let n = project.tracks.len();
        insert(&mut project, "cue.wav", &[24, 2, 0, 1, 25, 48, 48], 24).unwrap();
        assert_eq!(project.tracks.len(), n + 3);
        let frames = |i: usize| project.tracks[n + i].clips.iter().map(|c| c.start_frame).collect::<Vec<_>>();
        assert_eq!(frames(0), [0, 24]);
        assert_eq!(frames(1), [1, 25]);
        assert_eq!(frames(2), [2, 48]);
        assert!(insert(&mut project, "cue.wav", &[60, u64::MAX], 24).is_err());
        assert_eq!(project.tracks.len(), n + 3);
    }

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
        assert!(propose(&project).proposals.iter().all(|cue| !cues.iter().any(|audio| audio.id == cue.source_id)));
    }
}
