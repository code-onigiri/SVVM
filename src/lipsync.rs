use crate::{audio::{append_loop_seek, append_playback_filter}, media_audio::loop_seek};
use crate::{
    document::{Clip, ClipKind, Project, Track, TrackKind},
    portrait,
};
use std::{path::{Path, PathBuf}, process::Command};

const SAMPLE_RATE: u32 = 8_000;
const MAX_SECONDS: f64 = 600.0;
const MAX_FRAMES: u64 = 144_000;
// ponytail: each image interval is a render input; use a dedicated mouth source to support larger runs.
const MAX_RUNS: usize = 256;

pub struct Placement {
    source: PathBuf,
    audio_track_index: usize,
    source_start_frame: u64,
    playback: crate::document::ClipPlayback,
    animated: Option<Box<Clip>>,
    start_frame: u64,
    duration_frames: u64,
    frame_rate_num: u32,
    frame_rate_den: u32,
    next_clip_id: u64,
    track_id: u64,
}

pub struct Blink {
    pub closed_mouth: PathBuf,
    pub open_mouth: PathBuf,
    pub interval_seconds: f64,
    pub duration_seconds: f64,
}

impl Placement {
    pub fn new(project: &Project, audio_clip_id: u64) -> Result<(Self, u64), String> {
        let frame_rate_num = project.frame_rate_num;
        let frame_rate_den = project.frame_rate_den;
        if frame_rate_num == 0 || frame_rate_den == 0 {
            return Err("Project frame rate must be positive".into());
        }
        let audio = project.tracks.iter().flat_map(|track| &track.clips)
            .find(|clip| clip.id == audio_clip_id && matches!(clip.kind, ClipKind::Audio))
            .ok_or_else(|| format!("Audio clip {audio_clip_id} was not found"))?;
        let last_clip = project.tracks.iter().flat_map(|track| &track.clips)
            .map(|clip| clip.id).max().unwrap_or(0);
        let track_id = project.tracks.iter().map(|track| track.id).max().unwrap_or(0)
            .checked_add(1).ok_or("No track IDs left")?;
        let group = match audio.group_id {
            Some(id) => id,
            None => project.tracks.iter().flat_map(|track| &track.clips)
                .filter_map(|clip| clip.group_id).max().unwrap_or(0)
                .checked_add(1).ok_or("立ち絵のグループIDが不足しています。")?,
        };
        Ok((Self::for_audio(audio, frame_rate_num, frame_rate_den, last_clip, track_id)?, group))
    }

    pub fn for_audio(audio: &Clip, frame_rate_num: u32, frame_rate_den: u32, next_clip_id: u64, track_id: u64) -> Result<Self, String> {
        let source = audio.source.as_deref().filter(|value| Path::new(value).is_file())
            .ok_or("Audio clip has no local source file")?;
        audio.start_frame.checked_add(audio.duration_frames).ok_or("Audio clip end overflows")?;
        let seconds = audio.duration_frames as f64 * f64::from(frame_rate_den) / f64::from(frame_rate_num);
        if audio.duration_frames == 0 || audio.duration_frames > MAX_FRAMES || seconds > MAX_SECONDS {
            return Err("Mouth animation requires a nonempty clip of at most 10 minutes and 144,000 frames".into());
        }
        if !audio.playback.validate() {
            return Err("Audio playback rate is outside its supported range".into());
        }
        Ok(Self {
            source: source.into(),
            audio_track_index: audio.audio_track_index,
            source_start_frame: audio.source_start_frame,
            playback: audio.playback,
            animated: crate::speed::animated(audio).then(|| Box::new(audio.clone())),
            start_frame: audio.start_frame,
            duration_frames: audio.duration_frames,
            frame_rate_num,
            frame_rate_den,
            next_clip_id, track_id,
        })
    }
}

pub fn prepare(
    (placement, group): (Placement, u64),
    closed: &Path,
    open: &Path,
    x: f32,
    threshold: f32,
    blink: Option<Blink>,
) -> Result<Track, String> {
    if !crate::document::TransformProperty::PositionX.range().contains(&x) || !(0.0..=1.0).contains(&threshold) {
        return Err("Mouth position or threshold is outside its supported range".into());
    }
    let images = Images::load(closed, open, blink, placement.frame_rate_num, placement.frame_rate_den, false)?;
    let mut track = render(placement, &images, x, threshold)?;
    let custom = track.clips.iter().any(|clip| !crate::regenerate::generated_pose(clip)
        || clip.source.as_deref().and_then(|path| Path::new(path).parent()) != Path::new(&images.closed).parent());
    for clip in &mut track.clips {
        clip.group_id = Some(group);
        clip.manual_pose = custom;
    }
    Ok(track)
}

// Keep existing projects stable when an alternate animation is added alongside a PNG.
pub(crate) fn pose_path(folder: &Path, png: &str) -> PathBuf {
    let mut path = folder.join(png);
    for ext in ["png", "apng", "gif"] {
        path.set_extension(ext);
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            _ => return path,
        }
    }
    path.set_extension("png");
    path
}

pub(crate) fn pose_files() -> impl Iterator<Item = &'static str> {
    ["closed.png", "open.png", "blink-closed.png", "blink-open.png"].into_iter()
        .chain(VOWEL_POSES.into_iter().flat_map(|(normal, _, blink, _)| [normal, blink]))
}

pub(crate) fn pose_file(path: &Path) -> Option<&'static str> {
    if !matches!(path.extension()?.to_str()?, "png" | "apng" | "gif") { return None; }
    let stem = path.file_stem()?.to_str()?;
    pose_files().find(|file| file.strip_suffix(".png") == Some(stem))
}

pub(crate) const VOWEL_POSES: [(&str, &str, &str, &str); 5] = [
    ("a.png", "Mouth a", "blink-a.png", "Blink (mouth a)"),
    ("i.png", "Mouth i", "blink-i.png", "Blink (mouth i)"),
    ("u.png", "Mouth u", "blink-u.png", "Blink (mouth u)"),
    ("e.png", "Mouth e", "blink-e.png", "Blink (mouth e)"),
    ("o.png", "Mouth o", "blink-o.png", "Blink (mouth o)"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mouth { Closed, Open, Vowel(usize) }
pub(crate) type Intervals = Vec<(u64, Mouth)>;

pub struct Images {
    vowels: [[Option<String>; 2]; 5],
    closed: String,
    open: String,
    blink: Option<(String, String, f64, u64, bool)>,
}

pub(crate) fn expression_directories(parent: &Path, current: &Path, require_blink: bool) -> Result<Vec<PathBuf>, String> {
    let mut directories = std::fs::read_dir(parent).map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            entry.file_type().ok().filter(|kind| kind.is_dir()).map(|_| path)
        })
        .filter(|path| path.as_path() != current)
        .filter(|path| {
            let closed_blink = pose_path(path, "blink-closed.png").is_file();
            let open_blink = pose_path(path, "blink-open.png").is_file();
            pose_path(path, "closed.png").is_file() && pose_path(path, "open.png").is_file()
                && closed_blink == open_blink && (!require_blink || closed_blink)
        })
        .collect::<Vec<_>>();
    directories.sort();
    Ok(directories)
}

impl Images {
    pub(crate) fn pose(&self, name: &str) -> Option<&str> {
        match name {
            "Mouth open" => Some(&self.open),
            "Mouth closed" => Some(&self.closed),
            "Blink (mouth open)" => Some(&self.blink.as_ref()?.1),
            "Blink (mouth closed)" => Some(&self.blink.as_ref()?.0),
            _ => VOWEL_POSES.iter().enumerate().find_map(|(i, &(_, normal, _, blink))| {
                if name == normal { Some(self.vowels[i][0].as_deref().unwrap_or(&self.open)) }
                else if name == blink { Some(self.vowels[i][1].as_deref().unwrap_or(&self.blink.as_ref()?.1)) }
                else { None }
            }),
        }
    }

    pub fn from_directory(path: &Path, num: u32, den: u32) -> Result<Self, String> {
        let closed_mouth = pose_path(path, "blink-closed.png");
        let open_mouth = pose_path(path, "blink-open.png");
        let blink = (closed_mouth.symlink_metadata().is_ok() || open_mouth.symlink_metadata().is_ok()).then_some(Blink {
            closed_mouth, open_mouth, interval_seconds: 3.0, duration_seconds: 0.15,
        });
        let mut images = Self::load(&pose_path(path, "closed.png"), &pose_path(path, "open.png"), blink, num, den, true)?;
        for (i, (normal, _, blinking, _)) in VOWEL_POSES.into_iter().enumerate() {
            for (eye, file) in [normal, blinking].into_iter().enumerate() {
                if eye == 1 && images.blink.is_none() { continue; }
                let file = pose_path(path, file);
                match file.symlink_metadata() {
                    Ok(meta) if meta.is_file() => images.vowels[i][eye] = Some(portrait::read(&file)?),
                    Ok(_) => return Err(format!("通常の画像ファイルを指定してください: {}", file.display())),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                    Err(e) => return Err(format!("{}: {e}", file.display())),
                }
            }
        }
        Ok(images)
    }

    fn load(closed: &Path, open: &Path, blink: Option<Blink>, num: u32, den: u32, absolute: bool) -> Result<Self, String> {
        let blink = blink.map(|blink| -> Result<_, String> {
            let frames = |seconds: f64| {
                let value = seconds * f64::from(num) / f64::from(den);
                (value.is_finite() && value >= 1.0).then_some(value)
            };
            let interval = frames(blink.interval_seconds)
                .ok_or("Blink interval must span at least one frame")?;
            let duration = frames(blink.duration_seconds)
                .ok_or("Blink duration must span at least one frame")?;
            if duration.round() >= interval.floor() {
                return Err("Blink duration must be shorter than its interval".into());
            }
            Ok((portrait::read(&blink.closed_mouth)?, portrait::read(&blink.open_mouth)?, interval, duration.round() as u64, absolute))
        }).transpose()?;
        Ok(Self { closed: portrait::read(closed)?, open: portrait::read(open)?, blink, vowels: Default::default() })
    }
}

// Assign consonants to the following vowel or pause for YMM4-compatible LAB lip-sync.
fn mouth_shape(label: &str) -> Option<Mouth> {
    match label {
        "sil" | "pau" | "N" => Some(Mouth::Closed),
        _ => VOWEL_POSES.iter().position(|p| p.0[..1].eq_ignore_ascii_case(label)).map(Mouth::Vowel),
    }
}

pub(crate) fn lab_intervals(text: &str) -> Option<Intervals> {
    let mut intervals = Vec::new();
    let mut last = 0;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let mut fields = line.split_whitespace();
        let start = fields.next()?.parse::<u64>().ok()?;
        let end = fields.next()?.parse::<u64>().ok()?;
        if start < last || end < start { return None; }
        last = end;
        if let Some(open) = mouth_shape(fields.next()?) { intervals.push((end, open)); }
    }
    (!intervals.is_empty()).then_some(intervals)
}

pub(crate) fn voicevox_intervals(query: &str) -> Option<Intervals> {
    let query: serde_json::Value = serde_json::from_str(query).ok()?;
    let speed = query["speedScale"].as_f64().filter(|&v| v > 0.)?;
    let ticks = |seconds: f64| (seconds * 10_000_000. / speed).round() as u64;
    let mut time = query["prePhonemeLength"].as_f64().filter(|&v| v >= 0.)?;
    let mut intervals = vec![(ticks(time), Mouth::Closed)];
    for phrase in query["accent_phrases"].as_array()? {
        for mora in phrase["moras"].as_array()? {
            let consonant = mora["consonant_length"].as_f64().unwrap_or(0.);
            let vowel = mora["vowel_length"].as_f64()?;
            if consonant < 0. || vowel < 0. { return None; }
            time += consonant + vowel;
            if vowel > 0. && let Some(open) = mouth_shape(mora["vowel"].as_str()?) {
                intervals.push((ticks(time), open));
            }
        }
        if !phrase["pause_mora"].is_null() {
            let pause = query["pauseLength"].as_f64().or_else(|| phrase["pause_mora"]["vowel_length"].as_f64())?;
            let scale = query["pauseLengthScale"].as_f64().unwrap_or(1.);
            if pause < 0. || scale < 0. { return None; }
            time += pause * scale;
            intervals.push((ticks(time), Mouth::Closed));
        }
    }
    (intervals.len() > 1).then_some(intervals)
}

pub(crate) fn dialogue(
    placement: Placement, images: &Images, x: f32, intervals: Option<Intervals>, source_frames: u64,
) -> Result<Track, String> {
    let Some(intervals) = intervals else { return render(placement, images, x, 0.1) };
    let map = placement.animated.as_deref().map(crate::speed::Map::new).transpose()?;
    let clips = pose_clips(&placement, &images.closed, &images.open, x, images.blink.as_ref(), &images.vowels, |frame| {
        let source_frame = if let (Some(map), Some(clip)) = (&map, &placement.animated) {
            if map.rate(frame as f64) == 0. { return Mouth::Closed; }
            let position = map.position(clip, frame as f64, source_frames as f64);
            if crate::speed::reverse(clip) { position - 1e-6 } else { position }
        } else { frame as f64 * placement.playback.rate() };
        let time = (source_frame * f64::from(placement.frame_rate_den) * 10_000_000.
            / f64::from(placement.frame_rate_num)).floor() as u64;
        if source_frame < 0. || source_frame >= source_frames as f64 { Mouth::Closed }
        else { intervals.get(intervals.partition_point(|&(end, _)| end <= time)).map_or(Mouth::Closed, |&(_, shape)| shape) }
    })?;
    Ok(crate::document::track(placement.track_id, "Mouth animation", TrackKind::Video, clips))
}

pub fn render(placement: Placement, images: &Images, x: f32, threshold: f32) -> Result<Track, String> {
    let seconds = |frames: u64| frames as f64 * f64::from(placement.frame_rate_den)
        / f64::from(placement.frame_rate_num);
    let duration = seconds(placement.duration_frames);
    let mut placement = placement;
    let _guard = if let Some(clip) = placement.animated.take() {
        let (path, guard) = crate::audio::retime_for_lipsync(&clip, placement.frame_rate_num, placement.frame_rate_den)?;
        placement.source = path;
        placement.audio_track_index = 0;
        placement.source_start_frame = 0;
        placement.playback = Default::default();
        Some(guard)
    } else { None };
    let pcm = if placement.playback.percent == 0. {
        Vec::new()
    } else {
        sample_audio(&placement, duration)?
    };
    let clips = image_clips(&pcm, &placement, &images.closed, &images.open, x, threshold, images.blink.as_ref())?;
    Ok(crate::document::track(placement.track_id, "Mouth animation", TrackKind::Video, clips))
}

fn sample_audio(placement: &Placement, duration: f64) -> Result<Vec<u8>, String> {
    let Some(stream) = crate::media_audio::audio_stream(&placement.source, placement.audio_track_index)? else {
        return Err("Audio source has no audio streams".into());
    };
    let input_duration = duration * placement.playback.rate();
    let source_seek = placement.source_start_frame as f64 * f64::from(placement.frame_rate_den)
        / f64::from(placement.frame_rate_num);
    let mut filter = format!("aresample={SAMPLE_RATE}");
    let mut command = Command::new("ffmpeg");
    command.args(["-v", "error", "-nostdin"]);
    if placement.playback.percent < 0. {
        crate::audio::append_reverse_audio(&mut filter, &placement.source, source_seek,
            placement.playback.looped, input_duration, SAMPLE_RATE)?;
    } else {
        let input_end = if placement.playback.looped {
            let seek = loop_seek(&placement.source, source_seek)?;
            command.args(["-stream_loop", "-1"]);
            append_loop_seek(&mut filter, seek, SAMPLE_RATE);
            seek + input_duration
        } else {
            command.args(["-ss", &format!("{source_seek:.9}")]);
            input_duration
        };
        command.args(["-t", &format!("{input_end:.9}")]);
    }
    append_playback_filter(&mut filter, placement.playback, SAMPLE_RATE);
    filter.push_str(&format!(",atrim=duration={duration:.9}"));
    command.arg("-i").arg(&placement.source)
        .args(["-t", &format!("{duration:.9}"), "-map", &format!("0:a:{stream}"), "-ac", "1", "-ar", &SAMPLE_RATE.to_string(), "-af", &filter, "-f", "f32le", "pipe:1"]);


    let output = command
        .output()
        .map_err(|error| format!("Could not start FFmpeg: {error}"))?;
    if !output.status.success() {
        return Err(format!("Could not sample audio: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let pcm = output.stdout;
    if pcm.is_empty() || pcm.len() % 4 != 0 {
        return Err("Audio source produced no complete samples".into());
    }
    Ok(pcm)
}

fn image_clips(
    pcm: &[u8],
    placement: &Placement,
    closed: &str,
    open: &str,
    x: f32,
    threshold: f32,
    blink: Option<&(String, String, f64, u64, bool)>,
) -> Result<Vec<Clip>, String> {
    let sample_at = |frame: u64| {
        let count = (u128::from(frame) * u128::from(SAMPLE_RATE) * u128::from(placement.frame_rate_den))
            .div_ceil(u128::from(placement.frame_rate_num));
        (count.min((pcm.len() / 4) as u128) as usize) * 4
    };
    pose_clips(placement, closed, open, x, blink, &Default::default(), |frame| {
        if pcm[sample_at(frame)..sample_at(frame + 1)].chunks_exact(4)
            .any(|sample| f32::from_le_bytes(sample.try_into().unwrap()).abs() > threshold)
        { Mouth::Open } else { Mouth::Closed }
    })
}

fn pose_clips(
    placement: &Placement, closed: &str, open: &str, x: f32,
    blink: Option<&(String, String, f64, u64, bool)>, vowels: &[[Option<String>; 2]; 5],
    mut mouth: impl FnMut(u64) -> Mouth,
) -> Result<Vec<Clip>, String> {
    let mut next_id = placement.next_clip_id;
    let mut clips: Vec<Clip> = Vec::new();
    let mut previous = None;
    for frame in 0..placement.duration_frames {
        let shape = mouth(frame);
        // Round each onset, not the period, so fractional frame rates don't accumulate drift.
        let blinking = blink.filter(|(_, _, interval, duration, absolute)| {
            let frame = if *absolute { placement.start_frame + frame } else { frame };
            let cycle = ((frame as f64 + 0.5) / interval).ceil() - 1.0;
            cycle >= 1.0 && frame < (cycle * interval).round() as u64 + duration
        });
        let is_blinking = blinking.is_some();
        let vowel = match shape {
            Mouth::Vowel(i) => vowels[i][usize::from(is_blinking)].as_deref().map(|source| {
                (source, if is_blinking { VOWEL_POSES[i].3 } else { VOWEL_POSES[i].1 })
            }),
            _ => None,
        };
        let is_open = shape != Mouth::Closed;
        let (source, name): (&str, &str) = if let Some(pose) = vowel { pose }
        else if let Some((shut, wide, _, _, _)) = blinking {
            if is_open { (wide, "Blink (mouth open)") } else { (shut, "Blink (mouth closed)") }
        } else if is_open { (open, "Mouth open") } else { (closed, "Mouth closed") };
        if previous == Some(name) {
            clips.last_mut().unwrap().duration_frames += 1;
            continue;
        }
        if clips.len() == MAX_RUNS {
            return Err("Too many mouth image runs for one clip; split the audio or raise the threshold".into());
        }
        next_id = next_id.checked_add(1).ok_or("No clip IDs left")?;
        clips.push(Clip {
            source: Some(source.into()),
            position_x: x,
            ..crate::document::clip(next_id, name, placement.start_frame + frame, 1, ClipKind::Image)
        });
        previous = Some(name);
    }
    Ok(clips)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_pose_formats_keep_grouping_and_fallbacks() {
        let root = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("mixed-poses.png")).unwrap();
        let dir = &root.0;
        for file in ["closed.gif", "open.apng", "blink-open.gif", "blink-closed.png", "a.gif"] {
            std::fs::write(dir.join(file), []).unwrap();
        }
        assert_eq!(crate::ymmp::portrait_source(dir).unwrap(), dir.join("closed.gif"));
        assert_eq!(pose_path(dir, "open.png"), dir.join("open.apng"));
        assert!(crate::regenerate::pose_matches(&dir.join("a.gif"), "Mouth a"));
        assert!(crate::regenerate::pose_matches(&dir.join("blink-open.gif"), "Blink (mouth open)"));
        assert!(!crate::regenerate::pose_matches(&dir.join("open.apng"), "Blink (mouth open)"));
        assert!(!crate::regenerate::pose_matches(&dir.join("a.mp4"), "Mouth a"));
        std::fs::write(dir.join("closed.png"), []).unwrap();
        assert_eq!(pose_path(dir, "closed.png"), dir.join("closed.png"));
        std::fs::remove_file(dir.join("blink-closed.png")).unwrap();
        assert!(crate::ymmp::portrait_source(dir).is_err());
    }

    #[test]
    fn expression_choices_preserve_required_blink_images() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!("svvm-expression-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let current = root.join("current");
        let blink = root.join("blink");
        let no_blink = root.join("no-blink");
        for folder in [&current, &blink, &no_blink] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("closed.png"), []).unwrap();
            std::fs::write(folder.join("open.png"), []).unwrap();
        }
        for name in ["blink-closed.png", "blink-open.png"] {
            std::fs::write(blink.join(name), []).unwrap();
        }
        assert_eq!(expression_directories(&root, &current, true).unwrap(), [blink.clone()]);
        assert_eq!(expression_directories(&root, &current, false).unwrap(), [blink, no_blink]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn portrait_switch_preserves_blink_timing_and_undo_without_resynthesis() {
        use crate::document::{clip, History, VoiceLine};
        let mut project = Project::sample();
        project.tracks.truncate(3);
        let mut voice = clip(1, "A", 27, 4, ClipKind::Audio);
        voice.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), text: "hi".into(), spoken_text: "hi".into(),
            custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(), speaker: 3, tuning: None, pronounce: None });
        let caption = clip(2, "hi", 27, 4, ClipKind::Text);
        let mut pose = clip(3, "Blink (mouth open)", 27, 2, ClipKind::Image);
        pose.source = Some("/old/blink-open.png".into());
        pose.position_x = 77.;
        for (track, mut item) in project.tracks.iter_mut().zip([voice, caption, pose]) {
            item.group_id = Some(1);
            track.clips = vec![item];
        }
        let mut base = clip(5, "A", 27, 4, ClipKind::Image);
        base.source = Some("/old/closed.png".into());
        base.single_dialogue = true;
        base.group_id = Some(1);
        base.portrait = Some(crate::document::PortraitClip {
            character: "A".into(), role: crate::document::PortraitRole::Base, hide_when_no_speech: false,
        });
        project.tracks.push(crate::document::Track::empty_layer(40));
        project.tracks[3].clips.push(base);
        let mut images = Images { vowels: Default::default(), open: "/new/open.png".into(), closed: "/new/closed.png".into(), blink: None };
        assert!(crate::regenerate::portrait_replacement(&project, 1, &images).is_err());
        images.blink = Some(("/new/blink-closed.png".into(), "/new/blink-open.png".into(), 90., 5, true));
        let change = crate::regenerate::portrait_replacement(&project, 1, &images).unwrap();
        let mut history = History::default();
        history.execute(&mut project, change).unwrap();
        let pose = &project.tracks[2].clips[0];
        assert_eq!((pose.start_frame, pose.duration_frames, pose.position_x), (27, 2, 77.));
        assert_eq!(crate::regenerate::retake_sources(&project, 1).unwrap().1, Some("/new"));
        assert_eq!(project.tracks[3].clips[0].source.as_deref(), Some("/new/closed.png"));
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[3].clips[0].source.as_deref(), Some("/old/closed.png"));
        assert_eq!(project.tracks[2].clips[0].source.as_deref(), Some("/old/blink-open.png"));
        project.tracks[2].clips.push(crate::document::Clip {
            source: Some("/unrelated.png".into()),
            group_id: Some(1),
            ..clip(4, "Decoration", 40, 10, ClipKind::Image)
        });
        let change = crate::regenerate::portrait_replacement(&project, 1, &images).unwrap();
        history.execute(&mut project, change).unwrap();
        assert_eq!(project.tracks[2].clips.len(), 2);
        assert_eq!(project.tracks[2].clips[1].source.as_deref(), Some("/unrelated.png"));
    }

    #[test]
    fn manual_mouth_uses_audio_group_or_a_new_portrait_only_group() {
        let mut project = Project::sample();
        project.tracks.truncate(1);
        let mut audio = crate::document::clip(1, "voice", 0, 20, ClipKind::Audio);
        audio.source = Some(file!().into());
        let mut other = crate::document::clip(2, "caption", 0, 20, ClipKind::Text);
        other.group_id = Some(8);
        project.tracks[0].clips = vec![audio, other];
        assert_eq!(Placement::new(&project, 1).unwrap().1, 9);
        assert_eq!(project.tracks[0].clips[0].group_id, None);
        project.tracks[0].clips[0].group_id = Some(3);
        assert_eq!(Placement::new(&project, 1).unwrap().1, 3);
    }

    #[test]
    fn lab_timing_groups_consonants_closes_on_n_and_keeps_blink_and_tail() {
        let placement = Placement {
            animated: None, source: PathBuf::new(), audio_track_index: 0, source_start_frame: 0,
            playback: Default::default(), start_frame: 100, duration_frames: 9,
            frame_rate_num: 10, frame_rate_den: 1, next_clip_id: 0, track_id: 1 };
        let images = Images { vowels: Default::default(), closed: "closed".into(), open: "open".into(),
            blink: Some(("blink".into(), "blink-open".into(), 3., 1, false)) };
        let lab = "0 1000000 sil\n1000000 2000000 k\n2000000 4000000 A\n4000000 5000000 N\n5000000 9000000 u";
        let track = dialogue(placement, &images, 0., lab_intervals(lab), 7).unwrap();
        assert_eq!(track.clips.iter().map(|c| (c.source.as_deref().unwrap(), c.start_frame, c.duration_frames)).collect::<Vec<_>>(),
            [("closed",100,1), ("open",101,2), ("blink-open",103,1), ("closed",104,1),
             ("open",105,1), ("blink-open",106,1), ("closed",107,2)]);
        for invalid in ["", "0 20 k", "20 10 a", "0 100 a\n90 200 pau", "invalid"] {
            assert!(lab_intervals(invalid).is_none());
        }
    }

    #[test]
    fn voicevox_mora_timing_uses_adjusted_query_and_locked_playback_rate() {
        let query = serde_json::json!({
            "speedScale":2.0, "prePhonemeLength":0.4, "pauseLengthScale":2.0,
            "accent_phrases":[
                {"moras":[{"consonant_length":0.1,"vowel":"A","vowel_length":0.3}],
                 "pause_mora":{"vowel_length":0.2}},
                {"moras":[{"vowel":"i","vowel_length":0.4},{"vowel":"N","vowel_length":0.4}]}
            ]
        });
        let intervals = voicevox_intervals(&query.to_string());
        use Mouth::{Closed, Vowel};
        assert_eq!(intervals.as_deref(), Some([(2_000_000,Closed),(4_000_000,Vowel(0)),(6_000_000,Closed),
            (8_000_000,Vowel(1)),(10_000_000,Closed)].as_slice()));
        let placement = Placement {
            animated: None, source: PathBuf::new(), audio_track_index: 0, source_start_frame: 0,
            playback: crate::document::ClipPlayback { percent: 200., preserve_pitch: true, looped: false },
            start_frame: 40, duration_frames: 5, frame_rate_num: 10, frame_rate_den: 1, next_clip_id: 1, track_id: 2 };
        let images = Images { vowels: Default::default(), closed: "closed".into(), open: "open".into(), blink: None };
        let poses = dialogue(placement, &images, 0., intervals, 10).unwrap();
        assert_eq!(poses.clips.iter().map(|c| c.source.as_deref().unwrap()).collect::<Vec<_>>(),
            ["closed","open","closed","open","closed"]);
        assert!(voicevox_intervals("{}").is_none());
    }

    #[test]
    fn vowel_poses_use_matching_eyes_and_coalesce_missing_variants() {
        let placement = Placement {
            animated: None, source: PathBuf::new(), audio_track_index: 0, source_start_frame: 0,
            playback: Default::default(), start_frame: 0, duration_frames: 7, frame_rate_num: 10,
            frame_rate_den: 1, next_clip_id: 1, track_id: 2 };
        let mut images = Images { vowels: Default::default(), closed: "closed.png".into(), open: "open.png".into(),
            blink: Some(("blink-closed.png".into(), "blink-open.png".into(), 3., 2, true)) };
        images.vowels[0][0] = Some("a.png".into());
        images.vowels[3][1] = Some("blink-e.png".into());
        let lab = "0 1000000 A\n1000000 2000000 i\n2000000 3000000 u\n3000000 4000000 e\n4000000 5000000 o";
        let poses = dialogue(placement, &images, 0., lab_intervals(lab), 7).unwrap();
        assert_eq!(poses.clips.iter().map(|c| (c.source.as_deref().unwrap(), c.duration_frames)).collect::<Vec<_>>(),
            [("a.png",1),("open.png",2),("blink-e.png",1),("blink-open.png",1),("closed.png",1),("blink-closed.png",1)]);
        assert!(poses.clips.iter().all(crate::regenerate::generated_pose));
        assert_eq!(images.pose("Mouth o"), Some("open.png"));
        assert_eq!(images.pose("Blink (mouth e)"), Some("blink-e.png"));
    }

    #[test]
    fn reverse_mouth_starts_at_offset_from_end_and_wraps() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("mouth.wav")).unwrap();
        let source = dir.0.join("voice.wav");
        assert!(Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i",
            "aevalsrc=0.5*gte(t\\,0.5):s=8000:d=1"]).arg(&source).status().unwrap().success());
        let placement = Placement {
            animated: None, source, audio_track_index: 0, source_start_frame: 1,
            playback: crate::document::ClipPlayback { percent: -100., preserve_pitch: false, looped: true },
            start_frame: 0, duration_frames: 6, frame_rate_num: 4, frame_rate_den: 1, next_clip_id: 1, track_id: 2 };
        let images = Images { vowels: Default::default(), closed: "closed".into(), open: "open".into(), blink: None };
        let mouth = render(placement, &images, 0., 0.2).unwrap();
        assert_eq!(mouth.clips.iter().map(|c| (c.source.as_deref().unwrap(), c.duration_frames)).collect::<Vec<_>>(),
            [("open",1), ("closed",2), ("open",2), ("closed",1)]);
    }

    #[test]
    fn stopped_audio_keeps_mouth_closed_while_eyes_blink() {
        let placement = Placement {
            animated: None, source: PathBuf::new(), audio_track_index: 0, source_start_frame: 0,
            playback: crate::document::ClipPlayback { percent: 0., preserve_pitch: true, looped: true },
            start_frame: 0, duration_frames: 6, frame_rate_num: 30, frame_rate_den: 1, next_clip_id: 0, track_id: 1 };
        let images = Images { vowels: Default::default(), closed: "closed".into(), open: "open".into(),
            blink: Some(("blink".into(), "blink-open".into(), 4., 1, false)) };
        let track = render(placement, &images, 0., 0.1).unwrap();
        assert_eq!(track.clips.iter().map(|clip| (clip.source.as_deref().unwrap(), clip.duration_frames)).collect::<Vec<_>>(),
            [("closed", 4), ("blink", 1), ("closed", 1)]);
    }

    #[test]
    fn samples_selected_audio_stream() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("mouth.wav")).unwrap();
        let source = dir.0.join("two-tracks.mkv");
        assert!(Command::new("ffmpeg").args([
            "-v", "error", "-f", "lavfi", "-i", "sine=frequency=440:duration=0.25,volume=0.01",
            "-f", "lavfi", "-i", "sine=frequency=880:duration=0.25,volume=0.8",
            "-map", "0:a", "-map", "1:a", "-c:a", "pcm_s16le",
        ]).arg(&source).status().unwrap().success());
        let placement = Placement {
            animated: None,
            source, audio_track_index: 2, source_start_frame: 0, playback: Default::default(),
            start_frame: 0, duration_frames: 2_000, frame_rate_num: 8_000, frame_rate_den: 1,
            next_clip_id: 0, track_id: 1,
        };
        let selected = sample_audio(&placement, 0.25).unwrap();
        let fallback = sample_audio(&Placement { audio_track_index: 3, ..placement }, 0.25).unwrap();
        let peak = |pcm: &[u8]| pcm.chunks_exact(4).map(|sample| f32::from_le_bytes(sample.try_into().unwrap()).abs()).fold(0.0, f32::max);
        assert!(peak(&selected) > peak(&fallback) * 10.0);
    }

    #[test]
    fn segments_sampled_amplitude_into_ordered_image_runs() {
        let placement = Placement {
            animated: None,
            source: PathBuf::new(),
            audio_track_index: 0,
            source_start_frame: 0,
            playback: Default::default(),
            start_frame: 20,
            duration_frames: 4,
            frame_rate_num: 8_000,
            frame_rate_den: 1,
            next_clip_id: 8,
            track_id: 1,
        };
        let pcm: Vec<u8> = [0.0f32, 0.6, 0.0, 0.8]
            .into_iter().flat_map(f32::to_le_bytes).collect();
        let clips = image_clips(&pcm, &placement, "closed.png", "open.png", 3.0, 0.5, None).unwrap();
        assert_eq!(clips.iter().map(|clip| (clip.start_frame, clip.duration_frames, clip.source.as_deref())).collect::<Vec<_>>(), [
            (20, 1, Some("closed.png")),
            (21, 1, Some("open.png")),
            (22, 1, Some("closed.png")),
            (23, 1, Some("open.png")),
        ]);
        assert_eq!(clips.iter().map(|clip| clip.id).collect::<Vec<_>>(), [9, 10, 11, 12]);
    }

    #[test]
    fn blinking_uses_absolute_scene_frames_across_short_lines() {
        let placement = Placement {
            animated: None,
            source: PathBuf::new(),
            audio_track_index: 0,
            source_start_frame: 0,
            playback: Default::default(),
            start_frame: 3,
            duration_frames: 4,
            frame_rate_num: 1,
            frame_rate_den: 1,
            next_clip_id: 0,
            track_id: 1,
        };
        let blink = ("blink-closed.png".into(), "blink-open.png".into(), 4.0, 3, true);
        let clips = image_clips(&[], &placement, "closed.png", "open.png", 0.0, 0.5, Some(&blink)).unwrap();
        assert_eq!(clips.iter().map(|clip| (clip.start_frame, clip.duration_frames, clip.source.as_deref())).collect::<Vec<_>>(), [
            (3, 1, Some("closed.png")),
            (4, 3, Some("blink-closed.png")),
        ]);

        let next_line = Placement { start_frame: 5, duration_frames: 2, ..placement };
        let clips = image_clips(&[], &next_line, "closed.png", "open.png", 0.0, 0.5, Some(&blink)).unwrap();
        assert_eq!(clips.iter().map(|clip| (clip.start_frame, clip.duration_frames, clip.source.as_deref())).collect::<Vec<_>>(), [
            (5, 2, Some("blink-closed.png")),
        ]);

        let manual_blink = ("manual-closed.png".into(), "manual-open.png".into(), 4.0, 3, false);
        let clips = image_clips(&[], &next_line, "closed.png", "open.png", 0.0, 0.5, Some(&manual_blink)).unwrap();
        assert_eq!(clips.iter().map(|clip| (clip.start_frame, clip.duration_frames, clip.source.as_deref())).collect::<Vec<_>>(), [
            (5, 2, Some("closed.png")),
        ]);
    }

    #[test]
    fn blinking_rounds_rational_frame_rate_on_absolute_timeline() {
        let placement = Placement {
            animated: None,
            source: PathBuf::new(),
            audio_track_index: 0,
            source_start_frame: 0,
            playback: Default::default(),
            start_frame: 89,
            duration_frames: 4,
            frame_rate_num: 30_000,
            frame_rate_den: 1_001,
            next_clip_id: 0,
            track_id: 1,
        };
        let interval = 3.0 * f64::from(placement.frame_rate_num) / f64::from(placement.frame_rate_den);
        let duration = (0.1 * f64::from(placement.frame_rate_num) / f64::from(placement.frame_rate_den)).round() as u64;
        let blink = ("blink-closed.png".into(), "blink-open.png".into(), interval, duration, true);
        let clips = image_clips(&[], &placement, "closed.png", "open.png", 0.0, 0.5, Some(&blink)).unwrap();
        assert_eq!(clips.iter().map(|clip| (clip.start_frame, clip.duration_frames, clip.source.as_deref())).collect::<Vec<_>>(), [
            (89, 1, Some("closed.png")),
            (90, 3, Some("blink-closed.png")),
        ]);
    }

    #[test]
    fn blinking_overlaps_mouth_runs_and_rejects_invalid_timing() {
        let placement = Placement {
            animated: None,
            source: PathBuf::new(),
            audio_track_index: 0,
            source_start_frame: 0,
            playback: Default::default(),
            start_frame: 0,
            duration_frames: 6,
            frame_rate_num: 8_000,
            frame_rate_den: 1,
            next_clip_id: 0,
            track_id: 1,
        };
        let pcm: Vec<u8> = [0.0f32, 0.6, 0.0, 0.6, 0.0, 0.6]
            .into_iter().flat_map(f32::to_le_bytes).collect();
        let blink = ("blink-closed.png".into(), "blink-open.png".into(), 4.0, 2, false);
        let clips = image_clips(&pcm, &placement, "closed.png", "open.png", 0.0, 0.5, Some(&blink)).unwrap();
        assert_eq!(clips.iter().map(|clip| (clip.start_frame, clip.duration_frames, clip.source.as_deref())).collect::<Vec<_>>(), [
            (0, 1, Some("closed.png")),
            (1, 1, Some("open.png")),
            (2, 1, Some("closed.png")),
            (3, 1, Some("open.png")),
            (4, 1, Some("blink-closed.png")),
            (5, 1, Some("blink-open.png")),
        ]);
        let fractional = ("blink.png".into(), "blink-open.png".into(), 2.5, 1, false);
        let clips = image_clips(&[], &placement, "closed.png", "open.png", 0.0, 0.5, Some(&fractional)).unwrap();
        assert_eq!(clips.iter().filter(|clip| clip.source.as_deref() == Some("blink.png"))
            .map(|clip| clip.start_frame).collect::<Vec<_>>(), [3, 5]);
        let invalid = prepare(
            (placement, 1),
            Path::new("unused-closed.png"),
            Path::new("unused-open.png"),
            0.0,
            0.5,
            Some(Blink {
                closed_mouth: PathBuf::new(),
                open_mouth: PathBuf::new(),
                interval_seconds: 1.0,
                duration_seconds: 1.0,
            }),
        );
        assert!(invalid.unwrap_err().contains("shorter than its interval"));
    }
}
