use super::*;

// FFmpeg's reverse filter buffers every input frame. Feed it only a bounded
// window of project-rate pictures and concatenate lossless chunks on disk.
pub(super) fn prepare(source: &Path, clip: &Clip, project: &Project, timeline: std::ops::Range<u64>,
    assets: &Path, cancel: &AtomicBool, scene: Option<&crate::scene_render::SceneTiming>) -> Result<PathBuf, String> {
    let (_, duration, size) = crate::probe_import_media(source)?;
    let duration = scene.map(|s| s.frames as f64 * f64::from(s.fps_den) / f64::from(s.fps_num))
        .or(duration).ok_or("動画の長さを取得できません")?;
    let (w, h) = size.ok_or("動画の解像度を取得できません")?;
    let limit = (128 * 1024 * 1024 / (w * h * 4)).clamp(1, 240);
    let range = super::retime::timeline_local_range(clip.start_frame, clip.duration_frames, timeline);
    let rate = clip.playback.rate();
    let offset = seconds(clip.source_start_frame, project);
    let at = |n| {
        let consumed = offset + seconds(n, project) * rate;
        if scene.is_none() { return crate::media_audio::reverse_cursor(duration, consumed, clip.playback.looped); }
        let mut remaining = duration - if clip.playback.looped { consumed.rem_euclid(duration) } else { consumed };
        if clip.playback.looped {
            if remaining < 1e-10 || duration - remaining < 1e-10 { remaining = 0.; }
            return Some(remaining);
        }
        (remaining > 0.).then_some(remaining)
    };
    let fps = format!("{}/{}", project.frame_rate_num, project.frame_rate_den);
    let mut list = String::from("ffconcat version 1.0\n");
    let mut first = range.start;
    let mut chunks = std::collections::HashMap::new();
    while first < range.end {
        if cancel.load(Ordering::Relaxed) { return Err(EXPORT_CANCELLED.into()); }
        let Some(upper) = at(first) else { break };
        let mut count = (range.end - first).min(limit);
        // A chunk cannot cross the beginning of the source, even on loops.
        while count > 1 && seconds(count - 1, project) * rate >= upper - 0.0000005 { count -= 1; }
        let lower = at(first + count - 1).ok_or("逆再生の範囲が素材を超えています")?;
        let seek = (lower - 2.).max(0.);
        let key = ((lower * 1e6).round() as u64, count);
        if let Some(previous) = chunks.get(&key) {
            writeln!(list, "file {previous}\nduration {:.9}", seconds(count, project)).unwrap();
            first += count;
            continue;
        }
        let filename = format!("reverse-{}-{first}.nut", clip.id);
        let mut command = Command::new("ffmpeg");
        command.args(["-v", "error", "-nostdin", "-threads", "2"]);
        seek_input_seconds(&mut command, seek);
        let timestamps = if let Some(child) = scene {
            // Looped scenes wrap signed time before sampling, including timestamp zero.
            let child_fps = format!("{}/{}", child.fps_num, child.fps_den);
            let time = format!("round((PTS*TB+{seek:.12})*({child_fps}))/({child_fps})");
            let step = if clip.playback.looped {
                format!("ceil(({time}-{lower:.12})*({fps})/{rate:.12}-1e-8)")
            } else {
                format!("(floor(({time}-{lower:.12})*({fps})/{rate:.12}+1e-8)+1)")
            };
            format!("setpts=round({step}/({fps})/TB),settb=1/({fps})")
        } else {
            format!("setpts=ceil((PTS-round({:.9}/TB)+1)/{rate:.9})", lower - seek)
        };
        let filter = format!("settb=AVTB,{timestamps},tpad=stop_mode=clone:stop=-1,\
            fps=fps={fps}:start_time=0:round=up,trim=end_frame={count},reverse,setpts=N");
        command.args(["-noaccurate_seek", "-i"]).arg(source)
            .args(["-an", "-vf", &filter, "-c:v", "ffv1", "-pix_fmt", "bgra", "-threads", "2"]);
        run_export(command, &assets.join("chunk.nut"), &assets.join(&filename), cancel, |_| None, |_| {})?;
        writeln!(list, "file {filename}\nduration {:.9}", seconds(count, project)).unwrap();
        if clip.playback.looped { chunks.insert(key, filename); }
        first += count;
    }
    if first == range.start {
        // The entire requested range is past EOF. Feed framesync one clear
        // picture rather than an empty concat file or decoding the prefix.
        let name = format!("empty-{}.nut", clip.id);
        let mut command = Command::new("ffmpeg");
        command.args(["-v", "error", "-nostdin", "-f", "lavfi", "-i",
            &format!("color=black@0:s={w}x{h}:r={fps},format=bgra"), "-frames:v", "1", "-c:v", "ffv1"]);
        run_export(command, &assets.join("chunk.nut"), &assets.join(&name), cancel, |_| None, |_| {})?;
        writeln!(list, "file {name}").unwrap();
    }
    let path = assets.join(format!("reverse-{}.ffconcat", clip.id));
    fs::write(&path, list).map_err(|e| format!("逆再生の動画リストを書き込めません: {e}"))?;
    Ok(path)
}
