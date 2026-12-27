use super::{Clip, ClipKind, Command, FrameRange, MIX_RATE, Path, Project, Stdio, mix, timeline_end};
use crate::{export::TemporaryAssets, speed};
use std::{borrow::Cow, fs::File, io::{BufWriter, Read, Seek, SeekFrom, Write}, path::PathBuf};

// Limit temporary files across the entire mix, including nested references.
const SCRATCH: u64 = 2 * 1024 * 1024 * 1024;
const LIMIT: &str = "可変速の一時音声が2 GiBを超えます。素材を短くしてください。";

fn run(command: &mut Command, path: &Path, limit: u64) -> Result<(), String> {
    let out = command.arg("-fs").arg(limit.to_string()).arg(path).output().map_err(|e| e.to_string())?;
    if !out.status.success() { return Err(String::from_utf8_lossy(&out.stderr).into_owned()); }
    if path.metadata().map_err(|e| e.to_string())?.len() >= limit { return Err(LIMIT.into()); }
    Ok(())
}

pub(super) fn prepare(project: &mut Cow<'_, Project>, root: usize, start: u64, range: Option<FrameRange>, strict: bool)
    -> Result<Option<TemporaryAssets>, String>
{
    let Some(timeline) = project.scene(root) else { return Ok(None) };
    let audible = |c: &Clip| !c.hidden && matches!(c.kind, ClipKind::Audio | ClipKind::Video) && speed::animated(c);
    if !std::iter::once(project.as_ref()).chain(&project.additional_scenes).flat_map(|s| &s.tracks)
        .any(|t| t.visible && !t.muted && t.clips.iter().any(audible)) { return Ok(None); }
    let visible = range.unwrap_or_else(|| FrameRange { start, end: timeline_end(timeline) });
    if visible.start >= visible.end { return Ok(None); }
    let assets = TemporaryAssets::create(&std::env::temp_dir().join("mix.wav"))?;
    let mut space = SCRATCH;
    for index in crate::scene_render::render_order(project, root, Some(visible)) {
        let scene = project.scene(index).unwrap();
        let mut changes = Vec::new();
        let mut files = std::collections::HashMap::new();
        for (layer, track) in scene.tracks.iter().enumerate().filter(|(_, t)| t.visible && !t.muted) {
            for (item, clip) in track.clips.iter().enumerate().filter(|(_, c)| audible(c)) {
                if index == root && !visible.intersects(clip.start_frame, clip.duration_frames) { continue; }
                let child = assets.0.join("child.wav");
                let (source, stream) = if let Some(reference) = clip.scene_ref {
                    let Some(mut command) = mix(project, reference, 0, strict, None)? else { continue };
                    command.args(["-ar", &MIX_RATE.to_string(), "-ac", "2", "-c:a", "pcm_s16le", "-f", "wav"]);
                    run(&mut command, &child, space / 2)?;
                    (child.as_path(), 0)
                } else {
                    let Some(source) = clip.source.as_deref() else { continue };
                    let path = Path::new(source);
                    let file = files.entry(source).or_insert_with(|| super::AudioFile::new(path));
                    if !file.exists { continue; }
                    let Some(stream) = file.stream(path, clip.audio_track_index)? else { continue };
                    (path, stream)
                };
                let output = assets.0.join(format!("{index}-{layer}-{item}.wav"));
                let child_bytes = child.metadata().map_or(0, |m| m.len());
                render(clip, scene.frame_rate_num, scene.frame_rate_den, source, stream, &output, space - child_bytes)?;
                if child_bytes != 0 { std::fs::remove_file(child).map_err(|e| e.to_string())?; }
                space -= output.metadata().map_err(|e| e.to_string())?.len();
                changes.push((layer, item, output));
            }
        }
        if changes.is_empty() { continue; }
        let project = project.to_mut();
        let scene = if index == 0 { project } else { &mut project.additional_scenes[index - 1] };
        for (layer, item, output) in changes {
            let clip = &mut scene.tracks[layer].clips[item];
            clip.kind = ClipKind::Audio;
            clip.source = Some(output.to_str().ok_or("Invalid temporary audio path")?.to_owned());
            clip.scene_ref = None;
            clip.playback = Default::default();
            clip.source_start_frame = 0;
            clip.audio_track_index = 0;
            clip.echo = Default::default();
        }
    }
    Ok(Some(assets))
}

pub fn retime_for_lipsync(clip: &Clip, num: u32, den: u32) -> Result<(PathBuf, TemporaryAssets), String> {
    let path = Path::new(clip.source.as_deref().ok_or("Missing mouth audio")?);
    let stream = crate::media_audio::audio_stream(path, clip.audio_track_index)?.ok_or("No audio stream")?;
    let assets = TemporaryAssets::create(&std::env::temp_dir().join("mouth.wav"))?;
    let output = assets.0.join("mouth.wav");
    render(clip, num, den, path, stream, &output, SCRATCH)?;
    Ok((output, assets))
}

fn render(clip: &Clip, num: u32, den: u32, source: &Path, stream: usize, output: &Path, space: u64) -> Result<(), String> {
    let per_frame = f64::from(MIX_RATE) * f64::from(den) / f64::from(num);
    let count = (clip.duration_frames as f64 * per_frame).round() as u64;
    if count.saturating_mul(4).saturating_add(4096) >= space { return Err(LIMIT.into()); }
    let raw = output.with_extension("pcm");
    let mut filter = format!("aresample={MIX_RATE},aformat=channel_layouts=stereo");
    super::append_echo(&mut filter, clip.echo);
    run(Command::new("ffmpeg").args(["-v","error","-nostdin","-i"]).arg(source)
        .args(["-map", &format!("0:a:{stream}"), "-af", &filter, "-f", "f32le"]), &raw, space - count * 4 - 4096)?;
    let file = File::open(&raw).map_err(|e| e.to_string())?;
    let length = file.metadata().map_err(|e| e.to_string())?.len() / 8;
    let mut pcm = Window { file, length, start: u64::MAX, bytes: vec![0; 16384 * 8], looped: clip.playback.looped };
    let map = speed::Map::new(clip)?;
    let mut encoder = Command::new("ffmpeg").args(["-v","error","-nostdin","-f","f32le","-ar",&MIX_RATE.to_string(),"-ac","2","-i","pipe:0","-c:a","pcm_s16le"])
        .arg(output).stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let result = pcm.write(BufWriter::new(encoder.stdin.take().unwrap()), clip, &map, per_frame, count);
    let out = encoder.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() { return Err(String::from_utf8_lossy(&out.stderr).into_owned()); }
    result.map_err(|e| e.to_string())?;
    drop(pcm);
    std::fs::remove_file(raw).map_err(|e| e.to_string())
}

struct Window { file: File, length: u64, start: u64, bytes: Vec<u8>, looped: bool }

impl Window {
    fn sample(&mut self, index: i64) -> std::io::Result<[f32; 2]> {
        if self.length == 0 { return Ok([0.; 2]); }
        let frame = if self.looped { index.rem_euclid(self.length as i64) as u64 } else { index as u64 };
        if frame >= self.length { return Ok([0.; 2]); }
        let size = self.bytes.len() as u64 / 8;
        if frame < self.start || frame - self.start >= size {
            self.start = frame.saturating_sub(size / 2);
            self.file.seek(SeekFrom::Start(self.start * 8))?;
            self.file.read_exact(&mut self.bytes[..(self.length - self.start).min(size) as usize * 8])?;
        }
        let offset = (frame - self.start) as usize * 8;
        let bytes = &self.bytes[offset..offset + 8];
        Ok([f32::from_le_bytes(bytes[..4].try_into().unwrap()), f32::from_le_bytes(bytes[4..].try_into().unwrap())])
    }

    fn interpolate(&mut self, pos: f64) -> std::io::Result<[f32; 2]> {
        let base = pos.floor() as i64;
        let a = self.sample(base)?;
        let f = (pos - pos.floor()) as f32;
        if f == 0. { return Ok(a); }
        let b = self.sample(base.saturating_add(1))?;
        Ok(std::array::from_fn(|i| a[i] + f * (b[i] - a[i])))
    }

    fn write(&mut self, mut out: impl Write, clip: &Clip, map: &speed::Map, per_frame: f64, count: u64) -> std::io::Result<()> {
        let length = self.length as f64 / per_frame;
        let offset = if speed::reverse(clip) { 1. } else { 0. };
        let position = |sample: u64| map.position(clip, sample as f64 / per_frame, length) * per_frame - offset;
        // Overlap adjacent unit-speed grains to keep pitch independent of source travel.
        const HOP: u64 = 512;
        for n in 0..count {
            let rate = map.rate(n as f64 / per_frame);
            let pair = if rate == 0. { [0.; 2] } else if clip.playback.preserve_pitch {
                let left = n / HOP * HOP;
                let right = (left + HOP).min(count);
                let a = self.interpolate(position(left) + (n - left) as f64 * rate.signum())?;
                let b = self.interpolate(position(right) - (right - n) as f64 * rate.signum())?;
                let t = (n - left) as f32 / (right - left) as f32;
                let w = t * t * (3. - 2. * t);
                std::array::from_fn(|i| a[i] + w * (b[i] - a[i]))
            } else { self.interpolate(position(n))? };
            for value in pair { out.write_all(&value.to_le_bytes())?; }
        }
        out.flush()
    }
}

#[test]
fn animated_image_does_not_require_an_audio_probe() {
    use crate::document::{clip, track, TrackKind};
    let mut image = clip(1, "pose", 0, 10, ClipKind::Image);
    image.speed_offset = 1.;
    image.source = Some(std::env::current_exe().unwrap().to_string_lossy().into_owned());
    let mut project = Project::sample();
    project.tracks = vec![track(1, "", TrackKind::Video, vec![image])];
    project.additional_scenes.clear();
    assert!(super::mix_command(&project, 0, 0).unwrap().is_none());
}

#[test]
fn variable_speed_scene_seek_freezes_silently_and_replays_source() {
    use crate::document::{clip, track, TrackKind};
    use svvm_core::animation::{Keyframe, InterpolationMode};
    let assets = TemporaryAssets::create(&std::env::temp_dir().join("speed.wav")).unwrap();
    let path = assets.0.join("source.wav");
    assert!(Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i","aevalsrc=0.125+0.25*gte(t\\,0.2)|0.125:s=48000:d=1"]).arg(&path).status().unwrap().success());
    let mut child = Project::sample();
    child.frame_rate_num = 10;
    child.frame_rate_den = 1;
    child.audio_sample_rate = MIX_RATE;
    let mut voice = clip(1, "voice", 0, 10, ClipKind::Audio);
    voice.source = Some(path.to_string_lossy().into_owned());
    child.tracks = vec![track(1, "", TrackKind::Audio, vec![voice])];
    let mut project = child.clone();
    project.additional_scenes.push(child);
    let mut item = clip(2, "ref", 0, 8, ClipKind::Video);
    item.scene_ref = Some(1);
    item.speed_keyframes = [(0, 100.), (3, 0.), (5, -100.)].into_iter().map(|(frame, value)| Keyframe { frame, value, interpolation: InterpolationMode::Step }).collect();
    project.tracks = vec![track(1, "", TrackKind::Video, vec![item])];
    let render = |start| {
        let range = FrameRange { start, end: 8 };
        let result = super::wav_command(&project, 0, Some(range)).unwrap().args(["-f","s16le","pipe:1"]).output().unwrap();
        assert!(result.status.success());
        result.stdout
    };
    let all = render(0);
    let frame = 4800 * 4;
    assert_eq!(all.len(), 8 * frame);
    assert_eq!(render(4), all[4 * frame..]);
    let sample = |f| i16::from_le_bytes(all[f * frame + 40..f * frame + 42].try_into().unwrap());
    assert_eq!([sample(0),sample(2),sample(4),sample(5),sample(7)], [4096,12288,0,12288,4096]);
}
