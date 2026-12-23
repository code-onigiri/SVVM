use std::{fs, path::Path};

use crate::document::{ClipKind, Project, TrackKind};

const TRACK_NAME: &str = "Audacity labels";

/// Add a label to the hidden label track. Times are frames; equal endpoints are points.
pub(crate) fn add(project: &mut Project, start: u64, end: u64, name: &str) -> Result<(), String> {
    if end < start { return Err("label end precedes start".into()); }
    let duration = (end - start).max(1);
    let stop = start.checked_add(duration).ok_or("label time overflow")?;
    let track_index = project.tracks.iter().position(|track| track.name == TRACK_NAME && !track.visible
        && track.clips.iter().all(|c| c.start_frame >= stop || c.start_frame + c.duration_frames <= start));
    let next_id = crate::cli::next_clip_id(project)?;
    let mut clip = crate::document::clip(next_id, name, start, duration, ClipKind::Text);
    if start == end { clip.remark = "point".into(); }
    if let Some(index) = track_index {
        let clips = &mut project.tracks[index].clips;
        clips.insert(clips.partition_point(|c| c.start_frame < start), clip);
    } else {
        let id = project.tracks.iter().map(|track| track.id).max().unwrap_or(0)
            .checked_add(1).ok_or("track id space exhausted")?;
        let mut track = crate::document::track(id, TRACK_NAME, TrackKind::Text, vec![clip]);
        track.visible = false;
        project.tracks.push(track);
    }
    Ok(())
}

/// Import Audacity's tab-separated point and range labels.
pub(crate) fn import(project: &mut Project, input: &Path) -> Result<(), String> {
    let text = fs::read_to_string(input).map_err(|error| format!("{}: {error}", input.display()))?;
    let rate = project.frame_rate_num as f64 / project.frame_rate_den.max(1) as f64;
    if !rate.is_finite() || rate <= 0. { return Err("invalid project frame rate".into()); }
    for (line_no, line) in text.lines().enumerate() {
        if line.trim().is_empty() { continue; }
        let mut columns = line.splitn(3, '\t');
        let start: f64 = columns.next().unwrap_or("").parse().map_err(|_| format!("line {}: invalid start time", line_no + 1))?;
        let second = columns.next().ok_or_else(|| format!("line {}: expected time and label", line_no + 1))?;
        let (end, label) = match second.parse::<f64>() {
            Ok(end) => (end, columns.next().unwrap_or("")),
            Err(_) => (start, second),
        };
        if !start.is_finite() || !end.is_finite() || start < 0. || end < start {
            return Err(format!("line {}: invalid time range", line_no + 1));
        }
        let start_frame = (start * rate).round() as u64;
        let end_frame = (end * rate).round() as u64;
        add(project, start_frame, end_frame, label)?;
    }
    Ok(())
}

/// Export labels. Audacity supports ranges; point labels have equal endpoints.
pub(crate) fn export(project: &Project, output: &Path) -> Result<(), String> {
    let rate = project.frame_rate_num as f64 / project.frame_rate_den.max(1) as f64;
    if !rate.is_finite() || rate <= 0. { return Err("invalid project frame rate".into()); }
    let mut out = String::new();
    for track in &project.tracks {
        if track.name != TRACK_NAME { continue; }
        for clip in &track.clips {
            let start = clip.start_frame as f64 / rate;
            let end = if clip.remark == "point" { start } else { (clip.start_frame + clip.duration_frames) as f64 / rate };
            let label = clip.name.replace(['\t', '\r', '\n'], " ");
            out.push_str(&format!("{start:.9}\t{end:.9}\t{label}\n"));
        }
    }
    use std::io::Write;
    fs::File::create_new(output).and_then(|mut f| f.write_all(out.as_bytes())).map_err(|error| format!("{}: {error}", output.display()))
}
