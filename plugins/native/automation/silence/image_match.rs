use super::*;
use std::{io::Read, path::Path, process::{Command, Stdio}, sync::atomic::{AtomicBool, Ordering}};

// Decode the selected span once. Compare RGB, not luma: different team screens can be equally bright.
pub(crate) fn detect_image(project: &Project, id: u64, root: &Path, image: &Path, similarity: f64,
    minimum: u64, stop: &AtomicBool) -> Result<Vec<(u64, u64)>, String> {
    let (_, clip) = target(project, id)?;
    if !matches!(clip.kind, ClipKind::Video) { return Err("録画した動画を選択してください。".into()); }
    if !(0.0..=100.0).contains(&similarity) || minimum == 0 { return Err("一致率は0～100%、最短時間は1フレーム以上で指定してください。".into()); }
    clip.start_frame.checked_add(clip.duration_frames).ok_or("終了位置が範囲外です。")?;
    let source = root.join(clip.source.as_deref().unwrap()).canonicalize().map_err(|e| e.to_string())?;
    let image = image.canonicalize().map_err(|e| e.to_string())?;
    if !source.is_file() || !image.is_file() { return Err("ローカルファイルを指定してください。".into()); }
    let decoder = |path: &Path, seek: Option<f64>, filter: &str, count: u64| {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-v", "error", "-nostdin", "-xerror", "-protocol_whitelist", "file"]);
        if let Some(seconds) = seek { cmd.args(["-ss", &format!("{seconds:.9}")]); }
        cmd.arg("-i").arg(path).args(["-map", "0:V:0", "-vf", filter, "-frames:v", &count.to_string(),
            "-pix_fmt", "rgb24", "-f", "rawvideo", "-threads", "1", "-"]);
        cmd
    };
    const SIZE: usize = 96*54*3;
    const SCALE: &str = "scale=96:54:flags=area";
    let reference = decoder(&image, None, SCALE, 1).output().map_err(|e| e.to_string())?;
    if !reference.status.success() || reference.stdout.len() != SIZE { return Err("比較用の画像を読み込めません。".into()); }
    let (num, den) = (project.frame_rate_num, project.frame_rate_den);
    let seek = clip.source_start_frame as f64 * f64::from(den) / f64::from(num);
    let mut child = decoder(&source, Some(seek), &format!("fps={num}/{den}:start_time=0,{SCALE}"), clip.duration_frames)
        .stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let mut stream = child.stdout.take().unwrap();
    let mut buf = [0u8; SIZE];
    let mut start = None;
    let mut ranges = Vec::new();
    let threshold = ((100. - similarity) * 2.55 * SIZE as f64).round() as u32;
    for index in 0..clip.duration_frames {
        let cancel = stop.load(Ordering::Relaxed);
        if cancel || stream.read_exact(&mut buf).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if cancel { "検出を中止しました。" } else { "選択範囲の動画を最後まで読み込めません。" }.into());
        }
        let frame = clip.start_frame + index;
        let diff: u32 = buf.iter().zip(&reference.stdout).map(|(&a, &b)| u32::from(a.abs_diff(b))).sum();
        if diff <= threshold {
            start.get_or_insert(frame);
        } else if let Some(from) = start.take() && frame-from >= minimum {
            ranges.push((from, frame));
        }
    }
    if !child.wait().map_err(|e| e.to_string())?.success() { return Err("動画の解析に失敗しました。".into()); }
    let end = clip.start_frame + clip.duration_frames;
    if let Some(from) = start && end-from >= minimum { ranges.push((from, end)); }
    Ok(ranges)
}

#[test]
fn detects_only_long_matches_within_trim_including_last_frame() {
    let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("match.mkv")).unwrap();
    let image = dir.0.join("target.png");
    image::RgbImage::from_pixel(96,54,image::Rgb([255,0,0])).save(&image).unwrap();
    assert!(Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i",
        "color=red:s=96x54:r=10:d=2,drawbox=color=blue:t=fill:enable='between(n,5,8)+between(n,10,12)'",
        "-c:v","ffv1"]).arg(dir.0.join("test.mkv")).status().unwrap().success());
    let mut p = Project::sample();
    p.frame_rate_num = 10;
    p.frame_rate_den = 1;
    let mut c = crate::document::clip(1001,"recording",70,16,ClipKind::Video);
    c.source = Some("test.mkv".into());
    c.source_start_frame = 2;
    p.tracks[0].clips = vec![c];
    let scan = |min, cancel| detect_image(&p,1001,&dir.0,&image,97.,min,&AtomicBool::new(cancel));
    assert_eq!(scan(2,false).unwrap(), [(70,73),(81,86)]);
    assert_eq!(scan(1,false).unwrap(), [(70,73),(77,78),(81,86)]);
    assert!(scan(0,false).is_err());
    assert!(scan(1,true).is_err());
}
