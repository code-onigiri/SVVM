use super::*;
use crate::document::Track;
use std::{collections::{BTreeSet, HashMap}, io::Read};

// A resolved mouth pose is an ordinary image. Group IDs link it to speech but
// do not affect pixels; the source, unlike all the transforms, may change.
fn still(clip: &Clip) -> bool {
    matches!(clip.kind, ClipKind::Image) && clip.source.is_some() && static_plane(clip)
}

fn static_plane(clip: &Clip) -> bool {
    clip.shape.is_none() && clip.layer_item.is_none()
        && clip.transition.is_none() && clip.transition_rule_file.is_none()
        && clip.plugin_effect.as_ref().is_none_or(|effect| !effect.has_enabled())
        && clip.blend.is_normal() && !clip.clipping && clip.matte.is_none() && clip.effects.is_empty()
        && clip.fade == Default::default() && clip.scale_keyframes.is_empty()
        && clip.position_x_keyframes.is_empty() && clip.position_y_keyframes.is_empty()
        && clip.z_keyframes.is_empty() && clip.rotation_keyframes.is_empty()
        && clip.opacity_keyframes.is_empty()
}

// A caption-only interval can reuse its first display frame. File-backed layers
// and generated poses keep their normal per-frame source and animation checks.
pub(crate) fn caption_span(project: &Project, scene: usize, frame: u64) -> std::ops::Range<u64> {
    let single = frame..frame.saturating_add(1);
    if scene != 0 || project.camera.is_some() || !project.additional_scenes.is_empty() {
        return single;
    }
    let mut span = 0..u64::MAX;
    for clip in project.tracks.iter().filter(|t| t.visible).flat_map(|t| &t.clips) {
        if clip.hidden || matches!(clip.kind, ClipKind::Audio) { continue; }
        let end = clip.start_frame.saturating_add(clip.duration_frames);
        if end <= frame {
            span.start = span.start.max(end);
        } else if clip.start_frame > frame {
            span.end = span.end.min(clip.start_frame);
        } else if clip.is_caption() && static_plane(clip) && !clip.has_text_animation()
            && !clip.text_style.as_ref().is_some_and(TextStyle::typewriter)
            && crate::caption_tags::for_render(clip).is_none()
        {
            span.start = span.start.max(clip.start_frame);
            span.end = span.end.min(end);
        } else {
            return single;
        }
    }
    span
}

#[test]
fn caption_reuse_stops_at_overlaps_gaps_and_animated_text() {
    use crate::document::{clip, track, TrackKind};
    let mut p = Project::sample();
    let mut timed = clip(3, "timed", 12, 9, ClipKind::Text);
    timed.text_style = Some(TextStyle { display_interval_ms: 100., ..Default::default() });
    p.tracks = vec![
        track(1, "A", TrackKind::Text, vec![clip(1, "A", 0, 10, ClipKind::Text), timed]),
        track(2, "B", TrackKind::Text, vec![clip(2, "B", 4, 3, ClipKind::Text)]),
    ];
    assert_eq!(caption_span(&p, 0, 3), 0..4);
    assert_eq!(caption_span(&p, 0, 6), 4..7);
    assert_eq!(caption_span(&p, 0, 7), 7..10);
    assert_eq!(caption_span(&p, 0, 10), 10..12);
    assert_eq!(caption_span(&p, 0, 14), 14..15);
}

fn same_plane(a: &Clip, b: &Clip) -> bool {
    a.always_on_top == b.always_on_top && a.depth == b.depth
        && a.native_image_size == b.native_image_size && a.scale == b.scale
        && a.position_x == b.position_x && a.position_y == b.position_y
        && a.opacity == b.opacity && a.rotation == b.rotation && a.flip_horizontal == b.flip_horizontal
}

// drawtext applies bidi reordering before expanding metadata. Leave text
// requiring that pass on the original, literal textfile path.
fn needs_bidi(text: &str) -> bool {
    use unicode_bidi::BidiClass::*;
    text.chars().any(|c| matches!(unicode_bidi::bidi_class(c),
        R | AL | AN | RLE | RLO | LRE | LRO | PDF | RLI | LRI | FSI | PDI))
}

// Keep overlapping captions on separate layers. Bound the metadata chain
// even when an unrelated stateful effect prevents windowing the graph.
pub(super) fn caption_count(clips: &[(&Track, &Clip)], end: u64) -> usize {
    let (track, first) = clips[0];
    if !first.is_caption() || !static_plane(first) || first.name.is_empty() || needs_bidi(&first.name) { return 1; }
    let mut until = first.start_frame + first.duration_frames;
    let mut count = 1;
    for &(next_track, c) in clips.iter().take(64).skip(1) {
        if next_track.id != track.id || c.start_frame < until || c.start_frame >= end
            || !c.is_caption() || !static_plane(c) || !same_plane(first, c)
            || c.text_style != first.text_style || !c.decorations.is_empty() || c.name.is_empty()
            || c.has_text_animation() || needs_bidi(&c.name) || crate::caption_tags::for_render(c).is_some() { break; }
        count += 1;
        until = c.start_frame + c.duration_frames;
    }
    count
}

// Compare the complete IHDR: a decoder format change reinitializes the graph.
fn png(source: &str) -> Option<([u8; 13], String)> {
    let path = Path::new(source);
    if !path.extension()?.eq_ignore_ascii_case("png") || crate::portrait::animation_control(path).is_some() {
        return None;
    }
    let mut header = [0; 29];
    fs::File::open(path).ok()?.read_exact(&mut header).ok()?;
    if &header[..16] != b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" { return None; }
    let absolute = path.canonicalize().ok()?;
    let name = absolute.to_str()?;
    if name.contains(['\r', '\n']) { return None; }
    Some((header[16..].try_into().unwrap(), name.to_owned()))
}

pub(super) struct Run {
    pub clip: Clip,
    // Absolute end frame and escaped path, one per change of pose.
    poses: Vec<(u64, String)>,
}

impl Run {
    pub(super) fn changes(&self, span: FrameRange) -> impl Iterator<Item = u64> + '_ {
        let first = self.poses.partition_point(|&(end, _)| end <= span.start);
        self.poses[first..].iter().map(|p| p.0).take_while(move |&end| end < span.end)
    }

    pub fn manifest(&self, project: &Project, span: std::ops::Range<u64>, assets: &Path) -> Result<PathBuf, String> {
        let path = assets.join(format!("stills-{}.ffconcat", self.clip.id));
        let (num, den) = (project.frame_rate_num, project.frame_rate_den);
        let start = self.clip.start_frame.max(span.start);
        let first = self.poses.partition_point(|&(end, _)| end <= start);
        let mut manifest = String::from("ffconcat version 1.0\n");
        let mut elapsed = 0;
        for (end, source) in &self.poses[first..] {
            let frames = span.end.min(*end) - start;
            // The demuxer accumulates microseconds. Round boundaries, not durations.
            let boundary = (u128::from(frames) * u128::from(den) * 1_000_000 + u128::from(num) / 2) / u128::from(num);
            writeln!(manifest, "file '{source}'\noption framerate {num}/{den}\nduration {}us", boundary - elapsed).unwrap();
            elapsed = boundary;
            if *end >= span.end { break; }
        }
        fs::write(&path, manifest).map_err(|e| format!("Could not write PNG sequence: {e}"))?;
        Ok(path)
    }
}

pub(super) fn coalesce<'a>(clips: &mut Vec<(&Track, &'a Clip)>, project: &Project, assets: &Path, cancel: &AtomicBool)
    -> Result<HashMap<u64, Run>, String>
{
    let mut runs = HashMap::new();
    let mut sources = HashMap::new();
    let mut cache_budget = 256 * 1024 * 1024;
    let assets = assets.canonicalize().map_err(|e| format!("Could not resolve export assets: {e}"))?;
    let mut kept = 0;
    let mut i = 0;
    while i < clips.len() {
        let (track, first) = clips[i];
        clips[kept] = (track, first);
        kept += 1;
        let start = i;
        i += 1;
        if !still(first) { continue; }
        let mut header = |clip: &'a Clip| {
            let source = clip.source.as_deref()?;
            sources.entry(source).or_insert_with(|| png(source)).as_ref().map(|p| p.0)
        };
        while let Some(&(next_track, next)) = clips.get(i) {
            let previous = clips[i - 1].1;
            if next_track.id != track.id || !still(next) || !same_plane(previous, next)
                || previous.start_frame.checked_add(previous.duration_frames) != Some(next.start_frame)
                || !header(first).is_some_and(|h| header(next) == Some(h)) { break; }
            i += 1;
        }
        if i == start + 1 { continue; }
        let cache = cache_sources(&clips[start..i], first.id, project, &assets, &sources, cancel, &mut cache_budget)?;
        let mut poses = Vec::new();
        for group in clips[start..i].chunk_by(|a, b| a.1.source == b.1.source) {
            let original = group[0].1.source.as_deref().unwrap();
            let source = if let Some(path) = cache.get(original) {
                concat_path(path).ok_or_else(|| "Could not encode still cache path".to_owned())?
            } else {
                concat_path(Path::new(&sources[original].as_ref().unwrap().1))
                    .ok_or_else(|| "Could not encode still source path".to_owned())?
            };
            let last = group.last().unwrap().1;
            poses.push((last.start_frame + last.duration_frames, source));
        }
        let mut combined = first.clone();
        combined.duration_frames = poses.last().unwrap().0 - first.start_frame;
        if let Some(source) = cache.get(first.source.as_deref().unwrap()) {
            combined.source = Some(source.to_string_lossy().into_owned());
            combined.native_image_size = true;
            combined.scale = 100.0;
        }
        runs.insert(first.id, Run { clip: combined, poses });
    }
    clips.truncate(kept);
    Ok(runs)
}

fn concat_path(path: &Path) -> Option<String> {
    Some(path.to_str().filter(|path| !path.contains(['\r', '\n']))?
        .replace('\'', "'\\''"))
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{clip, track, TrackKind};
    use std::{fs, process::Command};

    #[test]
    fn repeated_special_path_uses_scaled_lossless_cache() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("cached-poses.mp4")).unwrap();
        let source = assets.0.join("pose 'one'.png");
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
            "color=red@0.5:s=320x180,format=rgba", "-frames:v", "1", "-threads", "1"])
            .arg(&source).status().unwrap().success());
        let mut project = Project::sample();
        project.width = 320;
        project.height = 240;
        project.background_argb = 0xff000000;
        let clips = (0..18).map(|frame| {
            let path = assets.0.join(format!("pose '{}'.png", frame % 9));
            if frame < 9 { fs::copy(&source, &path).unwrap(); }
            let mut c = clip(frame + 1, "pose", frame, 1, ClipKind::Image);
            c.source = Some(path.to_string_lossy().into_owned());
            c.scale = 50.;
            c
        }).collect();
        project.tracks = vec![track(1, "poses", TrackKind::Video, clips)];
        let movie = assets.0.join("movie.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        let output = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(movie)
            .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
        assert!(output.status.success());
        let size = 320 * 240 * 3;
        assert_eq!(output.stdout.len(), size * 18);
        for frame in output.stdout.chunks_exact(size) {
            let red = |x: usize| frame[(120 * 320 + x) * 3];
            assert!(red(75) < 10 && red(245) < 10 && red(85).abs_diff(128) < 10 && red(235).abs_diff(128) < 10);
        }
    }
}

fn cache_sources(
    clips: &[(&Track, &Clip)],
    run_id: u64,
    project: &Project,
    assets: &Path,
    sources: &HashMap<&str, Option<([u8; 13], String)>>,
    cancel: &AtomicBool,
    budget: &mut u64,
) -> Result<HashMap<String, PathBuf>, String> {
    if cancel.load(Ordering::Relaxed) { return Err(EXPORT_CANCELLED.into()); }
    if clips.len() < 16 { return Ok(HashMap::new()); }
    let first = clips[0].1;
    if first.native_image_size || !first.z_keyframes.is_empty()
        || first.depth.projection() != Some(1.) || first.scale <= 0. || first.scale / 100. > 4. {
        return Ok(HashMap::new());
    }
    let mut unique = BTreeSet::new();
    let mut changes = 0;
    for group in clips.chunk_by(|a, b| a.1.source == b.1.source) {
        unique.insert(group[0].1.source.as_deref().unwrap());
        changes += 1;
    }
    // One concat stream must not mix resized PAMs with original PNGs.
    if changes < unique.len() * 2 { return Ok(HashMap::new()); }
    let unique: Vec<_> = unique.into_iter().collect();

    // Fitted scaling is done once per repeated source. PAM is lossless RGBA and
    // avoids PNG inflate on every pose while keeping temporary storage bounded.
    let ihdr = &sources[first.source.as_deref().unwrap()].as_ref().unwrap().0;
    let source_width = u32::from_be_bytes(ihdr[0..4].try_into().unwrap());
    let source_height = u32::from_be_bytes(ihdr[4..8].try_into().unwrap());
    if source_width <= 128 && source_height <= 128 { return Ok(HashMap::new()); }
    let bound = |n| ((f64::from(n) * f64::from(first.scale) / 100.).ceil() as u32).max(2);
    let width = bound(project.width);
    let height = bound(project.height);
    let per_image = u64::from(width).saturating_mul(u64::from(height)).saturating_mul(4).saturating_add(4096);
    let bytes = per_image.saturating_mul(unique.len() as u64);
    if bytes > *budget { return Ok(HashMap::new()); }

    let mut cached = HashMap::new();
    let filter = format!("{},format=rgba", super::fitted_scale(project, &format!("({:.6})*1.000000000", first.scale)));
    for batch in unique.chunks(8) {
        if cancel.load(Ordering::Relaxed) { return Err(EXPORT_CANCELLED.into()); }
        let mut command = std::process::Command::new("ffmpeg");
        command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-filter_threads", "1", "-filter_complex_threads", "1"]);
        for source in batch {
            command.args(["-threads", "1", "-i"]).arg(&sources[*source].as_ref().unwrap().1);
        }
        let mut graph = String::new();
        for index in 0..batch.len() {
            if index != 0 { graph.push(';'); }
            write!(graph, "[{index}:v]{filter}[cache{index}]").unwrap();
        }
        command.args(["-filter_complex", &graph]);
        for (index, source) in batch.iter().enumerate() {
            let path = assets.join(format!("still-cache-{run_id}-{}.pam", cached.len()));
            command.arg("-map").arg(format!("[cache{index}]"))
                .args(["-frames:v", "1", "-c:v", "pam", "-pix_fmt", "rgba", "-threads", "1"])
                .arg(&path);
            cached.insert((*source).to_owned(), path);
        }
        run_ffmpeg(command, cancel, |_| None, |_| {})?;
    }
    *budget -= bytes;
    Ok(cached)
}
