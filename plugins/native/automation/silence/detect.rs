use super::*;
use std::{path::Path, process::Command, sync::atomic::AtomicBool};

pub(crate) fn detect(
    project: &Project,
    id: u64,
    threshold_db: f64,
    min_seconds: f64,
    padding_frames: u64,
    root: &Path,
    stop: &AtomicBool,
) -> Result<Vec<(u64, u64)>, String> {
    let (_, clip) = target(project, id)?;
    if !(-100.0..=-1.0).contains(&threshold_db) || !(0.01..=60.0).contains(&min_seconds)
        || padding_frames > 10_000 {
        return Err("無音のしきい値は -100～-1 dB、最短時間は 0.01～60 秒、余白は 0～10000 フレームで指定してください".into());
    }
    if project.frame_rate_num == 0 || project.frame_rate_den == 0 {
        return Err("フレームレートが不正です".into());
    }
    let fps = f64::from(project.frame_rate_num) / f64::from(project.frame_rate_den);
    let duration = clip.duration_frames as f64 / fps;
    clip.start_frame.checked_add(clip.duration_frames).ok_or("クリップの終了位置が範囲外です")?;
    let source = root.join(clip.source.as_deref().ok_or("音声ファイルが未指定です")?);
    let path = source.canonicalize().map_err(|e| format!("{}: {e}", source.display()))?;
    if !path.is_file() {
        return Err("ローカルの音声または動画ファイルを指定してください".into());
    }
    let stream = crate::media_audio::audio_stream(&path, clip.audio_track_index)?
        .ok_or("音声トラックがありません")?;
    let offset = clip.source_start_frame as f64 / fps;
    // Trim before detection: an output -t alone lets the filter see audio past the clip.
    let filter = format!("atrim=duration={duration:.9},silencedetect=n={threshold_db}dB:d={min_seconds:.9}");
    let mut command = Command::new("ffmpeg");
    command.args(["-hide_banner", "-nostdin", "-nostats", "-xerror", "-protocol_whitelist", "file",
            "-ss", &format!("{offset:.9}"), "-i"])
        .arg(path)
        .args(["-map", &format!("0:a:{stream}"), "-af", &filter, "-f", "null", "-"]);

    let mut ranges = Vec::new();
    let mut start = None;
    crate::detection_log::run(&mut command, stop, |line| {
        if !line.starts_with("[silencedetect @ ") && !line.starts_with("[Parsed_silencedetect_") {
            return Ok(());
        }
        let Some((event, value)) = line.split_once("] silence_").and_then(|(_, s)| s.split_once(": ")) else { return Ok(()) };
        let seconds = value.split_whitespace().next().and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite()).ok_or("無音検出の時刻を読み取れません")?;
        if event == "start" {
            start = Some(seconds);
        } else if event == "end" {
            let from = start.take().ok_or("無音区間の開始時刻がありません")?;
            // Only remove whole frames. Leave handles beside audible material, not at the clip edges.
            let first = if from <= 0.0 { 0 } else {
                ((from * fps).ceil() as u64).saturating_add(padding_frames)
            };
            let end = if seconds >= duration { clip.duration_frames } else {
                ((seconds * fps).floor() as u64).saturating_sub(padding_frames)
            };
            if first < end {
                let range = (clip.start_frame + first, clip.start_frame + end);
                if ranges.last().is_some_and(|&(_, previous_end)| previous_end > range.0) {
                    return Err("無音区間の時刻が重複または逆転しています".into());
                }
                ranges.push(range);
            }
        }
        Ok(())
    }).map_err(|e| format!("無音検出に失敗しました: {e}"))?;
    if start.is_some() {
        return Err("無音区間の終了時刻がありません".into());
    }
    Ok(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{clip, track, TrackKind};

    #[test]
    fn detects_only_selected_stream_inside_trim_with_inward_rounding_and_handles() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("silence.mkv")).unwrap();
        let path = dir.0.join("two-tracks.mkv");
        assert!(Command::new("ffmpeg").args([
            "-v", "error", "-f", "lavfi", "-i", "aevalsrc=0.25:s=8000:d=3",
            "-f", "lavfi", "-i", "aevalsrc='0.5*(lt(t,0.725)+gte(t,1.475)*lt(t,1.625))':s=8000:d=3",
            "-map", "0:a", "-map", "1:a", "-c:a", "pcm_s16le",
        ]).arg(&path).status().unwrap().success());
        let mut project = Project::sample();
        project.frame_rate_num = 20;
        project.frame_rate_den = 1;
        let mut item = clip(1, "音声", 100, 30, ClipKind::Audio);
        item.source = Some("two-tracks.mkv".into());
        item.audio_track_index = 2;
        item.source_start_frame = 10;
        project.tracks = vec![track(1, "音声", TrackKind::Audio, vec![item])];
        let stop = AtomicBool::new(false);
        assert_eq!(detect(&project, 1, -40., 0.2, 2, &dir.0, &stop).unwrap(), [(107, 117), (125, 130)]);
        assert_eq!(detect(&project, 1, -40., 0.5, 2, &dir.0, &stop).unwrap(), [(107, 117)]);
    }
}
