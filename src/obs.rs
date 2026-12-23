use crate::document::{ClipKind, Project, Track, TrackKind, clip};
use std::{path::Path, process::Command};

pub(crate) fn import(input: &Path, output: &Path) -> Result<Project, String> {
    let result = Command::new("ffprobe").args([
        "-v", "error", "-protocol_whitelist", "file,pipe", "-show_format", "-show_streams", "-show_chapters", "-of", "json",
    ]).arg(input).output().map_err(|e| format!("Could not start ffprobe: {e}"))?;
    if !result.status.success() {
        return Err(format!("Could not probe OBS recording {}: {}", input.display(), String::from_utf8_lossy(&result.stderr).trim()));
    }
    let data: serde_json::Value = serde_json::from_slice(&result.stdout).map_err(|e| format!("Invalid ffprobe output: {e}"))?;
    let streams = data["streams"].as_array().ok_or("Recording has no streams")?;
    let video = streams.iter().find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
        .ok_or("Recording has no video stream")?;
    let width = video["width"].as_u64().filter(|v| *v > 0 && *v <= u32::MAX as u64).ok_or("Invalid video width")? as u32;
    let height = video["height"].as_u64().filter(|v| *v > 0 && *v <= u32::MAX as u64).ok_or("Invalid video height")? as u32;
    let rate = video["avg_frame_rate"].as_str().and_then(parse_rate).or_else(|| video["r_frame_rate"].as_str().and_then(parse_rate)).unwrap_or((30, 1));
    let duration = data["format"]["duration"].as_str().and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.).ok_or("Recording has no usable duration")?;
    let frames = (duration * f64::from(rate.0) / f64::from(rate.1)).ceil().max(1.) as u64;
    let source = input.canonicalize().map_err(|e| e.to_string())?.to_string_lossy().into_owned();
    let mut tracks = vec![Track::empty_layer(1)];
    let mut video_clip = clip(1, input.file_name().and_then(|n| n.to_str()).unwrap_or("OBS recording"), 0, frames, ClipKind::Video);
    video_clip.source = Some(source.clone());
    tracks[0].clips.push(video_clip);
    tracks[0].muted = true;
    for (index, stream) in streams.iter().filter(|s| s["codec_type"] == "audio").enumerate() {
        let start = stream["start_time"].as_str().and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(0.);
        let stream_duration = stream["duration"].as_str().and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && *v > 0.).unwrap_or(duration);
        let at = (start.max(0.) * f64::from(rate.0) / f64::from(rate.1)).round() as u64;
        let length = (stream_duration * f64::from(rate.0) / f64::from(rate.1)).ceil().max(1.) as u64;
        let id = index as u64 + 2;
        let mut item = clip(id, stream["tags"]["title"].as_str().filter(|v| !v.is_empty()).map(str::to_owned)
            .unwrap_or_else(|| format!("Audio {}", index + 1)), at, length, ClipKind::Audio);
        item.source = Some(source.clone());
        item.audio_track_index = index + 1;
        let mut track = crate::document::track(id, &item.name, TrackKind::Audio, Vec::new());
        track.clips.push(item);
        tracks.push(track);
    }
    let mut project = crate::empty_timeline(output.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        [width, height], [rate.0, rate.1], 0xff000000, 48000);
    project.tracks = tracks;
    for chapter in data["chapters"].as_array().into_iter().flatten() {
        let seconds = chapter["start_time"].as_str().and_then(|v| v.parse::<f64>().ok())
            .filter(|t| t.is_finite() && *t >= 0.).ok_or("Invalid OBS chapter time")?;
        let at = (seconds * f64::from(rate.0) / f64::from(rate.1)).round() as u64;
        crate::labels::add(&mut project, at, at, chapter["tags"]["title"].as_str().unwrap_or("Chapter"))?;
    }
    Ok(project)
}

fn parse_rate(value: &str) -> Option<(u32, u32)> {
    let (a, b) = value.split_once('/')?;
    let rate = (a.parse().ok()?, b.parse().ok()?);
    (rate.0 > 0 && rate.1 > 0).then_some(rate)
}

#[cfg(test)]
mod tests {
    use super::parse_rate;

    #[test]
    fn parses_only_positive_frame_rates() {
        assert_eq!(parse_rate("30000/1001"), Some((30000, 1001)));
        assert_eq!(parse_rate("0/1"), None);
        assert_eq!(parse_rate("25"), None);
    }
}
