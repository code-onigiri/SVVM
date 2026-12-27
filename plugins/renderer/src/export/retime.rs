use super::*;

pub(super) fn source_timestamp(position: f64, project: &Project, from_end: bool) -> Option<f64> {
    let frame_seconds = f64::from(project.frame_rate_den) / f64::from(project.frame_rate_num);
    if !position.is_finite() || position < 0. || !frame_seconds.is_finite() || frame_seconds <= 0. {
        return None;
    }
    let timestamp = position * frame_seconds;
    (timestamp.is_finite()).then(|| {
        if from_end { (timestamp - 0.000002).max(0.) } else { timestamp }
    })
}
pub(super) fn timeline_local_range(
    start: u64,
    duration: u64,
    timeline: std::ops::Range<u64>,
) -> std::ops::Range<u64> {
    let local = |frame: u64| frame.saturating_sub(start).min(duration);
    local(timeline.start)..local(timeline.end)
}

// Decode only the samples needed by the timeline, in bounded chunks; repeated and
// reversed samples become ordinary lossless frames for the existing compositor.
pub(super) fn prepare(
    source: &Path,
    clip: &Clip,
    project: &Project,
    timeline: std::ops::Range<u64>,
    assets: &Path,
    cancel: &AtomicBool,
    scene: Option<&crate::scene_render::SceneTiming>,
) -> Result<PathBuf, String> {
    let (_, duration, size) = crate::probe_import_media(source)?;
    let duration = scene.map(|timing| {
        timing.frames as f64 * f64::from(timing.fps_den) / f64::from(timing.fps_num)
    }).or(duration).ok_or("Could not determine video duration")?;
    let (width, height) = size.ok_or("Could not determine video dimensions")?;
    let frame_seconds = f64::from(project.frame_rate_den) / f64::from(project.frame_rate_num);
    let length = duration / frame_seconds;
    let map = crate::speed::Map::new(clip)?;
    let fps = format!("{}/{}", project.frame_rate_num, project.frame_rate_den);
    let range = timeline_local_range(clip.start_frame, clip.duration_frames, timeline);
    let mut concat = String::from("ffconcat version 1.0\n");
    let mut first = range.start;
    while first < range.end {
        if cancel.load(Ordering::Relaxed) { return Err(EXPORT_CANCELLED.into()); }
        let n = (range.end - first).min(16);
        let mut command = Command::new("ffmpeg");
        command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-threads", "2", "-filter_complex_threads", "1"]);
        let mut filters = Vec::with_capacity(n as usize);
        let mut inputs = std::collections::HashMap::<String, usize>::new();
        let mut input_count = 0;
        let (source_length, source_frame_seconds, source_scale) = scene.map_or(
            (length, frame_seconds, 1.),
            |timing| (
                timing.frames as f64,
                f64::from(timing.fps_den) / f64::from(timing.fps_num),
                f64::from(timing.fps_num) * f64::from(project.frame_rate_den)
                    / (f64::from(timing.fps_den) * f64::from(project.frame_rate_num)),
            ),
        );
        for local in first..first + n {
            let local = local as f64;
            let position = map.position(clip, local, length);
            let label = format!("sample{}", filters.len());
            let from_end = crate::speed::reverse(clip);
            if let Some(child) = scene.filter(|_| position.is_finite() && position >= 0.) {
                let frame = svvm_core::speed::sampled_frame(position * source_scale, from_end && !clip.playback.looped);
                let frame = if clip.playback.looped { frame % child.frames } else { frame };
                if (frame as f64) < source_length {
                    let seek = (frame as f64 * source_frame_seconds * 1000.).round() / 1000.;
                    let key = format!("scene:{seek:.12}");
                    let input = if let Some(&input) = inputs.get(&key) { input } else {
                        let input = input_count;
                        input_count += 1;
                        inputs.insert(key, input);
                        command.args(["-threads", "1", "-ss"]).arg(format!("{seek:.12}")).arg("-i").arg(source);
                        input
                    };
                    filters.push(format!("[{input}:v]trim=end_frame=1,setpts=PTS-STARTPTS,format=rgba[{label}]"));
                    continue;
                }
            }
            if let Some(target) = source_timestamp(position, project, from_end).filter(|&t| scene.is_none() && t < duration) {
                // Sample the last presentation timestamp at or before the cursor.
                // Accurate input seeking alone chooses the next frame instead.
                let seek = (target - 2.).max(0.);
                let key = format!("media:{seek:.12}");
                let input = if let Some(&input) = inputs.get(&key) { input } else {
                    let input = input_count;
                    input_count += 1;
                    inputs.insert(key, input);
                    command.args(["-threads", "1", "-ss"]).arg(format!("{seek:.12}")).args(["-noaccurate_seek", "-i"]).arg(source);
                    input
                };
                let end = target - seek;
                filters.push(format!("[{input}:v]settb=AVTB,setpts=PTS-round({end:.9}/TB)-1,tpad=stop_mode=clone:stop=1,fps=fps={fps}:start_time=0:round=up,trim=end_frame=1,setpts=PTS-STARTPTS,format=rgba[{label}]"));
            } else {
                let input = input_count;
                input_count += 1;
                command.args(["-f", "lavfi", "-i"])
                    .arg(format!("color=c=black@0:s={width}x{height}:r={fps}:d=1,format=rgba"));
                filters.push(format!("[{input}:v]trim=end_frame=1,setpts=PTS-STARTPTS[{label}]"));
            }
        }
        let samples = (0..n).map(|i| format!("[sample{i}]")).collect::<String>();
        filters.push(format!("{samples}concat=n={n}:v=1:a=0,settb={}/{},setpts=N[out]", project.frame_rate_den, project.frame_rate_num));
        let chunk = format!("retime-{}-{first}.nut", clip.id);
        command.args(["-filter_complex", &filters.join(";")])
            .args(["-map", "[out]", "-an", "-c:v", "ffv1", "-pix_fmt", "bgra", "-r", &fps, "-threads", "2"]);
        run_export(command, &assets.join("retime.nut"), &assets.join(&chunk), cancel, |_| None, |_| {})?;
        writeln!(concat, "file {chunk}\nduration {:.9}", seconds(n, project)).unwrap();
        first += n;
    }
    let path = assets.join(format!("retime-{}.ffconcat", clip.id));
    fs::write(&path, concat).map_err(|error| format!("Could not write retimed video list: {error}"))?;

    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::timeline_local_range;

    #[test]
    fn timeline_range_maps_to_clip_local_frames() {
        assert_eq!(timeline_local_range(100, 50, 120..140), 20..40);
        assert_eq!(timeline_local_range(100, 50, 0..120), 0..20);
        assert_eq!(timeline_local_range(100, 50, 160..180), 50..50);
        assert_eq!(timeline_local_range(100, 50, 0..90), 0..0);
    }
}
