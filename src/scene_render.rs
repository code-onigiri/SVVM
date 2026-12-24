mod group;

use crate::{
    document::{ClipEffect, ClipKind, Project},
    export::{self, ExportSettings},
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct TemporaryDirectory(PathBuf);
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Matte {
    pub track_id: u64,
    pub offset: i32,
    pub invert: bool,
}


impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn has_group_audio(project: &Project) -> bool {
    std::iter::once(project).chain(&project.additional_scenes).flat_map(|s| &s.tracks)
        .filter(|t| t.visible).flat_map(|t| &t.clips).any(|c| !c.hidden
            && matches!(c.layer_item, Some(crate::document::LayerItem::Group { .. }))
            && c.effects.iter().filter_map(ClipEffect::active).any(ClipEffect::is_audio))
}

// YMM resolves video and audio composite ownership independently.
pub(crate) fn audio_groups(project: &Project) -> Result<std::borrow::Cow<'_, Project>, String> {
    if !has_group_audio(project) { return Ok(std::borrow::Cow::Borrowed(project)); }
    let mut projection = project.clone();
    let mut scenes = std::mem::take(&mut projection.additional_scenes);
    for scene in std::iter::once(&mut projection).chain(&mut scenes) {
        for track in &mut scene.tracks {
            track.clips.retain_mut(|clip| {
                if let Some(crate::document::LayerItem::Group { composite, audio_composite, .. }) = &mut clip.layer_item {
                    *composite = *audio_composite;
                    clip.effects.retain(ClipEffect::is_audio);
                    clip.fade = Default::default();
                    true
                } else { matches!(clip.kind, ClipKind::Audio | ClipKind::Video) }
            });
        }
    }
    projection.additional_scenes = scenes;
    Ok(std::borrow::Cow::Owned(group::expand(&projection)?))
}

/// Export one scene, rendering each referenced scene once with lossless alpha and audio.
pub fn export(
    project: &Project,
    scene: usize,
    output: &Path,
    settings: ExportSettings,
    cancel: &AtomicBool,
    range: Option<crate::export_range::FrameRange>,
    progress: impl FnMut(u64),
) -> Result<(), String> {
    check_cancel(cancel)?;
    project.validate()?;
    for scene in std::iter::once(project).chain(&project.additional_scenes) { validate_mattes(scene)?; }
    let original = project;
    // Use the preview/WAV mixer for retimed scenes and echo tails, independently
    // of video truncation and the intermediate container's timestamp precision.
    let audio_bus = has_group_audio(project) || std::iter::once(project).chain(&project.additional_scenes)
        .flat_map(|s| &s.tracks)
        .any(|t| t.audio.duck_from.is_some() || t.clips.iter().any(|clip| crate::speed::animated(clip)
            || clip.scene_ref.is_some() && (clip.echo.repeats() > 0 || clip.playback.percent != 100.)));
    let prepared = group::prepare(project)?;
    let project = prepared.as_ref();
    let selected = project.scene(scene).ok_or_else(|| format!("Scene index {scene} is out of range"))?;
    let range = range.map(|range| range.validate(crate::export_range::scene_frames(selected))).transpose()?;
    let order = render_order(project, scene, range);
    let visible = || order.iter().copied().flat_map(|i| project.scene(i).unwrap().tracks.iter()
        .filter(|t| t.visible).flat_map(move |t| t.clips.iter().map(move |c| (i,t,c))))
        .filter(|(i,_,c)| !c.hidden && (*i != scene || range.is_none_or(|r| r.intersects(c.start_frame, c.duration_frames))));
    if order.iter().any(|&i| project.scene(i).is_some_and(|s| s.camera.is_some()))
        || visible().any(|(_,_,c)| export::frame_composite(c)) {
        let audio = visible().any(|(_,t,c)| !t.muted && matches!(c.kind, ClipKind::Audio | ClipKind::Video));
        return export_frames(original, project, scene, output, settings, cancel, range, audio, progress);
    }
    if !audio_bus && !has_references(selected) {
        return export::export_transition_project_until(selected, output, settings, cancel,
            0, false, &HashMap::new(), range, progress);
    }
    let directory = TemporaryDirectory(create_temp_directory(output)?);
    let mut rendered = vec![None; project.additional_scenes.len() + 1];
    let mut stills = HashMap::new();
    for index in order {
        let current = project.scene(index).expect("validated scene index");
        if index == scene { break; }
        check_cancel(cancel)?;
        let (mut flat, fade_lengths) = flatten_scene(project, index, &rendered, None)?;
        if audio_bus {
            for track in &mut flat.tracks { track.muted = true; }
        }
        prepare_transitions(project, index, &mut flat, None, &directory.0, &mut stills, cancel)?;
        let path = directory.0.join(format!("scene-{index}.mkv"));
        export::export_transition_project_until(&flat, &path, settings, cancel,
            timeline_end(current), true, &fade_lengths, None, |_| {})?;
        rendered[index] = Some(path);
    }
    check_cancel(cancel)?;
    let (mut flat, fade_lengths) = flatten_scene(project, scene, &rendered, range)?;
    prepare_transitions(project, scene, &mut flat, range, &directory.0, &mut stills, cancel)?;
    if audio_bus {
        let wav = directory.0.join("groups.wav");
        export::export_scene_wav(original, scene, &wav, cancel, range, |_| {})?;
        for track in &mut flat.tracks { track.muted = true; }
        let id = flat.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).max().unwrap_or(0)
            .checked_add(1).ok_or("No clip ID available for mixed audio")?;
        let track_id = flat.tracks.iter().map(|t| t.id).max().unwrap_or(0)
            .checked_add(1).ok_or("No track ID available for mixed audio")?;
        let start = range.map_or(0, |r| r.start);
        let duration = range.map_or_else(|| timeline_end(selected), |r| r.len());
        let mut clip = crate::document::clip(id, "Audio mix", start, duration, ClipKind::Audio);
        clip.source = Some(wav.to_str().ok_or("Invalid audio mix path")?.to_owned());
        flat.tracks.push(crate::document::track(track_id, "Audio mix", crate::document::TrackKind::Audio, vec![clip]));
    }
    export::export_transition_project_until(&flat, output, settings, cancel,
        timeline_end(selected), false, &fade_lengths, range, progress)
}

// A static filter graph cannot change the order of layers mid-shot. Stream the
// same full-resolution compositor used by snapshots; retain only one frame on disk.
fn export_frames(original: &Project, project: &Project, scene: usize, output: &Path,
    settings: ExportSettings, cancel: &AtomicBool, range: Option<crate::export_range::FrameRange>,
    audio: bool, mut progress: impl FnMut(u64)) -> Result<(), String> {
    use std::process::{Command, Stdio};
    settings.validate()?;
    let timeline = project.scene(scene).unwrap();
    let frames = range.unwrap_or(crate::export_range::FrameRange { start: 0, end: timeline_end(timeline) });
    let assets = export::TemporaryAssets::create(output)?;
    let movie = assets.0.join("video").with_extension(output.extension().unwrap_or_else(|| "mp4".as_ref()));
    let wav = assets.0.join("mix.wav");
    let mut command = Command::new("ffmpeg");
    command.args(["-v","error","-f","image2pipe","-framerate",
        &format!("{}/{}", timeline.frame_rate_num, timeline.frame_rate_den), "-c:v","png","-i","pipe:0"]);
    if audio {
        export::export_scene_wav(original, scene, &wav, cancel, range, |_| {})?;
        command.arg("-i").arg(wav);
    }
    command.args(["-vf", &format!("pad=ceil(iw/2)*2:ceil(ih/2)*2{}", export::encoder_upload())]);
    export::encode_options(&mut command, timeline, settings, false, audio, output)?;
    let mut child = command.arg(&movie).stdin(Stdio::piped()).spawn()
        .map_err(|e| format!("Could not start video encoder: {e}"))?;
    let mut input = child.stdin.take().unwrap();
    let mode = export::StillOptions { full_size: true, preserve_alpha: false, usage: export::RenderUsage::Export };
    let mut cache = HashMap::new();
    let mut previous_used = HashSet::new();
    let result = (frames.start..frames.end).try_for_each(|frame| {
        check_cancel(cancel)?;
        let mut used = HashSet::new();
        let png = preview_frame(project, scene, frame, None, &assets.0, &mut cache, &mut used, true, 0, mode)?;
        std::io::copy(&mut fs::File::open(&png).map_err(|e| e.to_string())?, &mut input).map_err(|e| e.to_string())?;
        fs::remove_file(png).map_err(|error| error.to_string())?;
        let mut keep = std::mem::replace(&mut previous_used, used);
        keep.extend(previous_used.iter().copied());
        cache.retain(|key, path| {
            if keep.contains(key) { true } else { let _ = fs::remove_file(path); false }
        });
        progress(frame + 1 - frames.start);
        check_cancel(cancel)
    });
    drop(input);
    if result.is_err() { let _ = child.kill(); }
    let status = child.wait().map_err(|e| e.to_string())?;
    result?;
    check_cancel(cancel)?;
    if !status.success() { return Err(format!("Video encoding failed: {status}")); }
    fs::rename(movie, output).map_err(|e| format!("Could not finalize output file: {e}"))
}

pub(super) fn flat_preview(project: &Project, scene: usize) -> bool {
    scene == 0 && project.camera.is_none() && project.additional_scenes.is_empty()
        && !has_references(project) && !group::has_composites(project)
}

/// Render a selected scene frame. Frame indices use that scene's rational FPS; referenced
/// timelines are sampled by elapsed time. Invisible tracks contribute nothing; references
/// beyond the referenced timeline's clip extent are transparent unless looped.
pub fn preview(project: &Project, scene: usize, frame: u64, output: &Path, playing: bool) -> Result<(), String> {
    project.validate()?;
    let prepared = group::prepare(project)?;
    let project = prepared.as_ref();
    let selected = project.scene(scene).ok_or_else(|| format!("Scene index {scene} is out of range"))?;
    if selected.camera.is_none() && !has_references(selected) && selected.additional_scenes.is_empty() {
        return export::render_preview_frame(selected, frame, output, playing);
    }
    let directory = TemporaryDirectory(create_temp_directory(output)?);
    let mut cache = HashMap::new();
    let image = preview_frame(project, scene, frame, None, &directory.0, &mut cache, &mut HashSet::new(), true, 0, export::StillOptions::preview(playing))?;
    fs::rename(image, output).map_err(|error| format!("Could not save scene preview: {error}"))
}

/// Save a full-resolution still without overwriting an existing file.
pub fn snapshot(project: &Project, scene: usize, frame: u64, output: &Path, alpha: bool) -> Result<(), String> {
    let extension = output.extension().and_then(|value| value.to_str()).unwrap_or("");
    let jpeg = extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg");
    if !jpeg && !extension.eq_ignore_ascii_case("png") {
        return Err("Choose a .png, .jpg or .jpeg destination for the snapshot".into());
    }
    if jpeg && alpha {
        return Err("JPEG does not support transparency; choose .png".into());
    }
    if fs::symlink_metadata(output).is_ok() {
        return Err("Snapshot destination already exists".into());
    }
    with_snapshot(project, scene, frame, output, alpha, |image| {
        let jpeg_path;
        let image = if jpeg {
            jpeg_path = image.with_extension("jpg");
            let result = std::process::Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-i"]).arg(image)
                .args(["-frames:v", "1", "-c:v", "mjpeg", "-q:v", "2", "-pix_fmt", "yuvj444p", "-threads", "1"])
                .arg(&jpeg_path).output().map_err(|error| format!("Could not start JPEG encoder: {error}"))?;
            if !result.status.success() {
                return Err(format!("Could not encode JPEG: {}", String::from_utf8_lossy(&result.stderr).trim()));
            }
            &jpeg_path
        } else {
            image
        };
        fs::hard_link(image, output).map_err(|error| format!("Could not publish snapshot: {error}"))
    })
}

pub(crate) fn with_snapshot(
    project: &Project, scene: usize, frame: u64, temporary_near: &Path, alpha: bool,
    publish: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    project.validate()?;
    let prepared = group::prepare(project)?;
    let project = prepared.as_ref();
    project.scene(scene).ok_or_else(|| format!("Scene index {scene} is out of range"))?;
    let directory = TemporaryDirectory(create_temp_directory(temporary_near)?);
    let mode = export::StillOptions { full_size: true, preserve_alpha: alpha, usage: export::RenderUsage::Export };
    let image = preview_frame(project, scene, frame, None, &directory.0, &mut HashMap::new(), &mut HashSet::new(), true, 0, mode)?;
    publish(&image)
}

type Stills = HashMap<(usize, u64, Option<usize>, bool), PathBuf>;

fn prepare_transitions(
    project: &Project, index: usize, flat: &mut Project, range: Option<crate::export_range::FrameRange>,
    directory: &Path, cache: &mut Stills, cancel: &AtomicBool,
) -> Result<(), String> {
    let mode = export::StillOptions { full_size: true, preserve_alpha: false, usage: export::RenderUsage::Export };
    let mut used = HashSet::new();
    for (layer, track) in flat.tracks.iter_mut().enumerate().filter(|(_, t)| t.visible) {
        for clip in &mut track.clips {
            if clip.hidden || clip.transition.is_none() || range.is_some_and(|r| !r.intersects(clip.start_frame, clip.duration_frames)) {
                continue;
            }
            check_cancel(cancel)?;
            prepare_fade(project, index, layer, clip, directory, cache, &mut used, 0, mode)?;
        }
    }
    Ok(())
}

fn prepare_fade(
    project: &Project, index: usize, layer: usize, clip: &mut crate::document::Clip,
    directory: &Path, cache: &mut Stills, used: &mut HashSet<(usize, u64, Option<usize>, bool)>,
    depth: u8, mode: export::StillOptions,
) -> Result<(), String> {
    // The outgoing layers are frozen at the last frame before the transition.
    let scope = if clip.start_frame == 0 { 0 } else { layer };
    let path = preview_frame(project, index, clip.start_frame.saturating_sub(1), Some(scope),
        directory, cache, used, false, depth + 1, export::StillOptions { preserve_alpha: true, ..mode })?;
    clip.source = Some(path.to_string_lossy().into_owned());
    Ok(())
}

fn preview_frame(
    project: &Project,
    index: usize,
    frame: u64,
    upper_layers: Option<usize>,
    directory: &Path,
    cache: &mut Stills,
    used: &mut HashSet<(usize, u64, Option<usize>, bool)>,
    root: bool,
    depth: u8,
    mode: export::StillOptions,
) -> Result<PathBuf, String> {
    let key = (index, frame, upper_layers, mode.preserve_alpha);
    if !root {
        used.insert(key);
        if let Some(path) = cache.get(&key) { return Ok(path.clone()); }
    }
    if depth >= 64 { return Err("Scene preview is nested more than 64 levels".into()); }
    let scene = project.scene(index).ok_or_else(|| format!("Scene index {index} is out of range"))?;
    let mut flat = scene.clone();
    flat.additional_scenes.clear();
    if let Some(limit) = upper_layers { flat.tracks.truncate(limit); }
    for (layer, track) in flat.tracks.iter_mut().enumerate() {
        if !track.visible {
            track.clips.retain(|clip| clip.scene_ref.is_none());
            continue;
        }
        for clip in &mut track.clips {
            if !clip.hidden && clip.transition.is_some() && (clip.start_frame..clip.start_frame + clip.duration_frames).contains(&frame) {
                prepare_fade(project, index, layer, clip, directory, cache, used, depth, mode)?;
                continue;
            }
            let Some(reference) = clip.scene_ref.take() else { continue };
            clip.echo = Default::default();
            clip.effects.retain(|effect| !effect.is_audio());
            let target = project.scene(reference).ok_or_else(|| format!("Scene index {reference} is out of range"))?;
            let active = !clip.hidden && (clip.start_frame..clip.start_frame.saturating_add(clip.duration_frames)).contains(&frame);
            let child_frame = active.then(|| crate::speed::scene_frame(clip, frame - clip.start_frame, scene, target));
            clear_playback(clip);
            let Some(child_frame) = child_frame.filter(|&f| f < timeline_end(target)) else { continue };
            let path = preview_frame(project, reference, child_frame, None, directory, cache, used, false, depth + 1,
                export::StillOptions { preserve_alpha: true, ..mode })?;
            clip.kind = ClipKind::Image;
            clip.sound = Default::default();
            clip.volume_keyframes.clear();
            clip.pan_keyframes.clear();
            clip.source = Some(path.to_string_lossy().into_owned());
            clip.source_start_frame = 0;
        }
    }
    if flat.camera.is_some() {
        apply_camera(&mut flat, frame);
    }
    let path = directory.join(format!("preview-{index}-{frame}-{}-{}.png",
        upper_layers.map_or_else(|| "all".to_owned(), |limit| limit.to_string()), mode.preserve_alpha));
    export::render_transition_preview_frame_mode(&flat, frame, &path, mode)?;
    if !root { cache.insert(key, path.clone()); }
    Ok(path)
}

fn apply_camera(project: &mut Project, frame: u64) {
    let Some(camera) = project.camera.take() else { return };
    let ([camera_x, camera_y, camera_z], focal) = camera.view_at(frame, project.width);
    for (layer, track) in project.tracks.iter_mut().enumerate() {
        if camera.target_layer_start.is_some_and(|start| layer < start)
            || camera.target_layer_end.is_some_and(|end| layer > end) { continue; }
        for clip in &mut track.clips {
        if clip.hidden || matches!(clip.kind, ClipKind::Audio)
            || (camera.exclude_fixed_captions && clip.is_caption())
            || frame < clip.start_frame || frame >= clip.start_frame.saturating_add(clip.duration_frames) { continue; }
        let depth = clip.depth_at(frame).z - camera_z;
        let denominator = focal - depth;
        if denominator <= 1.0 {
            clip.hidden = true;
            continue;
        }
        let perspective = focal / denominator;
        let scale = clip.value_at(crate::document::TransformProperty::Scale, frame);
        let x = clip.value_at(crate::document::TransformProperty::PositionX, frame);
        let y = clip.value_at(crate::document::TransformProperty::PositionY, frame);
        clip.scale = scale * perspective;
        clip.position_x = (x - camera_x) * perspective;
        clip.position_y = (y - camera_y) * perspective;
        clip.scale_keyframes.clear();
        clip.position_x_keyframes.clear();
        clip.position_y_keyframes.clear();
        clip.depth.z = 0.;
        clip.z_keyframes.clear();
        let blur = ((depth - camera.focal_distance).abs() * camera.aperture / focal).clamp(0., 250.);
        if blur > 0. {
            clip.effects.push(ClipEffect::GaussianBlur { blur, hard_border: false });
        }
        }
    }
}

pub(crate) fn validate_mattes(scene: &Project) -> Result<(), String> {
    if !scene.tracks.iter().flat_map(|t| &t.clips).any(|c| c.matte.is_some()) { return Ok(()); }
    let by_id: HashMap<_, _> = scene.tracks.iter().enumerate().map(|(i, track)| (track.id, i)).collect();
    let mut edges = vec![Vec::new(); scene.tracks.len()];
    for (layer, track) in scene.tracks.iter().enumerate() {
        for clip in &track.clips {
            let Some(matte) = clip.matte else { continue };
            if !matches!(clip.kind, ClipKind::Video | ClipKind::Image | ClipKind::Text)
                || clip.layer_item.is_some() || clip.transition.is_some() {
                return Err(format!("Unsupported matte target: {}", clip.id));
            }
            if matte.offset.unsigned_abs() > 100_000 {
                return Err("Matte offset exceeds 100000 frames".into());
            }
            let Some(&matte_layer) = by_id.get(&matte.track_id) else {
                return Err(format!("Matte track {} does not exist", matte.track_id));
            };
            edges[layer].push(matte_layer);
        }
    }
    let mut state = vec![0u8; edges.len()];
    fn visit(node: usize, edges: &[Vec<usize>], state: &mut [u8]) -> bool {
        if state[node] == 1 { return false; }
        if state[node] == 2 { return true; }
        state[node] = 1;
        if edges[node].iter().any(|&next| !visit(next, edges, state)) { return false; }
        state[node] = 2;
        true
    }
    for node in 0..edges.len() {
        if !visit(node, &edges, &mut state) {
            return Err("Matte references contain a cycle".into());
        }
    }
    Ok(())
}

fn has_references(scene: &Project) -> bool {
    scene.tracks.iter().filter(|track| track.visible)
        .flat_map(|track| &track.clips).any(|clip| !clip.hidden && (clip.scene_ref.is_some() || clip.transition.is_some() || clip.matte.is_some()))
}

pub(crate) fn render_order(project: &Project, root: usize, range: Option<crate::export_range::FrameRange>) -> Vec<usize> {
    let mut ordered = Vec::new();
    let mut complete = vec![false; project.additional_scenes.len() + 1];
    let mut stack = vec![(root, false)];
    while let Some((index, finish)) = stack.pop() {
        if complete[index] { continue; }
        if finish {
            complete[index] = true;
            ordered.push(index);
            continue;
        }
        stack.push((index, true));
        let scene = project.scene(index).expect("validated scene index");
        stack.extend(scene.tracks.iter().filter(|track| track.visible)
            .flat_map(|track| &track.clips).filter(|clip| !clip.hidden)
            .filter(|clip| index != root || range.is_none_or(|range| range.intersects(clip.start_frame, clip.duration_frames)))
            .filter_map(|clip| clip.scene_ref).map(|child| (child, false)));
    }
    ordered
}

pub(super) struct SceneTiming {
    pub duration: u64,
    pub fps_num: u32,
    pub fps_den: u32,
    pub frames: u64,
}

fn clear_playback(clip: &mut crate::document::Clip) {
    clip.playback = Default::default();
    clip.speed_keyframes.clear();
    clip.speed_reverse = None;
    clip.speed_offset = 0.;
}

fn flatten_scene(
    project: &Project,
    index: usize,
    rendered: &[Option<PathBuf>],
    range: Option<crate::export_range::FrameRange>,
) -> Result<(Project, HashMap<u64, SceneTiming>), String> {
    let mut flat = project.scene(index).ok_or_else(|| format!("Scene index {index} is out of range"))?.clone();
    flat.additional_scenes.clear();
    let mut fade_lengths = HashMap::new();
    let fps_num = flat.frame_rate_num;
    let fps_den = flat.frame_rate_den;
    for track in &mut flat.tracks {
        for clip in &mut track.clips {
            let Some(reference) = clip.scene_ref.take() else { continue };
            clip.echo = Default::default();
            if clip.hidden || !track.visible || !range.is_none_or(|range| range.intersects(clip.start_frame, clip.duration_frames)) {
                clear_playback(clip);
                clip.effects.retain(|effect| !effect.is_audio());
                continue;
            }
            let child = project.scene(reference).expect("validated scene reference");
            let frames = timeline_end(child);
            let numerator = u128::from(frames) * u128::from(child.frame_rate_den) * u128::from(fps_num);
            let denominator = u128::from(child.frame_rate_num) * u128::from(fps_den);
            let remaining = numerator.saturating_sub(u128::from(clip.source_start_frame) * denominator);
            let available = if crate::speed::animated(clip) {
                // A curve can leave the source and return later in the same item.
                clip.duration_frames
            } else if clip.playback.percent == 0. {
                if remaining == 0 { 0 } else { clip.duration_frames }
            } else if clip.playback.percent == 100. {
                remaining.div_ceil(denominator).min(u128::from(u64::MAX)) as u64
            } else {
                (remaining as f64 / denominator as f64 / clip.playback.rate()).ceil() as u64
            };
            if numerator == 0 || (available == 0 && !clip.playback.looped) {
                clear_playback(clip);
                clip.effects.retain(|effect| !effect.is_audio());
                continue;
            }
            fade_lengths.insert(clip.id, SceneTiming {
                duration: clip.duration_frames, fps_num: child.frame_rate_num, fps_den: child.frame_rate_den, frames,
            });
            if !clip.playback.looped { clip.duration_frames = clip.duration_frames.min(available); }
            let path = rendered[reference].as_ref().ok_or("Referenced scene has not been rendered")?;
            clip.source = Some(path.to_string_lossy().into_owned());
        }
    }
    Ok((flat, fade_lengths))
}

fn timeline_end(project: &Project) -> u64 {
    project.tracks.iter().flat_map(|track| track.clips.iter()).map(|clip| clip.start_frame.saturating_add(clip.duration_frames)).max().unwrap_or(0)
}

fn scale_frames(frames: u64, from_num: u32, from_den: u32, to_num: u32, to_den: u32) -> u64 {
    let numerator = u128::from(frames) * u128::from(from_den) * u128::from(to_num);
    let denominator = u128::from(from_num) * u128::from(to_den);
    (numerator / denominator).min(u128::from(u64::MAX)) as u64
}

pub(crate) fn unwrapped_frame(local: u64, offset: u64, from: &Project, to: &Project, playback: crate::document::ClipPlayback) -> u64 {
    if playback.percent.abs() == 100. {
        scale_frames(local.saturating_add(offset), from.frame_rate_num, from.frame_rate_den, to.frame_rate_num, to.frame_rate_den)
    } else {
        let source = offset as f64 + local as f64 * playback.rate();
        (source * f64::from(from.frame_rate_den) * f64::from(to.frame_rate_num)
            / (f64::from(from.frame_rate_num) * f64::from(to.frame_rate_den))) as u64
    }
}

pub(super) fn reference_frame(local: u64, offset: u64, from: &Project, to: &Project, playback: crate::document::ClipPlayback) -> u64 {
    let end = timeline_end(to);
    if playback.looped && playback.percent < 0. && end > 0 {
        let elapsed = (offset as f64 + local as f64 * playback.rate())
            * f64::from(from.frame_rate_den) * f64::from(to.frame_rate_num)
            / (f64::from(from.frame_rate_num) * f64::from(to.frame_rate_den));
        return ((-elapsed + 1e-9).rem_euclid(end as f64).floor() as u64) % end;
    }
    let frame = unwrapped_frame(local, offset, from, to, playback);
    let frame = if playback.looped && end > 0 { frame % end } else { frame };
    if playback.percent < 0. && frame < end { end - 1 - frame } else { frame }
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) { Err(export::EXPORT_CANCELLED.into()) } else { Ok(()) }
}

fn create_temp_directory(output: &Path) -> Result<PathBuf, String> {
    let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|error| format!("Could not create temporary render folder: {error}"))?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let path = parent.join(format!(".scene-render-{}-{nonce}", std::process::id()));
    fs::create_dir(&path).map_err(|error| format!("Could not create temporary render folder: {error}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::{Project, scale_frames};

    #[test]
    fn held_nested_frame_is_reused_across_output_frames() {
        use super::*;
        use crate::document::{clip, track, ClipPlayback, TrackKind};
        let directory = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("held-frame")).unwrap());
        let still = directory.0.join("still.ppm");
        fs::write(&still, b"P3\n1 1\n255\n255 0 0\n").unwrap();
        let mut parent = Project::sample();
        parent.width = 16;
        parent.height = 16;
        let mut child = parent.clone();
        child.tracks = vec![track(1, "image", TrackKind::Mixed, vec![{
            let mut image = clip(1, "still", 0, 3, ClipKind::Image);
            image.source = Some(still.to_string_lossy().into_owned());
            image
        }])];
        let mut reference = clip(2, "held", 0, 3, ClipKind::Video);
        reference.scene_ref = Some(1);
        reference.playback = ClipPlayback { percent: 0., ..Default::default() };
        parent.tracks = vec![track(2, "child", TrackKind::Mixed, vec![reference])];
        parent.additional_scenes.push(child);

        let mut cache = HashMap::new();
        let mut used = HashSet::new();
        let mode = export::StillOptions { full_size: true, preserve_alpha: false, usage: export::RenderUsage::Export };
        for frame in 0..2 {
            let root = preview_frame(&parent, 0, frame, None, &directory.0, &mut cache, &mut used, true, 0, mode).unwrap();
            assert!(root.exists());
            let child_frame = cache.get(&(1, 0, None, true)).unwrap();
            assert!(child_frame.exists());
        }
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn camera_applies_perspective_and_depth_of_field() {
        use super::{apply_camera, ClipEffect, ClipKind};
        use crate::document::{clip, track, CameraSettings, TrackKind};
        let mut project = Project::sample();
        project.tracks = vec![track(1, "camera", TrackKind::Mixed, vec![clip(1, "near", 0, 1, ClipKind::Image)])];
        project.camera = Some(CameraSettings {
            position: [10., 0., 0.],
            focal_length: 1_000.,
            focal_distance: 0.,
            aperture: 20.,
            ..Default::default()
        });
        project.tracks[0].clips[0].depth.z = 100.;
        project.tracks[0].clips[0].position_x = 10.;
        apply_camera(&mut project, 0);
        let clip = &project.tracks[0].clips[0];
        assert!((clip.scale - 111.11111).abs() < 0.01);
        assert!((clip.position_x - 0.).abs() < 0.01);
        assert!(matches!(clip.effects.last(), Some(ClipEffect::GaussianBlur { blur, .. }) if (*blur - 2.).abs() < 0.01));
    }
 
    #[test]
    fn camera_seek_is_deterministic_and_respects_target_layers_and_captions() {
        use super::{apply_camera, ClipKind};
        use crate::document::{clip, track, CameraSettings, TrackKind};
        let mut project = Project::sample();
        let image = clip(1, "image", 0, 20, ClipKind::Image);
        let caption = clip(2, "caption", 0, 20, ClipKind::Text);
        project.tracks = vec![
            track(1, "target", TrackKind::Mixed, vec![image]),
            track(2, "caption", TrackKind::Mixed, vec![caption]),
        ];
        project.camera = Some(CameraSettings {
            target_layer_start: Some(0),
            target_layer_end: Some(0),
            exclude_fixed_captions: true,
            fov: Some(60.),
            shake: 4.,
            ..Default::default()
        });
        let mut sequential = project.clone();
        apply_camera(&mut sequential, 13);
        let mut sought = project;
        apply_camera(&mut sought, 13);
        assert_ne!(sequential.tracks[0].clips[0].position_x, 0.);
        assert_eq!(sequential.tracks[0].clips[0].position_x, sought.tracks[0].clips[0].position_x);
        assert_eq!(sequential.tracks[0].clips[0].position_y, sought.tracks[0].clips[0].position_y);
        assert_eq!(sequential.tracks[1].clips[0].position_x, 0.);
    }

    #[test]
    fn matte_validation_rejects_missing_tracks_and_cycles() {
        use super::validate_mattes;
        use crate::document::{clip, track, ClipKind, TrackKind};
        let mut project = Project::sample();
        project.tracks = vec![
            track(1, "a", TrackKind::Mixed, vec![clip(1, "a", 0, 1, ClipKind::Image)]),
            track(2, "b", TrackKind::Mixed, vec![clip(2, "b", 0, 1, ClipKind::Image)]),
        ];
        project.tracks[0].clips[0].matte = Some(super::Matte { track_id: 99, offset: 0, invert: false });
        assert!(validate_mattes(&project).unwrap_err().contains("does not exist"));
        project.tracks[0].clips[0].matte = Some(super::Matte { track_id: 2, offset: 0, invert: false });
        project.tracks[1].clips[0].matte = Some(super::Matte { track_id: 1, offset: 0, invert: false });
        assert!(validate_mattes(&project).unwrap_err().contains("cycle"));
    }

    #[test]
    fn converts_frames_between_rational_rates_by_elapsed_time() {
        assert_eq!(scale_frames(24, 24, 1, 30, 1), 30);
        assert_eq!(scale_frames(30, 30_000, 1_001, 24, 1), 24);
        assert_eq!(scale_frames(1, 30, 1, 24, 1), 0);
    }
    #[test]
    fn looping_scene_reference_wraps_but_empty_scene_does_not() {
        let parent = Project { frame_rate_num: 24, frame_rate_den: 1, ..Project::sample() };
        let mut child = Project { frame_rate_num: 30, frame_rate_den: 1, ..Project::sample() };
        child.tracks.truncate(1);
        child.tracks[0].clips.truncate(1);
        child.tracks[0].clips[0].start_frame = 0;
        child.tracks[0].clips[0].duration_frames = 30;
        let sample = |frame, offset, percent, looped| super::reference_frame(frame, offset, &parent, &child,
            crate::document::ClipPlayback { percent, looped, preserve_pitch: false });
        assert_eq!(sample(72, 0, 100., true), 0);
        assert_eq!(sample(73, 0, 100., true), 1);
        assert_eq!(sample(73, 0, 100., false), 91);
        assert_eq!(sample(7, 2, 50., false), 6);
        assert_eq!(sample(15, 2, 150., true), 0);
        assert_eq!(sample(16, 2, 150., true), 2);
        assert_eq!(sample(16, 2, -150., true), 27);
        assert_eq!(sample(24, 0, -100., true), 0);
        assert_eq!(sample(23, 2, 0., false), 2);
    }

    #[test]
    fn fade_transition_blends_prior_layers_and_ends_exclusively() {
        use super::*;
        use crate::document::{clip, InterpolationMode, TrackKind};
        let dir = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("fade")).unwrap());
        let mut project = Project::sample();
        project.width = 32;
        project.height = 32;
        project.tracks.truncate(2);
        for track in &mut project.tracks { track.kind = TrackKind::Mixed; track.clips.clear(); }
        for (id, start, color) in [(1, 0, "255 0 0"), (2, 1, "0 0 255")] {
            let path = dir.0.join(format!("{id}.ppm"));
            fs::write(&path, format!("P3\n1 1\n255\n{color}\n")).unwrap();
            let mut item = clip(id, color, start, if start == 0 { 1 } else { 5 }, ClipKind::Image);
            item.source = Some(path.to_string_lossy().into_owned());
            project.tracks[0].clips.push(item);
        }
        let mut fade = clip(3, "fade", 1, 4, ClipKind::Image);
        fade.transition = Some(InterpolationMode::Linear);
        use crate::document::{ClipEffect, Keyframe};
        fade.transition_before_effects.push(ClipEffect::Invert);
        fade.transition_after_effects.push(ClipEffect::Invert);
        fade.transition_after_effects.push(ClipEffect::Animated {
            effect: Box::new(ClipEffect::Brightness { amount: 0. }),
            channels: vec![vec![
                Keyframe { frame: 1, value: 0., interpolation: InterpolationMode::Linear },
                Keyframe { frame: 5, value: 1., interpolation: InterpolationMode::Linear },
            ]],
        });
        project.tracks[1].clips.push(fade);
        let movie = dir.0.join("fade.mp4");
        export(&project, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
            &AtomicBool::new(false), None, |_| {}).unwrap();
        let decode = |path: &Path| {
            let result = std::process::Command::new("ffmpeg").args(["-v","error","-i"]).arg(path)
                .args(["-threads","1","-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
            assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
            result.stdout
        };
        let video = decode(&movie);
        for (frame, expected) in [
            (1, [0i32, 255, 255]),
            (3, [128, 255, 191]),
            (5, [0, 0, 255]),
        ] {
            let png = dir.0.join(format!("{frame}.png"));
            preview(&project, 0, frame, &png, false).unwrap();
            for pixel in [&decode(&png)[..3], &video[frame as usize * 32 * 32 * 3..][..3]] {
                for (actual, expected) in pixel.iter().zip(expected) {
                    assert!((i32::from(*actual) - expected).abs() < 15, "frame {frame}: {pixel:?}");
                }
            }
        }
    }

    #[test]
    fn jump_transition_switches_at_exact_frame_at_fractional_fps() {
        use super::*;
        use crate::document::{clip, FadeMode::*, InterpolationMode::Jump, TrackKind};
        let dir = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("jump")).unwrap());
        let mut project = Project::sample();
        project.width = 32;
        project.height = 32;
        project.frame_rate_num = 30000;
        project.frame_rate_den = 1001;
        project.tracks.truncate(2);
        for track in &mut project.tracks { track.kind = TrackKind::Mixed; track.clips.clear(); }
        for (id, start, color) in [(1, 0, "255 0 0"), (2, 7, "0 0 255")] {
            let path = dir.0.join(format!("{id}.ppm"));
            fs::write(&path, format!("P3\n1 1\n255\n{color}\n")).unwrap();
            let mut item = clip(id, color, start, if start == 0 { 7 } else { 5 }, ClipKind::Image);
            item.source = Some(path.to_string_lossy().into_owned());
            project.tracks[0].clips.push(item);
        }
        project.tracks[1].clips.push(clip(3, "jump", 7, 4, ClipKind::Image));
        for (mode, blue) in [
            (In, [0, 0, 0, 0, 255]), (Out, [0, 255, 255, 255, 255]),
            (InOut, [0, 0, 255, 255, 255]), (OutIn, [0, 128, 128, 128, 255]),
        ] {
            project.tracks[1].clips[0].transition = Some(Jump(mode));
            let movie = dir.0.join(format!("{mode:?}.mp4"));
            export(&project, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
                &AtomicBool::new(false), None, |_| {}).unwrap();
            let result = std::process::Command::new("ffmpeg").args(["-v","error","-i"]).arg(movie)
                .args(["-threads","1","-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
            assert!(result.status.success());
            for (i, expected) in blue.into_iter().enumerate() {
                let actual = i32::from(result.stdout[(7+i)*32*32*3+2]);
                assert!((actual - expected).abs() < 10, "{mode:?} offset {i}: {actual}");
                assert_eq!((Jump(mode).value_at(i as f32 / 4.) * 255.).round() as i32, expected);
            }
        }
    }

    #[test]
    fn transition_opacity_replaces_the_incoming_layers_and_keeps_alpha() {
        use super::*;
        use crate::document::{clip, track, InterpolationMode, Keyframe, Shape, ShapeKind, TrackKind};
        let dir = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("transition-alpha")).unwrap());
        let mut project = Project::sample();
        project.width = 32;
        project.height = 32;
        project.background_argb = 0;
        let solid = |id, start, length, color_argb| {
            let mut item = clip(id, "fill", start, length, ClipKind::Image);
            item.shape = Some(Shape { kind: ShapeKind::Background, color_argb, ..Shape::default() });
            item
        };
        let mut fade = clip(3, "fade", 1, 4, ClipKind::Image);
        fade.transition = Some(InterpolationMode::Linear);
        fade.transition_before_effects.push(ClipEffect::Opacity { percent: 50., absolute: true });
        fade.transition_after_effects.push(ClipEffect::AnimatedOpacity { absolute: false, keys: vec![
            Keyframe { frame: 1, value: 0., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 5, value: 100., interpolation: InterpolationMode::Linear },
        ] });
        project.tracks = vec![
            track(1, "colors", TrackKind::Mixed, vec![solid(1, 0, 1, 0xffff0000), solid(2, 1, 5, 0xff0000ff)]),
            track(2, "fade", TrackKind::Mixed, vec![fade]),
        ];
        let still = dir.0.join("middle.png");
        snapshot(&project, 0, 3, &still, true).unwrap();
        let movie = dir.0.join("fade.mp4");
        export(&project, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
            &AtomicBool::new(false), None, |_| {}).unwrap();
        let decode = |path: &Path| {
            let result = std::process::Command::new("ffmpeg").args(["-v","error","-i"]).arg(path)
                .args(["-threads","1","-f","rawvideo","-pix_fmt","rgba","pipe:1"]).output().unwrap();
            assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
            result.stdout
        };
        let video = decode(&movie);
        let frame = |index: usize| &video[index * 32 * 32 * 4..][..4];
        for (actual, expected) in [
            (&decode(&still)[..4], [128_i32, 0, 128, 128]),
            (frame(0), [255, 0, 0, 255]), (frame(1), [128, 0, 0, 255]),
            (frame(3), [64, 0, 64, 255]), (frame(5), [0, 0, 255, 255]),
        ] {
            assert!(actual.iter().zip(expected).all(|(&a, e)| (i32::from(a) - e).abs() < 15),
                "expected {expected:?}, got {actual:?}");
        }
    }

    #[test]
    fn nested_color_transition_and_parent_push_match_single_frame_range() {
        use super::*;
        use crate::document::{clip, track, InterpolationMode, TrackKind, TransitionStyle};
        let dir = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("nested-transition")).unwrap());
        let red = dir.0.join("red.ppm");
        fs::write(&red, b"P3\n1 1\n255\n255 0 0\n").unwrap();
        let mut root = Project::sample();
        root.width = 32;
        root.height = 32;
        let mut child = root.clone();
        let mut image = clip(1, "red", 0, 6, ClipKind::Image);
        image.source = Some(red.to_string_lossy().into_owned());
        let mut color = clip(2, "color", 1, 4, ClipKind::Image);
        color.transition = Some(InterpolationMode::Linear);
        color.transition_style = TransitionStyle::ColorFade { color_argb: 0xff00ff00, hold: 0. };
        child.tracks = vec![
            track(1, "image", TrackKind::Mixed, vec![image]),
            track(2, "color", TrackKind::Mixed, vec![color]),
        ];
        let mut scene = clip(3, "child", 0, 6, ClipKind::Video);
        scene.scene_ref = Some(1);
        let mut push = clip(4, "push", 1, 4, ClipKind::Image);
        push.transition = Some(InterpolationMode::Linear);
        push.transition_style = TransitionStyle::Push { angle: 0. };
        root.tracks = vec![
            track(3, "child", TrackKind::Mixed, vec![scene]),
            track(4, "push", TrackKind::Mixed, vec![push]),
        ];
        root.additional_scenes.push(child);
        let still = dir.0.join("mid.png");
        let movie = dir.0.join("mid.mp4");
        preview(&root, 0, 3, &still, false).unwrap();
        export(&root, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
            &AtomicBool::new(false), Some(crate::export_range::FrameRange { start: 3, end: 4 }), |_| {}).unwrap();
        let decode = |path: &Path| {
            let decoded = std::process::Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
            assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
            assert_eq!(decoded.stdout.len(), 32 * 32 * 3);
            decoded.stdout
        };
        for path in [still, movie] {
            let pixels = decode(&path);
            for (x, channel) in [(8, 1), (24, 0)] {
                let pixel = &pixels[(16 * 32 + x) * 3..][..3];
                assert!(pixel[channel] > 220 && pixel[1 - channel] < 30 && pixel[2] < 30, "{path:?}, x={x}: {pixel:?}");
            }
        }

        // At 45° the top-right corner belongs to the stationary layer for either target.
        use crate::document::TransitionSide;
        for (target, channel) in [(TransitionSide::Before, 1), (TransitionSide::After, 0)] {
            root.tracks[1].clips[0].transition_style = TransitionStyle::Slide { angle: 45., target };
            let path = dir.0.join(format!("slide-{target:?}.png"));
            preview(&root, 0, 3, &path, false).unwrap();
            let pixels = decode(&path);
            let pixel = &pixels[(8 * 32 + 24) * 3..][..3];
            assert!(pixel[channel] > 220 && pixel[1 - channel] < 30, "{target:?}: {pixel:?}");
        }
        for (style, name) in [
            (false, "double-slide-door"),
            (true, "double-open-door"),
        ] {
            for target in [TransitionSide::Before, TransitionSide::After] {
                root.tracks[1].clips[0].transition_style = if style {
                    TransitionStyle::DoubleOpenDoor { angle: 0., target }
                } else {
                    TransitionStyle::DoubleSlideDoor { angle: 0., target }
                };
                let path = dir.0.join(format!("{name}-{target:?}.png"));
                preview(&root, 0, 3, &path, false).unwrap();
                let pixels = decode(&path);
                let pixel = |x: usize| &pixels[(16 * 32 + x) * 3..][..3];
                assert_ne!(pixel(16), pixel(4), "{name} {target:?}: center {:?}, pane {:?}", pixel(16), pixel(4));
                assert_ne!(pixel(16), pixel(28), "{name} {target:?}: center {:?}, pane {:?}", pixel(16), pixel(28));
            }
        }
    }

    #[test]
    fn color_fade_uses_the_native_color_hold_and_preserves_scene_timing() {
        use super::*;
        use crate::document::{clip, InterpolationMode, TrackKind, TransitionStyle};
        let dir = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("color-fade")).unwrap());
        let mut project = Project::sample();
        project.width = 32;
        project.height = 32;
        project.frame_rate_num = 4;
        project.frame_rate_den = 1;
        project.tracks.truncate(2);
        for track in &mut project.tracks { track.kind = TrackKind::Mixed; track.clips.clear(); }
        for (id, start, duration, color) in [(1, 0, 1, "255 0 0"), (2, 1, 5, "0 0 255")] {
            let path = dir.0.join(format!("{id}.ppm"));
            fs::write(&path, format!("P3\n1 1\n255\n{color}\n")).unwrap();
            let mut image = clip(id, color, start, duration, ClipKind::Image);
            image.source = Some(path.to_string_lossy().into_owned());
            project.tracks[0].clips.push(image);
        }
        let mut transition = clip(3, "color fade", 1, 4, ClipKind::Image);
        transition.transition = Some(InterpolationMode::Linear);
        transition.transition_style = TransitionStyle::ColorFade { color_argb: 0xff00_ff00, hold: 0. };
        project.tracks[1].clips.push(transition);

        let movie = dir.0.join("color-fade.mp4");
        export(&project, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
            &AtomicBool::new(false), None, |_| {}).unwrap();
        let decode = |path: &Path| {
            let result = std::process::Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
            assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
            result.stdout
        };
        let video = decode(&movie);
        for (frame, expected) in [(1, [255, 0, 0]), (3, [0, 255, 0]), (5, [0, 0, 255])] {
            let image = dir.0.join(format!("{frame}.png"));
            preview(&project, 0, frame, &image, false).unwrap();
            let preview = decode(&image);
            let exported = &video[frame as usize * 32 * 32 * 3..];
            for (actual, expected) in preview[..3].iter().zip(expected) {
                assert!((i32::from(*actual) - expected).abs() < 15, "preview frame {frame}: {:?}", &preview[..3]);
            }
            for (actual, expected) in exported[..3].iter().zip(expected) {
                assert!((i32::from(*actual) - expected).abs() < 15, "export frame {frame}: {:?}", &exported[..3]);
            }
        }
    }

    #[test]
    fn shrink_rotate_transition_swaps_targets_and_samples_both_curves() {
        use super::*;
        use crate::document::{clip, track, InterpolationMode, Keyframe, TrackKind, TransitionSide, TransitionStyle};
        let dir = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("shrink-rotate")).unwrap());
        let mut project = Project::sample();
        project.width = 80;
        project.height = 40;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        let images = [(1,0,2,"255 0 0"), (2,2,6,"0 0 255")].map(|(id,start,duration,color)| {
            let path = dir.0.join(format!("{id}.ppm"));
            fs::write(&path, format!("P3\n2 1\n255\n{color}\n{color}\n")).unwrap();
            let mut image = clip(id, color, start, duration, ClipKind::Image);
            image.source = Some(path.to_string_lossy().into_owned());
            image
        });
        let mut transition = clip(3, "縮小回転", 2, 4, ClipKind::Image);
        transition.transition = Some(InterpolationMode::Linear);
        let keys = |values: [f32; 3]| values.into_iter().enumerate().map(|(i, value)| Keyframe {
            frame: 2 + 2*i as u64, value, interpolation: InterpolationMode::Linear,
        }).collect();
        transition.transition_angle_keyframes = keys([0., 180., 360.]);
        transition.transition_fade_start_keyframes = keys([100., 0., 100.]);
        project.tracks = vec![track(1, "images", TrackKind::Mixed, images.into()),
            track(2, "transition", TrackKind::Mixed, vec![transition])];
        let decode = |path: &Path| {
            let out = std::process::Command::new("ffmpeg").args(["-v","error","-i"]).arg(path)
                .args(["-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            out.stdout
        };
        const STRIDE: usize = 80*40*3;
        for target in [TransitionSide::Before, TransitionSide::After] {
            project.tracks[1].clips[0].transition_style = TransitionStyle::ShrinkRotate { angle: 0., fade_start: 100., target };
            let movie = dir.0.join("shrink.mp4");
            let still = dir.0.join("shrink.png");
            export(&project, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
                &AtomicBool::new(false), None, |_| {}).unwrap();
            let video = decode(&movie);
            assert_eq!(video.len(), 8*STRIDE);
            for (frame, channel) in [(0,0),(2,0),(6,2),(7,2)] {
                assert!(video[frame*STRIDE + (20*80+40)*3 + channel] > 220, "{target:?}, frame {frame}");
            }
            preview(&project, 0, 4, &still, false).unwrap();
            for data in [&video[4*STRIDE..5*STRIDE], &decode(&still)[..]] {
                let pixel = |x: usize, y: usize| &data[(y*80+x)*3..][..3];
                // At 50% progress the moving 80x40 plane is 20x40, rotated 90° and half opaque.
                let mixed = pixel(40,5);
                assert!(mixed[0].abs_diff(127)<16 && mixed[2].abs_diff(127)<16, "{target:?}: {mixed:?}");
                let fixed = if target == TransitionSide::Before { 2 } else { 0 };
                assert!(pixel(24,20)[fixed] > 220, "{target:?}: {:?}", pixel(24,20));
            }
        }
    }

    #[test]
    fn mask_transitions_sample_animated_lines_and_rotated_rule_images() {
        use super::*;
        use crate::document::{clip, track, InterpolationMode, Keyframe, Shape, ShapeKind, TrackKind, TransitionStyle};
        let dir = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("mask-transition")).unwrap());
        let mut project = Project::sample();
        project.width = 64;
        project.height = 48;
        project.frame_rate_num = 30_000;
        project.frame_rate_den = 1001;
        let solid = |id, start, color_argb| {
            let mut item = clip(id, "fill", start, if start == 0 { 2 } else { 9 }, ClipKind::Image);
            item.shape = Some(Shape { kind: ShapeKind::Background, color_argb, ..Shape::default() });
            item
        };
        let mut item = clip(3, "mask", 2, 8, ClipKind::Image);
        item.transition = Some(InterpolationMode::Linear);
        project.tracks = vec![
            track(1, "colors", TrackKind::Mixed, vec![solid(1,0,0xffff0000), solid(2,2,0xff0000ff)]),
            track(2, "mask", TrackKind::Mixed, vec![item]),
        ];
        let rule = dir.0.join("mask's [black,white].pgm");
        fs::write(&rule, "P2\n4 2\n255\n0 0 255 255\n0 0 255 255\n").unwrap();
        let path = dir.0.join("still.png");
        let movie = dir.0.join("test.mp4");
        let decode = |file: &Path| {
            let output = std::process::Command::new("ffmpeg").args(["-v","error","-i"]).arg(file)
                .args(["-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            output.stdout
        };
        let keys = |values: [f32; 3]| values.into_iter().enumerate().map(|(i, value)| Keyframe {
            frame: 2 + 4*i as u64, value, interpolation: InterpolationMode::Linear,
        }).collect::<Vec<_>>();
        let pixel = |data: &[u8], x: usize, y: usize, channel: usize| {
            let actual = &data[(y*64+x)*3..][..3];
            assert!(actual[channel] > 225, "({x},{y}) channel {channel}: {actual:?}");
        };
        for (rule_image, vertical) in [(false,false),(false,true),(true,false),(true,true)] {
            let item = &mut project.tracks[1].clips[0];
            if rule_image {
                item.transition_style = TransitionStyle::RuleImage {
                    angle: 0., tolerance: 3., keep_aspect: !vertical, fixed_scale: vertical, reversed: vertical,
                };
                item.transition_rule_file = Some(rule.to_string_lossy().into_owned());
                item.transition_lines_keyframes.clear();
                item.transition_randomness_keyframes.clear();
                item.transition_angle_keyframes = keys([0., if vertical { 0. } else { 90. }, 180.]);
                item.transition_tolerance_keyframes = keys([0.,-50.,50.]);
            } else {
                item.transition_style = TransitionStyle::RandomLine { vertical, lines: 1., randomness: 100. };
                item.transition_lines_keyframes = keys([1.,4.,20.]);
                item.transition_randomness_keyframes = keys([100.,0.,100.]);
            }
            preview(&project, 0, 6, &path, false).unwrap();
            export(&project, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
                &AtomicBool::new(false), None, |_| {}).unwrap();
            let video = decode(&movie);
            let frame = |n: usize| &video[n*64*48*3..];
            pixel(frame(2), 12, 10, 0);
            pixel(frame(10), 12, 10, 2);
            if !rule_image { pixel(frame(9), 46, 36, 2); }
            for image in [frame(6), &decode(&path)[..]] {
                let first = if rule_image && vertical { 0 } else { 2 };
                pixel(image, 12, 10, first);
                pixel(image, 46, 36, 2-first);
                pixel(image, 46, 10, if vertical { 2-first } else { first });
            }
        }
        let item = &mut project.tracks[1].clips[0];
        item.transition_after_effects.push(ClipEffect::Opacity { percent: 50., absolute: true });
        preview(&project, 0, 6, &path, false).unwrap();
        let data = decode(&path);
        let mixed = &data[(10*64+46)*3..][..3];
        assert!(mixed[0].abs_diff(128) < 10 && mixed[2].abs_diff(128) < 10, "{mixed:?}");
    }

    #[test]
    fn switch_overlay_and_swap_transitions_respect_middle_frame_depth_and_alpha() {
        use super::*;
        use crate::document::{clip, track, InterpolationMode, Keyframe, Shape, ShapeKind, SwapOrbit, TrackKind, TransitionSide, TransitionStyle, TurnDirection};
        let dir = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("orbit")).unwrap());
        let mut project = Project::sample();
        project.width = 64;
        project.height = 48;
        project.background_argb = 0xff00ff00;
        let solid = |id, start, length, color_argb| {
            let mut item = clip(id, "fill", start, length, ClipKind::Image);
            item.shape = Some(Shape { kind: ShapeKind::Background, color_argb, ..Shape::default() });
            item
        };
        let mut item = clip(3, "cut", 2, 5, ClipKind::Image);
        item.transition = Some(InterpolationMode::Linear);
        item.transition_style = TransitionStyle::Switch;
        project.tracks = vec![
            track(1, "colors", TrackKind::Mixed, vec![solid(1,0,2,0xffff0000), solid(2,2,10,0xff0000ff)]),
            track(2, "cut", TrackKind::Mixed, vec![item]),
        ];
        let path = dir.0.join("still.png");
        let decode = |file: &Path| {
            let output = std::process::Command::new("ffmpeg").args(["-v","error","-i"]).arg(file)
                .args(["-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            output.stdout
        };
        let movie = |project: &Project| {
            let output = dir.0.join("orbit.mp4");
            export(project, 0, &output, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
                &AtomicBool::new(false), None, |_| {}).unwrap();
            decode(&output)
        };
        let pixel = |data: &[u8], frame: usize, x: usize, y: usize, channel: usize| {
            let actual = &data[3*((frame*48+y)*64+x)..][..3];
            assert!(actual[channel] > 225, "frame {frame} @ ({x},{y}) channel {channel}: {actual:?}");
        };
        for length in [4, 5] {
            project.tracks[1].clips[0].duration_frames = length;
            let video = movie(&project);
            for (frame, channel) in [(2+length.div_ceil(2)-1,0), (2+length.div_ceil(2),2)] {
                preview(&project, 0, frame, &path, false).unwrap();
                pixel(&decode(&path), 0, 32, 24, channel);
                pixel(&video, frame as usize, 32, 24, channel);
            }
        }
        for target in [TransitionSide::Before, TransitionSide::After] {
            let item = &mut project.tracks[1].clips[0];
            item.transition_style = TransitionStyle::Overlay { target };
            item.transition_before_effects = vec![ClipEffect::Opacity { percent: 50., absolute: true }];
            preview(&project, 0, 3, &path, false).unwrap();
            let video = movie(&project);
            let still = decode(&path);
            for image in [&still[..], &video[3*64*48*3..]] {
                if target == TransitionSide::After {
                    pixel(image, 0, 32, 24, 2);
                } else {
                    let center = &image[(24*64+32)*3..][..3];
                    assert!(center[0].abs_diff(128)<16 && center[2].abs_diff(128)<16, "{center:?}");
                }
            }
        }
        for orbit in [SwapOrbit::FullCircle, SwapOrbit::HalfCircle] {
            let item = &mut project.tracks[1].clips[0];
            item.transition_before_effects.clear();
            item.duration_frames = 8;
            item.transition_style = TransitionStyle::Swap { direction: TurnDirection::Right, radius: 0., fov: 0., orbit };
            let keys = |value| [2,6,10].map(|frame| Keyframe {
                frame, value: if frame == 6 { value } else { 0. }, interpolation: InterpolationMode::Linear,
            }).into();
            item.transition_radius_keyframes = keys(50.);
            item.transition_fov_keyframes = keys(90.);
            let video = movie(&project);
            pixel(&video, 2, 32, 24, 0);
            pixel(&video, 5, 32, 24, 0);
            pixel(&video, 6, 32, 24, 2);
            pixel(&video, 10, 32, 24, 2);
            preview(&project, 0, 6, &path, false).unwrap();
            let still = decode(&path);
            for image in [&still[..], &video[6*64*48*3..]] {
                pixel(image, 0, 48, 24, 0);
                pixel(image, 0, 16, 24, 2);
                pixel(image, 0, 16, 4, if orbit == SwapOrbit::FullCircle { 2 } else { 1 });
            }
        }
    }

    #[test]
    fn panel_transitions_project_the_visible_faces_and_hinge_from_the_selected_edge() {
        use super::*;
        use crate::document::{clip, track, InterpolationMode, Keyframe, TrackKind, TransitionSide, TransitionStyle, TurnDirection::*};
        let dir = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("panel")).unwrap());
        let mut project = Project::sample();
        project.width = 80;
        project.height = 40;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.background_argb = 0xff00_ff00;
        let images = [(1, 0, 2, "255 0 0"), (2, 2, 10, "0 0 255")].into_iter().map(|(id, start, duration, color)| {
            let path = dir.0.join(format!("{id}.ppm"));
            fs::write(&path, format!("P3\n2 1\n255\n{color}\n{color}\n")).unwrap();
            let mut image = clip(id, color, start, duration, ClipKind::Image);
            image.source = Some(path.to_string_lossy().into_owned());
            image
        }).collect();
        let mut item = clip(3, "panel", 2, 8, ClipKind::Image);
        item.transition = Some(InterpolationMode::Linear);
        project.tracks = vec![track(1, "images", TrackKind::Mixed, images),
            track(2, "transition", TrackKind::Mixed, vec![item])];
        let still = dir.0.join("panel.png");
        let movie = dir.0.join("panel.mp4");
        let decode = |path: &Path| {
            let decoded = std::process::Command::new("ffmpeg").args(["-v","error","-i"]).arg(path)
                .args(["-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
            assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
            decoded.stdout
        };
        let check = |pixels: &[u8], x: usize, y: usize, channel: usize, expected: u8| {
            let pixel = &pixels[(80*y+x)*3..][..3];
            assert!(pixel[channel].abs_diff(expected) < 20, "({x},{y}) {pixel:?}, channel {channel} expected {expected}");
        };
        for (direction, a, b) in [
            (Left, (20,20), (60,20)), (Right, (60,20), (20,20)),
            (Up, (40,10), (40,30)), (Down, (40,30), (40,10)),
        ] {
            project.tracks[1].clips[0].transition_style = TransitionStyle::CubeRotation { direction, fov: 30., fit: 100., shadow: 100. };
            preview(&project, 0, 6, &still, false).unwrap();
            let pixels = decode(&still);
            check(&pixels, a.0, a.1, 0, 180);
            check(&pixels, b.0, b.1, 2, 180);
            for target in [TransitionSide::Before, TransitionSide::After] {
                project.tracks[1].clips[0].transition_style = TransitionStyle::GetUp { base: direction, target };
                preview(&project, 0, 6, &still, false).unwrap();
                let pixels = decode(&still);
                let moving = if target == TransitionSide::Before { 0 } else { 2 };
                check(&pixels, a.0, a.1, moving, 255);
                check(&pixels, b.0, b.1, 2-moving, 255);
            }
        }
        for style in [
            TransitionStyle::Flip { direction: Right, fov: 0., fit: 0., shadow: 100. },
            TransitionStyle::CubeRotation { direction: Left, fov: 0., fit: 0., shadow: 100. },
            TransitionStyle::GetUp { base: Down, target: TransitionSide::After },
        ] {
            let item = &mut project.tracks[1].clips[0];
            item.transition_style = style;
            item.transition = Some(InterpolationMode::SineInOut);
            let keys = |value| vec![Keyframe { frame: 6, value, interpolation: InterpolationMode::Linear }];
            if !matches!(style, TransitionStyle::GetUp { .. }) {
                item.transition_fov_keyframes = keys(30.);
                item.transition_fit_keyframes = keys(100.);
                item.transition_shadow_keyframes = keys(0.);
            } else {
                item.transition_fov_keyframes.clear();
                item.transition_fit_keyframes.clear();
                item.transition_shadow_keyframes.clear();
            }
            export(&project, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
                &AtomicBool::new(false), None, |_| {}).unwrap();
            let video = decode(&movie);
            let frame = |n: usize| &video[n*80*40*3..];
            check(frame(2), 40, 20, 0, 255);
            check(frame(10), 40, 20, 2, 255);
            preview(&project, 0, 6, &still, false).unwrap();
            for midpoint in [frame(6), &decode(&still)[..]] {
                match style {
                    TransitionStyle::Flip { .. } => {
                        check(frame(5), 40, 20, 0, 255);
                        check(midpoint, 40, 20, 2, 255);
                        check(midpoint, 12, 20, 1, 255);
                    }
                    TransitionStyle::CubeRotation { .. } => {
                        check(midpoint, 20, 20, 0, 255);
                        check(midpoint, 60, 20, 2, 255);
                    }
                    _ => {
                        check(midpoint, 40, 4, 0, 255);
                        check(midpoint, 40, 36, 2, 255);
                    }
                }
            }
        }
    }

    #[test]
    fn slice_transition_staggers_stripes_and_reverses_the_moving_layer() {
        use super::*;
        use crate::document::{clip, track, InterpolationMode, Keyframe, SliceDirection, SliceStart, TrackKind, TransitionSide, TransitionStyle};
        let dir = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("slice")).unwrap());
        let mut project = Project::sample();
        project.width = 80;
        project.height = 40;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        let images = [(1, 0, 2, "255 0 0"), (2, 2, 8, "0 0 255")].into_iter().map(|(id, start, duration, color)| {
            let path = dir.0.join(format!("{id}.ppm"));
            fs::write(&path, format!("P3\n2 1\n255\n{color}\n{color}\n")).unwrap();
            let mut image = clip(id, color, start, duration, ClipKind::Image);
            image.source = Some(path.to_string_lossy().into_owned());
            image
        }).collect();
        let mut transition = clip(3, "帯状スライド移動", 2, 8, ClipKind::Image);
        transition.transition = Some(InterpolationMode::Linear);
        project.tracks = vec![track(1, "images", TrackKind::Mixed, images),
            track(2, "transition", TrackKind::Mixed, vec![transition])];
        let still = dir.0.join("slice.png");
        let movie = dir.0.join("slice.mp4");
        let check = |path: &Path, y: usize, channels: [usize; 4]| {
            let decoded = std::process::Command::new("ffmpeg").args(["-v","error","-i"]).arg(path)
                .args(["-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
            assert_eq!(decoded.stdout.len(), 80*40*3);
            for (i, channel) in channels.into_iter().enumerate() {
                let pixel = &decoded.stdout[(80*y+10+i*20)*3..][..3];
                assert!(pixel[channel] > 220 && pixel[2-channel] < 35, "{path:?} stripe {i}, y {y}: {pixel:?}");
            }
        };
        for (start, expected) in [
            (SliceStart::Left, [2,2,0,0]), (SliceStart::Right, [0,0,2,2]),
            (SliceStart::Center, [0,2,2,0]), (SliceStart::Outside, [2,0,0,2]),
        ] {
            project.tracks[1].clips[0].transition_style = TransitionStyle::Slice {
                slices: 4., angle: 0., shift: 100., start, direction: SliceDirection::Down, target: TransitionSide::Before,
            };
            preview(&project, 0, 6, &still, false).unwrap();
            check(&still, 20, expected);
        }
        for target in [TransitionSide::Before, TransitionSide::After] {
            let item = &mut project.tracks[1].clips[0];
            item.transition_style = TransitionStyle::Slice {
                slices: 2., angle: -45., shift: 100., start: SliceStart::Left, direction: SliceDirection::Alternating, target,
            };
            let keys = |values: [f32; 3]| values.into_iter().enumerate().map(|(i, value)| Keyframe {
                frame: 2 + 4*i as u64, value, interpolation: InterpolationMode::Linear,
            }).collect();
            item.transition_angle_keyframes = keys([-45., 0., 45.]);
            item.transition_slices_keyframes = keys([2., 4., 6.]);
            item.transition_shift_keyframes = keys([100., 0., 100.]);
            preview(&project, 0, 6, &still, false).unwrap();
            export(&project, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
                &AtomicBool::new(false), Some(crate::export_range::FrameRange { start: 6, end: 7 }), |_| {}).unwrap();
            let moving = if target == TransitionSide::Before { 0 } else { 2 };
            let fixed = 2-moving;
            for path in [&still, &movie] {
                check(path, 7, [fixed, moving, fixed, moving]);
                check(path, 32, [moving, fixed, moving, fixed]);
            }
        }
    }

    #[test]
    fn transition_direction_samples_the_angle_at_the_absolute_frame() {
        use super::*;
        use crate::document::{clip, track, InterpolationMode, Keyframe, TrackKind, TransitionSide, TransitionStyle};
        let dir = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("transition-angle")).unwrap());
        let mut project = Project::sample();
        project.width = 64;
        project.height = 48;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        let images = [(1, 0, 3, "255 0 0"), (2, 3, 8, "0 0 255")].into_iter().map(|(id, start, length, color)| {
            let path = dir.0.join(format!("{id}.ppm"));
            fs::write(&path, format!("P3\n4 3\n255\n{}", format!("{color}\n").repeat(12))).unwrap();
            let mut image = clip(id, color, start, length, ClipKind::Image);
            image.source = Some(path.to_string_lossy().into_owned());
            image
        }).collect();
        let mut transition = clip(3, "angle", 3, 8, ClipKind::Image);
        transition.transition = Some(InterpolationMode::Linear);
        transition.transition_angle_keyframes = [(3, 0.), (11, 180.)].map(|(frame, value)| Keyframe {
            frame, value, interpolation: InterpolationMode::Linear
        }).into();
        project.tracks = vec![track(1, "images", TrackKind::Mixed, images),
            track(2, "transition", TrackKind::Mixed, vec![transition])];
        let target = TransitionSide::Before;
        for style in [TransitionStyle::Push { angle: 0. }, TransitionStyle::Slide { angle: 0., target },
            TransitionStyle::DoubleSlideDoor { angle: 0., target }, TransitionStyle::DoubleOpenDoor { angle: 0., target }] {
            project.tracks[1].clips[0].transition_style = style;
            let movie = dir.0.join("angle.mp4");
            let still = dir.0.join("angle.png");
            preview(&project, 0, 7, &still, false).unwrap();
            export(&project, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
                &AtomicBool::new(false), Some(crate::export_range::FrameRange { start: 7, end: 8 }), |_| {}).unwrap();
            for path in [&still, &movie] {
                let decoded = std::process::Command::new("ffmpeg").args(["-v","error","-i"]).arg(path)
                    .args(["-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
                assert_eq!(decoded.stdout.len(), 64*48*3);
                // At the halfway point the motion is vertical. A static 0° would
                // put blue at the bottom center (doors) or red at top right (slide).
                let sample = |x: usize, y: usize| &decoded.stdout[3*(y*64+x)..][..3];
                assert!(sample(31,44)[0] > 200, "{style:?} {path:?}: {:?}", sample(31,44));
                if matches!(style, TransitionStyle::Push { .. } | TransitionStyle::Slide { .. }) {
                    assert!(sample(52,6)[2] > 200, "{style:?} {path:?}: {:?}", sample(52,6));
                } else {
                    assert!(sample(5,24)[2] > 200, "{style:?} {path:?}: {:?}", sample(5,24));
                }
            }
        }
    }

    #[test]
    fn door_transitions_and_side_effects_stay_inside_their_frame_ranges() {
        use super::*;
        use crate::document::{clip, track, InterpolationMode, TrackKind, TransitionSide, TransitionStyle};
        use crate::export_range::FrameRange;
        let dir = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("door-range")).unwrap());
        let mut project = Project::sample();
        project.width = 32;
        project.height = 32;
        project.frame_rate_num = 4;
        project.frame_rate_den = 1;
        let images = [(1, 0, 2, "255 0 0"), (2, 2, 6, "0 0 255"), (3, 8, 6, "0 255 0")]
            .into_iter().map(|(id, start, length, color)| {
                let path = dir.0.join(format!("{id}.ppm"));
                fs::write(&path, format!("P3\n1 1\n255\n{color}\n")).unwrap();
                let mut image = clip(id, color, start, length, ClipKind::Image);
                image.source = Some(path.to_string_lossy().into_owned());
                image
            }).collect();
        let doors = [
            (4, 2, TransitionStyle::DoubleSlideDoor { angle: 0., target: TransitionSide::Before }),
            (5, 8, TransitionStyle::DoubleOpenDoor { angle: 0., target: TransitionSide::Before }),
        ].into_iter().map(|(id, start, style)| {
            let mut door = clip(id, "door", start, 4, ClipKind::Image);
            door.transition = Some(InterpolationMode::Linear);
            door.transition_style = style;
            door.transition_before_effects.push(ClipEffect::Invert);
            door.transition_after_effects.push(ClipEffect::Invert);
            door
        }).collect();
        project.tracks = vec![
            track(1, "images", TrackKind::Mixed, images),
            track(2, "doors", TrackKind::Mixed, doors),
        ];
        let movie = dir.0.join("range.mp4");
        let range = FrameRange { start: 1, end: 13 };
        export(&project, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
            &AtomicBool::new(false), Some(range), |_| {}).unwrap();
        let decode = |path: &Path| {
            let decoded = std::process::Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
            assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
            decoded.stdout
        };
        const STRIDE: usize = 32 * 32 * 3;
        let video = decode(&movie);
        assert_eq!(video.len(), range.len() as usize * STRIDE);
        // Before and at each exclusive end, neither side's inversion may leak into the image.
        for (frame, expected) in [
            (1, [255, 0, 0]), (2, [0, 255, 255]), (4, [255, 255, 0]), (6, [0, 0, 255]),
            (7, [0, 0, 255]), (8, [255, 255, 0]), (10, [255, 0, 255]), (12, [0, 255, 0]),
        ] {
            let png = dir.0.join(format!("{frame}.png"));
            preview(&project, 0, frame, &png, false).unwrap();
            let still = decode(&png);
            let offset = (frame - range.start) as usize * STRIDE;
            for image in [&still[..], &video[offset..offset + STRIDE]] {
                let pixel = &image[(16 * 32 + 16) * 3..][..3];
                let matches_expected = pixel.iter().zip(expected).all(|(&a, b)| a.abs_diff(b) < 20);
                let allowed_door_start = matches!(frame, 2 | 8)
                    && (pixel.iter().zip([0, 255, 255]).all(|(&a, b)| a.abs_diff(b) < 20)
                        || pixel.iter().zip([255, 255, 0]).all(|(&a, b)| a.abs_diff(b) < 20)
                        || pixel.iter().zip([255, 0, 255]).all(|(&a, b)| a.abs_diff(b) < 20));
                assert!(matches_expected || allowed_door_start, "frame {frame}: {pixel:?}");
            }
        }
    }

    #[test]
    fn reference_offset_and_end_match_between_preview_and_export() {
        use super::*;
        use crate::document::TrackKind;
        use std::process::Command;

        let directory = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("scene-test")).unwrap());
        let red = directory.0.join("red.ppm");
        let blue = directory.0.join("blue.ppm");
        fs::write(&red, b"P3\n1 1\n255\n255 0 0\n").unwrap();
        fs::write(&blue, b"P3\n1 1\n255\n0 0 255\n").unwrap();
        let mut root = Project::sample();
        root.width = 64;
        root.height = 64;
        root.frame_rate_num = 10;
        root.frame_rate_den = 1;
        root.tracks.truncate(1);
        let track = &mut root.tracks[0];
        track.kind = TrackKind::Video;
        track.clips.truncate(1);
        let base = &mut track.clips[0];
        base.kind = ClipKind::Image;
        base.source = Some(red.to_string_lossy().into_owned());
        base.start_frame = 0;
        base.duration_frames = 3;
        let mut child = root.clone();
        child.frame_rate_num = 20;
        child.background_argb = 0x8000_ff00;
        child.tracks[0].clips[0].scale = 50.0;
        child.tracks[0].clips[0].source = Some(blue.to_string_lossy().into_owned());
        let mut reference = root.tracks[0].clone();
        reference.id += 1;
        let clip = &mut reference.clips[0];
        clip.id += 1;
        clip.kind = ClipKind::Video;
        clip.source = None;
        clip.scene_ref = Some(1);
        clip.start_frame = 1;
        clip.source_start_frame = 1;
        clip.duration_frames = 4;
        clip.sound.volume = 50.0;
        clip.fade.out_seconds = 0.4; // The short child asset must not advance the parent fade.
        root.tracks.push(reference);
        root.additional_scenes.push(child);

        let output = directory.0.join("reference.mp4");
        export(&root, 0, &output, ExportSettings { video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32 },
            &AtomicBool::new(false), None, |_| {}).unwrap();
        let decode = |path: &Path| {
            let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
            assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
            decoded.stdout
        };
        let video = decode(&output);
        let frame_size = 64 * 64 * 3;
        assert_eq!(video.len(), 5 * frame_size, "the edit must not shorten when its source ends");
        for (frame, channel) in [(0, 0), (1, 2), (2, 0)] {
            let preview_path = directory.0.join(format!("check-{frame}.png"));
            preview(&root, 0, frame as u64, &preview_path, false).unwrap();
            let still = decode(&preview_path);
            let center = (32 * 64 + 32) * 3;
            for pixels in [&video[frame * frame_size..][..frame_size], &still] {
                let pixel = &pixels[center..][..3];
                assert!(pixel[channel] > 180 && pixel[2 - channel] < 50, "frame {frame}: {pixel:?}");
                let edge = &pixels[..3];
                if frame == 1 {
                    assert!((95..165).contains(&edge[0]) && (95..165).contains(&edge[1]) && edge[2] < 35,
                        "semi-transparent green over red: {edge:?}");
                } else {
                    assert!(edge[0] > 180 && edge[1] < 50 && edge[2] < 50, "frame {frame} red edge: {edge:?}");
                }
            }
        }
        assert!(video[3 * frame_size..].iter().all(|&channel| channel < 20), "the reference must not loop");
        root.tracks[1].clips[0].playback.looped = true;
        root.tracks[1].clips[0].fade = Default::default();
        let movie = directory.0.join("loop.mp4");
        export(&root, 0, &movie, ExportSettings { video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32 },
            &AtomicBool::new(false), None, |_| {}).unwrap();
        let video = decode(&movie);
        for frame in [0, 1, 3, 4] {
            let still = directory.0.join(format!("loop-{frame}.png"));
            snapshot(&root, 0, frame as u64, &still, true).unwrap();
            let center = (32*64 + 32)*3;
            let rgb = if frame == 0 { 0 } else { 2 };
            assert!(decode(&still)[center+rgb] > 180 && video[frame*frame_size+center+rgb] > 180);
        }
    }

    #[test]
    fn scene_speed_samples_source_offset_before_rate_and_loops_at_child_end() {
        use super::*;
        use crate::document::{clip, track, TrackKind};
        let directory = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("scene-rate")).unwrap());
        let mut root = Project::sample();
        root.width = 32;
        root.height = 32;
        root.frame_rate_num = 10;
        root.frame_rate_den = 1;
        root.background_argb = 0xff000000;
        let mut child = root.clone();
        child.frame_rate_num = 15;
        let colors = ["255 0 0", "0 255 0", "0 0 255"];
        let frames = (0..6).map(|i| {
            let path = directory.0.join(format!("{i}.ppm"));
            fs::write(&path, format!("P3\n1 1\n255\n{}\n", colors[i as usize % 3])).unwrap();
            let mut image = clip(i + 1, "color", i, 1, ClipKind::Image);
            image.source = Some(path.to_string_lossy().into_owned());
            image
        }).collect();
        child.tracks = vec![track(1, "colors", TrackKind::Video, frames)];
        root.additional_scenes.push(child);
        let mut reference = clip(1, "child", 1, 8, ClipKind::Video);
        reference.scene_ref = Some(1);
        reference.source_start_frame = 1;
        root.tracks = vec![track(1, "reference", TrackKind::Video, vec![reference])];
        let decode = |path: &Path| {
            let decoded = std::process::Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
            assert!(decoded.status.success());
            decoded.stdout.chunks_exact(32 * 32 * 3).map(|frame| {
                frame[..3].iter().position(|&x| x > 180).unwrap_or(3)
            }).collect::<Vec<_>>()
        };
        for (percent, looped, offset, expected) in [
            (0., false, 1, [3, 1, 1, 1, 1, 1, 1, 1, 1]),
            (0., true, 5, [3, 1, 1, 1, 1, 1, 1, 1, 1]),
            (50., false, 1, [3, 1, 2, 0, 0, 1, 2, 3, 3]),
            (150., true, 1, [3, 1, 0, 0, 2, 1, 0, 0, 2]),
            (-50., false, 1, [3, 1, 0, 2, 2, 1, 0, 3, 3]),
            (-100., false, 0, [3, 2, 1, 2, 1, 3, 3, 3, 3]),
            (-150., true, 5, [3, 1, 2, 0, 0, 1, 2, 0, 0]),
            (-100., true, 0, [3, 0, 1, 0, 1, 0, 1, 0, 1]),
        ] {
            root.tracks[0].clips[0].source_start_frame = offset;
            let playback = &mut root.tracks[0].clips[0].playback;
            playback.percent = percent;
            playback.looped = looped;
            let path = directory.0.join(format!("{percent}-{offset}.mp4"));
            export(&root, 0, &path, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
                &AtomicBool::new(false), None, |_| {}).unwrap();
            assert_eq!(decode(&path), expected, "speed={percent}");
            for frame in [1, 3, 7] {
                let still = directory.0.join(format!("{percent}-{offset}-{frame}.png"));
                preview(&root, 0, frame, &still, false).unwrap();
                assert_eq!(decode(&still), [expected[frame as usize]]);
            }
        }
        let reference = &mut root.tracks[0].clips[0];
        reference.source_start_frame = 0;
        reference.playback = Default::default();
        reference.speed_keyframes = [(1, 100.), (4, 0.), (6, -100.)].into_iter().map(|(frame, value)| {
            crate::document::Keyframe { frame, value, interpolation: crate::document::InterpolationMode::Step }
        }).collect();
        let path = directory.0.join("speed-change.mp4");
        export(&root, 0, &path, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
            &AtomicBool::new(false), None, |_| {}).unwrap();
        let expected = [3, 0, 1, 0, 1, 1, 1, 0, 1];
        assert_eq!(decode(&path), expected);
        for frame in [0, 2, 5, 7] {
            let still = directory.0.join(format!("change-{frame}.png"));
            preview(&root, 0, frame, &still, false).unwrap();
            assert_eq!(decode(&still), [expected[frame as usize]]);
        }
        let reference = &mut root.tracks[0].clips[0];
        reference.source_start_frame = 5;
        reference.speed_keyframes = [(1, 100.), (2, -100.)].into_iter().map(|(frame, value)| {
            crate::document::Keyframe { frame, value, interpolation: crate::document::InterpolationMode::Step }
        }).collect();
        let path = directory.0.join("speed-reentry.mp4");
        export(&root, 0, &path, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
            &AtomicBool::new(false), None, |_| {}).unwrap();
        let expected = [3, 3, 3, 3, 3, 1, 0, 1, 0];
        assert_eq!(decode(&path), expected, "animated scene reference must render again after leaving its source");
        for frame in [1, 2, 3, 4, 5] {
            let still = directory.0.join(format!("reentry-{frame}.png"));
            preview(&root, 0, frame, &still, false).unwrap();
            assert_eq!(decode(&still), [expected[frame as usize]], "preview frame {frame}");
        }
    }

    #[test]
    fn snapshots_keep_full_size_and_alpha_and_never_replace_existing_files() {
        use super::*;
        use std::process::Command;

        let directory = TemporaryDirectory(create_temp_directory(&std::env::temp_dir().join("snapshot-test")).unwrap());
        let mut project = Project::sample();
        project.tracks.clear();
        project.width = 1281;
        project.height = 17;
        project.background_argb = 0x80ff_0000;
        let output = directory.0.join("alpha.png");
        snapshot(&project, 0, 0, &output, true).unwrap();
        let decode = |path: &Path| {
            let raw = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]).output().unwrap();
            assert!(raw.status.success(), "{}", String::from_utf8_lossy(&raw.stderr));
            raw.stdout
        };
        let bytes = fs::read(&output).unwrap();
        assert!(snapshot(&project, 0, 0, &output, false).is_err());
        assert_eq!(fs::read(&output).unwrap(), bytes);
        let raw = decode(&output);
        assert_eq!(raw.len(), 1281 * 17 * 4);
        assert_eq!(&raw[..4], &[255, 0, 0, 128]);
        let opaque = directory.0.join("opaque.png");
        snapshot(&project, 0, 0, &opaque, false).unwrap();
        let raw = decode(&opaque);
        assert_eq!(raw.len(), 1281 * 17 * 4);
        assert_eq!(&raw[..4], &[128, 0, 0, 255]);
        let jpeg = directory.0.join("opaque.JPEG");
        assert!(snapshot(&project, 0, 0, &jpeg, true).is_err());
        assert!(!jpeg.exists());
        snapshot(&project, 0, 0, &jpeg, false).unwrap();
        let bytes = fs::read(&jpeg).unwrap();
        assert_eq!(&bytes[..2], &[0xff, 0xd8]);
        let raw = decode(&jpeg);
        assert_eq!(raw.len(), 1281 * 17 * 4);
        assert!(raw[0].abs_diff(128) <= 3 && raw[1] <= 3 && raw[2] <= 3);
        assert_eq!(raw[3], 255);
        assert!(snapshot(&project, 0, 0, &jpeg, false).is_err());
        assert_eq!(fs::read(&jpeg).unwrap(), bytes);
    }
}
