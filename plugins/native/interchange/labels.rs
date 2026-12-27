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

pub(crate) fn add_chapter(project: &mut Project, frame: u64, name: &str) -> Result<(), String> {
    if name.trim().is_empty() { return Err("章のタイトルを指定してください。".into()); }
    if frame >= crate::export_range::scene_frames(project) { return Err("シーン内のフレームを指定してください。".into()); }
    if project.tracks.iter().filter(|t| t.name == TRACK_NAME).flat_map(|t| &t.clips).any(|c| c.start_frame == frame) {
        return Err("この位置には既にラベルがあります。".into());
    }
    add(project, frame, frame, name.trim())
}

pub(crate) fn timestamps(project: &Project) -> Result<String, String> {
    use std::fmt::Write;
    let mut chapters = project.tracks.iter().filter(|t| t.name == TRACK_NAME)
        .flat_map(|t| &t.clips).filter(|c| !c.hidden && !c.name.trim().is_empty()).collect::<Vec<_>>();
    if chapters.is_empty() { return Err("章を追加するか、ラベルを取り込んでください。".into()); }
    chapters.sort_by_key(|c| c.start_frame);
    let mut result = String::new();
    let mut previous = None;
    for c in chapters {
        let secs = u128::from(c.start_frame) * u128::from(project.frame_rate_den) / u128::from(project.frame_rate_num);
        let title = c.name.split_whitespace().collect::<Vec<_>>().join(" ");
        if previous == Some(secs) {
            result.pop();
            writeln!(result, " / {title}").unwrap();
            continue;
        }
        if secs >= 3600 { write!(result, "{}:", secs / 3600).unwrap(); }
        writeln!(result, "{:02}:{:02} {title}", secs / 60 % 60, secs % 60).unwrap();
        previous = Some(secs);
    }
    Ok(result)
}

#[test]
fn chapters_merge_same_second_labels_and_use_fractional_fps() {
    let mut scene = Project::sample();
    scene.frame_rate_num = 30000;
    scene.frame_rate_den = 1001;
    assert!(timestamps(&scene).is_err());
    add(&mut scene, 107893, 107893, "ボス戦").unwrap();
    add_chapter(&mut scene, 0, "開始").unwrap();
    assert!(add_chapter(&mut scene, 0, "重複").is_err());
    add_chapter(&mut scene, 1799, "2面\n開始").unwrap();
    add_chapter(&mut scene, 10, "予告").unwrap();
    assert_eq!(timestamps(&scene).unwrap(), "00:00 開始 / 予告\n01:00 2面 開始\n1:00:00 ボス戦\n");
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
