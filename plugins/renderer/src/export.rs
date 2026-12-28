mod mosaic;
mod reverse;
mod retime;
mod typewriter;
mod divided;
mod stills;
pub use stills::{background_source, caption_span};
mod matte;
mod windows;
mod profile;
use windows::Pass;
use crate::export_range::FrameRange;
use crate::audio::{MIX_RATE, append_clip_effects};
use crate::clipping::Mask;
use crate::document::LayerItem;
use crate::document::{Clip, ClipEffect, ClipKind, Project, Shape, ShapeKind, TextAlign, TextStyle, TransformProperty};
use unicode_segmentation::UnicodeSegmentation;
use std::{
    fs,
    io::{BufRead, BufReader},
    fmt::Write as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

// Framesync needs a transparent frame at EOF; otherwise it holds the last picture.
const RETIME_VIDEO_EOF: &str = "format=rgba,tpad=stop_mode=add:stop=1:color=black@0,settb=AVTB";

#[derive(Debug)]
pub struct TemporaryAssets(pub PathBuf);

#[derive(Clone, Copy)]
pub struct ExportSettings {
    pub video_bitrate_kbps: u32,
    pub audio_bitrate_kbps: u32,
}

impl ExportSettings {
    pub fn validate(self) -> Result<(), String> {
        if !(1_000..=100_000).contains(&self.video_bitrate_kbps)
            || !(32..=512).contains(&self.audio_bitrate_kbps)
        {
            return Err("Export bitrate is outside its supported range".into());
        }
        Ok(())
    }
}

impl TemporaryAssets {
    pub fn create(output: &Path) -> Result<Self, String> {
        if let Some(parent) = output.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|error| format!("Could not create output folder: {error}"))?;
        }
        let directory = temporary_assets_path(output);
        fs::create_dir(&directory).map_err(|error| format!("Could not create render assets folder: {error}"))?;
        Ok(Self(directory))
    }
}

impl Drop for TemporaryAssets {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub const EXPORT_CANCELLED: &str = "Export cancelled";

pub fn export_scene_wav(
    project: &Project,
    scene: usize,
    output: &Path,
    cancel: &AtomicBool,
    range: Option<crate::export_range::FrameRange>,
    progress: impl FnMut(u64),
) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(EXPORT_CANCELLED.into());
    }
    if !output.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("wav")) {
        return Err("Choose a .wav destination".into());
    }
    project.validate()?;
    let timeline = project.scene(scene).ok_or_else(|| format!("Scene index {scene} is out of range"))?;
    let range = range.map(|range| range.validate(crate::export_range::scene_frames(timeline))).transpose()?;
    let (command, _guard) = crate::audio::wav_command(project, scene, range)?.into_parts();
    let num = u128::from(timeline.frame_rate_num);
    let den = u128::from(timeline.frame_rate_den) * 1_000_000;
    let assets = TemporaryAssets::create(output)?;
    run_export(command, &assets.0.join("output.wav"), output, cancel, move |line| {
        let time: u64 = line.strip_prefix("out_time_us=")?.parse().ok()?;
        let offset = range.map_or(0, |range| range.start);
        u64::try_from(u128::from(time) * num / den + u128::from(offset)).ok()
    }, progress)
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn export_project(
    project: &Project,
    output: &Path,
    settings: ExportSettings,
) -> Result<(), String> {
    export_project_controlled(project, output, settings, &AtomicBool::new(false), |_| {})
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn export_project_controlled(
    project: &Project,
    output: &Path,
    settings: ExportSettings,
    cancel: &AtomicBool,
    progress: impl FnMut(u64),
) -> Result<(), String> {
    crate::scene_render::export(project, 0, output, settings, cancel, None, progress)
}

pub(super) fn export_transition_project_until(
    project: &Project,
    output: &Path,
    settings: ExportSettings,
    cancel: &AtomicBool,
    min_frames: u64,
    preserve_alpha: bool,
    scene_timing: &std::collections::HashMap<u64, crate::scene_render::SceneTiming>,
    range: Option<FrameRange>,
    mut progress: impl FnMut(u64),
) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(EXPORT_CANCELLED.into());
    }
    let resolved = crate::portrait_timeline::resolve(project)?;
    let project = resolved.as_ref();
    validate_timer_rendering(project)?;
    settings.validate()?;
    let original_duration = |clip: &Clip| scene_timing.get(&clip.id).map_or(clip.duration_frames, |t| t.duration);
    let end_frame = project.tracks.iter().flat_map(|track| &track.clips)
        .map(|clip| clip.start_frame.saturating_add(clip.duration_frames))
        .max()
        .unwrap_or(project.frame_rate_num as u64)
        .max(min_frames);
    let range = range.map(|range| range.validate(end_frame)).transpose()?;
    let start_frame = range.map_or(0, |range| range.start);
    let output_end_frame = range.map_or(end_frame, |range| range.end);
    let mut clips: Vec<_> = project
        .tracks
        .iter()
        .filter(|track| track.visible)
        .flat_map(|track| track.clips.iter().map(move |clip| (track, clip)))
        .filter(|(_, clip)| !clip.hidden && !crate::meshes::control(clip) && range.is_none_or(|r| r.intersects(clip.start_frame, original_duration(clip))))
        .collect();
    let assets = TemporaryAssets::create(output)?;
    let assets_dir = &assets.0;
    let _total = profile::Timer::start("timeline");
    let runs = {
        let _timer = profile::Timer::start("prepare_poses");
        stills::coalesce(&mut clips, project, assets_dir, cancel)?
    };
    for (_, clip) in &mut clips {
        if let Some(run) = runs.get(&clip.id) { *clip = &run.clip; }
    }
    clips.sort_by(|(_, left), (_, right)| draw_order(left, right));
    let encoder = crate::hardware::selected();
    let parts = windows::plan(&clips, FrameRange { start: start_frame, end: output_end_frame });
    if parts.is_empty() {
        return crate::hardware::with_encoder(encoder, || export_graph(project, output, settings, cancel, preserve_alpha, scene_timing, range, end_frame,
            clips, &runs, Pass::Direct, &mut progress));
    }
    let pixels = u64::from(project.width.next_multiple_of(2)) * u64::from(project.height.next_multiple_of(2));
    let lookahead = (!preserve_alpha && pixels <= 1280 * 720).then_some(pixels * 3 / 2);
    windows::render(&parts, range, output, assets_dir, cancel, lookahead, progress, |range, pass, dest, progress| {
        let selected = clips.iter().copied().filter(|(track, clip)| match pass {
            Pass::Direct => unreachable!(),
            Pass::Encode(_) => !track.muted && matches!(clip.kind, ClipKind::Audio | ClipKind::Video),
            Pass::Pictures(_) => !matches!(clip.kind, ClipKind::Audio),
        }).collect();
        crate::hardware::with_encoder(encoder, || export_graph(project, dest, settings, cancel, preserve_alpha, scene_timing, range, end_frame,
            selected, &runs, pass, progress))
    })
}

fn export_graph(
    project: &Project, output: &Path, settings: ExportSettings, cancel: &AtomicBool, preserve_alpha: bool,
    scene_timing: &std::collections::HashMap<u64, crate::scene_render::SceneTiming>,
    range: Option<FrameRange>, end_frame: u64,
    mut clips: Vec<(&crate::document::Track, &Clip)>,
    runs: &std::collections::HashMap<u64, stills::Run>, pass: Pass, progress: &mut dyn FnMut(u64),
) -> Result<(), String> {
    let preparation = profile::Timer::start("prepare_graph");
    let original_duration = |clip: &Clip| scene_timing.get(&clip.id).map_or(clip.duration_frames, |t| t.duration);
    let start_frame = range.map_or(0, |r| r.start);
    let output_end_frame = range.map_or(end_frame, |r| r.end);
    let assets = TemporaryAssets::create(output)?;
    let assets_dir = &assets.0;
    let viewport = [project.width, project.height];
    let [cw, ch] = capture_canvas(viewport, clips.iter().map(|(_, c)| *c))?;
    let composite_alpha = preserve_alpha || clips.iter().any(|(_, clip)| clip.blend.removes_alpha() || clip.layer_item.is_some() || clip.transition.is_some());
    let fps = format!("{}/{}", project.frame_rate_num, project.frame_rate_den);
    let duration = seconds(output_end_frame - start_frame, project);
    let last_clipped = clips.iter().rposition(|(_, clip)| {
        clip.depth.projection().is_some()
            && (clip.clipping || clip.matte.is_some()) && matches!(clip.kind, ClipKind::Image | ClipKind::Video | ClipKind::Text)
    });
    // Ordinary overlays use absolute PTS but count frames from the first output.
    // Captures, masks and transitions also have independent full-scene clocks.
    let origin = if clips.iter().any(|(_, c)| c.clipping || c.matte.is_some() || !c.blend.is_normal()
        || c.layer_item.is_some() || c.transition.is_some() || c.timer.is_some()) {
        0
    } else { start_frame };
    let temporary_output = assets_dir.join("output").with_extension(
        output.extension().unwrap_or_else(|| std::ffi::OsStr::new("mp4")),
    );

    let mut command = Command::new("ffmpeg");
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]);
    let background = background_color(project.background_argb, preserve_alpha);
    let alpha_format = if preserve_alpha { ",format=rgba" } else { "" };
    let raw_format = if preserve_alpha { "bgra" } else { "yuv420p" };
    let encoding = matches!(pass, Pass::Encode(_));
    let pictures = matches!(pass, Pass::Pictures(_));
    let mut pipe = None;
    if let Pass::Encode(reader) = pass {
        command.stdin(reader).args(["-f", "rawvideo", "-pixel_format", raw_format, "-video_size",
            &format!("{}x{}", project.width.next_multiple_of(2), project.height.next_multiple_of(2)),
            "-framerate", &fps, "-i", "pipe:0"]);
    } else {
        if let Pass::Pictures(writer) = pass { pipe = Some(writer); }
        command.args(["-f", "lavfi", "-i", &format!(
            "color=c={background}:s={}x{}:r={}:d={:.6}{alpha_format}",
            project.width, project.height, fps, seconds(output_end_frame - origin, project)
        )]);
    }

    // A silent, unretimed stream can seek independently of the audio mixer.
    // Keep the preceding keyframe: a slow/VFR source may hold it across the cut.
    let video_seek = |clip: &Clip, stream: Option<usize>| {
        if stream.is_none() && matches!(clip.kind, ClipKind::Video) && clip.source_start_frame == 0
            && !clip.playback.looped && clip.playback.percent == 100. && !crate::speed::animated(clip) {
            seconds(origin.saturating_sub(clip.start_frame), project).floor()
        } else { 0. }
    };
    let inactive = |c: &Clip| pictures && !range.unwrap().intersects(c.start_frame, original_duration(c));
    // A cut changes the selected stream and offset, not the source metadata.
    let mut durations = std::collections::HashMap::new();
    let mut audio_streams = std::collections::HashMap::new();
    let multiple_videos = clips.iter().filter(|(_, c)| matches!(c.kind, ClipKind::Video) && !inactive(c)).nth(1).is_some();
    let mut inputs = Vec::new();
    let mut plugin_inputs = std::collections::HashMap::new();
    let mut input_count = 0;
    let mut pam_budget = 32 * 1024 * 1024;
    for (clip_index, (track, clip)) in clips.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) { return Err(EXPORT_CANCELLED.into()); }
        if inactive(clip) { continue; }
        if matches!(clip.kind, ClipKind::Text)
            || ((track.muted || clip.playback.percent == 0.) && matches!(clip.kind, ClipKind::Audio))
        {
            continue;
        }
        if clip.voice.is_some() && clip.source.is_none() {
            return Err(format!("音声がありません。再生成してください: {}", clip.name));
        }
        let animated_shape = shape_video_needed(clip);
        let shape_path = if let Some(source) = clip.source.as_deref().filter(|source| crate::svg_shape::is_source(source)) {
            let path = assets_dir.join(format!("shape-{clip_index}.pam"));
            crate::svg_shape::write(source, &path)?;
            Some(path)
        } else if let Some(shape) = layer_shape(clip, project, clip.start_frame) {
            let mut path = assets_dir.join(format!("shape-{clip_index}.pam"));
            if animated_shape {
                let _timer = profile::Timer::start("prepare_shape_video");
                shape_video(clip, project, origin..output_end_frame, &fps, &mut path, cancel, &mut pam_budget)?;
            } else {
                crate::shape_raster::write(clip, shape, clip.start_frame, 0., &path)?;
            }
            Some(path)
        } else {
            None
        };
        let source = shape_path.as_deref().or_else(|| {
            clip.source
                .as_deref()
                .filter(|source| !source.is_empty())
                .map(Path::new)
        });
        let Some(source) = source else {
            continue;
        };
        if shape_path.is_none() && !source.is_file() {
            return Err(format!("Media file is missing: {}", source.display()));
        }
        if shape_path.is_none()
            && !clip.playback.looped
            && clip.source_start_frame > 0
            && !crate::speed::animated(clip)
            && matches!(clip.kind, ClipKind::Audio | ClipKind::Video)
            && durations.entry(&clip.source).or_insert_with(|| crate::media_audio::duration(source).ok())
                .is_some_and(|duration| seconds(clip.source_start_frame, project) >= duration)
        {
            continue;
        }
        let stream = if pictures || track.muted || clip.playback.percent == 0. {
            None
        } else {
            match clip.kind {
                ClipKind::Audio if clip.audio_track_index <= 1 => Some(0),
                ClipKind::Video | ClipKind::Audio => {
                    let count = match audio_streams.entry(&clip.source) {
                        std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                        std::collections::hash_map::Entry::Vacant(entry) =>
                            *entry.insert(crate::media_audio::audio_stream_count(source)?),
                    };
                    let stream = crate::media_audio::stream_ordinal(count, clip.audio_track_index);
                    if stream.is_none() && matches!(clip.kind, ClipKind::Audio) {
                        return Err(format!("No audio stream in {}", source.display()));
                    }
                    stream
                }
                _ => None,
            }
        };
        if encoding && stream.is_none() { continue; }
        if !encoding && clip.plugin_effect.as_ref().is_some_and(|effect| effect.has_enabled()) {
            let effect_start = clip.start_frame.max(start_frame);
            let effect_end = clip.start_frame.saturating_add(original_duration(clip)).min(output_end_frame);
            if effect_start < effect_end {
                let rendered = crate::render_effect(
                    clip, project, assets_dir, effect_start - clip.start_frame, effect_end - effect_start,
                    false, cancel, true,
                )?.ok_or_else(|| format!("Could not render plugin effect for {}", clip.name))?;
                command.arg("-i").arg(rendered);
                input_count += 1;
                plugin_inputs.insert(clip.id, input_count);
                // Only a video with audible sound needs the original file as a second input.
                if stream.is_none() {
                    inputs.push((input_count, *clip, None, track.volume, track.audio, None));
                    continue;
                }
            }
        }
        let mut loop_offset = None;
        let reversed;
        let manifest;
        let mut input_path = source;
        let animation;
        let mut retimed_path = None;
        if matches!(clip.kind, ClipKind::Video) && crate::speed::animated(clip) {
            retimed_path = Some(retime::prepare(source, clip, project, origin..output_end_frame, assets_dir, cancel, scene_timing.get(&clip.id))?);
            input_path = retimed_path.as_deref().expect("retimed path");
            command.args(["-f", "concat"]);
        }
        match clip.kind {
            ClipKind::Video if retimed_path.is_some() => {}
            ClipKind::Video if scene_timing.contains_key(&clip.id) && clip.playback.percent >= 0. && clip.playback.percent != 100. => {
                if clip.playback.looped && clip.playback.percent != 0. { command.args(["-stream_loop", "-1"]); }
            }
            ClipKind::Video if clip.playback.percent < 0. => {
                reversed = reverse::prepare(source, clip, project, origin..output_end_frame, assets_dir, cancel, scene_timing.get(&clip.id))?;
                input_path = &reversed;
                if stream.is_some() {
                    command.arg("-i").arg(source);
                    input_count += 1;
                }
                command.args(["-f", "concat"]);
            }
            ClipKind::Audio if clip.playback.percent < 0. => {}
            ClipKind::Image if animated_shape => {
                if input_path.extension().is_some_and(|s| s == "pam") {
                    command.args(["-f", "image2pipe", "-framerate", &fps, "-c:v", "pam", "-threads", "1"]);
                }
            }
            ClipKind::Image if runs.contains_key(&clip.id) => {
                manifest = runs[&clip.id].manifest(project, origin..output_end_frame, assets_dir)?;
                input_path = &manifest;
                command.args(["-f", "concat", "-safe", "0", "-protocol_whitelist", "file", "-threads", "1"]);
            }
            ClipKind::Image => {
                animation = crate::portrait::animation_input(&mut command, source, assets_dir, clip_index)?;
                if let Some(path) = &animation {
                    input_path = path;
                    loop_offset = Some(0.);
                } else {
                    if clip.transition.is_some() || clip.layer_item.is_some() {
                        command.args(["-loop", "1", "-t", &format!("{:.6}", seconds(clip.duration_frames, project))]);
                    }
                    command.args(["-threads", "1", "-framerate", &fps]);
                }
            }
            ClipKind::Video if clip.playback.percent == 0. => {
                let mut target = seconds(clip.source_start_frame, project);
                if clip.playback.looped { target = crate::media_audio::loop_seek(source, target)?; }
                let seek = (target - 2.).max(0.);
                seek_input_seconds(&mut command, seek);
                command.arg("-noaccurate_seek");
                loop_offset = Some(target - seek);
            }
            ClipKind::Video | ClipKind::Audio => {
                if clip.playback.looped {
                    command.args(["-stream_loop", "-1"]);
                    loop_offset = Some(crate::media_audio::loop_seek(source, seconds(clip.source_start_frame, project))?);
                } else if video_seek(clip, stream) > 0. {
                    seek_input_seconds(&mut command, video_seek(clip, stream));
                    command.arg("-noaccurate_seek");
                } else {
                    seek_input(&mut command, project, clip.source_start_frame);
                }
            }
            ClipKind::Text => unreachable!(),
        }
        // Each input otherwise reserves a full decoder pool, even for a cut
        // only a few frames long. Leave a single video free to use all cores.
        if multiple_videos && matches!(clip.kind, ClipKind::Video) { command.args(["-threads", "2"]); }
        command.arg("-i").arg(input_path);
        input_count += 1;
        inputs.push((input_count, *clip, stream, track.volume, track.audio, loop_offset));
        if let Some(path) = &clip.transition_rule_file {
            command.args(["-protocol_whitelist", "file,pipe", "-i"]).arg(path);
            input_count += 1;
        }
    }

    if encoding { clips.clear(); }
    let mut filters = Vec::new();
    let mut video_label = "base".to_owned();
    let precise_pts = if !encoding && inputs.iter().any(|(_, clip, _, _, _, _)| matches!(clip.kind, ClipKind::Video)) {
        ",settb=AVTB"
    } else { "" };
    let span = FrameRange { start: origin, end: output_end_frame };
    let continuous = |c: &Clip| c.plugin_effect.as_ref().is_some_and(|effect| effect.has_enabled())
        || matches!(c.kind, ClipKind::Video) || runs.contains_key(&c.id)
        || c.source.is_some() && inputs.iter().any(|(_,input,_,_,_,offset)| input.id == c.id && offset.is_some());
    let sparse = windows::sparse(&clips, span, continuous, None);
    // Keep cheap pose/position changes out of the expensive static background.
    // The second clock includes all background events as well as the foreground.
    let foreground = if sparse.as_ref().is_none_or(|(stop, _)| *stop < clips.len()) {
        windows::sparse(&clips, span, continuous, Some(runs))
            .filter(|(stop, _)| sparse.as_ref().is_none_or(|(first, _)| stop > first))
    } else { None };
    let first = sparse.as_ref().or(foreground.as_ref());
    let last = foreground.as_ref().or(first);
    let select = first.map_or_else(String::new, |(_, expr)| format!("select='{expr}',"));
    // The rawvideo pipe carries pixels and timestamps, but no aspect metadata.
    let aspect = if encoding { "setsar=1," } else { "" };
    filters.push(format!("[0:v]{aspect}{select}setpts=PTS-STARTPTS+{origin}{precise_pts}[base]"));
    let restore = |filters: &mut Vec<String>, label: &mut String, index| {
        if first.is_some_and(|(stop,_)| *stop == index) || last.is_some_and(|(stop,_)| *stop == index) {
            let next = last.filter(|(stop,_)| *stop > index)
                .map_or_else(String::new, |(_,expr)| format!(",select='{expr}'"));
            filters.push(format!("[{label}]fps=fps={fps}:round=near:eof_action=pass{precise_pts}{next}[restored{index}]"));
            *label = format!("restored{index}");
        }
    };
    if [cw, ch] != viewport {
        filters.push(format!("[base]format=rgba,pad={cw}:{ch}:(ow-iw)/2:(oh-ih)/2:color=black@0[expanded]"));
        video_label = "expanded".into();
    }
    let mut mask = Mask::new(cw, ch, &fps, seconds(output_end_frame, project));
    matte::prepare(project, clips.iter().map(|(_, c)| *c), matte::Sample::Movie(output_end_frame, settings, cancel, scene_timing),
        assets_dir, &mut command, input_count, &mut mask)?;
    let mut media = inputs.iter().filter(|(_, clip, _, _, _, _)| !matches!(clip.kind, ClipKind::Audio)).peekable();
    let mut skipped_format = None;
    let mut next_caption = 0;
    for (index, (_, clip)) in clips.iter().enumerate() {
        let original = *clip;
        restore(&mut filters, &mut video_label, index);
        if index < next_caption { continue; }
        if inactive(original) {
            // An overlay disabled by its time gate still negotiates a pixel
            // format. Keep RGB ↔ 4:2:0 boundaries (chroma rounding is lossy),
            // but don't open the input or allocate its plane and filter stack.
            if export_projection(original).is_none() { continue; }
            let rgb = composite_alpha || matches!(original.kind, ClipKind::Text)
                || !original.scale_keyframes.is_empty()
                || !original.effects.is_empty() && effect_chain(&original.effects, 1., original, project, None, assets_dir)?.1;
            if skipped_format != Some(rgb) {
                let format = if rgb { "rgba" } else { "yuv420p|yuva420p" };
                filters.push(format!("[{video_label}]format={format}[color{index}]"));
                video_label = format!("color{index}");
                skipped_format = Some(rgb);
            }
            continue;
        }
        skipped_format = None;
        let sparse_clock = last.is_some_and(|(stop, _)| index < *stop).then_some(fps.as_str());
        let remaining = crate::standard::remaining_draw(original);
        let clip = remaining.as_ref();
        let input = media.next_if(|(_, input_clip, ..)| input_clip.id == clip.id);
        if let Some(item) = &clip.layer_item {
            apply_capture(&mut filters, &mut video_label, original, item, project, index,
                input.map(|i| i.0), None, project.width, project.height, RenderUsage::Export, assets_dir)?;
            continue;
        }
        if let Some(&(input_index, _, stream, _, _, loop_offset)) = input {
            if original.transition.is_some() {
                video_label = render_transition(&mut filters, &video_label, input_index, original, project,
                    None, RenderUsage::Export, [cw, ch], 1., &fps, seconds(output_end_frame, project), assets_dir)?;
                continue;
            }
            let Some(projection) = export_projection(clip) else { continue };
            let start_frame = clip.start_frame;
            let start = seconds(start_frame, project);
            let media_label = format!("media{index}");
            let output_label = format!("video{index}");
            let scale_percent = value_expression(clip, TransformProperty::Scale, project, "t");
            let visible = visual_enable(clip, &scale_percent, origin, sparse_clock);
            let bounded = needs_viewport_zoom(clip, projection, project);
            let animate_scale = !clip.scale_keyframes.is_empty();
            let scale_expr = if bounded { "100".to_string() }
                else if animate_scale { (100.0 * projection).to_string() }
                else { format!("({scale_percent})*{projection:.9}") };
            let rotation_expr = value_expression(clip, TransformProperty::Rotation, project, "t");
            let (effects, resized, draw) = effect_chain(&original.effects, 1., original, project, None, assets_dir)?;
            let scale_filter = if resized || (clip.native_image_size && clip.shape.is_none()) {
                effect_scale(clip, project, &format!("({scale_expr})/100"))
            } else if animated_dimensions(clip) {
                native_image_scale(&format!("({scale_expr})/100"))
            } else if let Some(shape) = clip.geometry_at(clip.start_frame) {
                let (width, height) = shape_size(clip, shape, project, clip.start_frame);
                format!(
                    "scale=w='max(1,ceil({:.4}*({scale_expr})/100))':h='max(1,ceil({:.4}*({scale_expr})/100))':eval=frame",
                    width, height
                )
            } else {
                fitted_scale(project, &scale_expr)
            };
            let (alpha, animated_alpha) = visual_alpha(clip, project, original_duration(clip), "T");
            let alpha_filter = plane_alpha(clip.id, &alpha, animated_alpha);
            let rotate_filter = if clip.rotation != 0.0 || !clip.rotation_keyframes.is_empty() {
                rotation_filter(rotation_expr, !clip.rotation_keyframes.is_empty())
            } else {
                String::new()
            };
            let flip = if clip.flip_horizontal { "hflip," } else { "" };
            let rate = clip.playback.rate();
            let scene = scene_timing.get(&clip.id).filter(|_| clip.playback.percent >= 0. && rate != 1.);
            let still = matches!(clip.kind, ClipKind::Image) && loop_offset.is_none()
                && !shape_video_needed(clip) && !runs.contains_key(&clip.id)
                && !plugin_inputs.contains_key(&clip.id);
            let first_sample = start_frame.max(origin);
            let mut media_source = if let Some(&effect_input) = plugin_inputs.get(&clip.id) {
                format!("[{effect_input}:v]settb={}/{},setpts=N+{}", project.frame_rate_den,
                    project.frame_rate_num, clip.start_frame.max(start_frame))
            } else if runs.contains_key(&clip.id) {
                format!("[{input_index}:v]settb={}/{},setpts=PTS-STARTPTS+{first_sample}",
                    project.frame_rate_den, project.frame_rate_num)
            } else if matches!(clip.kind, ClipKind::Image) && loop_offset.is_some() {
                animated_image_source(input_index, clip, project, None)
            } else if crate::speed::animated(clip) {
                format!("[{input_index}:v]settb={}/{},setpts=N+{first_sample},{RETIME_VIDEO_EOF}",
                    project.frame_rate_den, project.frame_rate_num)
            } else if let Some(child) = scene {
                // The intermediate MKV has millisecond timestamps. Count decoded frames
                // instead so source offsets and loop boundaries don't drift across rates.
                let step = f64::from(child.fps_den) * f64::from(project.frame_rate_num)
                    / (f64::from(child.fps_num) * f64::from(project.frame_rate_den));
                let offset = if clip.playback.looped {
                    (clip.source_start_frame as f64).rem_euclid(child.frames as f64 * step)
                } else { clip.source_start_frame as f64 };
                if rate == 0. {
                    let frame = (offset / step + 1e-9).floor() as u64;
                    format!("[{input_index}:v]trim=start_frame={frame}:end_frame={},tpad=stop_mode=clone:stop={},\
                        settb={}/{},setpts=N+{start_frame}", frame + 1, clip.duration_frames - 1,
                        project.frame_rate_den, project.frame_rate_num)
                } else {
                    format!("[{input_index}:v]tpad=stop_mode=clone:stop=1,settb={}/{},setpts=ceil((N*{step:.15}-{offset:.15})/{rate:.15}-0.000000001),\
                        fps=fps={fps}:start_time=0:round=up,trim=end_frame={},setpts=N+{start_frame}",
                        project.frame_rate_den, project.frame_rate_num, clip.duration_frames)
                }
            } else if clip.playback.percent < 0. {
                format!("[{input_index}:v]settb={}/{},setpts=N+{first_sample},{RETIME_VIDEO_EOF}",
                    project.frame_rate_den, project.frame_rate_num)
            } else if rate == 0. {
                // Match the preview's prior-frame sampling, then hold only the
                // source image. Effects and transforms still run at project FPS.
                let target = loop_offset.expect("frozen video seek");
                format!("[{input_index}:v]settb=AVTB,setpts=PTS-round({target:.9}/TB),\
                    tpad=stop_mode=clone:stop=-1,fps=fps={fps}:start_time=0:round=up,trim=end_frame=1,\
                    tpad=stop_mode=clone:stop=-1,trim=end_frame={},setpts=N+{start_frame}", clip.duration_frames)
            } else if let Some(seek) = loop_offset {
                format!("[{input_index}:v]settb=AVTB,setpts=(PTS-STARTPTS-round({seek:.9}/TB))/{rate:.9}+{start:.9}/TB")
            } else if matches!(clip.kind, ClipKind::Video) {
                let seek = video_seek(clip, stream);
                if seek > 0. {
                    format!("[{input_index}:v]{RETIME_VIDEO_EOF},setpts=PTS+round({seek}/TB)+{start:.9}/TB")
                } else {
                    format!("[{input_index}:v]{RETIME_VIDEO_EOF},setpts=(PTS-STARTPTS)/{rate:.9}+{start:.9}/TB")
                }
            } else {
                let input_scale = background_input_scale(clip, project);
                // Images already use the project frame rate. Seconds/TB can truncate a frame early.
                let tb = shape_timebase(clip, project);
                let first = start_frame.max(origin);
                format!("[{input_index}:v]{tb}setpts=PTS-STARTPTS+{first}{input_scale}")
            };
            // Evaluate transforms on project frames, even when a slow source holds one picture.
            if scene.is_none() && clip.playback.percent > 0. && matches!(clip.kind, ClipKind::Video) && (!clip.scale_keyframes.is_empty() || !clip.rotation_keyframes.is_empty() || !clip.z_keyframes.is_empty()
                || animated_alpha
                || clip.effects.iter().any(|e| e.enabled() && !e.is_audio() && (!e.channels().is_empty() || matches!(e.base(),ClipEffect::Standard(_))))) {
                media_source.push_str(&format!(",fps=fps={fps}:round=up:eof_action=pass"));
            }
            let repeat = if still {
                repeat_still(clip, project, origin, output_end_frame, animated_alpha, bounded)
            } else { String::new() };
            let moving_effects = animated_effects(clip);
            if moving_effects { media_source.push_str(&repeat); }
            let effects = profile::effects(effects, index);
            let prepared = media_plane(media_source, &effects, flip, resized, clip);
            // colorchannelmixer and rotate fix their output dimensions at initialization.
            // Keep variable-size frames directly upstream of overlay.
            let zoom = if bounded {
                export_viewport_zoom(clip, project, projection)
            } else if animate_scale {
                let stable = still && !moving_effects && !animated_alpha && clip.rotation_keyframes.is_empty();
                zoom_filter(&scale_percent, stable)
            } else { String::new() };
            let repeat = if moving_effects { "" } else { &repeat };
            filters.push(format!("{prepared}{scale_filter},format=rgba{repeat},{alpha_filter}{rotate_filter}{zoom}[{media_label}]"));
            let offset = |property| if bounded { "0".to_owned() } else {
                format!("({})*{projection:.9}", value_expression(clip, property, project, "t"))
            };
            let (x_expr, y_expr) = draw.place(offset(TransformProperty::PositionX), offset(TransformProperty::PositionY), projection, "t");
            let eval = overlay_eval(clip, draw.has_position() || animate_scale || !still || moving_effects);
            if !clip.blend.is_normal() || last_clipped.is_some_and(|last| index <= last) {
                let canvas = format!("canvas{index}");
                let plane = format!("plane{index}");
                filters.push(format!(
                    "color=c=black@0:s={}x{}:r={}:d={:.12},format=rgba,setpts=PTS-STARTPTS{precise_pts}[{canvas}]",
                    cw, ch, fps, seconds(output_end_frame, project)
                ));
                filters.push(format!(
                    "[{canvas}][{media_label}]overlay=x='(W-w)/2+({x_expr})':y='(H-h)/2+({y_expr})':eval={eval}:enable='{visible}':format=auto:alpha=straight[{plane}]"
                ));
                let mask_end = start_frame.saturating_add(
                    original_duration(clip)
                );
                let plane = mask.apply(
                    &mut filters, index, plane, clip.clipping,
                    Some((start_frame, mask_end)), last_clipped.is_some_and(|last| index < last),
                );
                crate::blend::composite(clip.blend, &mut filters, &video_label, &plane, &output_label, composite_alpha);
            } else {
                filters.push(profile::overlay(&video_label, &media_label, format_args!(
                    "x='(W-w)/2+({x_expr})':y='(H-h)/2+({y_expr})':eval={eval}:enable='{visible}'{}",
                    if animate_scale { ":format=rgb:alpha=straight" }
                    else if resized || composite_alpha || rate != 1.0 { ":format=auto:alpha=straight" } else { "" }
                ), &output_label));
            }
            video_label = output_label;
            continue;
        }
        if !matches!(clip.kind, ClipKind::Text) {
            if matches!(clip.kind, ClipKind::Image | ClipKind::Video)
                && last_clipped.is_some_and(|last| index <= last)
            {
                let end_frame = clip.start_frame.saturating_add(clip.duration_frames);
                let plane = format!("emptyplane{index}");
                filters.push(format!(
                    "color=c=black@0:s={}x{}:r={}:d={:.12},format=rgba[{plane}]",
                    cw, ch, fps, seconds(output_end_frame, project)
                ));
                let mask_end = clip.start_frame.saturating_add(
                    original_duration(clip)
                );
                let plane = mask.apply(
                    &mut filters, index, plane, clip.clipping,
                    Some((clip.start_frame, mask_end)), last_clipped.is_some_and(|last| index < last),
                );
                filters.push(format!(
                    "[{video_label}][{plane}]overlay=x=0:y=0:eval=frame:enable='{}':format=auto:alpha=straight[video{index}]",
                    frame_enable(clip.start_frame, end_frame)
                ));
                video_label = format!("video{index}");
            }
            continue;
        }
        let Some(projection) = export_projection(clip) else { continue };
        let timer = clip.timer;
        let parsed = if timer.is_some() { None } else { crate::caption_tags::for_render(clip) };
        let render_style = clip.text_style.as_ref();
        let styled = if timer.is_some() { None } else { typewriter::style(clip, parsed.is_some()) };
        let start_frame = clip.start_frame;
        let bounded = needs_viewport_zoom(clip, projection, project);
        let projected = |property| if bounded { "0".to_owned() } else {
            format!("({})*{projection:.9}", value_expression(clip, property, project, "t"))
        };
        // drawtext accepts a size expression, but borderw and line_spacing are fixed integers.
        // Animate the completed ink plane when decorations must grow with the glyphs.
        let animate_ink = !clip.scale_keyframes.is_empty() && (styled.is_some() || render_style.is_some_and(|s|
            s.outline_width != 0 || s.line_spacing != 0 || s.shadow.is_some() || s.has_paint_layers() || s.underline || s.strikethrough));
        let animate_ink = animate_ink || bounded;
        let ink_scale = if bounded { 1.0 } else if animate_ink { projection } else { clip.scale / 100.0 * projection };
        let scale_percent = value_expression(clip, TransformProperty::Scale, project, "t");
        let scale = if bounded { "100".to_string() } else if animate_ink { (100.0 * projection).to_string() } else { format!("({scale_percent})*{projection:.9}") };
        let rotate = clip.rotation != 0.0 || !clip.rotation_keyframes.is_empty();
        let (effects, _, draw) = effect_chain(&original.effects, 1., original, project, None, assets_dir)?;
        let flip = if clip.flip_horizontal { "hflip," } else { "" };
        let static_ink = timer.is_none() && parsed.is_none() && !styled.as_deref().is_some_and(TextStyle::typewriter)
            && (clip.scale_keyframes.is_empty() || animate_ink);
        let separate_plane = static_ink || styled.is_some() || animate_ink || rotate || clip.flip_horizontal || !effects.is_empty()
            || clip.effects.iter().filter_map(ClipEffect::active).any(|e| matches!(e, ClipEffect::AnimatedOpacity { .. }))
            || clip.text_style.as_ref().is_some_and(|s| s.italic || s.bold || s.underline || s.strikethrough
                || s.fill_alpha != u8::MAX || s.shadow.is_some() || s.has_paint_layers() || sharp_outline(s))
            || (preserve_alpha && clip.fade != Default::default())
            || !clip.blend.is_normal() || last_clipped.is_some_and(|last| index <= last);
        let time = if separate_plane { "T" } else { "t" };
        let (alpha, animated_alpha) = visual_alpha(clip, project, original_duration(clip), time);
        let (position_x, position_y) = draw.place(projected(TransformProperty::PositionX), projected(TransformProperty::PositionY), projection, "t");
        let font_size = render_style.map_or_else(
            || format!("max(1,48*({scale})/100)"),
            |style| format!("max(1,{:.4}*({scale})/100)", style.font_size),
        );
        let mut visible = visual_enable(clip, &scale_percent, origin, sparse_clock);
        let timer_caption = timer.map_or(clip.name.as_str(), |timer| timer.format.label());
        let ink_filter = caption_filters(clip, render_style, parsed.is_some(), &font_size, &visible,
            ink_scale, timer_caption, project, assets_dir)?;
        let rotation = value_expression(clip, TransformProperty::Rotation, project, "t");
        let next_label = format!("text{index}");
        let default_font_size = format!("'{font_size}'");
        let isolated = !clip.blend.is_normal() || last_clipped.is_some_and(|last| index <= last);
        let [tw, th] = caption_plane(clip, project.width, project.height, projection);
        // Translate the ink before drawing when the old plane covered the
        // entire viewport. Integral offsets preserve drawtext's glyph rounding.
        let in_view = static_ink && styled.is_none() && !isolated && !animate_ink
            && !rotate && !clip.flip_horizontal && ink_filter.is_empty() && clip.effects.is_empty()
            && projection == 1. && clip.position_x_keyframes.is_empty() && clip.position_y_keyframes.is_empty()
            && [cw, ch] == viewport && cw.is_multiple_of(2) && ch.is_multiple_of(2)
            && [tw, th] != viewport && clip.position_x.fract() == 0. && clip.position_y.fract() == 0.
            && clip.position_x.abs() <= ((tw - cw) / 2) as f32
            && clip.position_y.abs() <= ((th - ch) / 2) as f32;
        let [tw, th] = if in_view { viewport } else { [tw, th] };
        let count = if !isolated && !bounded && static_ink && styled.is_none() {
            stills::caption_count(&clips[index..], output_end_frame)
        } else { 1 };
        next_caption = index + count;
        let mut metadata = String::new();
        let mut timestamp = if isolated { "PTS-STARTPTS".into() } else { format!("PTS-STARTPTS+{start_frame}") };
        let (drawtext, x_anchor, y_anchor) = if count > 1 {
            // One transparent picture per caption. Metadata expansion is literal:
            // user text never enters the filter graph or the drawtext expression.
            timestamp = start_frame.max(origin).to_string();
            let mut previous = start_frame.max(origin);
            for (n, &(_, item)) in clips[index..next_caption].iter().enumerate() {
                let path = prepare_caption_text(item, assets_dir.join(format!("text-{}.txt", index + n)), "Could not prepare text overlay")?;
                write!(metadata, "metadata=mode=add:key=caption:/value='{path}':enable='eq(n,{n})',").unwrap();
                if n > 0 {
                    write!(timestamp, "+{}*gte(N,{n})", item.start_frame - previous).unwrap();
                    previous = item.start_frame;
                    write!(visible, "+{}", visual_enable(item, &scale_percent, origin, sparse_clock)).unwrap();
                }
            }
            caption_drawtext(render_style, r"text='%{metadata\:caption}'", &font_size, &default_font_size, ink_scale)
        } else if let Some(style) = styled.as_deref() {
            (typewriter::filter(clip, style, parsed.as_ref(), project, &assets_dir.join(format!("text-{index}.ass")),
                tw, th, ink_scale, None, isolated, None)?, "", "")
        } else if let Some(timer) = timer {
            let path = assets_dir.join(format!("timer-{index}.txt"));
            let expression = timer_text_expression(timer, clip.duration_frames, project.frame_rate_num as f64 / project.frame_rate_den.max(1) as f64,
                (isolated || !separate_plane).then_some(start_frame));
            fs::write(&path, expression.as_bytes()).map_err(|error| format!("Could not prepare timer overlay: {error}"))?;
            let input = format!("textfile='{}':expansion=normal", escape_filter_path(&path));
            caption_drawtext(render_style, &input, &font_size, &default_font_size, ink_scale)
        } else {
            let path = prepare_caption_text(clip, assets_dir.join(format!("text-{index}.txt")), "Could not prepare text overlay")?;
            caption_drawtext(render_style, &format!("textfile='{path}':expansion=none"), &font_size, &default_font_size, ink_scale)
        };
        if !separate_plane {
            filters.push(format!(
                "[{video_label}]{drawtext}:x='{x_anchor}+({position_x})':y='{y_anchor}+({position_y})':alpha='{alpha}':enable='{visible}'[{next_label}]"
            ));
        } else {
            let rotate_filter = if rotate {
                rotation_filter(rotation, !clip.rotation_keyframes.is_empty())
            } else { String::new() };
            let alpha_filter = plane_alpha(clip.id, &alpha, animated_alpha);
            let plane_label = format!("textplane{index}");
            let drawtext_plane = if styled.is_some() { drawtext } else if in_view {
                format!("{drawtext}:x='{x_anchor}+({position_x})':y='{y_anchor}+({position_y})'")
            } else {
                let enable = if isolated { format!(":enable='{visible}'") } else { String::new() };
                format!("{drawtext}{enable}:x='{x_anchor}':y='{y_anchor}'")
            };
            let plane_scale = if bounded {
                export_viewport_zoom(clip, project, projection)
            } else if animate_ink {
                let stable = static_ink && !isolated && !animated_effects(clip) && !animated_alpha && clip.rotation_keyframes.is_empty();
                zoom_filter(&scale_percent, stable)
            } else { String::new() };
            let eval = overlay_eval(clip, draw.has_position() || animate_ink || !static_ink || animated_effects(clip));
            let frames = if isolated { output_end_frame } else if static_ink { count as u64 } else { clip.duration_frames };
            let repeat = if count == 1 && static_ink && !isolated {
                repeat_still(clip, project, origin, output_end_frame, animated_alpha, bounded)
            } else { String::new() };
            let (before, after) = if animated_effects(clip) { (repeat.as_str(), "") } else { ("", repeat.as_str()) };
            let effects = profile::effects(effects, index);
            filters.push(format!(
                "color=c=black@0:s={tw}x{th}:r={fps},trim=end_frame={frames},format=rgba,{metadata}setpts='{timestamp}',\
                 {drawtext_plane}{ink_filter}{before},{effects}{flip}format=rgba{after},{alpha_filter}{rotate_filter}{plane_scale}[{plane_label}]"
            ));
            if isolated {
                let canvas = format!("textcanvas{index}");
                let positioned = format!("textpositioned{index}");
                filters.push(format!(
                    "color=c=black@0:s={}x{}:r={}:d={:.12},format=rgba[{canvas}]",
                    cw, ch, fps, seconds(output_end_frame, project)
                ));
                filters.push(format!(
                    "[{canvas}][{plane_label}]overlay=x='(W-w)/2+({position_x})':y='(H-h)/2+({position_y})':eval=frame:format=auto:alpha=straight[{positioned}]"
                ));
                let mask_end = start_frame.saturating_add(
                    original_duration(clip)
                );
                let plane = mask.apply(
                    &mut filters, index, positioned, clip.clipping,
                    Some((start_frame, mask_end)), last_clipped.is_some_and(|last| index < last),
                );
                crate::blend::composite(clip.blend, &mut filters, &video_label, &plane, &next_label, composite_alpha);
            } else {
                filters.push(profile::overlay(&video_label, &plane_label, format_args!(
                    "x='(W-w)/2+({x})':y='(H-h)/2+({y})':eval={eval}:enable='{visible}':format=rgb:alpha=straight",
                    x = if in_view { "0" } else { &position_x }, y = if in_view { "0" } else { &position_y },
                ), &next_label));
            }
        }
        video_label = next_label;
    }


    restore(&mut filters, &mut video_label, clips.len());
    let audio_inputs: Vec<_> = inputs
        .iter()
        .filter(|(_, _, stream, _, _, _)| stream.is_some())
        .collect();
    // Export stereo even when every source is mono; YMM4's MP4 audio track is always stereo.
    let stereo = true;
    let samples = range.map(|range| range.samples(project, MIX_RATE)).transpose()?;
    for (index, (input_index, clip, stream, track_volume, track_audio, loop_offset)) in audio_inputs.iter().enumerate() {
        let delay_samples = u128::from(clip.start_frame) * u128::from(project.frame_rate_den)
            * u128::from(MIX_RATE) / u128::from(project.frame_rate_num);
        let clip_duration = seconds(clip.duration_frames, project);
        let fade_duration = seconds(original_duration(clip), project);
        // The original audio input immediately precedes the reversed video chunks.
        let audio_index = if clip.playback.percent < 0. && matches!(clip.kind, ClipKind::Video) {
            *input_index - 1
        } else { *input_index };
        let mut filter = format!("[{audio_index}:a:{}]asetpts=PTS-STARTPTS,aresample={MIX_RATE}", stream.unwrap());
        if clip.playback.percent < 0. {
            crate::audio::append_reverse_audio(&mut filter, Path::new(clip.source.as_deref().unwrap()),
                seconds(clip.source_start_frame, project), clip.playback.looped,
                clip_duration * clip.playback.rate(), MIX_RATE)?;
        } else if let Some(seek) = loop_offset {
            crate::audio::append_loop_seek(&mut filter, *seek, MIX_RATE);
        }
        crate::audio::append_echo(&mut filter, clip.echo);
        crate::audio::append_playback_filter(&mut filter, clip.playback, MIX_RATE);
        write!(filter, ",atrim=duration={clip_duration:.9}").expect("writing to String cannot fail");
        append_clip_effects(&mut filter, &clip.effects, fade_duration, 0., stereo, project, clip.start_frame)?;
        if clip.effects.iter().filter_map(ClipEffect::active).any(|e|matches!(e.base(),ClipEffect::Standard(d) if d.entry.audio())) {
            write!(filter, ",atrim=duration={clip_duration:.9}").unwrap();
        }
        // Stateful effects need history. Sample-wise fades, gain and pan only
        // need the elapsed sample count, not the discarded audio itself.
        let offset = samples.as_ref().map_or(0, |s| u128::from(s.start));
        let skip = offset.saturating_sub(delay_samples);
        if skip > 0 {
            write!(filter, ",atrim=start_sample={skip},asetpts=PTS-STARTPTS").unwrap();
        }
        crate::audio::append_clip_sound(&mut filter, clip, project, fade_duration, skip as f64 / f64::from(MIX_RATE), *track_volume);
        crate::audio::append_track_audio(&mut filter, *track_audio);
        if delay_samples > offset {
            write!(filter, ",adelay={}S:all=1", delay_samples - offset).unwrap();
        }
        filter.push_str(&format!("[audio{index}]"));
        filters.push(filter);
    }
    let audio_label = if audio_inputs.is_empty() {
        None
    } else if audio_inputs.len() == 1 {
        Some("audio0".to_owned())
    } else {
        let labels = (0..audio_inputs.len())
            .map(|index| format!("[audio{index}]"))
            .collect::<String>();
        filters.push(format!(
            "{labels}amix=inputs={}:duration=longest:normalize=0[aout]",
            audio_inputs.len()
        ));
        Some("aout".to_owned())
    };
    let audio_label = match (audio_label, samples) {
        (Some(label), Some(samples)) => {
            filters.push(format!(
                "[{label}]apad,atrim=end_sample={},asetpts=PTS-STARTPTS[audio_range]", samples.end - samples.start
            ));
            Some("audio_range".to_owned())
        }
        (audio_label, _) => audio_label,
    };
    if [cw, ch] != viewport {
        filters.push(format!("[{video_label}]crop={}:{}[viewport]", project.width, project.height));
        video_label = "viewport".into();
    }
    let final_video_label = "finalvideo";
    let trim = range.map_or_else(String::new, |range| {
        format!(",trim=start_frame={}:end_frame={},setpts=PTS-STARTPTS", range.start - origin, range.end - origin)
    });
    if composite_alpha && !preserve_alpha {
        filters.push(format!("[{video_label}]format=gbrap,premultiply=inplace=1,format=rgb24[flattened]"));
        video_label = "flattened".into();
    }
    filters.push(if preserve_alpha {
        format!(
            "[{video_label}]pad=ceil(iw/2)*2:ceil(ih/2)*2:color=black@0,format=rgba{trim}[{final_video_label}]"
        )
    } else {
        let upload = if pictures { "" } else { encoder_upload() };
        format!("[{video_label}]pad=ceil(iw/2)*2:ceil(ih/2)*2{trim}{upload}[{final_video_label}]")
    });
    attach_video_graph(&mut command, filters, assets_dir, &final_video_label)?;
    if let Some(audio_label) = &audio_label {
        command.args(["-map", &format!("[{audio_label}]")]);
    }
    drop(preparation);
    let _execution = profile::Timer::start(if pictures { "pictures_ffmpeg" }
        else if encoding { "encoder_ffmpeg" } else { "direct_ffmpeg" });
    if let Some(writer) = pipe {
        command.stdout(writer).args(["-threads", "1", "-pix_fmt", raw_format, "-fps_mode", "passthrough",
            "-f", "rawvideo", "pipe:1"]);
        let frames = run_ffmpeg(command, cancel, |line| line.strip_prefix("frame=")?.trim().parse().ok(), progress)?;
        if frames != output_end_frame - start_frame {
            return Err(format!("Incomplete video window starting at {start_frame}: {frames} frames"));
        }
        return Ok(());
    }
    encode_options(&mut command, project, settings, preserve_alpha, audio_label.is_some(), output)?;
    command.args(["-r", &fps]);
    if range.is_none() {
        command.args(["-t", &format!("{duration:.6}")]);
    }
    run_export(command, &temporary_output, output, cancel, |line| {
        line.strip_prefix("frame=")?.trim().parse().ok()
    }, progress)
}

// A complex graph's output cannot also have a separate -vf filter.
pub(super) fn encoder_upload() -> &'static str {
    if crate::hardware::selected() == crate::hardware::Encoder::Vaapi { ",format=nv12,hwupload" } else { "" }
}

fn append_encoder_options(command: &mut Command, encoder: crate::hardware::Encoder, bitrate_kbps: u32) {
    command.args(["-c:v", encoder.codec().expect("video encoder"), "-b:v", &format!("{bitrate_kbps}k")]);
    match encoder {
        crate::hardware::Encoder::Cpu => { command.arg("-pix_fmt").arg("yuv420p"); }
        crate::hardware::Encoder::Nvenc => { command.args(["-preset", "p5", "-pix_fmt", "yuv420p"]); }
        crate::hardware::Encoder::Vaapi => {
            command.args(["-vaapi_device", "/dev/dri/renderD128", "-pix_fmt", "vaapi"]);
        }
        crate::hardware::Encoder::QuickSync => { command.args(["-preset", "medium", "-pix_fmt", "nv12"]); }
        crate::hardware::Encoder::VideoToolbox => { command.args(["-pix_fmt", "nv12", "-allow_sw", "0"]); }
    }
}

pub(super) fn encode_options(command: &mut Command, project: &Project, settings: ExportSettings,
    preserve_alpha: bool, audio: bool, output: &Path) -> Result<(), String> {
    if audio {
        command.args(["-c:a", if preserve_alpha { "pcm_f32le" } else { "aac" }]);
        if !preserve_alpha {
            let rate = project.audio_sample_rate;
            if !matches!(rate, 8000 | 11025 | 12000 | 16000 | 22050 | 24000 | 32000 | 44100 | 48000 | 64000 | 88200 | 96000) {
                return Err(format!("MP4のAAC音声は {rate} Hz に対応していません。動画設定で44100 Hzまたは48000 Hzを選ぶか、WAVで書き出してください。"));
            }
            command.args(["-ar", &rate.to_string(), "-ac", "2"]);
            command.args(["-b:a", &format!("{}k", settings.audio_bitrate_kbps)]);
        }
    } else {
        command.arg("-an");
    }
    if preserve_alpha {
        command.args(["-c:v", "ffv1", "-pix_fmt", "bgra"]);
    } else {
        let encoder = crate::hardware::selected();
        crate::hardware::check_available(encoder)?;
        append_encoder_options(command, encoder, settings.video_bitrate_kbps);
    }
    if let Some(extension) = output.extension().and_then(|extension| extension.to_str()) {
        if extension.eq_ignore_ascii_case("mp4") || extension.eq_ignore_ascii_case("mov") {
            command.args(["-movflags", "+faststart"]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod encoder_option_tests {
    use super::*;

    #[test]
    fn encoder_options_select_codec_and_pixel_format() {
        for (encoder, codec, pixel) in [
            (crate::hardware::Encoder::Cpu, "libx264", "yuv420p"),
            (crate::hardware::Encoder::Nvenc, "h264_nvenc", "yuv420p"),
            (crate::hardware::Encoder::Vaapi, "h264_vaapi", "vaapi"),
            (crate::hardware::Encoder::QuickSync, "h264_qsv", "nv12"),
            (crate::hardware::Encoder::VideoToolbox, "h264_videotoolbox", "nv12"),
        ] {
            let mut command = Command::new("ffmpeg");
            append_encoder_options(&mut command, encoder, 6000);
            let args: Vec<String> = command.get_args().map(|arg| arg.to_string_lossy().into_owned()).collect();
            assert!(args.windows(2).any(|pair| pair[0] == "-c:v" && pair[1] == codec));
            assert!(args.windows(2).any(|pair| pair[0] == "-pix_fmt" && pair[1] == pixel));
            assert!(args.windows(2).any(|pair| pair[0] == "-b:v" && pair[1] == "6000k"));
            if encoder == crate::hardware::Encoder::Vaapi {
                assert!(!args.iter().any(|a| a == "-vf"));
                assert_eq!(crate::hardware::with_encoder(encoder, encoder_upload), ",format=nv12,hwupload");
            }
        }
    }
}

fn run_export(
    mut command: Command,
    temporary_output: &Path,
    output: &Path,
    cancel: &AtomicBool,
    progress_frame: impl Fn(&str) -> Option<u64> + Send + 'static,
    mut progress: impl FnMut(u64),
) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(EXPORT_CANCELLED.into());
    }
    command.arg(temporary_output);
    run_ffmpeg(command, cancel, progress_frame, &mut progress)?;
    fs::rename(temporary_output, output)
        .map_err(|error| format!("Could not finalize output file: {error}"))
}

fn run_ffmpeg(
    mut command: Command, cancel: &AtomicBool,
    progress_frame: impl Fn(&str) -> Option<u64> + Send + 'static,
    mut progress: impl FnMut(u64),
) -> Result<u64, String> {
    // Keep stdout free for raw video. Drain diagnostics and progress together.
    let profiling = profile::enabled();
    if profiling { command.args(["-loglevel", "repeat+info", "-nostats", "-benchmark_all"]); }
    let mut child = command.args(["-progress", "pipe:2"]).stderr(Stdio::piped()).spawn()
        .map_err(|error| format!("Could not start FFmpeg: {error}"))?;
    drop(command);
    let stderr = child.stderr.take().expect("piped FFmpeg stderr");
    let (tx, rx) = std::sync::mpsc::channel();
    let progress_reader = thread::spawn(move || {
        let mut detail = String::new();
        let mut timings = profile::Timings::default();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if profiling && timings.consume(&line) { continue; }
            if let Some(frame) = progress_frame(line.trim()) {
                let _ = tx.send(frame);
            } else if !line.split_once('=').is_some_and(|(name,_)|
                name.starts_with("stream_") || name.starts_with("out_time") || matches!(name,
                    "frame" | "fps" | "bitrate" | "total_size" | "dup_frames" | "drop_frames" | "speed" | "progress")) {
                let _ = writeln!(detail, "{line}");
            }
        }
        timings.report();
        detail
    });
    let mut frame = 0u64;
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = progress_reader.join();
            return Err(EXPORT_CANCELLED.into());
        }
        // The reader closes the channel at EOF. Wake immediately on completion
        // or progress, while still checking for cancellation during long frames.
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(value) if value > frame => {
                frame = value;
                progress(frame);
            }
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break child.wait(),
        }
    };
    let detail = progress_reader.join().unwrap_or_default();
    let status = status.map_err(|error| format!("Could not wait for FFmpeg: {error}"))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(EXPORT_CANCELLED.into());
    }
    if !status.success() {
        let detail = detail.trim();
        let encoder = crate::hardware::selected();
        let failure = if detail.is_empty() {
            "FFmpeg export failed".to_owned()
        } else {
            format!("FFmpeg export failed: {detail}")
        };
        return Err(match encoder {
            crate::hardware::Encoder::Cpu => failure,
            _ => format!("{failure}\\n{} initialization or encoding failed; verify FFmpeg support, device permissions, and driver.", encoder.label()),
        });
    }
    Ok(frame)
}
pub fn render_preview_frame(project: &Project, frame: u64, output: &Path, playing: bool) -> Result<(), String> {
    render_preview_frame_mode(project, frame, output, StillOptions::preview(playing))
}

#[derive(Clone, Copy)]
pub(crate) enum RenderUsage {
    Playing,
    Paused,
    Export,
}

#[derive(Clone, Copy)]
pub(crate) struct StillOptions {
    pub full_size: bool,
    pub preserve_alpha: bool,
    pub usage: RenderUsage,
}

impl StillOptions {
    pub fn preview(playing: bool) -> Self {
        Self {
            full_size: false, preserve_alpha: false,
            usage: if playing { RenderUsage::Playing } else { RenderUsage::Paused },
        }
    }
}

pub(crate) fn render_preview_frame_mode(
    project: &Project,
    frame: u64,
    output: &Path,
    options: StillOptions,
) -> Result<(), String> {
    render_preview_frame_mode_inner(project, frame, Some(output), options, true).map(drop)
}

pub(super) fn preview_bgra(project: &Project, frame: u64, playing: bool) -> Result<(u32, u32, Vec<u8>), String> {
    render_preview_frame_mode_inner(project, frame, None, StillOptions::preview(playing), true)
}

/// Rasterize one static caption in preview coordinates, with straight alpha.
pub fn caption_bgra(project: &Project, clip: &Clip, frame: u64, playing: bool) -> Result<(u32, u32, Vec<u8>), String> {
    if !matches!(clip.kind, ClipKind::Text) {
        return Err("Expected a text clip".into());
    }
    let mut layer = crate::document::empty_timeline(
        "Caption".into(), [project.width, project.height],
        [project.frame_rate_num, project.frame_rate_den], 0, project.audio_sample_rate,
    );
    layer.tracks[0].clips.push(clip.clone());
    let options = StillOptions { preserve_alpha: true, ..StillOptions::preview(playing) };
    render_preview_frame_mode_inner(&layer, frame, None, options, true)
}

/// Use the normal media decoder and playback clock for a depth-tested plane.
/// Remove placement here: the GPU applies it once, in world space.
pub fn plane_rgba(project: &Project, clip: &Clip, frame: u64, size: [u32;2]) -> Result<image::RgbaImage, String> {
    if clip.ymmp_opaque.as_ref().is_some_and(|m| m.shape.is_some()) {
        return Err("Cannot sample a mesh as a media plane".into());
    }
    let mut layer = crate::document::empty_timeline(
        "3D plane".into(), [project.width, project.height],
        [project.frame_rate_num, project.frame_rate_den], 0, project.audio_sample_rate,
    );
    let mut source = clip.clone();
    // Sample the source only. The outer composition owns the 3D stack and
    // any remaining layer effects; keeping the stack here would recurse.
    source.ymmp_opaque = None;
    source.effects.clear();
    source.plugin_effect = None;
    source.clipping = false;
    source.matte = None;
    source.blend = Default::default();
    source.depth_test = false;
    source.depth = Default::default();
    source.z_keyframes.clear();
    source.position_x = 0.;
    source.position_y = 0.;
    source.position_x_keyframes.clear();
    source.position_y_keyframes.clear();
    source.scale = 100.;
    source.scale_keyframes.clear();
    source.rotation = 0.;
    source.rotation_keyframes.clear();
    source.opacity = 100.;
    source.opacity_keyframes.clear();
    source.flip_horizontal = false;
    source.fade = Default::default();
    layer.tracks[0].clips.push(source);
    let options = StillOptions {
        full_size: size == [project.width, project.height], preserve_alpha: true, usage: RenderUsage::Export,
    };
    let (w, h, mut pixels) = render_preview_frame_mode_inner(&layer, frame, None, options, false)?;
    for p in pixels.chunks_exact_mut(4) { p.swap(0, 2); }
    image::RgbaImage::from_raw(w, h, pixels).ok_or_else(|| "Incomplete 3D plane".into())
}

pub(super) fn render_transition_preview_frame_mode(
    project: &Project,
    frame: u64,
    output: &Path,
    options: StillOptions,
) -> Result<(), String> {
    render_preview_frame_mode_inner(project, frame, Some(output), options, false).map(drop)
}

fn animated_image_source(input: usize, clip: &Clip, project: &Project, frame: Option<u64>) -> String {
    let origin = clip.face_start.or_else(|| clip.portrait_fade_span.map(|span| span.0)).unwrap_or(clip.start_frame);
    let offset = frame.unwrap_or(clip.start_frame).saturating_sub(origin);
    let (count, start) = if frame.is_some() { (1, 0) } else { (clip.duration_frames, clip.start_frame) };
    format!("[{input}:v]fps=fps={}/{}:start_time=0:round=up,trim=start_frame={offset}:end_frame={},setpts=N+{start}",
        project.frame_rate_num, project.frame_rate_den, offset + count)
}

pub(super) fn render_preview_frame_mode_inner(
    project: &Project,
    frame: u64,
    output: Option<&Path>,
    StillOptions { full_size, preserve_alpha, usage }: StillOptions,
    validate_project: bool,
) -> Result<(u32, u32, Vec<u8>), String> {
    if validate_project { project.validate()?; }
    let resolved = crate::portrait_timeline::resolve(project)?;
    let project = resolved.as_ref();
    validate_timer_rendering(project)?;
    let (width, height) = if full_size {
        (project.width, project.height)
    } else {
        let scale = (1280.0 / f64::from(project.width)).min(720.0 / f64::from(project.height)).min(1.0);
        (((f64::from(project.width) * scale).round() as u32).max(2) & !1,
         ((f64::from(project.height) * scale).round() as u32).max(2) & !1)
    };
    let mut active: Vec<_> = project.tracks.iter()
        .filter(|track| track.visible)
        .flat_map(|track| &track.clips)
        .filter(|clip| !clip.hidden && !crate::meshes::control(clip) && frame >= clip.start_frame
            && frame < clip.start_frame.saturating_add(clip.duration_frames)
            && matches!(clip.kind, ClipKind::Image | ClipKind::Video | ClipKind::Text))
        .collect();
    let groups = crate::meshes::groups(&active);
    if let [group] = groups.as_slice()
        && group.len() == active.len() && !crate::meshes::postprocess(active[0])
        && output.is_none() && !preserve_alpha
    {
        let mut pixels = crate::meshes::render(project, &active, frame, [width, height])?;
        crate::meshes::flatten_bgra(&mut pixels, project.background_argb);
        return Ok((width, height, pixels));
    }
    // Gaps in a dialogue track need no FFmpeg process. Keep non-black
    // backgrounds on the usual YUV conversion path for identical colors.
    let background = project.background_argb;
    if active.is_empty() && output.is_none() && !preserve_alpha && !full_size
        && (background >> 24 == 0 || background & 0xffffff == 0)
    {
        return Ok((width, height, [0, 0, 0, 255].repeat((width * height) as usize)));
    }
    let assets_path = output.map_or_else(
        || temporary_assets_path(&std::env::temp_dir().join("preview")),
        temporary_assets_path,
    );
    fs::create_dir_all(&assets_path)
        .map_err(|error| format!("Could not create preview assets folder: {error}"))?;
    let _temporary_assets = TemporaryAssets(assets_path);
    let assets_dir = &_temporary_assets.0;
    let mut layers = Vec::with_capacity(groups.len());
    for range in &groups {
        let rgba = crate::meshes::render(project, &active[range.clone()], frame, [width, height])?;
        let first = active[range.start];
        // FFmpeg reads preview layers once. Keep PNG for full-size assets and plugin inputs.
        let path = if full_size || first.plugin_effect.as_ref().is_some_and(|fx| fx.has_enabled()) {
            let path = assets_dir.join(format!("mesh-{}.png", range.start));
            image::save_buffer(&path, &rgba, width, height, image::ColorType::Rgba8)
                .map_err(|e| format!("Cannot save mesh layer: {e}"))?;
            path
        } else {
            use std::io::Write as _;
            let path = assets_dir.join(format!("mesh-{}.pam", range.start));
            fs::File::create(&path).and_then(|file| {
                let mut file = std::io::BufWriter::with_capacity(128, file);
                crate::shape_raster::pam_header(&mut file, width as usize, height as usize)?;
                file.write_all(&rgba)?;
                file.flush()
            }).map_err(|e| format!("Cannot save mesh layer: {e}"))?;
            path
        };
        let mut layer = crate::document::clip(first.id, "3D", first.start_frame, first.duration_frames, ClipKind::Image);
        layer.effects.clone_from(&first.effects);
        layer.plugin_effect.clone_from(&first.plugin_effect);
        layer.blend = first.blend;
        layer.clipping = first.clipping;
        layer.matte = first.matte;
        layer.source = Some(path.to_string_lossy().into_owned());
        layer.always_on_top = first.always_on_top;
        layers.push(layer);
    }
    for (range, layer) in groups.into_iter().zip(&layers).rev() {
        active.splice(range, [layer]);
    }
    let mut command = Command::new("ffmpeg");
    command.args(["-hide_banner", "-loglevel", "error", "-y"]);
    let alpha_format = if preserve_alpha || full_size { ",format=rgba" } else { "" };
    command.args([
        "-f",
        "lavfi",
        "-i",
        &format!(
            "color=c={}:s={width}x{height}:r=1:d=1{alpha_format}",
            background_color(project.background_argb, preserve_alpha)
        ),
    ]);

    // Sorting, projection and effect-local transforms all consume the same sampled Z.
    let sampled: Vec<_> = active.iter().filter(|c| !c.z_keyframes.is_empty()).map(|&c| {
        let mut sample = c.clone();
        sample.depth = c.depth_at(frame);
        sample.z_keyframes.clear();
        sample
    }).collect();
    let mut depths = sampled.iter();
    active.retain_mut(|clip| {
        if !clip.z_keyframes.is_empty() { *clip = depths.next().unwrap(); }
        clip.depth.projection().is_some()
    });
    active.sort_by(|left, right| draw_order(left, right));
    let [cw, ch] = capture_canvas([width, height], active.iter().copied())?;
    let composite_alpha = preserve_alpha || active.iter().any(|clip| clip.blend.removes_alpha() || clip.layer_item.is_some() || clip.transition.is_some());
    let needs_masks = active.iter().any(|clip| clip.clipping || clip.matte.is_some());
    let mut media_inputs = Vec::new();
    let mut preview_seek_limits = std::collections::HashMap::new();
    let mut premultiplied_caption = false;
    let mut input_index = 0;
    for (clip_index, clip) in active.iter().enumerate() {
        if matches!(clip.kind, ClipKind::Text) || matches!(clip.layer_item, Some(LayerItem::FrameBuffer { .. } | LayerItem::Group { .. })) {
            media_inputs.push((None, *clip));
            continue;
        }
        if clip.value_at(TransformProperty::Scale, frame) <= 0.0 {
            // Preserve an empty mask so the clipped layer cannot attach to a previous item.
            if needs_masks { media_inputs.push((None, *clip)); }
            continue;
        }
        let shape_path = if let Some(source) = clip.source.as_deref().filter(|source| crate::svg_shape::is_source(source)) {
            let path = assets_dir.join(format!("preview-shape-{clip_index}.pam"));
            crate::svg_shape::write(source, &path)?;
            Some(path)
        } else if let Some(shape) = layer_shape(clip, project, frame) {
            let path = assets_dir.join(format!("preview-shape-{clip_index}.pam"));
            crate::shape_raster::write_still(clip, shape, frame, seconds(frame - clip.start_frame, project), &path)?;
            Some(path)
        } else {
            None
        };
        let local_frame = frame.saturating_sub(clip.start_frame);
        let plugin_source = crate::render_effect(
            clip, project, assets_dir, local_frame, 1, true,
            &AtomicBool::new(false), matches!(usage, RenderUsage::Export),
        )?;
        let source = plugin_source.as_deref().or_else(|| shape_path.as_deref()).or_else(|| {
            clip.source
                .as_deref()
                .filter(|source| !source.is_empty())
                .map(Path::new)
        });
        let Some(source) = source else {
            if needs_masks {
                media_inputs.push((None, *clip));
            }
            continue;
        };
        if shape_path.is_none() && plugin_source.is_none() && !source.is_file() {
            if matches!(usage, RenderUsage::Export) {
                return Err(format!("Media file is missing: {}", source.display()));
            }
            continue;
        }
        let mut input_path = source;
        let animation;
        if plugin_source.is_some() {
            // The renderer already sampled this exact clip-local frame.
            command.args(["-threads", "1"]);
        } else if matches!(clip.kind, ClipKind::Image) {
            animation = crate::portrait::animation_input(&mut command, source, &assets_dir, clip_index)?;
            if let Some(path) = &animation {
                input_path = path;
                preview_seek_limits.insert(clip.id, 0.);
            } else {
                command.args(["-threads", "1"]);
            }
        } else {
            let logical_target = seconds(clip.source_start_frame, project)
                + seconds(local_frame, project) * clip.playback.rate();
            let target = if crate::speed::animated(clip) {
                let length = crate::media_audio::duration(source)?
                    / (f64::from(project.frame_rate_den) / f64::from(project.frame_rate_num));
                let position = crate::speed::position(clip, local_frame as f64, length);
                retime::source_timestamp(position, project, crate::speed::reverse(clip))
                    .filter(|&t| t < length * f64::from(project.frame_rate_den) / f64::from(project.frame_rate_num))
            } else if clip.playback.percent < 0. {
                // Framesync adds one microsecond below; sample strictly before the cursor.
                crate::media_audio::reverse_cursor(crate::media_audio::duration(source)?, logical_target, clip.playback.looped)
                    .map(|end| (end - 0.000002).max(0.))
            } else if matches!(clip.kind, ClipKind::Video) && clip.playback.looped {
                Some(crate::media_audio::loop_seek(source, logical_target)?)
            } else if matches!(clip.kind, ClipKind::Video) && logical_target > 0.
                && logical_target >= crate::media_audio::duration(source)? {
                None
            } else {
                Some(logical_target)
            };
            let Some(target) = target else {
                if needs_masks { media_inputs.push((None, *clip)); }
                continue;
            };
            if clip.playback.percent == 100. && !clip.playback.looped && !crate::speed::animated(clip) {
                seek_input_seconds(&mut command, target);
            } else {
                let seek = (target - 2.0).max(0.0);
                seek_input_seconds(&mut command, seek);
                command.arg("-noaccurate_seek");
                preview_seek_limits.insert(clip.id, target - seek);
            }
        }
        command.arg("-i").arg(input_path);
        input_index += 1;
        media_inputs.push((Some(input_index), *clip));
        if let Some(path) = &clip.transition_rule_file {
            command.args(["-protocol_whitelist", "file,pipe", "-i"]).arg(path);
            input_index += 1;
        }
    }
    let last_clipped = media_inputs.iter().rposition(|(_, clip)| clip.clipping || clip.matte.is_some());
    let mut mask = Mask::new(cw, ch, "1", 1.0);
    matte::prepare(project, media_inputs.iter().map(|(_, c)| *c),
        matte::Sample::Still(frame, StillOptions { full_size, preserve_alpha, usage }),
        assets_dir, &mut command, input_index, &mut mask)?;

    let precise_pts = if preview_seek_limits.is_empty() { "" } else { ",settb=AVTB" };
    let mut filters = vec![format!("[0:v]setpts=PTS-STARTPTS{precise_pts}[base]")];
    let mut video_label = "base".to_owned();
    if [cw, ch] != [width, height] {
        filters.push(format!("[base]format=rgba,pad={cw}:{ch}:(ow-iw)/2:(oh-ih)/2:color=black@0[expanded]"));
        video_label = "expanded".into();
    }
    let resolution_scale =
        (width as f32 / project.width as f32).min(height as f32 / project.height as f32);
    for (index, (input_index, clip)) in media_inputs.iter().enumerate() {
        let original = *clip;
        let mut remaining = crate::standard::remaining_draw(original);
        let clip = remaining.as_ref();
        if let Some(item) = &clip.layer_item {
            apply_capture(&mut filters, &mut video_label, original, item, project, index,
                *input_index, Some(frame), width, height, usage, &assets_dir)?;
            continue;
        }
        if let Some(input_index) = input_index {
            if original.transition.is_some() {
                video_label = render_transition(&mut filters, &video_label, *input_index, original, project,
                    Some(frame), usage, [cw, ch], resolution_scale, "1", 1., &assets_dir)?;
                continue;
            }
            let media_label = format!("preview_media{index}");
            let output_label = format!("preview_video{index}");
            let projection = clip.depth.projection().unwrap_or(1.0);
            let zoom = (clip.value_at(TransformProperty::Scale, frame) / 100.).max(0.) * projection;
            let bounded = needs_viewport_zoom(clip, projection, project);
            let scale = if bounded { resolution_scale } else { zoom * resolution_scale };
            let (factor, absolute) = opacity_effect_value(&clip.effects, usage, frame);
            let opacity = if absolute {
                factor
            } else {
                let opacity = clip.value_at(TransformProperty::Opacity, frame);
                factor * f64::from((opacity / 100.0).clamp(0.0, 1.0)
                    * visual_fade_value(clip, frame, project))
            };
            let position_x = clip.value_at(TransformProperty::PositionX, frame) * projection;
            let position_y = clip.value_at(TransformProperty::PositionY, frame) * projection;
            let rotation = clip.value_at(TransformProperty::Rotation, frame);
            let (overlay_width, overlay_height) = if let Some(shape) = clip.geometry_at(frame) {
                let (width, height) = shape_size(clip, shape, project, frame);
                (
                    (width * scale).ceil().max(1.0) as u32,
                    (height * scale).ceil().max(1.0) as u32,
                )
            } else {
                (
                    (project.width as f32 * scale).round().max(1.0) as u32,
                    (project.height as f32 * scale).round().max(1.0) as u32,
                )
            };
            let flip = if clip.flip_horizontal { "hflip," } else { "" };
            let rotate_filter = if rotation != 0.0 {
                rotation_filter(rotation, false)
            } else {
                String::new()
            };
            let (rotate_filter, position_x, position_y) = if bounded {
                let viewport = viewport_zoom(width, height, zoom, position_x * resolution_scale, position_y * resolution_scale);
                (format!("{rotate_filter}{viewport}"), 0., 0.)
            } else { (rotate_filter, position_x, position_y) };
            let (effects, resized, draw) = effect_chain(&original.effects, resolution_scale, original, project, Some(frame), &assets_dir)?;
            let (px, py) = draw.place(format!("{:.2}", position_x * resolution_scale), format!("{:.2}", position_y * resolution_scale), projection * resolution_scale, "t");
            // Synthetic mesh layers already have preview dimensions and straight RGBA.
            let mesh_plane = layers.as_ptr_range().contains(&std::ptr::from_ref(original))
                && !crate::meshes::postprocess(original) && [overlay_width, overlay_height] == [width, height];
            let media_source = if let Some(&end) = preview_seek_limits.get(&clip.id) {
                // Framesync samples the prior decoded frame at time zero.
                if matches!(clip.kind, ClipKind::Image) {
                    animated_image_source(*input_index, clip, project, Some(frame))
                } else if clip.playback.looped {
                    format!("[{input_index}:v]settb=AVTB,setpts=PTS-round({end:.9}/TB)-1")
                } else {
                    format!("[{input_index}:v]{RETIME_VIDEO_EOF},setpts=PTS-round({end:.9}/TB)-1")
                }
            } else {
                let input_scale = background_input_scale(clip, project);
                format!("[{input_index}:v]setpts=PTS-STARTPTS{input_scale}")
            };
            let prepared = media_plane(media_source, &effects, flip, resized, clip);
            if mesh_plane {
                filters.push(format!("{prepared}format=rgba[{media_label}]"));
            } else {
                let scale_filter = if resized || (clip.native_image_size && clip.shape.is_none()) {
                    effect_scale(clip, project, &format!("{scale:.9}"))
                } else if clip.shape.is_some() {
                    format!("scale={overlay_width}:{overlay_height}")
                } else {
                    format!("scale={overlay_width}:{overlay_height}:force_original_aspect_ratio=decrease")
                };
                filters.push(format!("{prepared}{scale_filter},format=rgba,colorchannelmixer=aa={opacity:.4}{rotate_filter}[{media_label}]"));
            }
            if !clip.blend.is_normal() || last_clipped.is_some_and(|last| index <= last) {
                let canvas = format!("preview_canvas{index}");
                let plane = format!("preview_plane{index}");
                filters.push(format!(
                    "color=c=black@0:s={cw}x{ch}:r=1:d=1,format=rgba{precise_pts}[{canvas}]"
                ));
                filters.push(format!(
                    "[{canvas}][{media_label}]overlay=x='(W-w)/2+{px}':y='(H-h)/2+{py}':format=auto:alpha=straight[{plane}]"
                ));
                let next_is_clipped = media_inputs[index + 1..].first().is_some_and(|(_, next)| next.clipping);
                let plane = mask.apply(
                    &mut filters, index, plane, clip.clipping, None, next_is_clipped,
                );
                crate::blend::composite(clip.blend, &mut filters, &video_label, &plane, &output_label, composite_alpha);
            } else {
                filters.push(format!(
                    "[{video_label}][{media_label}]overlay=x='(W-w)/2+{px}':y='(H-h)/2+{py}'{}[{output_label}]",
                    if resized || composite_alpha || full_size || clip.playback.rate() != 1.0 { ":format=auto:alpha=straight" } else { "" }
                ));
            }
            video_label = output_label;
            continue;
        }
        if !matches!(clip.kind, ClipKind::Text) {
            if last_clipped.is_some_and(|last| index <= last) {
                let plane = format!("preview_empty{index}");
                filters.push(format!(
                    "color=c=black@0:s={cw}x{ch}:r=1:d=1,format=rgba[{plane}]"
                ));
                let next_is_clipped = media_inputs[index + 1..].first().is_some_and(|(_, next)| next.clipping);
                let plane = mask.apply(
                    &mut filters, index, plane, clip.clipping, None, next_is_clipped,
                );
                filters.push(format!(
                    "[{video_label}][{plane}]overlay=x=0:y=0:format=auto:alpha=straight[preview_video{index}]"
                ));
                video_label = format!("preview_video{index}");
            }
            continue;
        }
        let animated = clip.has_text_animation();
        let mut timer_text = clip.timer.map(|timer| timer.text(
            frame.saturating_sub(clip.start_frame), clip.duration_frames,
            f64::from(project.frame_rate_num) / f64::from(project.frame_rate_den),
        ));
        // Rich text and replacement rules read clip.name. Plain timers can
        // write the formatted digits directly without copying the clip.
        if timer_text.is_some() && (animated || typewriter::style(clip, false).is_some()
            || !crate::caption_tags::replacement::configured_rules().is_empty())
        {
            remaining.to_mut().name = timer_text.take().unwrap();
        }
        let clip = remaining.as_ref();
        let caption_text = timer_text.as_deref().unwrap_or(&clip.name);
        let parsed = if timer_text.is_none() { crate::caption_tags::for_render(clip) } else { None };
        let text_style = animated.then(|| clip.text_style_at(frame)).flatten();
        let render_style = text_style.as_ref().or(clip.text_style.as_ref());
        let styled = if animated { None } else { typewriter::style(clip, parsed.is_some()) };
        let styled_style = if animated { render_style } else { styled.as_deref() };
        let projection = clip.depth.projection().unwrap_or(1.0);
        let zoom = (clip.value_at(TransformProperty::Scale, frame) / 100.).max(0.) * projection;
        let bounded = needs_viewport_zoom(clip, projection, project);
        let scale = if bounded { resolution_scale } else { zoom * resolution_scale };
        let (factor, absolute) = opacity_effect_value(&clip.effects, usage, frame);
        let opacity = if absolute {
            factor
        } else {
            let opacity = original.value_at(TransformProperty::Opacity, frame);
            factor * f64::from((opacity / 100.0).clamp(0.0, 1.0)
                * visual_fade_value(clip, frame, project))
        };
        let position_x = clip.value_at(TransformProperty::PositionX, frame) * projection * resolution_scale;
        let position_y = clip.value_at(TransformProperty::PositionY, frame) * projection * resolution_scale;
        let rotation = clip.value_at(TransformProperty::Rotation, frame);
        let output_label = format!("preview_text{index}");
        let font_size = render_style.map_or_else(
            || (48.0 * scale).round().max(1.0).to_string(),
            |style| (f32::from(style.font_size) * scale).round().max(1.0).to_string(),
        );
        let ink_filter = caption_filters(clip, render_style, parsed.is_some(), &font_size,
            if scale == 0. { "0" } else { "1" }, scale, caption_text, project, &assets_dir)?;

        let isolated = !clip.blend.is_normal() || last_clipped.is_some_and(|last| index <= last);
        if clip.text_style.as_ref().is_some_and(|style| style.split_by_character)
            && let Some(style) = styled_style

        {
            let plane = divided_caption(&mut filters, original, clip, style, parsed.as_ref(), project, &assets_dir, frame,
                usage, width, height, scale, resolution_scale, &ink_filter, bounded.then_some(zoom))?;
            if isolated {
                let canvas = format!("preview_textcanvas{index}");
                let positioned = format!("preview_textpositioned{index}");
                filters.push(format!("color=c=black@0:s={cw}x{ch}:r=1:d=1,format=rgba[{canvas}]"));
                filters.push(format!("[{canvas}][{plane}]overlay=x='(W-w)/2':y='(H-h)/2':format=auto:alpha=straight[{positioned}]"));
                let next_is_clipped = media_inputs[index + 1..].first().is_some_and(|(_, next)| next.clipping);
                let plane = mask.apply(&mut filters, index, positioned, clip.clipping, None, next_is_clipped);
                crate::blend::composite(clip.blend, &mut filters, &video_label, &plane, &output_label, composite_alpha);
            } else {
                filters.push(format!("[{video_label}][{plane}]overlay=x='(W-w)/2':y='(H-h)/2':format=auto:alpha=straight[{output_label}]"));
            }
            video_label = output_label;
            continue;
        }
        let (effects, _, draw) = effect_chain(&original.effects, resolution_scale, original, project, Some(frame), &assets_dir)?;
        let flip = if clip.flip_horizontal { "hflip," } else { "" };
        let direct = styled_style.is_none() && !bounded && rotation == 0. && !clip.flip_horizontal
            && effects.is_empty() && ink_filter.is_empty() && !(preserve_alpha && clip.fade != Default::default()) && !isolated;
        if direct && opacity == 0. && !preserve_alpha {
            continue;
        }
        let [tw, th] = caption_plane(clip, width, height, projection * resolution_scale);
        let (drawtext, x_anchor, y_anchor) = if let Some(style) = styled_style {
            (typewriter::filter(clip, style, parsed.as_ref(), project, &assets_dir.join(format!("preview-text-{index}.ass")),
                tw, th, scale, Some(frame), isolated, None)?, "", "")

        } else {
            let path = prepare_caption_text_value(caption_text, clip.text_style.as_ref(),
                assets_dir.join(format!("preview-text-{index}.txt")), "Could not prepare preview text")?;
            let (draw, x, y) = caption_drawtext(render_style, &format!("textfile='{path}':expansion=none"), &font_size, &font_size, scale);
            (if scale == 0.0 { format!("{draw}:enable=0") } else { draw }, x, y)
        };
        if direct {
            let draw = format_args!("{drawtext}:x='{x_anchor}+({position_x:.2})':y='{y_anchor}+({position_y:.2})':alpha={opacity:.4}");
            if output.is_none() && preserve_alpha {
                // On transparent black drawtext writes premultiplied RGB and squares
                // font alpha. White ink measures coverage, including overlapping strokes.
                // When the ink already has a full green channel, it is its own
                // coverage pass. Keep the separate mask for darker outlines.
                if render_style.is_none_or(|s| s.fill & 0xff00 == 0xff00
                    && (s.outline_width == 0 || s.outline & 0xff00 == 0xff00))
                {
                    filters.push(format!("[{video_label}]{draw},format=rgba,split[paint][coverage]"));
                    filters.push("[coverage]extractplanes=g[mask]".into());
                } else {
                    filters.push(format!("[{video_label}]split[ink][coverage]"));
                    filters.push(format!("[ink]{draw}[paint]"));
                    filters.push(format!("[coverage]{draw}:fontcolor=white:bordercolor=white,format=rgba,extractplanes=g[mask]"));
                }
                filters.push(format!("[paint][mask]alphamerge,format=bgra[{output_label}]"));
                premultiplied_caption = true;
            } else {
                filters.push(format!("[{video_label}]{draw}[{output_label}]"));
            }
        } else {
            let rotate_filter = if rotation != 0.0 { rotation_filter(rotation, false) } else { String::new() };
            let (rotate_filter, position_x, position_y) = if bounded {
                let viewport = viewport_zoom(width, height, zoom, position_x, position_y);
                (format!("{rotate_filter}{viewport}"), 0., 0.)
            } else { (rotate_filter, position_x, position_y) };
            let (px, py) = draw.place(format!("{position_x:.2}"), format!("{position_y:.2}"), projection * resolution_scale, "t");
            let plane_label = format!("preview_textplane{index}");
            let drawtext = if styled_style.is_some() { drawtext } else { format!("{drawtext}:x='{x_anchor}':y='{y_anchor}'") };
            filters.push(format!(
                "color=c=black@0:s={tw}x{th}:r=1:d=1,format=rgba,{drawtext}{ink_filter},{effects}{flip}colorchannelmixer=aa={opacity:.4}{rotate_filter}[{plane_label}]"
            ));
            if isolated {
                let canvas = format!("preview_textcanvas{index}");
                let positioned = format!("preview_textpositioned{index}");
                filters.push(format!(
                    "color=c=black@0:s={cw}x{ch}:r=1:d=1,format=rgba[{canvas}]"
                ));
                filters.push(format!(
                    "[{canvas}][{plane_label}]overlay=x='(W-w)/2+{px}':y='(H-h)/2+{py}':format=auto:alpha=straight[{positioned}]"
                ));
                let next_is_clipped = media_inputs[index + 1..].first().is_some_and(|(_, next)| next.clipping);
                let plane = mask.apply(
                    &mut filters, index, positioned, clip.clipping, None, next_is_clipped,
                );
                crate::blend::composite(clip.blend, &mut filters, &video_label, &plane, &output_label, composite_alpha);
            } else {
                filters.push(format!(
                    "[{video_label}][{plane_label}]overlay=x='(W-w)/2+{px}':y='(H-h)/2+{py}':format=rgb:alpha=straight[{output_label}]"
                ));
            }
        }
        video_label = output_label;
    }
    if [cw, ch] != [width, height] {
        filters.push(format!("[{video_label}]crop={width}:{height}[viewport]"));
        video_label = "viewport".into();
    }
    if composite_alpha && !preserve_alpha {
        filters.push(format!("[{video_label}]format=gbrap,premultiply=inplace=1,format=rgb24[flattened]"));
        video_label = "flattened".into();
    }
    attach_video_graph(&mut command, filters, &assets_dir, &video_label)?;
    command.args(["-frames:v", "1"]);
    if let Some(path) = output {
        command.args(["-update", "1"]);
        if !full_size && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("png")) {
            command.args(["-compression_level", "1"]);
        }
        command.arg(path);
    } else {
        // GPUI and the frame-by-frame encoder both consume packed BGRA.
        command.args(["-threads", "1", "-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"]);
    }
    let result = command.output().map_err(|error| format!("Could not start FFmpeg preview: {error}"))?;
    if !result.status.success() {
        if let Some(path) = output { let _ = fs::remove_file(path); }
        let detail = String::from_utf8_lossy(&result.stderr);
        return Err(format!("FFmpeg preview failed: {}", detail.trim()));
    }
    let mut pixels = result.stdout;
    if premultiplied_caption {
        // Convert only covered edges. FFmpeg can skip unpremultiply when the
        // stream's alpha metadata is straight despite drawtext's RGB values.
        for block in pixels.chunks_mut(256) {
            if block == &[0; 256][..block.len()] { continue; }
            for pixel in block.chunks_exact_mut(4) {
                let alpha = u16::from(pixel[3]);
                if alpha == 0 || alpha == 255 { continue; }
                for channel in &mut pixel[..3] {
                    *channel = ((u16::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
    }
    Ok((width, height, pixels))
}

// The anchor sits at the centre of the transparent plane until overlay. Reserve
// the part of the viewport exposed by translation before rasterizing the text.
fn caption_plane(clip: &Clip, width: u32, height: u32, scale: f32) -> [u32; 2] {
    let extent = |side: u32, position: f32, keys: &[svvm_core::animation::Keyframe]| {
        let offset = position.abs().max(keys.first().map_or(0., |k| k.value.abs()))
            .max(channel_extent(keys, f32::MAX));
        side + 2 * ((offset * scale).ceil() as u32).min(side.div_ceil(2))
    };
    let w = extent(width, clip.position_x, &clip.position_x_keyframes);
    let h = extent(height, clip.position_y, &clip.position_y_keyframes);
    if u64::from(w) * u64::from(h) > 8192 * 8192 { [width, height] } else { [w, h] }
}

fn divided_caption(
    filters: &mut Vec<String>, original: &Clip, clip: &Clip, style: &TextStyle,
    parsed: Option<&crate::caption_tags::Parsed>, project: &Project, assets: &Path, frame: u64,
    usage: RenderUsage, width: u32, height: u32, scale: f32, resolution_scale: f32,
    ink: &str, bounded_zoom: Option<f32>,
) -> Result<String, String> {
    let mut previous = format!("divided_caption{}", clip.id);
    filters.push(format!("color=c=black@0:s={width}x{height}:r=1:d=1,format=rgba[{previous}]"));
    if scale <= 0. { return Ok(previous); }
    let mut glyphs = Vec::new();
    let runs = parsed.map_or(&clip.decorations, |p| &p.decorations);
    let largest = runs.iter().map(|r| r.scale as f32).fold(1., f32::max);
    let padding = f32::from(style.outline_width) * 2.;
    let side = ((scale * (f32::from(style.font_size) * largest * 3. + padding)).ceil() as u32)
        .clamp(8, width.max(height).saturating_mul(2).max(8)).next_multiple_of(2);
    let path = assets.join(format!("divided-{}.ass", clip.id));
    typewriter::filter(clip, style, parsed, project, &path, side, side, scale, Some(frame), true, Some(&mut glyphs))?;
    let fps = project.frame_rate_num as f64 / project.frame_rate_den as f64;
    let projection = clip.depth.projection().unwrap_or(1.) * resolution_scale;
    let flip = if clip.flip_horizontal { "hflip," } else { "" };
    let mut glyph_clip = original.clone();
    for glyph in glyphs {
        let frame_at = frame - glyph.start;
        glyph_clip.duration_frames = glyph.end - glyph.start;
        glyph_clip.id = u64::from(svvm_core::animation::random_seed(clip.id, glyph.id));
        let (effects, _, draw) = effect_chain(&glyph_clip.effects, resolution_scale, &glyph_clip, project, Some(frame_at), assets)?;
        let (factor, absolute) = opacity_effect_value(&glyph_clip.effects, usage, frame_at);
        let opacity = if absolute { factor } else {
            let alpha = divided::opacity(frame_at - clip.start_frame, glyph_clip.duration_frames, fps,
                clip.fade.in_seconds, clip.fade.out_seconds);
            factor * alpha * f64::from((clip.value_at(TransformProperty::Opacity, frame_at) / 100.).clamp(0., 1.))
        };
        if opacity <= 0. { continue; }
        let transformed = format!("divided_glyph{}_{}", clip.id, glyph.id);
        let output = format!("divided_mix{}_{}", clip.id, glyph.id);
        let rotation = clip.value_at(TransformProperty::Rotation, frame_at);
        let mut transform = if rotation != 0. { rotation_filter(rotation, false) } else { String::new() };
        let x = clip.value_at(TransformProperty::PositionX, frame_at) * projection;
        let y = clip.value_at(TransformProperty::PositionY, frame_at) * projection;
        let (x, y) = if let Some(zoom) = bounded_zoom {
            transform.push_str(&viewport_zoom(width, height, zoom, x + glyph.x * zoom, y + glyph.y * zoom));
            (0., 0.)
        } else { (x + glyph.x, y + glyph.y) };
        let (px, py) = draw.place(format!("{x:.2}"), format!("{y:.2}"), projection, "t");
        filters.push(format!(
            "color=c=black@0:s={side}x{side}:r=1:d=1,format=rgba,{}{ink},{effects}{flip}colorchannelmixer=aa={opacity:.6}{transform}[{transformed}]",
            glyph.filter
        ));
        filters.push(format!(
            "[{previous}][{transformed}]overlay=x='(W-w)/2+({px})':y='(H-h)/2+({py})':format=auto:alpha=straight[{output}]"
        ));
        previous = output;
    }
    Ok(previous)
}

fn attach_video_graph(command: &mut Command, filters: Vec<String>, assets: &Path, output: &str) -> Result<(), String> {
    let graph = filters.join(";");
    // swscale creates a worker pool per scale/format conversion, not per movie.
    let limit = match filters.len() { 0..=60 => 6, 61..=120 => 4, _ => 2 };
    let threads = thread::available_parallelism().map_or(1, |n| n.get().min(limit));
    command.arg("-filter_complex_threads").arg(threads.to_string());
    // Perspective near the camera can request enormous intermediate frames.
    command.args(["-max_alloc", "536870912"]);
    // Animated stacks can exceed Linux's 128 KiB per-argument limit.
    if graph.len() >= 128 * 1024 {
        let path = assets.join("graph.ffgraph");
        fs::write(&path, graph).map_err(|e| format!("フィルターの保存に失敗しました: {e}"))?;
        command.arg("-/filter_complex").arg(path);
    } else {
        command.arg("-filter_complex").arg(graph);
    }
    command.arg("-map").arg(format!("[{output}]"));
    Ok(())
}

fn capture_canvas<'a>([w, h]: [u32; 2], mut clips: impl Iterator<Item=&'a Clip>) -> Result<[u32;2], String> {
    if !clips.any(|c| matches!(c.layer_item, Some(LayerItem::FrameBuffer { frame_out: true, .. }))) {
        return Ok([w,h]);
    }
    // ponytail: half a viewport of overscan on each side; tile before increasing the raster budget.
    let expanded = [w + 2*w.div_ceil(2), h + 2*h.div_ceil(2)];
    if u64::from(expanded[0])*u64::from(expanded[1]) > 8192*8192 {
        return Err("画面外描画の作業領域が大きすぎます".into());
    }
    Ok(expanded)
}

fn animated_dimensions(clip: &Clip) -> bool {
    clip.width_keyframes.len() > 1 || clip.height_keyframes.len() > 1
        || clip.line_path.as_ref().is_some_and(|path| path.animated())
        // Partial or offset strokes can also expose a projecting dash cap.
        || clip.line_thickness_keyframes.len() > 1 || clip.line_length_rate_keyframes.len() > 1
        || clip.line_dash_offset_keyframes.len() > 1
}

fn shape_video_needed(clip: &Clip) -> bool {
    clip.geometry().is_some_and(|s| s.kind == ShapeKind::AudioSpectrum && clip.source.is_some()
        || s.kind == ShapeKind::ConcentrationLine && s.concentration.speed > 0.
        && s.concentration.density > 0. && s.concentration.density < 100. && s.concentration.center_width < 100.)
        || animated_dimensions(clip) || clip.stroke_keyframes.len() > 1
        || clip.superformula_m_keyframes.len() > 1 || clip.superformula_n_keyframes.len() > 1
        || clip.center_angle_keyframes.len() > 1 || clip.center_angle_base_keyframes.len() > 1
        || clip.round_keyframes.len() > 1 || clip.dent_keyframes.len() > 1
}

fn shape_timebase(clip: &Clip, project: &Project) -> String {
    if shape_video_needed(clip) {
        format!("settb={}/{},", project.frame_rate_den, project.frame_rate_num)
    } else {
        String::new()
    }
}

fn shape_video(clip: &Clip, project: &Project, range: std::ops::Range<u64>, fps: &str,
    path: &mut PathBuf, cancel: &AtomicBool, pam_budget: &mut u64) -> Result<(), String> {
    use std::io::Write;
    let mut frames = clip.start_frame.max(range.start)..range.end.min(clip.start_frame + clip.duration_frames);
    // FFV1 needs constant dimensions. Center each raster in its largest sampled
    // extent; overshooting curves can exceed both endpoint values.
    let canvas = if animated_dimensions(clip) {
        let mut size = [1, 1];
        for frame in frames.clone() {
            if cancel.load(Ordering::Relaxed) { return Err(EXPORT_CANCELLED.into()); }
            let shape = clip.geometry_at(frame).expect("validated shape");
            let [w, h] = crate::shape_raster::dimensions(clip, shape, frame)?;
            size[0] = size[0].max(w);
            size[1] = size[1].max(h);
        }
        if size[0] * size[1] > 8192 * 8192 { return Err("図形のアニメーション範囲が大きすぎます。".into()); }
        Some(size)
    } else { None };
    // Small sequences are already self-delimiting images. Bound raw storage
    // across the graph; keep lossless FFV1/NUT for larger rasters.
    let [w, h] = match canvas {
        Some(size) => size,
        None => crate::shape_raster::dimensions(clip, clip.geometry_at(frames.start).expect("validated shape"), frames.start)?,
    };
    let bytes = (w as u64 * h as u64 * 4 + 128).saturating_mul(frames.end - frames.start);
    let mut render = |output: &mut dyn Write| {
        let mut stream = std::io::BufWriter::new(output);
        for frame in frames.by_ref() {
            if cancel.load(Ordering::Relaxed) { return Err(EXPORT_CANCELLED.to_owned()); }
            let shape = layer_shape(clip, project, frame).expect("validated shape");
            crate::shape_raster::write_clip_frame(clip, shape, frame, seconds(frame - clip.start_frame, project), canvas, &mut stream)?;
        }
        stream.flush().map_err(|e| format!("Could not flush shape frames: {e}"))
    };
    if bytes <= *pam_budget {
        *pam_budget -= bytes;
        let mut file = fs::File::create(path).map_err(|e| format!("Could not create shape sequence: {e}"))?;
        return render(&mut file);
    }
    path.set_extension("nut");
    let mut child = Command::new("ffmpeg")
        .args(["-v","error","-f","image2pipe","-framerate",fps,"-c:v","pam","-i","pipe:0",
            "-c:v","ffv1","-threads","2","-pix_fmt","bgra"])
        .arg(path).stdin(Stdio::piped()).spawn().map_err(|e| format!("Could not start shape encoder: {e}"))?;
    let result = render(&mut child.stdin.take().unwrap());
    if result.is_err() { let _ = child.kill(); }
    let _wait = profile::Timer::start("shape_encoder_wait");
    let status = child.wait().map_err(|e| format!("Could not wait for shape encoder: {e}"))?;
    result?;
    if !status.success() { return Err(format!("Could not encode shape {}: {status}", clip.id)); }
    Ok(())
}

fn layer_shape(clip: &Clip, project: &Project, frame: u64) -> Option<Shape> {
    let mut shape = clip.geometry_at(frame)?;
    if clip.layer_item.is_some() { shape.color_argb = 0xffff_ffff; }
    // A uniform background needs only one source pixel. An inset outline
    // must be drawn at scene resolution before effects and item scaling.
    if shape.kind == ShapeKind::Background
        && (clip.stroke_keyframes.len() > 1 || shape.stroke_thickness.is_some_and(|n| n > 0. && 2. * n < project.width.min(project.height) as f32))
    {
        (shape.width, shape.height) = (project.width as f32, project.height as f32);
        shape.kind = ShapeKind::Rectangle;
    }
    Some(shape)
}

// Capture the already composited layers at the current timestamp. The source of an
// EffectItem is the scene, not its mask: only mask geometry follows the item transform.
fn apply_capture(filters: &mut Vec<String>, base: &mut String, clip: &Clip, item: &LayerItem,
    project: &Project, index: usize, input: Option<usize>, frame: Option<u64>, width: u32, height: u32,
    usage: RenderUsage, assets: &Path) -> Result<(), String> {
    if matches!(item, LayerItem::Group { .. }) { return Err("Group must be resolved before compositing".into()); }
    let ratio = (width as f32 / project.width as f32).min(height as f32 / project.height as f32);
    let (effects, _, draw) = effect_chain(&clip.effects, ratio, clip, project, frame, assets)?;
    let value = |property, time| match frame {
        Some(f) => clip.value_at(property, f).to_string(),
        None => value_expression(clip, property, project, time),
    };
    let projection = clip.depth.projection().unwrap_or(0.);
    let offset = |property| format!("({})*{}", value(property, "t"), projection*ratio);
    let (x,y) = draw.place(offset(TransformProperty::PositionX), offset(TransformProperty::PositionY), projection*ratio, "t");
    let zoom = value(TransformProperty::Scale, "t");
    let visible = if frame.is_some() { "1".into() } else { visual_enable(clip, &zoom, 0, None) };
    let (opacity, animated) = if let Some(f) = frame {
        let (factor, absolute) = opacity_effect_value(&clip.effects, usage, f);
        let fade = visual_fade_value(clip, f, project);
        let alpha = if absolute { factor } else { factor * f64::from(clip.value_at(TransformProperty::Opacity, f) * fade / 100.) };
        (alpha.to_string(), false)
    } else {
        visual_alpha(clip, project, clip.duration_frames, "T")
    };
    let opacity = plane_alpha(clip.id, &opacity, animated);
    let rotate = if clip.rotation != 0. || !clip.rotation_keyframes.is_empty() {
        rotation_filter(value(TransformProperty::Rotation, "t"), frame.is_none() && !clip.rotation_keyframes.is_empty())
    } else { String::new() };
    let clear = matches!(item, LayerItem::FrameBuffer { clear_background: true, .. });
    let alpha = matches!(item, LayerItem::FrameBuffer { alpha: true, .. } | LayerItem::Effect { .. });
    let keep = if clear { format!("lutrgb=r=0:g=0:b=0:a=0:enable='{visible}'") } else { "null".into() };
    let opaque = if alpha { "" } else { "premultiply=inplace=1,lutrgb=a=255," };
    let crop = if matches!(item, LayerItem::FrameBuffer { frame_out: true, .. }) { String::new() } else { format!("crop={width}:{height},") };
    filters.push(format!("[{base}]format=rgba,split[under{index}][capture{index}];[under{index}]{keep}[kept{index}];[capture{index}]{crop}{opaque}{effects}format=rgba[processed{index}]"));
    let flip = if clip.flip_horizontal { "hflip," } else { "" };
    let mut px = format!("(W-w)/2+({x})");
    let mut py = format!("(H-h)/2+({y})");
    match item {
        LayerItem::Effect { mask, invert, .. } => {
            let input = input.ok_or("Missing effect mask")?;
            let size = if frame.is_none() && animated_dimensions(clip) {
                "iw:ih".to_owned()
            } else {
                let shape = clip.geometry_at(frame.unwrap_or(clip.start_frame)).unwrap_or(*mask);
                let (w, h) = shape_size(clip, shape, project, frame.unwrap_or(clip.start_frame));
                format!("{}:{}", (w*ratio).round().max(1.), (h*ratio).round().max(1.))
            };
            let pts = if frame.is_some() { "PTS-STARTPTS".into() } else {
                format!("PTS-STARTPTS+{}", clip.start_frame)
            };
            let tb = if frame.is_some() { String::new() } else { shape_timebase(clip, project) };
            let mut feather = String::from("alphaextract,");
            let mut padding = String::new();
            let sigma = clip.value_at(TransformProperty::MaskBlur, frame.unwrap_or(clip.start_frame)) * ratio;
            let animated = frame.is_none() && clip.mask_blur_keyframes.len() > 1;
            if animated || sigma > 0. {
                let extent = if animated { channel_extent(&clip.mask_blur_keyframes, 250.) * ratio } else { sigma };
                let pad = (extent * 3.).ceil() as u32;
                // Normal masks may extend beyond the viewport; inverted masks
                // are clipped to the input bounds before the Gaussian pass.
                let pad_filter = format!("pad=iw+{0}:ih+{0}:{pad}:{pad}:black", 2*pad);
                if *invert {
                    write!(feather, "{pad_filter},").unwrap();
                } else {
                    padding = format!(",{pad_filter}@0");
                }
                if animated {
                    let curve = format!("clip({},0,250)*{ratio}", value(TransformProperty::MaskBlur, "T"));
                    animated_blur(&mut feather, clip.id, clip.effects.len(), &curve, "steps=4");
                } else {
                    write!(feather, "gblur=sigma={sigma}:steps=4,").unwrap();
                }
                write!(feather, "crop=iw-{0}:ih-{0}:{pad}:{pad},", 2*pad).unwrap();
            }
            if *invert { feather.push_str("negate,"); }
            let feather = feather.trim_end_matches(',');
            filters.push(format!("[processed{index}]split=3[color{index}][srca{index}][matte{index}];[matte{index}]lutrgb=a=0{padding}[blank{index}];\
                [{input}:v]{tb}setpts={pts},{flip}scale={size}:flags=neighbor,format=rgba{rotate}[shape{index}];\
                [blank{index}][shape{index}]overlay=x='{px}':y='{py}':format=auto:alpha=straight,format=rgba,{feather}[mask{index}];\
                [srca{index}]alphaextract[coverage{index}];\
                [coverage{index}][mask{index}]blend=all_mode=multiply[maskedalpha{index}];\
                [color{index}][maskedalpha{index}]alphamerge[masked{index}]"));
            px = "(W-w)/2".into();
            py = "(H-h)/2".into();
        }
        LayerItem::FrameBuffer { .. } => {
            let scale = native_image_scale(&format!("({zoom})*{projection}/100"));
            filters.push(format!("[processed{index}]{flip}{scale},format=rgba{rotate}[masked{index}]"));
        }
        LayerItem::Group { .. } => unreachable!(),
    }
    let next = format!("captureout{index}");
    filters.push(format!("[masked{index}]format=rgba,{opacity}[draw{index}];[kept{index}][draw{index}]overlay=x='{px}':y='{py}':enable='{visible}':format=auto:alpha=straight[{next}]"));
    *base = next;
    Ok(())
}

fn draw_order(left: &Clip, right: &Clip) -> std::cmp::Ordering {
    // Animated depths have already been sampled before sorting.
    // Validated Z values are finite. Equal depths (including ±0) retain layer order.
    left.always_on_top.cmp(&right.always_on_top)
        .then_with(|| left.draw_z(0).partial_cmp(&right.draw_z(0)).unwrap())
}

// Ordered planes can cross; captures, clipping and effect-local transforms also
// consume depth before the final viewport projection.
pub(super) fn frame_composite(clip: &Clip) -> bool {
    if crate::meshes::matches(clip) { return true; }
    if clip.has_text_animation() || clip.text_style.as_ref().is_some_and(|style| style.split_by_character) { return true; }
    // drawtext counts the minus sign as a digit and is limited to signed 32-bit totals.
    if let Some(timer) = clip.timer {
        use crate::timer::TimerFormat::*;
        if matches!(timer.format, S | Ss | Sss | Ssss) && (timer.initial_value < 0. || timer.count_down
            || timer.initial_value + clip.duration_frames as f64 * timer.playback_rate / 100. >= i32::MAX as f64)
            || clip.text_style.as_ref().is_some_and(|s| s.vertical || s.letter_spacing != 0.) { return true; }
    }
    // FFmpeg cannot renegotiate changing plane sizes between chained filters.
    // Sample animated bounds before applying downstream effects on each frame.
    if clip.all_effects().filter_map(ClipEffect::active).any(|e| match e.base() {
        ClipEffect::Crop { .. } | ClipEffect::Margin { .. } => !e.keys().is_empty(),
        // The balloon follows scaled ink, but its rays must still reach the viewport edges.
        ClipEffect::Standard(data) if data.entry.spec.id == "ComicBalloonEffect" =>
            matches!(clip.kind, ClipKind::Text) && !clip.scale_keyframes.is_empty(),
        ClipEffect::Standard(data) => matches!(data.entry.spec.id, "ParticleOutputEffect" | "CameraShakeEffect")
            || (data.entry.spec.id == "MotionTrailEffect"
                && (!clip.position_x_keyframes.is_empty() || !clip.position_y_keyframes.is_empty()))
            || (data.entry.spec.id.starts_with("Camera") && !e.keys().is_empty())
            || crate::standard::moving_media(data) || crate::standard::noise::moving(data, e),
        _ => false,
    }) { return true; }
    !clip.z_keyframes.is_empty() && (clip.depth.ordered || clip.depth_test || clip.layer_item.is_some()
        || clip.clipping || clip.matte.is_some() || clip.effects.iter().any(|e| e.enabled() && !e.is_audio()))
        || !clip.transition_angle_keyframes.is_empty() && matches!(clip.transition_style,
            crate::document::TransitionStyle::DoubleOpenDoor { .. } | crate::document::TransitionStyle::DoubleSlideDoor { .. })
}

fn export_projection(clip: &Clip) -> Option<f32> {
    if clip.z_keyframes.is_empty() { clip.depth.projection() } else { Some(1.) }
}

// Avoid enormous intermediate planes, but don't magnify transparent padding
// when a small native image just needs to fill the canvas.
fn needs_viewport_zoom(clip: &Clip, projection: f32, project: &Project) -> bool {
    if !clip.z_keyframes.is_empty() { return true; }
    let zoom = projection * clip.scale.max(channel_extent(&clip.scale_keyframes, 100_000.))
        .max(clip.scale_keyframes.first().map_or(0., |k| k.value)) / 100.;
    if zoom <= 4. { return false; }
    if clip.native_image_size && clip.effects.is_empty()
        && let Some(source) = &clip.source
        && let Ok((_, _, Some((w,h)))) = crate::probe_import_media(Path::new(source))
    {
        let factor = zoom.max(projection);
        return w as f32 * factor > project.width as f32 * 4. || h as f32 * factor > project.height as f32 * 4.;
    }
    true
}

fn export_viewport_zoom(clip: &Clip, project: &Project, projection: f32) -> String {
    let projection = if clip.z_keyframes.is_empty() { format!("{projection:.9}") } else {
        let z = value_expression(clip, TransformProperty::PositionZ, project, "T");
        format!("(st(6,({z}));if(lt(ld(6),1000),1000/(1000-ld(6)),0))")
    };
    let projected = |property| format!("({})*{projection}", value_expression(clip, property, project, "T"));
    viewport_zoom(project.width, project.height, format!("({})/100", projected(TransformProperty::Scale)),
        projected(TransformProperty::PositionX), projected(TransformProperty::PositionY))
}

// Sample the visible rectangle in source coordinates. Transparent padding also
// supplies the outside color when the item moves offscreen or shrinks to zero.
fn viewport_zoom(width: u32, height: u32, zoom: impl std::fmt::Display, x: impl std::fmt::Display, y: impl std::fmt::Display) -> String {
    // Registers 0–4 are scratch space for position curves.
    let sample = |channel| format!("st(5,({zoom}));if(gt(ld(5),0),{channel}((W-1)/2+(X-(W-1)/2-({x}))/ld(5),(H-1)/2+(Y-(H-1)/2-({y}))/ld(5)),0)");
    format!(",format=gbrap,pad=w='max(iw,{width})+4':h='max(ih,{height})+4':x=(ow-iw)/2:y=(oh-ih)/2:color=black@0,geq=r='{}':g='{}':b='{}':a='{}',crop={width}:{height},format=rgba",
        sample("r"), sample("g"), sample("b"), sample("alpha"))
}

fn fitted_scale(project: &Project, scale_expr: &str) -> String {
    format!(
        "scale=w='max(2,trunc({}*({scale_expr})/100/2)*2)':h='max(2,trunc({}*({scale_expr})/100/2)*2)':force_original_aspect_ratio=decrease:eval=frame",
        project.width, project.height
    )
}

// A slow zoom can hold one integer raster size for dozens of frames. Evaluate
// with the actual post-effect dimensions. Framesync holds each scaled picture
// until the next change; never discard a frame with changing ink or alpha.
fn zoom_filter(percent: &str, stable: bool) -> String {
    let factor = format!("({percent})/100");
    let mut zoom = String::new();
    if stable && !percent.contains("st(") {
        write!(zoom, ",select='st(0,{factor});\
            st(1,not(eq(round(iw*ld(0)),round(iw*ld(2)))*eq(round(ih*ld(0)),round(ih*ld(2)))));\
            st(2,ld(0));eq(n,0)+ld(1)'").unwrap();
    }
    write!(zoom, ",{},format=rgba", native_image_scale(&factor)).unwrap();
    zoom
}

fn native_image_scale(factor: &str) -> String {
    format!("scale=w='max(1,round(iw*({factor})))':h='max(1,round(ih*({factor})))':eval=frame")
}

pub use svvm_core::scene::geometry::shape_size;

fn background_input_scale(clip: &Clip, project: &Project) -> String {
    // The solid source is one pixel. Pixel-space effects need scene dimensions
    // before clip zoom; otherwise the existing zoom stage scales it directly.
    if !clip.effects.is_empty() && clip.shape.is_some_and(|shape| shape.kind == ShapeKind::Background) {
        format!(",format=rgba,scale={}:{}:flags=neighbor", project.width, project.height)
    } else {
        String::new()
    }
}

// The last absolute effect supersedes item opacity, fades, and earlier effects.
fn opacity_effect_expression(
    effects: &[ClipEffect],
    usage: RenderUsage,
    project: &Project,
    time: &str,
) -> (String, bool, bool) {
    use std::fmt::Write;
    let mut curves = String::new();
    let mut constant_factor = 1.0;
    let mut absolute = false;
    for effect in effects.iter().rev().filter_map(ClipEffect::active) {
        match effect {
            ClipEffect::Opacity { percent, absolute: effect_absolute } => {
                constant_factor *= f64::from(*percent) / 100.0;
                if *effect_absolute {
                    absolute = true;
                    break;
                }
            }
            ClipEffect::AnimatedOpacity { keys, absolute: effect_absolute } => {
                write!(curves, "*clip(({})/100,0,1)", keyframes_expression(keys, time, project)).unwrap();
                if *effect_absolute {
                    absolute = true;
                    break;
                }
            }
            ClipEffect::PreviewOnly { playing, paused } if !match usage {
                RenderUsage::Playing => *playing,
                RenderUsage::Paused => *paused,
                RenderUsage::Export => false,
            } => {
                return ("0".into(), true, false);
            }
            _ => {}
        }
    }
    (format!("{constant_factor}{curves}"), absolute, !curves.is_empty())
}

fn opacity_effect_value(effects: &[ClipEffect], usage: RenderUsage, frame: u64) -> (f64, bool) {
    let mut factor = 1.0;
    for effect in effects.iter().rev().filter_map(ClipEffect::active) {
        match effect {
            ClipEffect::Opacity { percent, absolute } => {
                factor *= f64::from(*percent) / 100.0;
                if *absolute { return (factor, true); }
            }
            ClipEffect::AnimatedOpacity { keys, absolute } => {
                factor *= f64::from(svvm_core::animation::sample_keys(keys, frame).clamp(0., 100.)) / 100.0;
                if *absolute { return (factor, true); }
            }
            ClipEffect::PreviewOnly { playing, paused } if !match usage {
                RenderUsage::Playing => *playing,
                RenderUsage::Paused => *paused,
                RenderUsage::Export => false,
            } => return (0.0, true),
            _ => {}
        }
    }
    (factor, false)
}

// Fit against the original media dimensions, not a cropped or expanded effect plane.
fn effect_scale(clip: &Clip, project: &Project, factor: &str) -> String {
    if clip.native_image_size || clip.shape.is_some() {
        native_image_scale(factor)
    } else {
        native_image_scale(&format!("min({}/rw,{}/rh)*({factor})", project.width, project.height))
    }
}

// CompositeItemPicker replaces the upper layers with the transition. Leaving
// them under a transparent result would show the incoming scene twice.
fn render_transition(
    filters: &mut Vec<String>, scene: &str, input: usize, clip: &Clip, project: &Project,
    frame: Option<u64>, usage: RenderUsage, [width, height]: [u32; 2], scale: f32,
    fps: &str, duration: f64, assets: &Path,
) -> Result<String, String> {
    let prefix = format!("transition{}", clip.id);
    let bg = project.background_argb.to_be_bytes();
    let active = if frame.is_some() { "1".into() } else {
        frame_enable(clip.start_frame, clip.start_frame + clip.duration_frames)
    };
    filters.push(format!(
        "[{scene}]format=rgba,split[{prefix}_incoming][{prefix}_under];\
         [{prefix}_under]lutrgb=r={}:g={}:b={}:a={}:enable='{active}'[{prefix}_background]",
        bg[1], bg[2], bg[3], bg[0]
    ));
    let start = if frame.is_some() { 0 } else { clip.start_frame };
    filters.push(format!("[{input}:v]setpts=PTS-STARTPTS+{start},format=rgba[{prefix}_still]"));
    for (source, side, stack) in [
        ("still", "before", &clip.transition_before_effects),
        ("incoming", "after", &clip.transition_after_effects),
    ] {
        let (effects, _, draw) = effect_chain(stack, scale, clip, project, frame, assets)?;
        let opacity = if frame.is_none() && stack.iter().filter_map(ClipEffect::active)
            .any(|e| matches!(e, ClipEffect::AnimatedOpacity { .. })) {
            let (factor, _, animated) = opacity_effect_expression(stack, usage, project, "T");
            format!("format=rgba,{},", plane_alpha(format_args!("{prefix}_{side}"), &factor, animated))
        } else {
            let factor = opacity_effect_value(stack, usage, frame.unwrap_or(clip.start_frame)).0;
            if factor == 1. { String::new() } else { format!("colorchannelmixer=aa={factor},") }
        };
        let name = format!("{prefix}_{side}");
        if draw.has_position() {
            let (x, y) = draw.place("0".into(), "0".into(), scale, "t");
            filters.push(format!(
                "[{prefix}_{source}]{effects}{opacity}format=rgba[{name}_draw];\
                 color=c=black@0:s={width}x{height}:r={fps}:d={duration},format=rgba[{name}_clear];\
                 [{name}_clear][{name}_draw]overlay=x='(W-w)/2+({x})':y='(H-h)/2+({y})':format=auto:alpha=straight[{name}]"
            ));
        } else {
            filters.push(format!(
                "[{prefix}_{source}]{effects}{opacity}format=rgba,pad=w='max(iw,{width})':h='max(ih,{height})':\
                 x=(ow-iw)/2:y=(oh-ih)/2:color=black@0,crop={width}:{height}:(iw-{width})/2:(ih-{height})/2[{name}]"
            ));
        }
    }
    if clip.transition_rule_file.is_some() {
        // A separate input keeps arbitrary file names out of the filter expression.
        let frames = if frame.is_some() { 1 } else { clip.duration_frames };
        filters.push(format!(
            "[{}:v]trim=end_frame=1,format=gray,loop=loop={}:size=1:start=0,settb=1/({fps}),setpts=N+{start}[{prefix}_rule]",
            input + 1, frames - 1
        ));
    }
    let result = transition_composite(filters, &format!("{prefix}_after"), &format!("{prefix}_before"),
        clip, project, frame, [width, height], &prefix, fps, &duration.to_string())?;
    let output = format!("{prefix}_composite");
    filters.push(format!(
        "[{prefix}_background][{result}]overlay=enable='{active}':format=auto:alpha=straight[{output}]"
    ));
    Ok(output)
}

fn transition_progress(
    clip: &Clip,
    project: &Project,
    frame: Option<u64>,
    time: &str,
) -> String {
    if let Some(frame) = frame {
        return format!("{:.12}", (frame.saturating_sub(clip.start_frame) as f64
            / clip.duration_frames.max(1) as f64).clamp(0., 1.));
    }
    let start = seconds(clip.start_frame, project);
    format!("(round(({time}-{start:.12})*{}/{})/{})",
        project.frame_rate_num, project.frame_rate_den, clip.duration_frames.max(1))
}

fn transition_ease(mode: svvm_core::animation::InterpolationMode, progress: &str) -> String {
    if mode == svvm_core::animation::InterpolationMode::Linear { return progress.to_owned(); }
    use svvm_core::animation::{InterpolationMode, Keyframe};
    let keys = [
        Keyframe { frame: 0, value: 0., interpolation: mode },
        Keyframe { frame: 1, value: 1., interpolation: InterpolationMode::Linear },
    ];
    keyframes_expression_at_frame(&keys, progress)
}

fn door_transition_progress(clip: &Clip, frame: Option<u64>) -> String {
    if let Some(frame) = frame {
        return format!("{:.12}", (frame.saturating_sub(clip.start_frame) as f64
            / clip.duration_frames.max(1) as f64).clamp(0., 1.));
    }
    // perspective's `in` counter is local to the still-image stream; timestamps
    // do not make it timeline-relative. Target-side reversal happens below.
    format!("((in-1)/{})", clip.duration_frames.max(1))
}

fn door_points(angle: f32, width: u32, height: u32) -> [[f32; 2]; 4] {
    let (width, height) = (width as f32, height as f32);
    let (half_width, half_height) = (width / 2., height / 2.);
    let diagonal = (height / width).atan();
    let other_diagonal = std::f32::consts::PI - diagonal;
    if angle < diagonal {
        [
            [half_width, -angle.tan() * half_width],
            [half_width, half_height],
            [-half_width, half_height],
            [-half_width, angle.tan() * half_width],
        ]
    } else if angle < other_diagonal {
        [
            [half_height / angle.tan(), -half_height],
            [half_width, -half_height],
            [half_width, half_height],
            [-half_height / angle.tan(), half_height],
        ]
    } else {
        [
            [-half_width, angle.tan() * half_width],
            [-half_width, -half_height],
            [half_width, -half_height],
            [half_width, -angle.tan() * half_width],
        ]
    }
}

fn door_delta(angle: f32, width: u32, height: u32) -> [f32; 2] {
    let (width, height) = (width as f32, height as f32);
    let diagonal = (height / width).atan();
    let other_diagonal = std::f32::consts::PI - diagonal;
    let half_width = width / 2.;
    let half_height = height / 2.;
    if angle < diagonal {
        [0., angle.tan() * half_width + half_height]
    } else if angle < std::f32::consts::FRAC_PI_2 {
        [half_width + half_height / angle.tan(), 0.]
    } else if angle < other_diagonal {
        [half_width - half_height / angle.tan(), 0.]
    } else {
        [0., angle.tan() * half_width - half_height]
    }
}

fn door_mask_expression(points: [[f32; 2]; 4], width: u32, height: u32) -> String {
    let edges = (0..4).map(|i| {
        let [x1, y1] = points[i];
        let [x2, y2] = points[(i + 1) % 4];
        let cross = format!(
            "(({x2:.9}-{x1:.9})*(Y-{height}/2-({y1:.9}))-({y2:.9}-{y1:.9})*(X-{width}/2-({x1:.9})))"
        );
        cross
    }).collect::<Vec<_>>();
    let positive = edges.iter().map(|edge| format!("gte({edge},0)")).collect::<Vec<_>>().join("*");
    let negative = edges.iter().map(|edge| format!("lte({edge},0)")).collect::<Vec<_>>().join("*");
    format!("max({positive},{negative})")
}

fn door_panel(
    filters: &mut Vec<String>,
    source: &str,
    label: &str,
    points: [[f32; 2]; 4],
    left: bool,
    width: u32,
    height: u32,
) {
    let points = if left {
        points.map(|[x, y]| [-x, -y])
    } else {
        points
    };
    let mask = door_mask_expression(points, width, height);
    filters.push(format!(
        "[{source}]format=gbrap,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='alpha(X,Y)*({mask})':i=nearest[{label}]"
    ));
}

fn door_transition(
    filters: &mut Vec<String>,
    base: &str,
    media: &str,
    target: crate::document::TransitionSide,
    angle: f32,
    eased: &str,
    open: bool,
    [width, height]: [u32; 2],
    prefix: &str,
) -> String {
    use crate::document::TransitionSide;
    let mut angle = (std::f32::consts::FRAC_PI_2 - angle.to_radians()) % std::f32::consts::PI;
    if angle < 0. { angle += std::f32::consts::PI; }
    let points = door_points(angle, width, height);
    let [raw_dx, raw_dy] = door_delta(angle, width, height);
    let delta_length = raw_dx.hypot(raw_dy);
    let (dx, dy) = if open { (raw_dx / delta_length, raw_dy / delta_length) } else { (raw_dx, raw_dy) };
    let (foreground, background, rate) = match target {
        TransitionSide::Before => (base, media, eased.to_owned()),
        TransitionSide::After => (media, base, format!("(1-({eased}))")),
    };
    filters.push(format!("[{background}]split[{prefix}_half0][{prefix}_half1]"));
    let mut result = foreground.to_owned();
    for (index, left) in [true, false].into_iter().enumerate() {
        let pane = format!("{prefix}_pane{index}");
        door_panel(filters, &format!("{prefix}_half{index}"), &pane, points, left, width, height);
        let transformed = if open {
            let label = format!("{prefix}_door{index}");
            let sign = if left { -1. } else { 1. };
            let (pivot_x, pivot_y) = (sign * width as f32 / 2. * dx, sign * height as f32 / 2. * dy);
            let theta = if left { format!("(-1.57079632679)*({rate})*({:.9})", dx) } else { format!("(1.57079632679)*({rate})*({:.9})", dx) };
            let phi = if left { format!("(1.57079632679)*({rate})*({:.9})", dy) } else { format!("(-1.57079632679)*({rate})*({:.9})", dy) };
            let mut coords = Vec::new();
            // Add a transparent rim: perspective repeats the outermost pixel outside its input.
            let (w, h) = (width + 4, height + 4);
            for (i, [x, y]) in [[0., 0.], [w as f32, 0.], [0., h as f32], [w as f32, h as f32]].into_iter().enumerate() {
                let (x, y) = (x - w as f32 / 2. - pivot_x, y - h as f32 / 2. - pivot_y);
                let z = format!("(-({x:.9})*sin({theta}))");
                let rotated_x = format!("(({x:.9})*cos({theta})+({pivot_x:.9}))");
                let rotated_y = format!("(({y:.9})*cos({phi})-{z}*sin({phi})+({pivot_y:.9}))");
                let rotated_z = format!("(({y:.9})*sin({phi})+{z}*cos({phi}))");
                let projected_x = format!("({w}/2+{rotated_x}/(1-({rotated_z})/1000))");
                let projected_y = format!("({h}/2+{rotated_y}/(1-({rotated_z})/1000))");
                coords.push(format!("x{i}='{projected_x}':y{i}='{projected_y}'"));
            }
            filters.push(format!(
                "[{pane}]pad=iw+4:ih+4:2:2:color=black@0,perspective={}:eval=frame:sense=destination:interpolation=cubic[{label}]",
                coords.join(":")
            ));
            label
        } else {
            pane
        };
        let next = format!("{prefix}_door_layer{index}");
        let (x, y) = if open {
            ("0".to_owned(), "0".to_owned())
        } else {
            let sign = if left { -1. } else { 1. };
            (format!("({sign})*({dx:.9})*({rate})"), format!("({sign})*({dy:.9})*({rate})"))
        };
        filters.push(format!(
            "[{result}][{transformed}]overlay=x='(W-w)/2+({x})':y='(H-h)/2+({y})':eval=frame:format=auto:alpha=straight[{next}]"
        ));
        result = next;
    }
    let output = format!("{prefix}_output");
    filters.push(format!("[{result}]format=rgba[{output}]"));
    output
}

// Inverse projection of one rotating plane. Hoist camera and easing calculations
// out of the pixel loop: geq visits each scanline left-to-right in each plane.
fn project_panel(filters: &mut Vec<String>, input: &str, output: &str, init: &str, map: &str, shade: &str) {
    let sample = |channel: &str| {
        let light = if channel == "alpha" { "1" } else { shade };
        format!("if(eq(X,0),{init});{map};if(between(ld(0),-0.5,W-0.5)*between(ld(1),-0.5,H-0.5),\
                 {channel}(ld(0),ld(1))*{light},0)")
    };
    filters.push(format!(
        "[{input}]format=gbrap,geq=r='{}':g='{}':b='{}':a='{}',format=rgba[{output}]",
        sample("r"), sample("g"), sample("b"), sample("alpha")
    ));
}

fn rotating_faces(
    filters: &mut Vec<String>, before: &str, after: &str, prefix: &str,
    direction: crate::document::TurnDirection, cube: bool,
    eased: &str, fov: &str, fit: &str, shadow: &str,
) -> String {
    use crate::document::TurnDirection::*;
    let horizontal = matches!(direction, Left | Right);
    let (edge, axis, other) = if horizontal {
        ("W/2", "(X-(W-1)/2)", "(Y-(H-1)/2)")
    } else {
        ("H/2", "(Y-(H-1)/2)", "(X-(W-1)/2)")
    };
    let sign = if matches!(direction, Right | Down) { 1 } else { -1 };
    let depth = if cube { edge } else { "0" };
    let min_distance = if cube { 1. } else { 1.02 };
    // 6 = camera distance, 7 = fit then pullback, 8 = shadow then brightness,
    // 9 = turn. Curves may overwrite scratch registers 0..5.
    let camera = format!(
        "st(6,clip({fov},0,179.9));st(6,if(lt(ld(6),0.1),{edge}*2000,clip(H/2/tan(ld(6)*PI/360),{edge}*{min_distance},{edge}*2000)));\
         st(7,clip(({fit})/100,0,1));st(8,clip(({shadow})/100,0,1));st(9,clip({eased},0,1))"
    );
    let turn = if cube {
        // On a cube the near shared edge limits depth; the two outer edges
        // may instead limit the fit on the rotation axis.
        format!("st(9,ld(9)*PI/2);st(2,sin(ld(9))+cos(ld(9))-1);\
            st(7,ld(7)*min(-{edge}*ld(2),-{edge}*(abs(cos(ld(9))-sin(ld(9)))-1)-ld(6)*ld(2)))")
    } else {
        // Native easing is rounded to float before the face test. cos(PI/2)
        // in double precision otherwise leaves SineInOut on the old face.
        format!("st(9,ld(9)*PI);st(2,min(asin(min(1,4/({edge}))),PI/12));\
            st(9,if(lt(ld(9),PI/2-0.00000005),min(ld(9),PI/2-ld(2)),max(ld(9),PI/2+ld(2))));\
            st(7,-ld(7)*{edge}*sin(ld(9)))")
    };
    let quarter = if cube { "PI/2" } else { "PI" };
    let coords = if horizontal {
        "st(0,ld(2)+(W-1)/2);st(1,ld(1)+(H-1)/2)"
    } else {
        "st(0,ld(1)+(W-1)/2);st(1,ld(2)+(H-1)/2)"
    };
    // With local coordinate a, the projected axis is
    // d*(a*cos + depth*sin)/(d + depth*(1-cos) - pullback + a*sin).
    let map = format!(
        "if(ld(9),st(2,({axis}*ld(5)-ld(6)*{depth}*ld(4))/(ld(6)*ld(3)-{axis}*ld(4)));\
         st(1,{other}*(ld(5)+ld(2)*ld(4))/ld(6));\
         {coords},st(0,-1))"
    );
    let front = format!("{prefix}_front");
    let back = format!("{prefix}_back");
    for (input, output, offset) in [(before, &front, "0"), (after, &back, quarter)] {
        let init = format!(
            "{camera};{turn};st(3,cos(ld(9)-{offset}));st(4,{sign}*sin(ld(9)-{offset}));\
             st(5,ld(6)+{depth}*(1-ld(3))-ld(7));st(8,1-ld(8)*(1-abs(ld(3))));\
             st(9,gt(ld(3)*(ld(6)+{depth}-ld(7)),{depth}))"
        );
        project_panel(filters, input, output, &init, &map, "ld(8)");
    }
    let output = format!("{prefix}_output");
    filters.push(format!("[{back}][{front}]overlay=format=auto:alpha=straight[{output}]"));
    output
}

fn transition_composite(
    filters: &mut Vec<String>,
    base: &str,
    before: &str,
    clip: &Clip,
    project: &Project,
    frame: Option<u64>,
    [width, height]: [u32; 2],
    prefix: &str,
    fps: &str,
    duration: &str,
) -> Result<String, String> {
    use crate::document::TransitionStyle;
    use svvm_core::animation::InterpolationMode;
    let pixel_filter = matches!(clip.transition_style, TransitionStyle::Fade | TransitionStyle::ColorFade { .. }
        | TransitionStyle::ShrinkRotate { .. } | TransitionStyle::Slice { .. }
        | TransitionStyle::Flip { .. } | TransitionStyle::CubeRotation { .. } | TransitionStyle::GetUp { .. }
        | TransitionStyle::Swap { .. } | TransitionStyle::Switch
        | TransitionStyle::RandomLine { .. } | TransitionStyle::RuleImage { .. });
    let p = transition_progress(clip, project, frame, if pixel_filter { "T" } else { "t" });
    let mode = clip.transition.unwrap_or(InterpolationMode::Linear);
    let eased = transition_ease(mode, if matches!(clip.transition_style, TransitionStyle::Slice { .. }) { "ld(5)" } else { &p });
    let parameter = |property| match frame {
        Some(at) => clip.value_at(property, at).to_string(),
        None => value_expression(clip, property, project, "T"),
    };
    let media = before.to_owned();
    let mut style = clip.transition_style;
    if let Some(at) = frame && let Some(angle) = style.angle_mut() {
        *angle = clip.value_at(TransformProperty::TransitionAngle, at);
    }
    match style {
        TransitionStyle::Fade => {
            let weight = format!("clip({eased},0,1)");
            let output = format!("{prefix}_output");
            filters.push(format!(
                "[{base}]format=gbrap,premultiply=inplace=1[{prefix}_a];\
                 [{media}]format=gbrap,premultiply=inplace=1[{prefix}_b];\
                 [{prefix}_a][{prefix}_b]blend=all_expr='A*({weight})+B*(1-({weight}))',unpremultiply=inplace=1,format=rgba[{output}]"
            ));
            Ok(output)
        }
        TransitionStyle::ColorFade { color_argb, hold } => {
            let [alpha, red, green, blue] = color_argb.to_be_bytes();
            let fade = (1. - f64::from(hold.clamp(0., 100.)) / 100.) / 2.;
            let local_frame = frame.map_or_else(
                || format!("round((T-{:.12})*{}/{})", seconds(clip.start_frame, project),
                    project.frame_rate_num, project.frame_rate_den),
                |frame| frame.saturating_sub(clip.start_frame).to_string(),
            );
            let edge_rate = format!("(min({p},1-{p})/{fade:.12})");
            let color_weight = if fade == 0. {
                "1".to_owned()
            } else {
                let ease = transition_ease(clip.transition.unwrap_or(InterpolationMode::Linear), &edge_rate);
                let center = if clip.duration_frames >= 2 {
                    format!("lte(abs(2*({local_frame})-{}),1)", clip.duration_frames)
                } else { "0".into() };
                format!("if(gte(min({p},1-{p}),{fade:.12}),1,if({center},1,clip({ease},0,1)))")
            };
            let color = format!("{prefix}_color");
            let base_rgba = format!("{prefix}_base_rgba");
            let selected = format!("{prefix}_selected");
            let output = format!("{prefix}_output");
            let selection = if frame.is_some() { format!("lt({p},0.5)") }
                else { format!("lt(T,{:.12})",
                    seconds(clip.start_frame, project) + seconds(clip.duration_frames, project) / 2.) };
            filters.push(format!("[{base}]format=rgba[{base_rgba}]"));
            filters.push(format!(
                "[{base_rgba}][{media}]blend=all_expr='if({selection},B,A)',format=gbrap,premultiply=inplace=1[{selected}]"
            ));
            filters.push(format!(
                "color=c=0x{red:02x}{green:02x}{blue:02x}@{:.6}:s={width}x{height}:r={fps}:d={duration},format=gbrap,premultiply=inplace=1[{color}]",
                f64::from(alpha) / 255.
            ));
            filters.push(format!(
                "[{selected}][{color}]blend=all_expr='A*(1-({color_weight}))+B*({color_weight})':shortest=1,unpremultiply=inplace=1,format=rgba[{output}]"
            ));
            Ok(output)
        }
        TransitionStyle::RandomLine { vertical, .. } => {
            let lines = parameter(TransformProperty::TransitionLines);
            let randomness = parameter(TransformProperty::TransitionRandomness);
            let last = mode.value_at((clip.duration_frames - 1) as f32 / clip.duration_frames as f32).clamp(0., 1.);
            let threshold = if last > 0. { last } else { 1. };
            let axis = if vertical { "(X+0.5)/W" } else { "(Y+0.5)/H" };
            // YMM4 seeds the shader from a runtime object hash. Use a stable
            // band hash instead so seeking and reloading reproduce the pattern.
            let choose = format!(
                "st(6,round(clip({lines},1,100000)));st(7,clip(({randomness})/100,0,1));\
                 st(8,floor({axis}*ld(6)));st(9,mod(abs(sin((ld(8)+1)*12.9898)*43758.5453),1));\
                 if(gte(({eased})+0.0000001,{threshold}*((ld(8)+0.5)/ld(6)*(1-ld(7))+ld(9)*ld(7))),A,B)"
            );
            let output = format!("{prefix}_output");
            filters.push(format!(
                "[{base}]format=gbrap[{prefix}_live];[{before}]format=gbrap[{prefix}_frozen];\
                 [{prefix}_live][{prefix}_frozen]blend=all_expr='{choose}',format=rgba[{output}]"
            ));
            Ok(output)
        }
        TransitionStyle::RuleImage { keep_aspect, fixed_scale, reversed, .. } => {
            let Some(path) = clip.transition_rule_file.as_deref() else {
                filters.push(format!("[{base}]nullsink"));
                return Ok(media);
            };
            let (_, _, size) = crate::probe_import_media(Path::new(path))
                .map_err(|error| format!("ルール画像 {path}: {error}"))?;
            let (w, h) = size.ok_or_else(|| format!("画像の寸法を取得できません: {path}"))?;
            let (mut sx, mut sy) = (width as f64 / w as f64, height as f64 / h as f64);
            if keep_aspect { sx = sx.max(sy); sy = sx; }
            let (mw, mh) = (w as f64 * sx, h as f64 * sy);
            let cover = if fixed_scale {
                (f64::from(width).hypot(f64::from(height)) / mw.min(mh)).to_string()
            } else {
                format!("max(({width}*abs(ld(6))+{height}*abs(ld(7)))/{mw},({height}*abs(ld(6))+{width}*abs(ld(7)))/{mh})")
            };
            let angle = parameter(TransformProperty::TransitionAngle);
            let tolerance = parameter(TransformProperty::TransitionTolerance);
            let level = if reversed { "1-lum(ld(2),ld(3))/255" } else { "lum(ld(2),ld(3))/255" };
            let mask = format!(
                "if(eq(X,0),st(6,({angle})*PI/180);st(7,sin(ld(6)));st(6,cos(ld(6)));\
                 st(8,{cover});st(9,clip(0.1+0.002*({tolerance}),0,1));st(5,clip({eased},0,1)));\
                 st(0,(X-(W-1)/2)/({sx}*ld(8)));st(1,(Y-(H-1)/2)/({sy}*ld(8)));\
                 st(2,floor((W-{w})/2)+clip(({w}-1)/2+ld(0)*ld(6)+ld(1)*ld(7),0,{w}-1));\
                 st(3,floor((H-{h})/2)+clip(({h}-1)/2-ld(0)*ld(7)+ld(1)*ld(6),0,{h}-1));\
                 st(4,{level});if(lte(ld(5),0),0,if(gte(ld(5),1),255,\
                 if(gt(ld(9),0),255*clip((ld(5)*(1+ld(9))-ld(4))/ld(9),0,1),255*gte(ld(5),ld(4)))))"
            );
            let output = format!("{prefix}_output");
            // The rule mask multiplies the incoming scene's own alpha rather
            // than replacing it. A transparent incoming pixel leaves the old scene visible.
            filters.push(format!(
                "[{prefix}_rule]pad=w='max(iw,{width})':h='max(ih,{height})':x=(ow-iw)/2:y=(oh-ih)/2,\
                 geq=lum='{mask}',crop={width}:{height}:(iw-{width})/2:(ih-{height})/2[{prefix}_cover];\
                 [{base}]format=rgba,split[{prefix}_ink][{prefix}_alpha];\
                 [{prefix}_alpha]alphaextract[{prefix}_a];\
                 [{prefix}_a][{prefix}_cover]blend=all_mode=multiply[{prefix}_masked];\
                 [{prefix}_ink][{prefix}_masked]alphamerge[{prefix}_incoming_masked];\
                 [{before}][{prefix}_incoming_masked]overlay=format=auto:alpha=straight[{output}]"
            ));
            Ok(output)
        }
        TransitionStyle::Switch => {
            let output = format!("{prefix}_output");
            let midpoint = clip.start_frame + clip.duration_frames.div_ceil(2);
            let first = if let Some(at) = frame { u8::from(at < midpoint).to_string() } else {
                format!("lt(round(T*{}/{}),{midpoint})", project.frame_rate_num, project.frame_rate_den)
            };
            filters.push(format!(
                "[{base}]format=gbrap[{prefix}_live];[{before}]format=gbrap[{prefix}_still_cut];\
                 [{prefix}_live][{prefix}_still_cut]blend=all_expr='if({first},B,A)',format=rgba[{output}]"
            ));
            Ok(output)
        }
        TransitionStyle::Overlay { target } => {
            let (top, bottom) = match target {
                crate::document::TransitionSide::Before => (before, base),
                crate::document::TransitionSide::After => (base, before),
            };
            let output = format!("{prefix}_output");
            filters.push(format!("[{bottom}][{top}]overlay=format=auto:alpha=straight[{output}]"));
            Ok(output)
        }
        TransitionStyle::Swap { orbit, direction, .. } => {
            use crate::document::{SwapOrbit, TurnDirection::*};
            let radius = parameter(TransformProperty::TransitionRadius);
            let fov = parameter(TransformProperty::TransitionFov);
            let (size, dx, dy) = match direction {
                Left => ("W", -1, 0), Right => ("W", 1, 0),
                Up => ("H", 0, -1), Down => ("H", 0, 1),
            };
            // Project each face about the screen center. Store inverse camera
            // distance so a parallel projection (FOV < 0.1°) stays finite.
            let camera = format!(
                "st(6,clip({fov},0,179.9));st(6,if(lt(ld(6),0.1),0,2*tan(ld(6)*PI/360)/H));\
                 st(7,clip({radius},0,100000)*{size}/200);st(8,{eased})"
            );
            for (source, side, sign) in [(before, "old", 1), (base, "new", -1)] {
                let orbit_map = match orbit {
                    SwapOrbit::FullCircle => format!(
                        "st(7,if(gt(ld(6),0),min(ld(7)/2,0.9/ld(6)),ld(7)/2));st(8,2*PI*clip(ld(8),0,1));\
                         st(9,1-({sign})*ld(6)*ld(7)*sin(ld(8)));st(7,{sign}*ld(7)*(1-cos(ld(8))))"
                    ),
                    SwapOrbit::HalfCircle => format!(
                        "st(9,1+ld(6)*ld(7)*(1-({sign})*cos(PI*ld(8))));st(7,{sign}*ld(7)*sin(PI*ld(8)))"
                    ),
                };
                let map = format!(
                    "st(0,(X-(W-1)/2)*ld(9)+(W-1)/2-({dx})*ld(7));\
                     st(1,(Y-(H-1)/2)*ld(9)+(H-1)/2-({dy})*ld(7))"
                );
                project_panel(filters, source, &format!("{prefix}_{side}"), &format!("{camera};{orbit_map}"), &map, "1");
            }
            // The nearer face is on top. With a zero radius both depths are
            // equal, and the incoming face wins the tie at the midpoint.
            let old_on_top = match orbit {
                SwapOrbit::FullCircle => format!("lt({eased},0.499999985)"),
                SwapOrbit::HalfCircle => format!(
                    "(st(9,{eased});st(8,cos(PI*ld(9)));if(gt(({radius}),0)*gt(abs(ld(8)),0.00000005),gt(ld(8),0),lt(ld(9),0.499999985)))"
                ),
            };
            let output = format!("{prefix}_output");
            filters.push(format!(
                "[{prefix}_old]split[{prefix}_o1][{prefix}_o2];[{prefix}_new]split[{prefix}_n1][{prefix}_n2];\
                 [{prefix}_n1][{prefix}_o1]overlay=format=auto:alpha=straight,format=gbrap[{prefix}_old_top];\
                 [{prefix}_o2][{prefix}_n2]overlay=format=auto:alpha=straight,format=gbrap[{prefix}_new_top];\
                 [{prefix}_old_top][{prefix}_new_top]blend=all_expr='if({old_on_top},A,B)',format=rgba[{output}]"
            ));
            Ok(output)
        }
        TransitionStyle::Flip { direction, .. } | TransitionStyle::CubeRotation { direction, .. } => {
            Ok(rotating_faces(filters, before, base, prefix, direction, matches!(style, TransitionStyle::CubeRotation { .. }),
                &eased, &parameter(TransformProperty::TransitionFov), &parameter(TransformProperty::TransitionFit),
                &parameter(TransformProperty::TransitionShadow)))
        }
        TransitionStyle::GetUp { base: hinge, target } => {
            use crate::document::{TransitionSide, TurnDirection::*};
            let (moving, fixed, turn) = match target {
                TransitionSide::Before => (before, base, eased),
                TransitionSide::After => (base, before, format!("1-({eased})")),
            };
            let horizontal = matches!(hinge, Left | Right);
            let (axis, other, size, cross) = if horizontal { ("X","Y","W","H") } else { ("Y","X","H","W") };
            let (a, b) = if horizontal { (0,1) } else { (1,0) };
            let (origin, sign) = if matches!(hinge, Left | Up) { ("-0.5", 1) } else { (if horizontal { "W-0.5" } else { "H-0.5" }, -1) };
            let scale = f64::from(height) / f64::from(project.height);
            let init = format!(
                "st(6,({turn})*PI/2);st(7,1000*{scale});st(6,if(gt({size},ld(7)*0.9),max(ld(6),-asin(ld(7)*0.9/{size})),ld(6)));\
                 st(8,cos(ld(6)));st(9,sin(ld(6)))"
            );
            let map = format!(
                "st(2,({axis}-({origin}))*{sign});st(3,ld(8)-ld(2)*ld(9)/ld(7));\
                 if(gt(ld(3),0),st({a},({origin})+{sign}*ld(2)/ld(3));\
                 st({b},({other}-({cross}-1)/2)*ld(8)/ld(3)+({cross}-1)/2),st(0,-1))"
            );
            let output = format!("{prefix}_output");
            project_panel(filters, moving, &format!("{prefix}_moving"), &init, &map, "1");
            filters.push(format!("[{fixed}][{prefix}_moving]overlay=format=auto:alpha=straight[{output}]"));
            Ok(output)
        }
        TransitionStyle::Slice { start, direction, target, .. } => {
            use crate::document::{SliceDirection, SliceStart, TransitionSide};
            let angle = parameter(TransformProperty::TransitionAngle);
            let count = parameter(TransformProperty::TransitionSlices);
            let shift = parameter(TransformProperty::TransitionShift);
            // Project onto the stripe normal, numbering from the right at angle zero.
            // Translation along the stripe preserves this index, even at oblique angles.
            let (groups, rank) = match start {
                SliceStart::Left => ("ld(7)", "ld(7)-1-ld(9)"),
                SliceStart::Right => ("ld(7)", "ld(9)"),
                SliceStart::Center => ("ceil(ld(7)/2)", "floor(abs(ld(9)-(ld(7)-1)/2))"),
                SliceStart::Outside => ("ceil(ld(7)/2)", "min(ld(9),ld(7)-1-ld(9))"),
            };
            let sign = match direction {
                SliceDirection::Down => "1",
                SliceDirection::Up => "-1",
                SliceDirection::Alternating => "(2*mod(ld(9),2)-1)",
            };
            let (moving, fixed, distance) = match target {
                TransitionSide::Before => (before, base, eased),
                TransitionSide::After => (base, before, format!("1-({eased})")),
            };
            // Only evaluate keyframe curves once per scanline. Their scratch registers
            // are 0–5; retain the angle, count and shift in 6–8 across pixels.
            let warp = format!(
                "if(eq(X,0),st(6,mod(90-({angle}),180)*PI/180);st(7,floor(clip({count},1,100)));st(8,clip({shift},0,100000)/100));\
                 st(9,clip(floor(ld(7)*(0.5+((Y-(H-1)/2)*cos(ld(6))-(X-(W-1)/2)*sin(ld(6)))/(W*abs(sin(ld(6)))+H*abs(cos(ld(6)))))),0,ld(7)-1));\
                 st(5,clip(({p})*(1+ld(8)*({groups}-1))-ld(8)*({rank}),0,1));\
                 st(4,({distance})*{sign}/max(abs(cos(ld(6)))/W,abs(sin(ld(6)))/H));\
                 st(2,X-cos(ld(6))*ld(4));st(3,Y-sin(ld(6))*ld(4))"
            );
            let sample = |channel| format!(
                "{warp};if(between(ld(2),-0.5,W-0.5)*between(ld(3),-0.5,H-0.5),{channel}(ld(2),ld(3)),0)"
            );
            let output = format!("{prefix}_output");
            filters.push(format!(
                "[{moving}]format=gbrap,geq=r='{}':g='{}':b='{}':a='{}',format=rgba[{prefix}_moving];\
                 [{fixed}][{prefix}_moving]overlay=format=auto:alpha=straight[{output}]",
                sample("r"), sample("g"), sample("b"), sample("alpha")
            ));
            Ok(output)
        }
        TransitionStyle::ShrinkRotate { target, .. } => {
            let angle = parameter(TransformProperty::TransitionAngle);
            let fade = parameter(TransformProperty::TransitionFadeStart);
            let (moving, fixed, progress) = match target {
                crate::document::TransitionSide::Before => (before, base, eased),
                crate::document::TransitionSide::After => (base, before, format!("1-({eased})")),
            };
            // Inverse-map a fixed canvas: a zero-scale frame has no moving pixels.
            // Interpolation Béziers also use register 5, so cache the scale above it.
            let sample = |channel| format!(
                "if(eq(X,0),st(9,1-({progress}));st(6,({angle})*(1-ld(9))*PI/180));if(gt(ld(9),0),\
                 st(7,(W-1)/2+((X-(W-1)/2)*cos(ld(6))+(Y-(H-1)/2)*sin(ld(6)))/ld(9));\
                 st(8,(H-1)/2+((Y-(H-1)/2)*cos(ld(6))-(X-(W-1)/2)*sin(ld(6)))/ld(9));\
                 if(between(ld(7),0,W-1)*between(ld(8),0,H-1),{channel}(ld(7),ld(8)),0),0)"
            );
            let opacity = format!("(if(eq(X,0),st(7,clip(({fade})/100,0,1));st(5,if(gte(ld(7),1),1,clip(ld(9)/(1-ld(7)),0,1))));ld(5))");
            let output = format!("{prefix}_output");
            filters.push(format!(
                "[{moving}]format=gbrap,geq=r='{}':g='{}':b='{}':a='({})*{opacity}',format=rgba[{prefix}_moving];\
                 [{fixed}][{prefix}_moving]overlay=format=auto:alpha=straight[{output}]",
                sample("r"), sample("g"), sample("b"), sample("alpha")
            ));
            Ok(output)
        }
        TransitionStyle::DoubleSlideDoor { angle, target } => {
            let slide_progress = transition_progress(clip, project, frame, "t");
            let slide_eased = transition_ease(clip.transition.unwrap_or(InterpolationMode::Linear), &slide_progress);
            Ok(door_transition(filters, base, &media, target, angle, &slide_eased, false, [width, height], prefix))
        }
        TransitionStyle::DoubleOpenDoor { angle, target } => {
            let door_progress = door_transition_progress(clip, frame);
            let door_eased = transition_ease(clip.transition.unwrap_or(InterpolationMode::Linear), &door_progress);
            Ok(door_transition(filters, base, &media, target, angle, &door_eased, true, [width, height], prefix))
        },
        TransitionStyle::Push { angle } | TransitionStyle::Slide { angle, .. } => {
            // Intersect the ray with the viewport, including on non-square canvases.
            let (dx, dy) = if frame.is_none() && !clip.transition_angle_keyframes.is_empty() {
                let degrees = value_expression(clip, TransformProperty::TransitionAngle, project, "t");
                let axis = |func| format!("(st(6,({degrees})*PI/180);{func}(ld(6))/max(abs(cos(ld(6)))/{width},abs(sin(ld(6)))/{height}))");
                (axis("cos"), axis("sin"))
            } else {
                let (y, x) = f64::from(angle).to_radians().sin_cos();
                let scale = (x.abs() / f64::from(width)).max(y.abs() / f64::from(height));
                (format!("{:.9}", x / scale), format!("{:.9}", y / scale))
            };
            let transparent = format!("{prefix}_clear");
            filters.push(format!(
                "color=c=black@0:s={width}x{height}:r={fps}:d={duration},format=rgba[{transparent}]"
            ));
            let (first, first_x, first_y, second, second_x, second_y) = match clip.transition_style {
                TransitionStyle::Push { .. } => (
                    base,
                    format!("-({dx})*(1-({eased}))"),
                    format!("-({dy})*(1-({eased}))"),
                    media.as_str(),
                    format!("({dx})*({eased})"),
                    format!("({dy})*({eased})"),
                ),
                TransitionStyle::Slide { target: crate::document::TransitionSide::Before, .. } => (
                    base, "0".into(), "0".into(), media.as_str(),
                    format!("({dx})*({eased})"), format!("({dy})*({eased})"),
                ),
                TransitionStyle::Slide { target: crate::document::TransitionSide::After, .. } => (
                    media.as_str(), "0".into(), "0".into(), base,
                    format!("-({dx})*(1-({eased}))"), format!("-({dy})*(1-({eased}))"),
                ),
                _ => unreachable!(),
            };
            let first_layer = format!("{prefix}_first");
            let output = format!("{prefix}_output");
            filters.push(format!(
                "[{transparent}][{first}]overlay=x='(W-w)/2+({first_x})':y='(H-h)/2+({first_y})':eval=frame:format=auto:alpha=straight[{first_layer}]"
            ));
            filters.push(format!(
                "[{first_layer}][{second}]overlay=x='(W-w)/2+({second_x})':y='(H-h)/2+({second_y})':eval=frame:format=auto:alpha=straight[{output}]"
            ));
            Ok(output)
        }
    }
}

fn media_plane(mut source: String, effects: &str, flip: &str, resized: bool, clip: &Clip) -> String {
    if resized && !clip.native_image_size && clip.shape.is_none() {
        write!(source, ",split[fitref][work];[work]{effects}{flip}null[processed];[processed][fitref]").unwrap();
    } else {
        source.push(',');
        source.push_str(effects);
        source.push_str(flip);
    }
    source
}

#[cfg(test)]
fn clip_effect_filters(effects: &[ClipEffect]) -> String {
    effect_chain(effects, 1., &crate::document::clip(0, "image", 0, 1, ClipKind::Image), &Project::sample(), Some(0), Path::new(".")).unwrap().0
}

enum EffectTime<'a> {
    Preview(u64),
    Export(&'a Project),
}

// Keep the same canvas across frames. Spline and spring curves can overshoot
// their endpoints, while Bézier progress stays inside its control polygon.
pub(crate) fn channel_extent(keys: &[svvm_core::animation::Keyframe], limit: f32) -> f32 {
    use svvm_core::animation::InterpolationMode::*;
    let mut maximum = 0f32;
    for pair in keys.windows(2) {
        let (a, b) = (pair[0].value, pair[1].value);
        maximum = maximum.max(a.abs()).max(b.abs());
        match pair[0].interpolation {
            Bezier([_, y1, _, y2]) => maximum = maximum.max((a + (b-a)*y1).abs()).max((a + (b-a)*y2).abs()),
            Spline | Acceleration | Random(..) | Back(_) | Elastic(_) | GlobalEasing(_) => maximum = maximum.max(2. * a.abs().max(b.abs())),
            _ => {}
        }
    }
    maximum.min(limit)
}

pub(crate) fn animated_blur(filters: &mut String, clip_id: u64, index: usize, sigma: &str, settings: &str) {
    let target = format!("gblur@blur{clip_id}_{index}");
    // sendcmd parses separators after FFmpeg unquotes the graph.
    let value = sigma.replace(',', r"\\,").replace(';', r"\\;");
    write!(filters, "sendcmd=c='0 [expr] {target} sigma {value},[expr] {target} sigmaV {value}',\
        {target}=sigma=0:{settings},").unwrap();
}

// Text lives on a transparent project-sized plane. Find each ink edge by
// binary search on the alpha integral, not the font's estimated advance.
pub(crate) fn ink_edge(axis: char, end: bool) -> String {
    let sum = if axis == 'W' { "alphasum(ld(2),H-1)" } else { "alphasum(W-1,ld(2))" };
    let before = if end { format!("lt({sum},alphasum(W-1,H-1))") } else { format!("eq({sum},0)") };
    format!("(st(0,0);st(1,{axis}-1);while(lt(ld(0),ld(1)),\
        st(2,floor((ld(0)+ld(1))/2));if({before},st(0,ld(2)+1),st(1,ld(2))));ld(0)+{})", u8::from(end))
}

fn background_mask(text: bool, padding: [u32; 4], margins: [String; 4], radius: &str, alpha: &str) -> String {
    // geq has separate registers per slice. Cache the rectangle at the start
    // of each row; interpolation expressions use registers 0..4 as scratch.
    let mut init = String::new();
    for (i, (pad, margin)) in padding.into_iter().zip(margins).enumerate() {
        let end = i % 2 == 1;
        let axis = if i < 2 { 'W' } else { 'H' };
        let edge = if text { ink_edge(axis, end) } else if end { format!("{axis}-{pad}") } else { pad.to_string() };
        let sign = if end { '+' } else { '-' };
        write!(init, "st({},{edge}{sign}({margin}));", i + 5).unwrap();
    }
    let present = if text { "gt(alphasum(W-1,H-1),0)*" } else { "" };
    format!("if(eq(X,0),{init}st(9,{present}({alpha}));\
        st(4,max(0,min({radius},min(ld(6)-ld(5),ld(8)-ld(7))/2))));\
        st(0,min(X+0.5-ld(5),ld(6)-X-0.5));st(1,min(Y+0.5-ld(7),ld(8)-Y-0.5));\
        if(lte(max(0,ld(4)-ld(0))^2+max(0,ld(4)-ld(1))^2,ld(4)^2),ld(9),0)")
}

fn effect_chain(effects: &[ClipEffect], scale: f32, clip: &Clip, project: &Project, preview: Option<u64>, assets: &Path) -> Result<(String, bool, crate::standard::Draw), String> {
    let mut draw = crate::standard::Draw::default();
    let time = preview.map_or(EffectTime::Export(project), EffectTime::Preview);
    let text = matches!(clip.kind, ClipKind::Text);
    let clip_id = clip.id;
    let mut filters = String::new();
    let mut resized = false;
    // Twice the offset of the current plane center from the item's pivot, in source pixels.
    let (mut dx, mut dy) = (0i64, 0i64);
    for (index, source) in effects.iter().filter_map(ClipEffect::active).enumerate() {
        let effect = source.base();
        let animated = |p| !source.channel(p).is_empty();
        // Static text parameters below are already in preview pixels. Curves
        // stay in project units until after interpolation and clamping.
        let value = |p, fallback: f32, factor: f32| {
            let keys = source.channel(p);
            if keys.is_empty() { return fallback.to_string(); }
            let (min, max) = source.channel_range(p).unwrap();
            match time {
                EffectTime::Preview(frame) =>
                    (svvm_core::animation::sample_keys(keys, frame).clamp(min, max) * factor).to_string(),
                EffectTime::Export(project) =>
                    format!("clip({},{min},{max})", keyframes_expression(keys, "T", project)),
            }
        };
        let extent = |p, fallback: f32| {
            let keys = source.channel(p);
            if keys.is_empty() { return fallback.abs(); }
            channel_extent(keys, source.channel_range(p).unwrap().1) * scale
        };
        let mask_blur = |filters: &mut String, p, blur: f32, divisor: f32, settings| {
            let sigma = match time {
                EffectTime::Export(_) if animated(p) => {
                    let curve = format!("{}/{divisor}", value(p, blur, scale));
                    return animated_blur(filters, clip_id, index, &curve, settings);
                }
                EffectTime::Preview(frame) if animated(p) => {
                    let (min, max) = source.channel_range(p).unwrap();
                    svvm_core::animation::sample_keys(source.channel(p), frame).clamp(min, max) * scale
                }
                _ => blur,
            } / divisor;
            if sigma > 0. { write!(filters, "gblur=sigma={sigma}:{settings},").unwrap(); }
        };
        let scaled;
        let effect = if scale != 1. && let Some(value) = scaled_text_effect(effect, scale) {
            scaled = value;
            &scaled
        } else { effect };
        // Expand immediately before each operation: later effects must not alter earlier masks.
        let (px, py) = match *effect {
            ClipEffect::Shadow { x, y, blur, opacity, color_argb } if (opacity > 0. || animated(2)) && color_argb >> 24 != 0 => {
                let pad = 3. * extent(3, blur);
                (extent(0, x) + pad, extent(1, y) + pad)
            }
            ClipEffect::Outline { thickness, opacity, x, y, color_argb, .. } if (opacity > 0. || animated(1)) && color_argb >> 24 != 0 =>
                { let pad = extent(0, thickness); (pad + extent(2, x), pad + extent(3, y)) }
            ClipEffect::Bloom { blur, fixed_size: false, strength, .. } if strength > 0. || animated(0) => {
                let pad = extent(2, blur);
                (pad, pad)
            }
            ClipEffect::Blur { sigma } | ClipEffect::GaussianBlur { blur: sigma, hard_border: false } => {
                let pad = 3. * extent(0, sigma);
                (pad, pad)
            }
            ClipEffect::AnimatedGaussianBlur { ref keys, hard_border: false } => {
                let pad = 3. * channel_extent(keys, 250.) * scale;
                (pad, pad)
            }
            _ => (0., 0.),
        };
        if px > 0. || py > 0. {
            let (x, y) = (px.ceil() as u32, py.ceil() as u32);
            write!(filters, "format=rgba,pad=iw+2*{x}:ih+2*{y}:{x}:{y}:color=black@0,").unwrap();
            resized = true;
        }
        match *effect {
            ClipEffect::Standard(ref data) => {
                if data.entry.audio() { continue; }
                center_plane(&mut filters, dx, dy);
                (dx, dy) = (0, 0);
                resized |= crate::standard::video(&mut filters, &mut draw, source, data, project, clip, preview, scale, index, assets)?;
            }
            ClipEffect::FillForeground { color_argb, opacity, brush_only } => {
                let [a, r, g, b] = color_argb.to_be_bytes();
                if !brush_only {
                    if a == 0 || (opacity == 0. && !animated(0)) { continue; }
                    filters.push_str("format=rgba,split[ink][mask];[mask]");
                }
                let opacity = value(0, opacity, 1.);
                if animated(0) && preview.is_none() {
                    write!(filters, "format=gbrap,geq=r={r}:g={g}:b={b}:a='round(alpha(X,Y)*{a}*{opacity}/25500)':i=nearest,").unwrap();
                } else {
                    write!(filters, "format=gbrap,lutrgb=r={r}:g={g}:b={b}:a='round(val*{a}*{opacity}/25500)',").unwrap();
                }
                if !brush_only {
                    filters.push_str("null[paint];[ink][paint]overlay=format=rgb:alpha=straight,");
                }
            }
            ClipEffect::FillBackground { color_argb, opacity, round, left, right, top, bottom, background_only } => {
                let [a, r, g, b] = color_argb.to_be_bytes();
                if !background_only && (a == 0 || (opacity == 0. && !animated(0))) { continue; }
                let sides = [left, right, top, bottom];
                let padding = std::array::from_fn(|i| {
                    let side = sides[i];
                    if animated(i+2) { extent(i+2, side) } else { side.max(0.) }
                }).map(|n| n.ceil() as u32);
                let [l, r_pad, t, b_pad] = padding;
                if padding != [0; 4] {
                    write!(filters, "format=rgba,pad=iw+{l}+{r_pad}:ih+{t}+{b_pad}:{l}:{t}:color=black@0,").unwrap();
                    dx += i64::from(r_pad) - i64::from(l);
                    dy += i64::from(b_pad) - i64::from(t);
                    resized = true;
                }
                let margins = std::array::from_fn(|i| value(i+2, sides[i], scale));
                let mut alpha = background_mask(text, padding, margins, &value(1, round, scale),
                    &format!("{a}*{}/100", value(0, opacity, 1.)));
                if background_only {
                    alpha.push_str("*(1-alpha(X,Y)/255)");
                } else {
                    filters.push_str("format=rgba,split[ink][mask];[mask]");
                }
                write!(filters, "format=gbrap,geq=r={r}:g={g}:b={b}:a='round({alpha})':i=nearest,").unwrap();
                if !background_only {
                    filters.push_str("null[paint];[paint][ink]overlay=format=rgb:alpha=straight,");
                }
            }
            ClipEffect::ChromaticAberration { strength } => {
                if strength == 0. && !animated(0) { continue; }
                center_plane(&mut filters, dx, dy);
                (dx, dy) = (0, 0);
                let amount = value(0, strength, 1.);
                let expansion = extent(0, strength) / 200.;
                // Scale red out and blue in about the item pivot. Sampling
                // beyond the plane must be transparent, not edge-clamped.
                let sample = |channel: &str, sign: char| format!(
                    "(st(5,1{sign}({amount})/100);if(gt(ld(5),0),\
                     st(6,(W-1)/2+(X-(W-1)/2)/ld(5));st(7,(H-1)/2+(Y-(H-1)/2)/ld(5));\
                     if(between(ld(6),0,W-1)*between(ld(7),0,H-1),{channel}(ld(6),ld(7)),0),0))");
                write!(filters, "format=rgba,pad=iw+2*ceil(iw*{expansion}):ih+2*ceil(ih*{expansion}):-1:-1:color=black@0,\
                    format=gbrap,premultiply=inplace=1,geq=r='{}':g='g(X,Y)':b='{}':a='min(255,{}+alpha(X,Y)+{})',unpremultiply=inplace=1,",
                    sample("r", '+'), sample("b", '-'), sample("alpha", '+'), sample("alpha", '-')).unwrap();
                resized = true;
            }
            ClipEffect::Brightness { .. } | ClipEffect::Saturation { .. } | ClipEffect::Exposure { .. } if animated(0) => {
                let amount = value(0, 0., 1.);
                filters.push_str("format=gbrap,geq=");
                for channel in ['r', 'g', 'b'] {
                    let pixel = format!("{channel}(X,Y)");
                    let output = match effect {
                        ClipEffect::Brightness { .. } => format!("{pixel}+255*({amount})"),
                        ClipEffect::Exposure { .. } => format!("{pixel}*pow(2,({amount})/100)"),
                        _ => format!("{pixel}+({amount})*({pixel}-0.2126*r(X,Y)-0.7152*g(X,Y)-0.0722*b(X,Y))"),
                    };
                    write!(filters, "{channel}='round(clip({output},0,255))':").unwrap();
                }
                filters.push_str("a='alpha(X,Y)':i=nearest,");
            }
            ClipEffect::Grayscale | ClipEffect::Saturation { .. } => {
                let amount = match *effect {
                    ClipEffect::Saturation { amount } => f64::from(amount),
                    _ => -1.0,
                };
                if amount == 0.0 {
                    continue;
                }
                let (r, g, b) = (-amount * 0.2126, -amount * 0.7152, -amount * 0.0722);
                let (rr, gg, bb) = (r + 1.0 + amount, g + 1.0 + amount, b + 1.0 + amount);
                write!(filters, "format=rgba,colorchannelmixer=rr={rr:.9}:rg={g:.9}:rb={b:.9}:gr={r:.9}:gg={gg:.9}:gb={b:.9}:br={r:.9}:bg={g:.9}:bb={bb:.9},")
                    .expect("infallible String write");
            }
            ClipEffect::Exposure { percent } => {
                if percent == 0.0 { continue; }
                let gain = (f64::from(percent) / 100.0).exp2();
                let expr = format!("round(clip(val*{gain:.9},0,255))");
                write!(filters, "format=rgba,lutrgb=r='{expr}':g='{expr}':b='{expr}',")
                    .expect("infallible String write");
            }
            ClipEffect::Sepia { strength, intensity } => {
                if (strength == 0. && !animated(0)) || (intensity == 0. && !animated(1)) { continue; }
                let weight = format!("({}/100)", value(0, strength, 1.));
                let tone = format!("({}/100)", value(1, intensity, 1.));
                // Direct2D's coefficients aren't documented. Use the standard RGB sepia matrix.
                filters.push_str("format=rgba,geq=");
                for (i, (channel, coefficients)) in [
                    ('r', [0.393, 0.769, 0.189]),
                    ('g', [0.349, 0.686, 0.168]),
                    ('b', [0.272, 0.534, 0.131]),
                ].into_iter().enumerate() {
                    let [r, g, b] = coefficients;
                    if i != 0 { filters.push(':'); }
                    write!(filters,
                        "{channel}='round((1-{weight})*{channel}(X,Y)+{weight}*clip((1-{tone})*{channel}(X,Y)+{tone}*({r}*r(X,Y)+{g}*g(X,Y)+{b}*b(X,Y)),0,255))'")
                        .expect("infallible String write");
                }
                filters.push_str(":a='alpha(X,Y)':i=nearest,");
            }
            ClipEffect::Gamma { .. } | ClipEffect::LinearTransfer { .. } | ClipEffect::Posterize { .. }
                if matches!(source, ClipEffect::Animated { .. }) => {
                // Unlike the static LUTs, geq evaluates on the project's frame clock.
                filters.push_str("format=gbrap,geq=");
                for (i, channel) in ["r", "g", "b", "alpha"].into_iter().enumerate() {
                    let pixel = format!("{channel}(X,Y)");
                    let expr = match *effect {
                        ClipEffect::Gamma { gamma, red, green, blue } => {
                            let gamma = value(0, gamma, 1.);
                            let color = if i == 3 { "1".into() } else { value(i + 1, [red, green, blue][i], 1.) };
                            format!("pow({pixel}/255,1/({gamma}*{color}))*255")
                        }
                        ClipEffect::LinearTransfer { slope, intercept } => {
                            let gain = value(i, slope[i], 1.);
                            let offset = value(i + 4, intercept[i], 1.);
                            format!("clip(({pixel}*({gain})+255*({offset}))/100,0,255)")
                        }
                        ClipEffect::Posterize { red, green, blue } if i < 3 => {
                            let count = value(i, [red, green, blue][i], 1.);
                            format!("(st(9,floor({count}));min(ld(9)-1,floor({pixel}*ld(9)/255))*255/(ld(9)-1))")
                        }
                        _ => pixel,
                    };
                    let field = ["r", "g", "b", "a"][i];
                    write!(filters, "{field}='round({expr})':").unwrap();
                }
                filters.push_str("i=nearest,");
            }
            ClipEffect::LinearTransfer { slope, intercept } => {
                if slope == [100.0; 4] && intercept == [0.0; 4] { continue; }
                // ponytail: 8-bit effects clip between stages; use a float
                // pipeline if matching Direct2D's unclamped intermediates is required.
                filters.push_str("format=rgba,lutrgb");
                for (i, channel) in ['r', 'g', 'b', 'a'].into_iter().enumerate() {
                    let separator = if i == 0 { '=' } else { ':' };
                    let gain = f64::from(slope[i]) / 100.0;
                    let offset = f64::from(intercept[i]) * 255.0 / 100.0;
                    write!(filters, "{separator}{channel}='round(clip(val*({gain:.12})+({offset:.12}),0,255))'")
                        .expect("infallible String write");
                }
                filters.push(',');
            }
            ClipEffect::Posterize { red, green, blue } => {
                filters.push_str("format=rgba,lutrgb");
                for (separator, channel, count) in [('=', 'r', red), (':', 'g', green), (':', 'b', blue)] {
                    let count = count as u8;
                    let last = count - 1;
                    write!(filters, "{separator}{channel}='round(min({last},floor(val*{count}/255))*255/{last})'")
                        .expect("infallible String write");
                }
                filters.push(',');
            }
            ClipEffect::Binarization { threshold, inverted, keep_color } => {
                // The integer RGB weights sum to 256, so white meets the 100% threshold exactly.
                let threshold = format!("({}*65280/100)", value(0, threshold, 1.));
                let comparison = if inverted { "lt" } else { "gte" };
                filters.push_str("format=rgba,geq=");
                for (index, channel) in ['r', 'g', 'b'].into_iter().enumerate() {
                    if index != 0 { filters.push(':'); }
                    if keep_color {
                        write!(filters, "{channel}='if({comparison}(77*r(X,Y)+150*g(X,Y)+29*b(X,Y),{threshold}),{channel}(X,Y),0)'")
                    } else {
                        write!(filters, "{channel}='if({comparison}(77*r(X,Y)+150*g(X,Y)+29*b(X,Y),{threshold}),255,0)'")
                    }.expect("infallible String write");
                }
                filters.push_str(":a='alpha(X,Y)':i=nearest,");
            }
            ClipEffect::Tint { color_argb } => {
                if color_argb == u32::MAX { continue; }
                let [a, r, g, b] = if color_argb >> 24 == 0 { [0; 4] } else { color_argb.to_be_bytes() };
                // FFmpeg holds straight RGBA; Direct2D applies the premultiplied tint.
                write!(filters, "format=rgba,lutrgb=r='round(val*{r}/255)':g='round(val*{g}/255)':b='round(val*{b}/255)':a='round(val*{a}/255)',")
                    .expect("infallible String write");
            }
            ClipEffect::Gamma { gamma, red, green, blue } => {
                if gamma == 1.0 && red == 1.0 && green == 1.0 && blue == 1.0 {
                    continue;
                }
                let exponent = |channel: f32| 1.0 / (gamma * channel);
                write!(
                    filters,
                    "format=rgba,lutrgb=r='round(pow(val/255,{:.9})*255)':g='round(pow(val/255,{:.9})*255)':b='round(pow(val/255,{:.9})*255)':a='round(pow(val/255,{:.9})*255)',",
                    exponent(red), exponent(green), exponent(blue), exponent(1.)
                ).expect("infallible String write");
            }
            ClipEffect::Invert => filters.push_str("format=rgba,negate=components=r+g+b,"),
            ClipEffect::Blur { sigma } if !animated(0) => gaussian_blur(&mut filters, sigma),
            ClipEffect::GaussianBlur { blur, .. } => gaussian_blur(&mut filters, blur),
            ClipEffect::AnimatedGaussianBlur { .. } | ClipEffect::Blur { .. } => match time {
                EffectTime::Preview(frame) => {
                    let (min, max) = source.channel_range(0).unwrap();
                    gaussian_blur(&mut filters, svvm_core::animation::sample_keys(source.channel(0), frame).clamp(min, max) * scale);
                }
                EffectTime::Export(_) => {
                    filters.push_str("format=gbrap,premultiply=inplace=1,");
                    animated_blur(&mut filters, clip_id, index, &value(0, 0., scale), "steps=4");
                    filters.push_str("unpremultiply=inplace=1,");
                }
            },
            ClipEffect::ChromaKey { color_argb, tolerance, feather, invert } => {
                // Work in RGB, without chroma subsampling or replacing the original alpha.
                let [_, r, g, b] = color_argb.to_be_bytes();
                let distance = format!("hypot(hypot(r(X,Y)-{r},g(X,Y)-{g}),b(X,Y)-{b})");
                let limit = format!("({}*255*sqrt(3)/100)", value(0, tolerance, 1.));
                let mask = if feather {
                    format!("(st(9,{limit});if(gt(ld(9),0),clip(({distance}-ld(9))/min(ld(9),44.167),0,1),gt({distance},0)))")
                } else {
                    format!("gt({distance},{limit})")
                };
                let polarity = if invert { "1-" } else { "" };
                write!(filters, "format=gbrap,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='round(alpha(X,Y)*({polarity}{mask}))':i=nearest,")
                    .expect("infallible String write");
            }
            ClipEffect::Monocolorization { color_argb, strength, keep_brightness } => {
                let [alpha, red, green, blue] = color_argb.to_be_bytes();
                if alpha == 0 || (strength == 0. && !animated(0)) { continue; }
                let amount = format!("({}*{alpha}/25500)", value(0, strength, 1.));
                // Direct2D's shader isn't available to FFmpeg; use Rec.709 luminance when preserving brightness.
                let target = |channel: u8| {
                    if keep_brightness {
                        format!("({channel}*({:.9}*r(X,Y)+{:.9}*g(X,Y)+{:.9}*b(X,Y))/255)", 0.2126, 0.7152, 0.0722)
                    } else {
                        channel.to_string()
                    }
                };
                let red = target(red);
                let green = target(green);
                let blue = target(blue);
                write!(filters,
                    "format=rgba,geq=r='lerp(r(X,Y),{red},{amount})+0.5':g='lerp(g(X,Y),{green},{amount})+0.5':b='lerp(b(X,Y),{blue},{amount})+0.5':a='alpha(X,Y)':interpolation=nearest,")
                    .expect("infallible String write");
            }
            ClipEffect::Mosaic { size, shape } => {
                if size <= 1.0 && !animated(0) { continue; }
                mosaic::append(&mut filters, shape, &value(0, size, scale));
            }
            ClipEffect::Crop { left, right, top, bottom, .. } | ClipEffect::Margin { left, right, top, bottom } => {
                // Media filters run before the final viewport scale. Text is
                // already rasterized at preview resolution.
                let mut sides = [left, right, top, bottom];
                for (p, side) in sides.iter_mut().enumerate() {
                    if animated(p) {
                        let frame = preview.ok_or("Animated bounds require frame compositing")?;
                        *side = svvm_core::animation::sample_keys(source.channel(p), frame).clamp(0., 100_000.);
                    }
                    if text { *side *= scale; }
                }
                if sides == [0.; 4] { continue; }
                if let ClipEffect::Crop { center, .. } = *effect {
                    let [l, r, t, b] = sides.map(|n| n.floor() as i64);
                    crop_alpha(&mut filters, sides, text);
                    if text {
                        if center {
                            dx += r - l;
                            dy += b - t;
                        }
                        continue;
                    }
                    write!(filters, "crop=w='max(1,iw-{l}-{r})':h='max(1,ih-{t}-{b})':x='min({l},iw-1)':y='min({t},ih-1)':exact=1,").unwrap();
                    if !center {
                        dx += l - r;
                        dy += t - b;
                    }
                } else {
                    let [l, r, t, b] = sides.map(|n| n.round() as i64);
                    write!(filters, "format=rgba,pad=iw+{l}+{r}:ih+{t}+{b}:{l}:{t}:color=black@0,").unwrap();
                    dx += r - l;
                    dy += b - t;
                }
                resized = true;
            }
            ClipEffect::Skew { angle_x, angle_y, center, center_x, center_y } => {
                if angle_x == 0. && angle_y == 0. && !animated(0) && !animated(1) { continue; }
                let factor = if text { scale } else { 1. };
                let angles = [value(0, angle_x, 1.), value(1, angle_y, 1.)];
                let pivot = [value(2, center_x * factor, factor), value(3, center_y * factor, factor)];
                skew_plane(&mut filters, angles, center, pivot, [dx, dy], project, text);
                (dx, dy) = (0, 0);
                resized = true;
            }
            ClipEffect::RoundCorner { radius, blur } => {
                // Blur a transparent-padded copy of alpha, then multiply the source alpha by the mask.
                let pad = (2. * extent(0, radius)).ceil() as u32;
                let radius = value(0, radius, scale);
                let mask = if animated(1) {
                    let softness = value(1, blur, 1.);
                    format!("geq=lum='clip((2*lum(X,Y)-255)*255/(2.54*{softness}+1),0,255)':i=nearest")
                } else {
                    let slope = 255.0 / (2.54 * f64::from(blur) + 1.0);
                    format!("lut=y='clip((2*val-255)*{slope},0,255)'")
                };
                // The short edge is only known at runtime after earlier transforms. Command
                // both axes before padding; each blur needs a unique target within the graph.
                // Retimed preview frames can start before zero; sendcmd ignores negative PTS.
                let target = format!("gblur@corner{clip_id}_{index}");
                let value = format!("min({radius},min(W,H))*2/3").replace(',', r"\\,").replace(';', r"\\;");
                let (before, after) = match time {
                    EffectTime::Preview(_) => ("setpts=PTS+round(86400/TB),", "setpts=PTS-round(86400/TB),"),
                    EffectTime::Export(_) => ("", ""),
                };
                write!(filters, "format=gbrap,split[rc_base][rc_a];[rc_a]alphaextract,split[rc_src][rc_blur];\
                    [rc_blur]{before}sendcmd=c='0 [expr] {target} sigma {value},[expr] {target} sigmaV {value}',{after}\
                    pad=iw+2*{pad}:ih+2*{pad}:{pad}:{pad}:black,{target}=sigma=0:steps=4,\
                    crop=iw-2*{pad}:ih-2*{pad}:{pad}:{pad},{mask}[rc_mask];\
                    [rc_src][rc_mask]blend=all_mode=multiply[rc_out];[rc_base][rc_out]alphamerge,")
                    .expect("infallible String write");
            }
            ClipEffect::FlipHorizontal => { dx = -dx; filters.push_str("hflip,"); }
            ClipEffect::FlipVertical => { dy = -dy; filters.push_str("vflip,"); }
            ClipEffect::Flip { horizontal, vertical } => {
                if horizontal { dx = -dx; filters.push_str("hflip,"); }
                if vertical { dy = -dy; filters.push_str("vflip,"); }
            }
            ClipEffect::Brightness { amount } => {
                let offset = f64::from(amount) * 255.0;
                write!(filters, "format=rgba,lutrgb=r='clip(val+({offset:.6}),0,255)':g='clip(val+({offset:.6}),0,255)':b='clip(val+({offset:.6}),0,255)':a=val,")
                    .expect("infallible String write");
            }
            ClipEffect::Sharpen { sharpness, threshold } => {
                if (sharpness == 0. && !animated(0)) || (threshold >= 100. && !animated(1)) { continue; }
                let amount = value(0, sharpness, 1.);
                let threshold = format!("({}*2.55)", value(1, threshold, 1.));
                let channel = |name: &str| {
                    format!(
                        "st(8,{name}(X,Y));st(9,ld(8)-({name}(X-1,Y)+{name}(X+1,Y)+{name}(X,Y-1)+{name}(X,Y+1))/4);clip(ld(8)+{amount}*if(gte(abs(ld(9)),{threshold}),ld(9),0),0,255)"
                    )
                };
                let (red, green, blue) = (channel("r"), channel("g"), channel("b"));
                write!(
                    filters,
                    "format=rgba,geq=r='{red}':g='{green}':b='{blue}':a='alpha(X,Y)':interpolation=nearest,"
                ).expect("infallible String write");
            }
            ClipEffect::Shadow { x, y, opacity, blur, color_argb } => {
                let [a, r, g, b] = color_argb.to_be_bytes();
                if (opacity == 0. && !animated(2)) || a == 0 { continue; }
                filters.push_str("format=gbrap,split[fg][mask];[mask]");
                mask_blur(&mut filters, 3, blur, 1., "steps=3:planes=8");
                if !animated(0) && !animated(1) && !animated(2) && x.fract() == 0. && y.fract() == 0. {
                    // Translate after blur so samples beyond the plane remain clear.
                    if x != 0. || y != 0. {
                        let (w, h) = (x.abs(), y.abs());
                        write!(filters, "pad=iw+{w}:ih+{h}:{}:{}:black@0,crop=iw-{w}:ih-{h}:{}:{}:exact=1,",
                            x.max(0.), y.max(0.), (-x).max(0.), (-y).max(0.)).unwrap();
                    }
                    write!(filters, "lutrgb=r={r}:g={g}:b={b}:a='val*{a}*{opacity}/25500'").unwrap();
                } else {
                    let (x, y) = (value(0, x, scale), value(1, y, scale));
                    let opacity = value(2, opacity, 1.);
                    write!(filters, "geq=r={r}:g={g}:b={b}:a='st(8,X-({x}));st(9,Y-({y}));\
                        if(between(ld(8),0,W-1)*between(ld(9),0,H-1),alpha(ld(8),ld(9))*{a}*{opacity}/25500,0)':i=nearest").unwrap();
                }
                filters.push_str("[shadow];[shadow][fg]overlay=format=rgb:alpha=straight,format=rgba,");
            }
            ClipEffect::Outline { thickness, opacity, x, y, outline_only, color_argb } => {
                let [a, r, g, b] = color_argb.to_be_bytes();
                if (thickness == 0. && !animated(0)) || (opacity == 0. && !animated(1)) || a == 0 {
                    if outline_only { filters.push_str("format=rgba,colorchannelmixer=aa=0,"); }
                    continue;
                }
                let gain = format!("({a}*{}/25500)", value(1, opacity, 1.));
                filters.push_str("format=rgba,split[fg][mask];[mask]alphaextract,");
                // Alternate square and diamond neighborhoods for an approximately round edge.
                let curve = match time {
                    EffectTime::Export(project) if animated(0) =>
                        Some(keyframes_expression(source.channel(0), "t", project)),
                    _ => None,
                };
                let width = match time {
                    EffectTime::Preview(frame) if animated(0) =>
                        svvm_core::animation::sample_keys(source.channel(0), frame).clamp(0., 500.) * scale,
                    _ => extent(0, thickness),
                };
                for pass in 0..width.floor() as usize {
                    let neighbors = if pass % 5 < 2 { 90 } else { 255 };
                    write!(filters, "dilation=coordinates={neighbors}").unwrap();
                    if let Some(curve) = &curve {
                        write!(filters, ":enable='gte({curve},{})'", pass + 1).unwrap();
                    }
                    filters.push(',');
                }
                if curve.is_some() || width.fract() > 0. {
                    let fraction = if curve.is_some() {
                        format!("mod({},1)", value(0, thickness, scale))
                    } else { width.fract().to_string() };
                    write!(filters, "split[lo][hi];[hi]dilation[dilated];\
                        [lo][dilated]blend=all_expr='A+(B-A)*{fraction}',").unwrap();
                }
                if x != 0. || y != 0. || animated(2) || animated(3) {
                    let (x, y) = (value(2, x, scale), value(3, y, scale));
                    write!(filters, "geq=lum='st(8,X-({x}));st(9,Y-({y}));\
                        if(between(ld(8),0,W-1)*between(ld(9),0,H-1),lum(ld(8),ld(9)),0)':i=nearest,").unwrap();
                }
                if outline_only {
                    filters.push_str("null[outer];[fg]alphaextract[inside];[outer][inside]blend=all_expr='A*(255-B)/255',");
                }
                if animated(1) && preview.is_none() {
                    write!(filters, "format=gbrap,geq=r={r}:g={g}:b={b}:a='round(r(X,Y)*{gain})':i=nearest,format=rgba,").unwrap();
                } else {
                    // Copy red (the grayscale mask) to alpha before coloring the stroke.
                    write!(filters, "format=gbrap,shuffleplanes=0:1:2:2,lutrgb=r={r}:g={g}:b={b}:a='round(val*{gain})',format=rgba,").unwrap();
                }
                if !outline_only {
                    filters.push_str("null[stroke];[stroke][fg]overlay=format=rgb:alpha=straight,format=rgba,");
                }
            }
            ClipEffect::Bloom { strength, threshold, blur, colorize, color_argb, .. } => {
                if strength == 0. && !animated(0) { continue; }
                let [a, r, g, b] = color_argb.to_be_bytes();
                let strength = value(0, strength, 1.);
                let threshold = format!("({}*65280/100)", value(1, threshold, 1.));
                filters.push_str("format=gbrap,split[original][light];[original]premultiply=inplace=1[bloom_source];[light]");
                if colorize {
                    write!(filters, "geq=r={r}:g={g}:b={b}:a='alpha(X,Y)*{a}/255").unwrap();
                } else {
                    filters.push_str("geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='alpha(X,Y)");
                }
                write!(filters, "*gt(77*r(X,Y)+150*g(X,Y)+29*b(X,Y),{threshold})':i=nearest,premultiply=inplace=1,").unwrap();
                mask_blur(&mut filters, 2, blur, 3., "steps=3");
                write!(filters, "null[halo];[bloom_source][halo]blend=all_expr='min(255,A+B*{strength}/100)',\
                    unpremultiply=inplace=1,format=rgba,").unwrap();
            }
            ClipEffect::Configured { .. } | ClipEffect::Animated { .. } | ClipEffect::Opacity { .. }
            | ClipEffect::AnimatedOpacity { .. } | ClipEffect::PreviewOnly { .. } => {}
            ClipEffect::Volume { .. } | ClipEffect::Gain { .. } | ClipEffect::FadeIn { .. } | ClipEffect::AudioFade { .. }
            | ClipEffect::FadeOut { .. } | ClipEffect::Pan { .. } | ClipEffect::LowPass { .. }
            | ClipEffect::HighPass { .. } | ClipEffect::BandPass { .. } | ClipEffect::Notch { .. }
            | ClipEffect::Peak { .. } | ClipEffect::LowShelf { .. } | ClipEffect::HighShelf { .. }
            | ClipEffect::Tremolo { .. } | ClipEffect::BitCrusher { .. } | ClipEffect::Distortion { .. }
            | ClipEffect::Compressor { .. } | ClipEffect::Limiter { .. } | ClipEffect::Vibrato { .. }
            | ClipEffect::Monaural { .. } | ClipEffect::Delay { .. } => {}
        }
    }
    center_plane(&mut filters, dx, dy);
    resized |= draw.rotate(&mut filters);
    if draw.has_position() && filters.is_empty() && text { filters.push_str("null,"); }
    Ok((filters, resized, draw))
}

fn gaussian_blur(filters: &mut String, sigma: f32) {
    if sigma > 0. {
        write!(filters, "format=gbrap,premultiply=inplace=1,gblur=sigma={sigma}:steps=4,unpremultiply=inplace=1,").unwrap();
    }
}

fn crop_alpha(filters: &mut String, [l, r, t, b]: [f32; 4], text: bool) {
    // Cover only the part of each source pixel inside the crop rectangle.
    // A fully cropped item still needs a transparent plane for the remaining stack.
    let [x0, x1, y0, y1] = if text {
        [ink_edge('W', false), ink_edge('W', true), ink_edge('H', false), ink_edge('H', true)]
    } else {
        ["0".into(), "W".into(), "0".into(), "H".into()]
    };
    write!(filters, "format=gbrap,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='\
        if(eq(X,0),st(5,{x0}+{l});st(6,{x1}-{r});st(7,{y0}+{t});st(8,{y1}-{b}));\
        round(alpha(X,Y)*max(0,min(X+1,ld(6))-max(X,ld(5)))*max(0,min(Y+1,ld(8))-max(Y,ld(7))))':i=nearest,").unwrap();
}

fn center_plane(filters: &mut String, dx: i64, dy: i64) {
    if dx != 0 || dy != 0 {
        write!(filters, "format=rgba,pad=iw+{}:ih+{}:{}:{}:color=black@0,",
            dx.abs(), dy.abs(), dx.max(0), dy.max(0)).unwrap();
    }
}

pub(crate) fn skew_plane(filters: &mut String, angles: [String; 2], center: crate::document::SkewCenter,
    pivot: [String; 2], [dx, dy]: [i64; 2], project: &Project, text: bool) {
    use crate::document::SkewCenter::*;
    // Keep the input centered inside a transparent guard. For an edge pivot
    // retain the original extent on that axis by using a fixed guard there.
    let [x, y] = angles.map(|a| match a.parse::<f64>() {
        Ok(degrees) => format!("{:.12}", (degrees % 180.).to_radians().tan()),
        Err(_) => format!("tan(({a})*PI/180)"),
    });
    let axis = |slope: &str, size: &str, limit: u32, offset: i64, cross: i64, fixed: bool, edge: bool, custom: &str| {
        let guard = offset.unsigned_abs().div_ceil(2) + 1;
        let max_pad = limit.div_ceil(2);
        let distance = if edge { size.to_owned() } else if center == Custom {
            format!("({size}/2+abs(({custom})-({cross})/2))")
        } else { format!("({size}/2+{})", cross.unsigned_abs() as f64 / 2.) };
        let extra = match slope.parse::<f64>() {
            Ok(0.) => "0".to_owned(),
            Ok(s) if !fixed && (center != Custom || custom.parse::<f64>().is_ok()) =>
                format!("min({max_pad},ceil({distance}*{:.12}))", s.abs()),
            _ => max_pad.to_string(),
        };
        format!("({guard}+{extra})")
    };
    let horizontal = matches!(center, Left | Right);
    let vertical = matches!(center, Top | Bottom);
    let mx = axis(&x, "ih", project.width, dx, dy, horizontal, vertical, &pivot[1]);
    let my = axis(&y, "iw", project.height, dy, dx, vertical, horizontal, &pivot[0]);
    write!(filters, "format=gbrap,pad=w='iw+2*{mx}':h='ih+2*{my}':x=(ow-iw)/2:y=(oh-ih)/2:color=black@0,").unwrap();
    let edge = |size, end, guard: &str| {
        if text { format!("({}-{size}/2)", ink_edge(size, end)) }
        else if end { format!("({size}/2-{guard})") } else { format!("({guard}-{size}/2)") }
    };
    let [cx, cy] = match center {
        Left | Right => [edge('W', center == Right, &mx), format!("(-({dy})/2)")],
        Top | Bottom => [format!("(-({dx})/2)"), edge('H', center == Bottom, &my)],
        Custom => [format!("({}-({dx})/2)", pivot[0]), format!("({}-({dy})/2)", pivot[1])],
        Center => [format!("(-({dx})/2)"), format!("(-({dy})/2)")],
    };
    // Invert Matrix3x2.CreateSkew. Cache time-dependent parameters once
    // per scanline; keyframe curves and ink bounds use registers 0..4.
    let init = format!("if(eq(X,0),st(5,{x});st(6,{y});st(7,{cx});st(8,{cy});st(9,1-ld(5)*ld(6)));");
    let coords = format!("st(0,X-(W-1)/2-({dx})/2-ld(7));st(1,Y-(H-1)/2-({dy})/2-ld(8));\
        st(2,(W-1)/2+ld(7)+(ld(0)-ld(5)*ld(1))/ld(9));\
        st(3,(H-1)/2+ld(8)+(ld(1)-ld(6)*ld(0))/ld(9));");
    filters.push_str("premultiply=inplace=1,geq=");
    for (plane, sample) in [("r","r"),(":g","g"),(":b","b"),(":a","alpha")] {
        write!(filters, "{plane}='{init}if(lt(abs(ld(9)),1e-9),0,{coords}if(between(ld(2),0,W-1)*between(ld(3),0,H-1),{sample}(ld(2),ld(3)),0))'").unwrap();
    }
    filters.push_str(",unpremultiply=inplace=1,");
}

fn prepare_caption_text(clip: &Clip, path: PathBuf, error_context: &str) -> Result<String, String> {
    prepare_caption_text_value(&clip.name, clip.text_style.as_ref(), path, error_context)
}

fn prepare_caption_text_value(text: &str, style: Option<&TextStyle>, path: PathBuf, error_context: &str) -> Result<String, String> {
    let text = crate::caption_layout::wrapped(text, style);
    fs::write(&path, text.as_bytes())
        .map_err(|error| format!("{error_context}: {error}"))?;
    Ok(escape_filter_path(&path))
}

fn caption_anchors(style: Option<&TextStyle>) -> (&'static str, &'static str) {
    use crate::document::TextVerticalAlign;
    let x = match style.map(|s| s.alignment).unwrap_or_default() {
        TextAlign::Left => "w/2",
        TextAlign::Center => "(w-text_w)/2",
        TextAlign::Right => "w/2-text_w",
    };
    let y = match style.map(|s| s.vertical_alignment).unwrap_or_default() {
        TextVerticalAlign::Top => "h/2",
        TextVerticalAlign::Center => "(h-text_h)/2",
        TextVerticalAlign::Bottom => "h/2-text_h",
    };
    (x, y)
}

fn caption_font(style: Option<&TextStyle>) -> String {
    const FALLBACK: &str = crate::JAPANESE_FONT;
    let family = style.map(|s| s.font_family.as_str()).filter(|s| !s.is_empty()).unwrap_or(FALLBACK);
    let bold = style.is_some_and(|s| s.bold);
    // Keep Windows font names in the project, but prefer a Japanese font over
    // Fontconfig's generic Latin default when the requested family is absent.
    let mut option = String::from(r"fontfile='\:family=");
    for c in family.chars() {
        if matches!(c, '\\' | ':' | ',') { option.push_str(r"\\"); }
        match c {
            '\'' => option.push_str(r"\'\''"), // Escape the option quote, then the filtergraph quote.
            '\\' => option.push_str(r"\\"),
            ':' => option.push_str(r"\:"),
            _ => option.push(c),
        }
    }
    if family != FALLBACK {
        option.push(',');
        option.push_str(FALLBACK);
    }
    if bold { option.push_str(r"\:weight=bold"); }
    option.push('\'');
    option
}

fn caption_drawtext(
    style: Option<&TextStyle>,
    input: &str,
    font_size: &str,
    default_font_size: &str,
    resolution_scale: f32,
) -> (String, &'static str, &'static str) {
    let (x_anchor, y_anchor) = caption_anchors(style);
    let font = caption_font(style);
    let style = style.map_or_else(
        || format!("fontcolor=white:fontsize={default_font_size}"),
        |style| drawtext_style(style, font_size, resolution_scale),
    );
    (
        format!("drawtext={font}:{input}:{style}"),
        x_anchor,
        y_anchor,
    )
}

fn timer_text_expression(
    timer: crate::timer::Timer,
    duration_frames: u64,
    fps: f64,
    global_start: Option<u64>,
) -> String {
    use crate::timer::TimerFormat::*;
    let duration_frames = if timer.count_down { duration_frames as f64 } else { 0. };
    let rate = timer.playback_rate / 100. * if timer.count_down { -1. } else { 1. };
    let frame = global_start.map_or_else(|| "n".to_owned(), |start| format!("(n-{start})"));
    let frame_seconds = format!("round({frame}*10000000/({fps:.17}))/10000000");
    let duration = format!("round({duration_frames:.0}*10000000/({fps:.17}))/10000000");
    let seconds = format!("({:.17}+({duration})+({frame_seconds})*({rate:.17}))", timer.initial_value);
    let raw_ticks = format!("({seconds}*100)");
    let floor = format!("floor({raw_ticks})");
    let fraction = format!("({raw_ticks}-{floor})");
    let ticks = format!("({floor}+if(eq({fraction},0.5),mod({floor},2),gte({fraction},0.5)))");
    let abs_ticks = format!("abs({ticks})");
    let component = |divisor: &str, modulo: &str| {
        format!("%{{eif:mod(trunc({abs_ticks}/{divisor}),{modulo}):d:2}}")
    };
    match timer.format {
        S | Ss | Sss | Ssss => format!("%{{eif:trunc({ticks}/100):d:{}}}", timer.format as usize + 1),
        Ssff => format!("{}.{}", component("100", "60"), component("1", "100")),
        Mmss => format!("{}:{}", component("6000", "60"), component("100", "60")),
        Mmssff => format!("{}:{}.{}", component("6000", "60"), component("100", "60"), component("1", "100")),
        Hhmmss => format!("{}:{}:{}", component("360000", "24"), component("6000", "60"), component("100", "60")),
        Hhmmssff => format!("{}:{}:{}.{}", component("360000", "24"), component("6000", "60"), component("100", "60"), component("1", "100")),
    }
}

fn validate_timer_rendering(project: &Project) -> Result<(), String> {
    for clip in project.tracks.iter().flat_map(|track| track.clips.iter()) {
        if clip.timer.is_some()
            && (!clip.decorations.is_empty()
                || clip.text_style.as_ref().is_some_and(|style| style.typewriter()))
        {
            return Err(format!("Timer {} uses unsupported typewriter or decorated text styling", clip.id));
        }
    }
    Ok(())
}

fn sharp_outline(style: &TextStyle) -> bool {
    style.border_join == crate::document::TextBorderJoin::MiterOrBevel && style.outline_width != 0 && style.shadow.is_none()
}

fn drawtext_style(style: &TextStyle, font_size: &str, resolution_scale: f32) -> String {
    let align = match style.alignment {
        TextAlign::Left => "L",
        TextAlign::Center => "C",
        TextAlign::Right => "R",
    };
    let (fill, outline) = if sharp_outline(style) {
        (0xffff00, 0)
    } else if style.fill_alpha == u8::MAX && style.shadow.is_none() {
        (style.fill, style.outline)
    } else {
        // Opaque green/red encode glyph and outline coverage respectively.
        (0x00ff00, 0xff0000)
    };
    format!(
        "fontcolor=0x{fill:06X}:fontsize='{font_size}':bordercolor=0x{outline:06X}:borderw={}:line_spacing={}:text_align={align}",
        if sharp_outline(style) { 0. } else { (f32::from(style.outline_width) * resolution_scale).round() },
        (f32::from(style.line_spacing) * resolution_scale).round()
    )
}

fn caption_ink_filter(style: Option<&TextStyle>, resolution_scale: f32) -> String {
    let Some(style) = style else { return String::new() };
    // Slant only the transparent text plane, including the outline, even for fonts without italics.
    let slant = if style.italic { ",shear=shx=0.2:fillcolor=black@0:interp=bilinear" } else { "" };
    let sharp = sharp_outline(style);
    if !sharp && style.fill_alpha == u8::MAX && style.shadow.is_none() { return slant.to_owned(); }
    // Expand only the red copy of the glyph. Green retains the original antialiased fill.
    let mut expand = String::new();
    if sharp {
        expand.push_str(",format=gbrap");
        let width = (f32::from(style.outline_width) * resolution_scale).round() as usize;
        // Keep the fast 3x3 kernel for thin strokes. For thick ones, three
        // adjacent copies of each covered interval grow its radius from r to 3r+1.
        let mut radius = width.min(20);
        for _ in 0..radius {
            expand.push_str(",dilation=threshold0=0:threshold1=0:threshold2=255:threshold3=0");
        }
        while radius < width {
            let d = (width - radius).min(2 * radius + 1);
            for (a, b) in [(d, 0), (0, d)] {
                write!(expand, ",geq=r='max(r(X,Y),max(r(X-{a},Y-{b}),r(X+{a},Y+{b})))':g='g(X,Y)':b=0:i=nearest").unwrap();
            }
            radius += d;
        }
    }
    // Drawing a translucent font directly on RGBA with drawtext squares its
    // alpha. Reconstruct straight RGBA from opaque coverage before compositing.
    let fill = format!("g(X,Y)*{:.9}", f64::from(style.fill_alpha) / 255.0);
    let shadow_coverage;
    let outline = if let Some(shadow) = style.shadow {
        let d = (f32::from(style.font_size) * resolution_scale / 24.).round().max(1.);
        let opacity = if shadow == crate::document::TextShadow::Normal { 1.0 } else { 0.5 };
        // Composite the offset silhouette behind the fill. geq clamps outside samples to the edge.
        shadow_coverage = format!("if(gte(X,{d})*gte(Y,{d}),g(X-{d},Y-{d})*{opacity}*(1-({fill})/255),0)");
        &shadow_coverage
    } else if sharp { "max(0,r(X,Y)-g(X,Y))" } else { "r(X,Y)" };
    let alpha = format!("{fill}+{outline}");
    let channel = |shift: u32| {
        let fg = (style.fill >> shift) & 255;
        let border = (style.outline >> shift) & 255;
        format!("({fg}*{fill}+{border}*{outline})/max(1,{alpha})")
    };
    format!("{expand},geq=r='{}':g='{}':b='{}':a='{alpha}':interpolation=nearest{slant}",
        channel(16), channel(8), channel(0))
}
fn caption_filters(clip: &Clip, style: Option<&TextStyle>, tagged: bool, font: &str, visible: &str,
    scale: f32, text: &str, project: &Project, assets: &Path,
) -> Result<String, String> {
    let mut ink = String::new();
    if !tagged && clip.decorations.is_empty() {
        ink = caption_ink_filter(style, scale);
        // Static captions use the font's line metrics in libass. Timers still use dynamic drawtext.
        if clip.timer.is_some() { ink.push_str(&caption_decoration_filter(clip, font, visible, text)); }
    }
    // Rich text already contains the per-run colors. Decorate its combined alpha
    // before repeating a still frame, even if the clip has animated effects.
    if let Some(style) = style.filter(|s| s.has_paint_layers() && scale > 0.) {
        let (layers, _, _) = effect_chain(&style.paint_layers(scale), 1., clip, project, None, assets)?;
        if let Some(filters) = layers.strip_suffix(',') {
            ink.push(',');
            ink.push_str(filters);
        }
    }
    Ok(ink)
}

fn caption_decoration_filter(clip: &Clip, font_size: &str, visible: &str, text: &str) -> String {
    let Some(style) = clip.text_style.as_ref().filter(|style| !style.vertical && !style.typewriter() && style.letter_spacing == 0. && (style.underline || style.strikethrough)) else {
        return String::new();
    };
    // ponytail: text advance estimates for decorations; use shaped glyph metrics if caption rendering gains a shared text shaper.
    let text = crate::caption_layout::wrapped(text, Some(style));
    let line_count = text.lines().count().max(1);
    let font = format!("({font_size})");
    let block_height = format!("{font}*{line_count}");
    let top = match style.vertical_alignment {
        crate::document::TextVerticalAlign::Top => "ih/2".into(),
        crate::document::TextVerticalAlign::Center => format!("(ih-{block_height})/2"),
        crate::document::TextVerticalAlign::Bottom => format!("ih/2-{block_height}"),
    };
    let mut filters = String::new();
    for (index, line) in text.lines().enumerate() {
        let advance: f32 = line.graphemes(true).map(|cluster| match cluster {
            " " => 0.33,
            c if c.is_ascii() => 0.6,
            _ => 1.0,
        }).sum();
        if advance == 0.0 { continue; }
        let width = format!("{font}*{advance:.4}");
        let x = match style.alignment {
            TextAlign::Left => "iw/2".into(),
            TextAlign::Center => format!("(iw-{width})/2"),
            TextAlign::Right => format!("iw/2-{width}"),
        };
        for (enabled, offset) in [(style.underline, 0.9), (style.strikethrough, 0.52)] {
            if !enabled { continue; }
            let y = format!("{top}+{font}*{index}+{font}*{offset}");
            filters.push_str(&format!(
                ",drawbox=x='{x}':y='{y}':w='{width}':h='max(1,{font}/16)':color=0x{:06X}@{:.6}:t=fill:replace=1:enable='{visible}'",
                style.fill, f64::from(style.fill_alpha) / 255.0,
            ));
        }
    }
    filters
}

// Only pixel distances change with preview resolution, never angles or percentages.
fn scaled_text_effect(effect: &ClipEffect, scale: f32) -> Option<ClipEffect> {
    use ClipEffect::*;
    Some(match *effect {
        FillBackground { color_argb, opacity, round, left, right, top, bottom, background_only } => FillBackground {
            color_argb, opacity, round: round * scale, left: left * scale, right: right * scale,
            top: top * scale, bottom: bottom * scale, background_only,
        },
        Blur { sigma } => Blur { sigma: sigma * scale },
        Mosaic { size, shape } => Mosaic { size: size * scale, shape },
        RoundCorner { radius, blur } => RoundCorner { radius: radius * scale, blur },
        GaussianBlur { blur, hard_border } => GaussianBlur { blur: blur * scale, hard_border },
        Outline { thickness, opacity, x, y, outline_only, color_argb } =>
            Outline { thickness: thickness * scale, opacity, x: x * scale, y: y * scale, outline_only, color_argb },
        Bloom { strength, threshold, blur, fixed_size, colorize, color_argb } =>
            Bloom { strength, threshold, blur: blur * scale, fixed_size, colorize, color_argb },
        Shadow { x, y, blur, opacity, color_argb } =>
            Shadow { x: x * scale, y: y * scale, blur: blur * scale, opacity, color_argb },
        _ => return None,
    })
}

fn background_color(argb: u32, preserve_alpha: bool) -> String {
    let alpha = (argb >> 24) as u8;
    let mut red = (argb >> 16) as u8;
    let mut green = (argb >> 8) as u8;
    let mut blue = argb as u8;
    if preserve_alpha {
        format!("0x{red:02X}{green:02X}{blue:02X}@{:.6}", f64::from(alpha) / 255.0)
    } else {
        red = ((u16::from(red) * u16::from(alpha)) / 255) as u8;
        green = ((u16::from(green) * u16::from(alpha)) / 255) as u8;
        blue = ((u16::from(blue) * u16::from(alpha)) / 255) as u8;
        format!("0x{red:02X}{green:02X}{blue:02X}")
    }
}


fn seconds(frames: u64, project: &Project) -> f64 {
    frames as f64 * project.frame_rate_den as f64 / project.frame_rate_num.max(1) as f64
}

fn seek_input(command: &mut Command, project: &Project, frame: u64) {
    seek_input_seconds(command, seconds(frame, project));
}

fn seek_input_seconds(command: &mut Command, seconds: f64) {
    if seconds > 0.0 {
        command.args(["-ss", &format!("{seconds:.9}")]);
    }
}

fn visual_enable(clip: &Clip, scale_percent: &str, origin: u64, sparse_clock: Option<&str>) -> String {
    let end = clip.start_frame.saturating_add(clip.duration_frames);
    let mut enable = if let Some(fps) = sparse_clock {
        format!("gte(round(t*{fps}),{})*lt(round(t*{fps}),{end})", clip.start_frame)
    } else {
        frame_enable(clip.start_frame.saturating_sub(origin), end.saturating_sub(origin))
    };
    // FFmpeg scale requires a positive raster size, even while the item is invisible.
    if clip.scale == 0.0 || clip.scale_keyframes.iter().any(|key| key.value == 0.0) {
        enable.push_str(&format!("*gt({scale_percent},0)"));
    }
    enable
}

fn frame_enable(start_frame: u64, end_frame: u64) -> String {
    format!("gte(n,{start_frame})*lt(n,{end_frame})")
}

fn overlay_eval(clip: &Clip, moving: bool) -> &'static str {
    if moving || !clip.position_x_keyframes.is_empty() || !clip.position_y_keyframes.is_empty() {
        "frame"
    } else { "init" }
}

fn animated_effects(clip: &Clip) -> bool {
    clip.effects.iter().filter_map(ClipEffect::active).any(|e| !e.is_audio()
        && !matches!(e, ClipEffect::AnimatedOpacity { .. })
        && (!e.keys().is_empty() || matches!(e.base(), ClipEffect::Standard(data)
            if !matches!(data.entry.spec.id, "ComicBalloonEffect" | "StripePatternEffect"))))
}

// Overlay framesync holds the last picture until the visibility gate closes.
// Only synthesize extra pictures for filters that actually change the pixels.
fn repeat_still(clip: &Clip, project: &Project, origin: u64, end: u64, animated_alpha: bool, bounded: bool) -> String {
    let first = clip.start_frame.max(origin);
    let last = end.min(clip.start_frame.saturating_add(clip.duration_frames)) - 1;
    let mut until = first;
    if animated_effects(clip) || bounded || (animated_alpha && clip.fade != Default::default()) {
        until = last;
    } else {
        for keys in [&clip.scale_keyframes, &clip.rotation_keyframes, &clip.opacity_keyframes] {
            if let Some(key) = keys.last() { until = until.max(key.frame); }
        }
        for effect in clip.effects.iter().filter_map(ClipEffect::active) {
            if let Some(key) = effect.keys().last() { until = until.max(key.frame); }
        }
    }
    let count = until.min(last).saturating_sub(first);
    if count == 0 {
        // libass restores clip-local timing after drawing static glyphs.
        return if first > clip.start_frame && matches!(clip.kind, ClipKind::Text) {
            format!(",setpts={first}")
        } else { String::new() };
    }
    format!(",tpad=stop_mode=clone:stop={count},settb={}/{},setpts=N+{first}",
        project.frame_rate_den, project.frame_rate_num)
}

fn visual_alpha(clip: &Clip, project: &Project, duration: u64, time: &str) -> (String, bool) {
    let (factor, absolute, animated) = opacity_effect_expression(&clip.effects, RenderUsage::Export, project, time);
    if absolute { return (factor, animated); }
    let fade = visual_fade_expr(clip, project, duration, time);
    if !animated && fade.is_empty() && clip.opacity_keyframes.is_empty() && clip.opacity == 100. {
        return (factor, false);
    }
    let opacity = value_expression(clip, TransformProperty::Opacity, project, time);
    let mut alpha = format!("({opacity})/100*({factor})");
    if !fade.is_empty() { write!(alpha, "*({fade})").unwrap(); }
    (alpha, animated || !clip.opacity_keyframes.is_empty() || !fade.is_empty())
}

// sendcmd evaluates the complete curve once per timestamp, including overlapping
// fades (minimum, not product) and absolute opacity overrides.
fn plane_alpha(id: impl std::fmt::Display, alpha: &str, animated: bool) -> String {
    if !animated {
        return if alpha == "1" { "null".into() } else { format!("colorchannelmixer=aa='{alpha}'") };
    }
    let target = format!("colorchannelmixer@alpha{id}");
    let value = format!("clip({alpha},0,1)").replace(',', r"\\,").replace(';', r"\\;");
    format!("sendcmd=c='0 [expr] {target} aa {value}',{target}")
}

fn visual_fade_expr(
    clip: &crate::document::Clip,
    project: &Project,
    duration_frames: u64,
    time: &str,
) -> String {
    let fade = clip.fade;
    if fade.in_seconds == 0.0 && fade.out_seconds == 0.0 {
        return String::new();
    }
    let (start_frame, duration_frames) = clip.portrait_fade_span.unwrap_or((clip.start_frame, duration_frames));
    let start = seconds(start_frame, project);
    let end = start + seconds(duration_frames, project);
    let mut expression = "1".to_owned();
    if fade.in_seconds > 0.0 {
        expression = format!(
            "min({expression},max(0,({time}-{start:.9})/{:e}))",
            fade.in_seconds
        );
    }
    if fade.out_seconds > 0.0 {
        expression = format!(
            "min({expression},max(0,({end:.9}-{time})/{:e}))",
            fade.out_seconds
        );
    }
    expression
}

pub(super) fn visual_fade_value(clip: &crate::document::Clip, frame: u64, project: &Project) -> f32 {
    let fade = clip.fade;
    let (start, length) = clip.portrait_fade_span.unwrap_or((clip.start_frame, clip.duration_frames));
    let elapsed = seconds(frame.saturating_sub(start), project);
    let duration = seconds(length, project);
    let mut alpha = 1.0f64;
    if fade.in_seconds > 0.0 {
        alpha = alpha.min(elapsed / f64::from(fade.in_seconds));
    }
    if fade.out_seconds > 0.0 {
        alpha = alpha.min((duration - elapsed) / f64::from(fade.out_seconds));
    }
    alpha.clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_gaps_end_at_visible_captions_and_keep_background_color() {
        let mut project = crate::document::empty_timeline("Test".into(), [3840, 2160], [30, 1], 0xff000000, 48000);
        let mut hidden = crate::document::clip(2, "Hidden", 0, 20, ClipKind::Text);
        hidden.hidden = true;
        project.tracks[0].clips = vec![hidden, crate::document::clip(1, "Title", 5, 5, ClipKind::Text)];
        let gap = preview_bgra(&project, 4, true).unwrap();
        assert_eq!((gap.0, gap.1, gap.2.len()), (1280, 720, 1280 * 720 * 4));
        assert!(gap.2.chunks_exact(4).all(|p| p == [0, 0, 0, 255]));
        assert!(preview_bgra(&project, 5, true).unwrap().2.iter().step_by(4).any(|&b| b > 0));
        project.tracks[0].clips[1].opacity = 0.;
        assert!(preview_bgra(&project, 5, true).unwrap() == gap);
        project.background_argb = 0x00ff0000;
        assert!(preview_bgra(&project, 10, false).unwrap() == gap);
        project.background_argb = 0x80ff0000;
        let colored = preview_bgra(&project, 10, false).unwrap().2;
        assert!((124..=130).contains(&colored[2]) && colored[3] == 255);
    }

    #[test]
    fn full_green_caption_preserves_dark_outline_coverage() {
        let project = crate::document::empty_timeline("Test".into(), [318, 158], [30, 1], 0, 48000);
        let mut clip = crate::document::clip(1, "Caption", 3, 12, ClipKind::Text);
        clip.opacity = 65.;
        let render = |outline| {
            let mut clip = clip.clone();
            clip.text_style = Some(TextStyle {
                font_family: "DejaVu Sans".into(), font_size: 26, fill: 0x22ff80, outline, outline_width: 2,
                ..Default::default()
            });
            caption_bgra(&project, &clip, 5, true).unwrap().2
        };
        // Changing only the border color must not change antialiasing.
        // Compare alpha directly: the opaque YUV preview subsamples chroma.
        let dark = render(0x101010);
        let green = render(0x00ff00);
        assert_ne!(dark, green);
        assert!(green.chunks_exact(4).any(|p| p[3] > 100));
        assert!(dark.iter().skip(3).step_by(4).eq(green.iter().skip(3).step_by(4)));
    }

    #[test]
    fn caption_bgra_recomposes_like_preview() {
        let mut project = crate::document::empty_timeline("Test".into(), [320, 160], [30, 1], 0xff303030, 48000);
        let mut clip = crate::document::clip(1, "Caption", 3, 12, ClipKind::Text);
        clip.position_x = 23.;
        clip.position_y = -14.;
        clip.scale = 125.;
        clip.opacity = 65.;
        for (rotation, fill, fill_alpha, outline, outline_width) in [
            (0., 0xffffff, 255, 0, 0),
            (0., 0xffffff, 255, 0x101010, 2),
            (0., 0xdadada, 255, 0x777777, 2),
            (13., 0xe45292, 162, 0x386fae, 2),
        ] {
            clip.rotation = rotation;
            clip.text_style = Some(TextStyle {
                font_family: "DejaVu Sans".into(), font_size: 26, fill, fill_alpha, outline, outline_width,
                ..Default::default()
            });
            project.tracks[0].clips = vec![clip.clone()];
            let (w, h, ink) = caption_bgra(&project, &clip, 5, true).unwrap();
            let (pw, ph, preview) = preview_bgra(&project, 5, true).unwrap();
            assert_eq!((w, h, ink.len()), (pw, ph, preview.len()));
            assert_eq!(&ink[..4], &[0, 0, 0, 0]);
            assert!(ink.chunks_exact(4).any(|p| (40..190).contains(&p[3])));
            for (pixel, reference) in ink.chunks_exact(4).zip(preview.chunks_exact(4)) {
                let alpha = u32::from(pixel[3]);
                for c in 0..3 {
                    let over = (u32::from(pixel[c]) * alpha + 48 * (255 - alpha) + 127) / 255;
                    // The opaque preview background goes through limited-range YUV.
                    assert!(over.abs_diff(u32::from(reference[c])) <= 6, "{pixel:?} over gray vs {reference:?}");
                }
            }
        }
    }

    #[test]
    fn timer_preview_renders_digits_instead_of_the_item_label() {
        let mut project = crate::document::empty_timeline("Timer".into(), [320, 120], [30, 1], 0xff000000, 48000);
        let timer = crate::timer::Timer::default();
        for spacing in [0., 2.] {
            let mut clip = crate::document::clip(1, "<#ff0000>Label", 0, 90, ClipKind::Text);
            clip.timer = Some(timer);
            clip.text_style = Some(TextStyle { letter_spacing: spacing, ..Default::default() });
            project.tracks[0].clips = vec![clip];
            let timed = preview_bgra(&project, 30, false).unwrap();
            let line = &mut project.tracks[0].clips[0];
            line.name = timer.text(30, 90, 30.);
            line.timer = None;
            assert!(timed == preview_bgra(&project, 30, false).unwrap(), "spacing {spacing}");
        }
    }

    #[test]
    fn timer_movie_matches_preview_for_offset_countdown_and_signed_totals() {
        use crate::timer::{Timer, TimerFormat};
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("timer.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 320;
        project.height = 120;
        project.background_argb = 0xff000000;
        project.frame_rate_num = 10;
        for (i, timer) in [Timer::default(), Timer { initial_value: -12., format: TimerFormat::Ssss, ..Default::default() },
            Timer { initial_value: 2.4, count_down: true, playback_rate: 200., format: TimerFormat::Hhmmssff }].into_iter().enumerate() {
            let mut clip = crate::document::clip(1, "タイマー", 2, 3, ClipKind::Text);
            clip.timer = Some(timer);
            clip.text_style = Some(TextStyle { font_size: 34, ..Default::default() });
            project.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
            let movie = assets.0.join(format!("{i}.mp4"));
            export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
            let frames = gray_pixels(&movie);
            for frame in [2, 4] {
                let path = assets.0.join(format!("{i}-{frame}.png"));
                render_preview_frame(&project, frame, &path, false).unwrap();
                let still = gray_pixels(&path);
                assert!(still.iter().any(|&p| p > 180));
                let diff = still.iter().zip(&frames[frame as usize*320*120..]).filter(|(a,b)| a.abs_diff(**b)>100).count();
                assert!(diff < 25, "{timer:?} frame {frame}: {diff} mismatched pixels");
            }
        }
    }

    #[test]
    fn double_open_door_uses_perspective_panel_motion() {
        let mut clip = crate::document::clip(1, "door", 7, 10, ClipKind::Image);
        clip.transition = Some(svvm_core::animation::InterpolationMode::Linear);
        clip.transition_style = crate::document::TransitionStyle::DoubleOpenDoor {
            angle: 0.0,
            target: crate::document::TransitionSide::After,
        };
        let mut filters = Vec::new();
        let project = Project::sample();
        transition_composite(
            &mut filters, "base", "before", &clip, &project, None,
            [project.width, project.height], "door", "30", "1",
        ).unwrap();
        assert!(filters.iter().any(|filter| filter.contains("perspective=")));
        assert!(filters.iter().any(|filter| filter.contains("(in-1)/")));
        assert!(filters.iter().all(|filter| !filter.contains("(in-1-7)")));
        assert!(filters.iter().all(|filter| !filter.contains("(t-")));
    }

    #[test]
    fn sharp_border_expands_corners_without_recoloring_the_fill() {
        let style = TextStyle { border_join: crate::document::TextBorderJoin::MiterOrBevel,
            outline_width: 2, fill: 0x00ff00, outline: 0x0000ff, ..Default::default() };
        let graph = format!("color=black@0:s=16x16:d=1,format=rgba,drawbox=x=7:y=7:w=2:h=2:c=yellow:t=fill{}",
            caption_ink_filter(Some(&style), 1.0));
        let out = Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i",&graph,"-frames:v","1",
            "-pix_fmt","rgba","-f","rawvideo","pipe:1"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let pixel = |p: usize| &out.stdout[p*68..p*68+4];
        assert_eq!(pixel(7), [0,255,0,255]);
        assert_eq!(pixel(5), [0,0,255,255]);
        assert_eq!(pixel(4)[3], 0);
    }

    #[test]
    fn thick_sharp_border_reaches_exactly_the_requested_corner() {
        let style = TextStyle { border_join: crate::document::TextBorderJoin::MiterOrBevel,
            outline_width: 90, fill: 0x00ff00, outline: 0x0000ff, ..Default::default() };
        let graph = format!("color=black@0:s=192x192:d=1,format=rgba,drawbox=x=95:y=95:w=2:h=2:c=yellow:t=fill{}",
            caption_ink_filter(Some(&style), 1.));
        let out = Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i",&graph,"-frames:v","1",
            "-pix_fmt","rgba","-f","rawvideo","pipe:1"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        for i in 0..192 {
            let p = (192 + 1) * i * 4;
            match i {
                95..=96 => assert_eq!(out.stdout[p..p+4], [0,255,0,255]),
                5..=186 => assert_eq!(out.stdout[p..p+4], [0,0,255,255]),
                _ => assert_eq!(out.stdout[p+3], 0),
            }
        }
    }

    #[test]
    fn caption_decorations_change_preview_pixels() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-caption-decorations.png")).unwrap();
        let mut project = Project::sample();
        project.width = 160;
        project.height = 96;
        project.background_argb = 0xff000000;
        project.tracks = vec![crate::document::Track {
            id: 1, name: "text".into(), kind: crate::document::TrackKind::Text,
            visible: true, muted: false, color_argb: crate::document::DEFAULT_TRACK_COLOR,
            volume: 100.0, audio: Default::default(), clips: vec![crate::document::clip(1, "TEST", 0, 1, ClipKind::Text)],
        }];
        let style = TextStyle {
            font_family: "DejaVu Sans".into(), font_size: 24,
            alignment: TextAlign::Left, vertical_alignment: crate::document::TextVerticalAlign::Top,
            ..Default::default()
        };
        let pixels = |path: &Path| {
            Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-i"])
                .arg(path)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
                .output().unwrap().stdout
        };
        project.tracks[0].clips[0].text_style = Some(style.clone());
        let preview = assets.0.join("caption.png");
        render_preview_frame(&project, 0, &preview, false).unwrap();
        let lines = |rgb: &[u8]| rgb.chunks_exact(160 * 3).enumerate()
            .filter_map(|(y, row)| row[80 * 3..].windows(54 * 3)
                .step_by(3).any(|span| span.chunks_exact(3).all(|p| p[0] > 100)).then_some(y))
            .collect::<Vec<_>>();
        assert!(lines(&pixels(&preview)).is_empty());
        project.tracks[0].clips[0].text_style = Some(TextStyle {
            underline: true, strikethrough: true, ..style
        });
        let preview = assets.0.join("decorated.png");
        render_preview_frame(&project, 0, &preview, false).unwrap();
        let output = assets.0.join("decorated.mp4");
        export_project(&project, &output, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
        for path in [preview, output] {
            let rows = lines(&pixels(&path));
            assert!(rows.windows(2).any(|pair| pair[1] - pair[0] >= 5), "expected two strokes: {rows:?}");
        }
    }

    #[test]
    fn caption_decoration_tracks_proportional_width_and_line_spacing() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-lines.png")).unwrap();
        let mut project = Project::sample();
        project.width = 256;
        project.height = 160;
        project.background_argb = 0xff000000;
        let mut clip = crate::document::clip(1, "iiiiii\nWWWWWW", 0, 2, ClipKind::Text);
        clip.text_style = Some(TextStyle {
            font_family: "DejaVu Sans".into(), font_size: 32, line_spacing: 32,
            underline: true, ..Default::default()
        });
        project.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
        let preview = assets.0.join("preview.png");
        let output = assets.0.join("video.mp4");
        render_preview_frame(&project, 0, &preview, false).unwrap();
        export_project(&project, &output, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
        for path in [preview, output] {
            let pixels = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"]).output().unwrap();
            assert!(pixels.status.success());
            let widest = |rows: &[u8]| rows.chunks_exact(256).enumerate()
                .map(|(y, row)| (row.iter().filter(|&&p| p > 150).count(), y)).max().unwrap();
            let (top, bottom) = pixels.stdout.split_at(80 * 256);
            let (narrow, y1) = widest(top);
            let (wide, y2) = widest(bottom);
            assert!(narrow > 40 && wide > 160 && wide > 2 * narrow, "{narrow} {wide}");
            assert_eq!(80 + y2 - y1, 64);
        }
    }

    fn render(source: &str, effects: &[ClipEffect]) -> std::process::Output {
        let filters = clip_effect_filters(effects);
        Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", source, "-vf"])
            .arg(if filters.is_empty() { "null" } else { filters.trim_end_matches(',') })
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .output()
            .expect("start FFmpeg")
    }

    #[test]
    fn outside_frame_preserves_opaque_input_and_limits_selected_edges() {
        let mut frame = crate::standard::ENTRIES.iter().find(|e| e.name=="FrameLineEffect").unwrap().create();
        frame.values[1] = 2.;
        for edge in [0.,1.] {
            frame.values[3] = edge;
            let result = render("color=red:s=20x20,format=rgba", &[ClipEffect::Standard(Box::new(frame.clone()))]);
            assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
            assert_eq!(result.stdout.len(), 24*24*4);
            let pixel = |x: usize, y:usize| &result.stdout[4*(24*y+x)..][..4];
            assert_eq!(pixel(12,1), &[255,255,255,255]);
            assert!(pixel(12,12)[0] > 250 && pixel(12,12)[1] < 5);
            assert_eq!(pixel(0,0)[3], if edge == 0. { 255 } else { 0 });
        }
    }

    #[test]
    fn fill_effects_use_ink_bounds_and_subtract_original_alpha() {
        let source = "nullsrc=s=32x24,format=gbrap,geq=r=255:g=255:b=255:a='255*between(X,10,21)*between(Y,8,15)':i=nearest";
        let fill = ClipEffect::FillBackground { color_argb: 0xff00ff00, opacity: 50., round: 4.,
            left: 4., right: 4., top: 4., bottom: 4., background_only: true };
        let clip = crate::document::clip(1, "ink", 0, 1, ClipKind::Text);
        let filters = effect_chain(&[fill], 1., &clip, &Project::sample(), Some(0), Path::new(".")).unwrap().0;
        let output = Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", source,
            "-vf", filters.trim_end_matches(','), "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let alpha = |x: usize, y: usize| output.stdout[4*(y*40+x)+3];
        assert_eq!((alpha(9,16), alpha(10,16), alpha(14,16), alpha(29,16), alpha(30,16)), (0,128,0,128,0));
        assert_eq!((alpha(10,8), alpha(20,8), alpha(20,23), alpha(20,24)), (0,128,128,0));
        let brush = render(source, &[ClipEffect::FillForeground { color_argb: 0x80ff0000, opacity: 50., brush_only: true }]);
        assert!(brush.status.success(), "{}", String::from_utf8_lossy(&brush.stderr));
        assert_eq!(brush.stdout[3], 0);
        let center = 4*(12*32+16);
        assert_eq!(&brush.stdout[center..center+4], &[255,0,0,64]);
    }

    #[test]
    fn crop_fractional_edges_intersect_ink_and_can_remove_every_pixel() {
        let source = "nullsrc=s=24x16,format=gbrap,geq=r=130:g=80:b=0:a='200*between(X,5,18)*between(Y,3,12)':i=nearest";
        let mut filters = String::new();
        crop_alpha(&mut filters, [2.25, 1.5, 1.5, 2.], true);
        let result = Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i",source,
            "-vf",filters.trim_end_matches(','),"-frames:v","1","-f","rawvideo","-pix_fmt","rgba","pipe:1"]).output().unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        let alpha = |x: usize, y: usize| result.stdout[4*(y*24+x)+3];
        assert_eq!([alpha(6,5),alpha(7,4),alpha(7,5),alpha(8,5),alpha(17,5),alpha(18,5),alpha(8,11)],
            [0,75,150,200,100,0,0]);
        for (left, right) in [(12.,12.), (23.75,0.5), (27.,0.)] {
            let out = render(source, &[ClipEffect::Crop { left, right, top: 0., bottom: 0., center: true }]);
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(out.stdout.len(), 16*4);
            assert!(out.stdout.chunks_exact(4).all(|p| p[3] == 0));
        }
    }

    #[test]
    fn margin_and_skew_keep_original_center_and_transformed_corners() {
        let source = "color=red:s=16x16,format=rgba";
        let margin = render(source, &[ClipEffect::Margin { left: 8., right: 0., top: 0., bottom: 4. }]);
        assert!(margin.status.success(), "{}", String::from_utf8_lossy(&margin.stderr));
        let alpha = |x: usize, y: usize| margin.stdout[4 * (32 * y + x) + 3];
        assert_eq!((alpha(7,12), alpha(8,12), alpha(23,12), alpha(24,12)), (0,255,255,0));
        assert_eq!((alpha(16,3), alpha(16,4), alpha(16,19), alpha(16,20)), (0,255,255,0));
        for (angle_x, angle_y, w, h, x, y) in [
            (45., 0., 34, 18, 29, 15), (0., -45., 18, 34, 15, 5),
            (45., -45., 34, 34, 29, 17),
        ] {
            let out = render(source, &[ClipEffect::Skew { angle_x, angle_y, center: Default::default(), center_x: 0., center_y: 0. }]);
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(out.stdout.len(), w * h * 4);
            let alpha = |x: usize, y: usize| out.stdout[4 * (w * y + x) + 3];
            assert_eq!(alpha(0, 0), 0);
            assert_eq!(alpha(w / 2, h / 2), 255);
            assert!(alpha(x, y) > 220 && alpha(w - x, h - y) > 220, "{angle_x}, {angle_y}");
        }
    }

    #[test]
    fn mosaic_shapes_have_distinct_tiles_and_keep_color_and_alpha_together() {
        use crate::document::MosaicShape;
        let mut tiles = Vec::new();
        for shape in MosaicShape::ALL {
            let output = render("nullsrc=s=48x32,format=gbrap,geq=r='X*4':g='Y*6':b=93:a='50+X*4':i=nearest",
                &[ClipEffect::Mosaic { size: 8., shape }]);
            assert!(output.status.success(), "{shape:?}: {}", String::from_utf8_lossy(&output.stderr));
            let rgba = output.stdout;
            assert_eq!(rgba.len(), 48*32*4);
            assert_eq!(rgba[3] == 0, shape == MosaicShape::Circle);
            let mut colors = std::collections::BTreeSet::new();
            for p in rgba.chunks_exact(4) {
                if p[3] == 0 { assert_eq!(shape, MosaicShape::Circle); continue; }
                assert_eq!(p[3], p[0] + 50);
                assert_eq!(p[2], 93);
                colors.insert((p[0], p[1]));
            }
            assert!((15..100).contains(&colors.len()), "{shape:?}: {} cells", colors.len());
            assert!(!tiles.contains(&rgba), "duplicate mosaic shape: {shape:?}");
            tiles.push(rgba);
        }
    }

    #[test]
    fn mosaic_samples_rgba_and_round_corner_masks_only_alpha() {
        let mosaic = render("nullsrc=s=5x3,format=gbrap,geq=r='X*40':g='Y*30':b=90:a='100+X':i=nearest",
            &[ClipEffect::Mosaic { size: 2., shape: Default::default() }]);
        assert!(mosaic.status.success(), "{}", String::from_utf8_lossy(&mosaic.stderr));
        assert_eq!(mosaic.stdout.len(), 5 * 3 * 4);
        assert_eq!(&mosaic.stdout[..8], &[40,30,90,101,40,30,90,101]);
        assert_eq!(&mosaic.stdout[56..], &[160,60,90,104]);

        let oversized = render("nullsrc=s=48x3,format=gbrap,geq=r=213:g=32:b=4:a=255",
            &[ClipEffect::RoundCorner { radius: 250., blur: 1. }]);
        assert!(oversized.status.success(), "{}", String::from_utf8_lossy(&oversized.stderr));
        let center_alpha = oversized.stdout[(48 + 24) * 4 + 3];
        let corner_alpha = oversized.stdout[3];
        assert!(center_alpha > 200 && corner_alpha < 20, "{center_alpha}, {corner_alpha}");

        let rounded = render("nullsrc=s=48x48,format=gbrap,geq=r=213:g=32:b=4:a=230",
            &[ClipEffect::RoundCorner { radius: 8., blur: 1. }, ClipEffect::RoundCorner { radius: 3., blur: 0. }]);
        assert!(rounded.status.success(), "{}", String::from_utf8_lossy(&rounded.stderr));
        assert_eq!(rounded.stdout[3], 0);
        assert_eq!(&rounded.stdout[4*1176..4*1177], &[213, 32, 4, 230]);
    }

    #[test]
    fn skew_anchor_and_angle_follow_local_bounds_and_independent_keys() {
        use crate::document::SkewCenter::*;
        use svvm_core::animation::{InterpolationMode, Keyframe};
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.background_argb = 0xff000000;
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-skew.mp4")).unwrap();
        let mut item = crate::document::clip(1, "pivot", 0, 3, ClipKind::Image);
        item.shape = Some(Shape { width: 16., height: 16., ..Default::default() });
        let skew = |angle_x, angle_y, center| ClipEffect::Skew { angle_x, angle_y, center, center_x: -6., center_y: 4. };
        let centroid = |data: &[u8]| {
            let (x,y,n) = data.iter().enumerate().filter(|(_,p)| **p > 128)
                .fold((0,0,0), |(x,y,n),(i,_)| (x+i%64, y+i/64, n+1));
            assert!((230..280).contains(&n), "unexpected area {n}");
            ((x as f32/n as f32+0.5).round() as i32, (y as f32/n as f32+0.5).round() as i32)
        };
        let preview = assets.0.join("skew.png");
        for (x,y,anchor,expected) in [
            (45.,0.,Top,(40,32)), (45.,0.,Bottom,(24,32)), (0.,45.,Left,(32,40)),
            (0.,45.,Right,(32,24)), (45.,0.,Center,(32,32)), (45.,0.,Custom,(28,32)),
        ] {
            item.effects = vec![skew(x,y,anchor)];
            project.tracks = vec![test_track(1, TrackKind::Mixed, vec![item.clone()])];
            render_preview_frame(&project, 0, &preview, false).unwrap();
            assert_eq!(centroid(&gray_pixels(&preview)), expected, "{anchor:?}");
        }
        let mut effect = skew(0.,0.,Custom);
        let keys = |values: [f32;3]| values.into_iter().enumerate().map(|(i,value)| Keyframe {
            frame: i as u64, value, interpolation: InterpolationMode::Linear,
        }).collect();
        effect.set_channel(0, keys([0.,45.,-45.]));
        effect.set_channel(3, keys([4.,-8.,-6.]));
        item.effects = vec![effect];
        project.tracks = vec![test_track(1, TrackKind::Mixed, vec![item])];
        let movie = assets.0.join("skew.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        let pixels = gray_pixels(&movie);
        assert_eq!(pixels.len(), 3*4096);
        for (i,expected) in [(32,32),(40,32),(26,32)].into_iter().enumerate() {
            render_preview_frame(&project, i as u64, &preview, false).unwrap();
            assert_eq!(centroid(&gray_pixels(&preview)), expected);
            assert_eq!(centroid(&pixels[i*4096..(i+1)*4096]), expected);
        }
    }

    #[test]
    fn skew_presets_use_the_item_edge_and_preserve_alpha() {
        let mut project = Project::sample();
        project.width = 48;
        project.height = 32;
        let clip = crate::document::clip(1, "skew", 0, 30, ClipKind::Image);
        for (name, index) in [("InOutSkewEffect", 2), ("RepeatSkewEffect", 6), ("RandomSkewEffect", 3)] {
            let mut effect = crate::standard::ENTRIES.iter().find(|e| e.name == name).unwrap().create();
            effect.values[index-2] = 45.;
            effect.values[index] = 1.;
            if index == 6 { effect.values[0] = 0.; effect.values[3] = 0.; }
            let effects = [ClipEffect::Standard(Box::new(effect))];
            let chain = |time| effect_chain(&effects, 1., &clip, &project, time, Path::new(".")).unwrap().0;
            let run = |filter: String, count: &str| {
                let output = Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i",
                    "color=white:s=16x16:r=30,format=rgba","-vf",filter.trim_end_matches(','),
                    "-frames:v",count,"-f","rawvideo","-pix_fmt","rgba","pipe:1"]).output().unwrap();
                assert!(output.status.success(), "{name}: {}", String::from_utf8_lossy(&output.stderr));
                output.stdout
            };
            let movie = run(chain(None), "2");
            let frame = u64::from(index != 2);
            let still = run(chain(Some(frame)), "1");
            let start = frame as usize * still.len();
            assert_eq!(movie.len(), 2*still.len());
            assert!(movie[start..start+still.len()].iter().zip(&still).all(|(a,b)| a.abs_diff(*b) <= 1), "{name}");
            let ink: Vec<_> = still.chunks_exact(4).enumerate().filter(|(_,p)| p[3] > 128).map(|(i,_)| i%66).collect();
            assert!((230..=270).contains(&ink.len()), "{name}: {}", ink.len());
            if index != 3 {
                assert!(ink.iter().sum::<usize>() / ink.len() >= 39, "{name}");
            }
        }
    }

    #[test]
    fn effect_mesh_translation_keeps_the_entire_shape() {
        let mut mesh = crate::standard::ENTRIES.iter().find(|e| e.name == "MeshDeformationEffect").unwrap().create();
        mesh.mesh_size = Some([3, 3]);
        mesh.values = std::iter::once(0.).chain([4., -3.].repeat(9)).collect();
        let result = render("color=white:s=16x16,format=rgba", &[ClipEffect::Standard(Box::new(mesh))]);
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        let opaque: Vec<_> = result.stdout.chunks_exact(4).enumerate()
            .filter_map(|(i, p)| (p[3] > 128).then_some((i % 24, i / 24))).collect();
        assert_eq!(opaque.len(), 16 * 16);
        assert_eq!((opaque[0], opaque[255]), ((8, 0), (23, 15)));
    }

    #[test]
    fn effect_pivot_preserves_position_before_rotation_and_moves_with_the_item() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-pivot.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 96;
        project.height = 96;
        project.background_argb = 0xff000000;
        let standard = |id: &str, values: &[f32]| {
            let mut e = crate::standard::ENTRIES.iter().find(|e| e.name == id).unwrap().create();
            e.values.copy_from_slice(values);
            ClipEffect::Standard(Box::new(e))
        };
        for (keep, angle, center) in [(0., 0., 40), (1., 0., 48), (1., 180., 64)] {
            let mut item = crate::document::clip(1, "pivot", 0, 2, ClipKind::Image);
            item.shape = Some(Shape { width: 16., height: 16., color_argb: 0xffffffff, ..Default::default() });
            item.effects = vec![standard("CenterPointEffect", &[3., 0., 0., 0., keep]), standard("RotateEffect", &[0., 0., angle, 1.])];
            project.tracks = vec![test_track(1, TrackKind::Mixed, vec![item])];
            let preview = assets.0.join(format!("preview-{center}.png"));
            let movie = assets.0.join(format!("movie-{center}.mp4"));
            render_preview_frame(&project, 0, &preview, false).unwrap();
            export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
            for file in [preview, movie] {
                let raw = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&file)
                    .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"]).output().unwrap();
                assert!(raw.status.success(), "{}", String::from_utf8_lossy(&raw.stderr));
                let lit: Vec<_> = (0..96).filter(|&x| raw.stdout[48*96+x] > 128).collect();
                assert!((15..=17).contains(&lit.len()) && (lit[lit.len()/2] as i32-center).abs() <= 1, "{file:?} {lit:?}");
            }
        }
    }

    #[test]
    fn capture_layers_are_timed_and_mask_only_the_selected_region_in_preview_and_export() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("capture.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 96;
        project.height = 64;
        project.background_argb = 0xff000000;
        let mut source = crate::document::clip(1, "white", 0, 3, ClipKind::Image);
        source.shape = Some(Shape { kind: ShapeKind::Background, color_argb: 0xffffffff, ..Default::default() });
        let mut mask = crate::document::clip(2, "partial", 1, 1, ClipKind::Image);
        mask.position_x = 16.;
        mask.layer_item = Some(LayerItem::Effect { mask: Shape { kind: ShapeKind::Rectangle,
            width: 24., height: 24., ..Default::default() }, invert: false, blur: 0. });
        mask.effects.push(ClipEffect::Invert);
        let mut buffer = crate::document::clip(3, "frame", 2, 1, ClipKind::Image);
        buffer.layer_item = Some(LayerItem::FrameBuffer { clear_background: true, alpha: true, frame_out: false });
        buffer.scale = 50.;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![source]), test_track(2, TrackKind::Video, vec![mask, buffer])];
        let movie = assets.0.join("capture.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        let pixels = |path: &Path| {
            let output = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            output.stdout
        };
        let video = pixels(&movie);
        for (frame, expected) in [[true,true,true], [true,true,false], [false,true,true]].iter().enumerate() {
            let path = assets.0.join(format!("capture-{frame}.png"));
            render_preview_frame_mode(&project, frame as u64, &path, StillOptions {
                full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
            }).unwrap();
            let still = pixels(&path);
            for (x, white) in [8, 40, 64].into_iter().zip(expected) {
                let i = (32*96+x)*3;
                for sample in [still[i], video[frame*96*64*3+i]] {
                    assert!(if *white {sample>230} else {sample<25}, "frame {frame} x={x}: {sample}");
                }
            }
        }
    }

    #[test]
    fn mask_blur_uses_absolute_time_and_inverts_after_softening() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("mask-blur.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 96;
        project.height = 64;
        project.background_argb = 0xff000000;
        let mut base = crate::document::clip(1, "white", 0, 6, ClipKind::Image);
        base.shape = Some(Shape { kind: ShapeKind::Background, ..Default::default() });
        let mut mask = crate::document::clip(2, "mask", 2, 4, ClipKind::Image);
        mask.layer_item = Some(LayerItem::Effect { mask: Shape { width: 48., height: 48., ..Default::default() },
            invert: true, blur: 0. });
        mask.effects.push(ClipEffect::Invert);
        mask.mask_blur_keyframes = [(2, 0.), (4, 10.), (5, 0.)].map(|(frame, value)| svvm_core::animation::Keyframe {
            frame, value, interpolation: svvm_core::animation::InterpolationMode::Linear,
        }).to_vec();
        project.tracks = vec![test_track(1, TrackKind::Video, vec![base]), test_track(2, TrackKind::Video, vec![mask])];
        let movie = assets.0.join("mask.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        let frames = gray_pixels(&movie);
        for frame in [2, 4, 5] {
            let path = assets.0.join(format!("{frame}.png"));
            render_preview_frame_mode(&project, frame, &path, StillOptions {
                full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
            }).unwrap();
            let still = gray_pixels(&path);
            for image in [&frames[frame as usize * 96 * 64..], &still[..]] {
                let sample = |x: usize| image[32*96+x];
                assert!(sample(48) > 215 && sample(4) < 25);
                assert!(if frame == 4 { (35..120).contains(&sample(20)) } else { sample(20) < 20 },
                    "frame {frame}: {}", sample(20));
            }
        }
    }

    #[test]
    fn mask_feather_preserves_transparent_source_pixels() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("mask-alpha.png")).unwrap();
        let mut project = Project::sample();
        project.width = 96;
        project.height = 64;
        project.background_argb = 0;
        let mut source = crate::document::clip(1, "square", 0, 1, ClipKind::Image);
        source.shape = Some(Shape { width: 32., height: 32., ..Default::default() });
        let mut partial = crate::document::clip(2, "partial", 0, 1, ClipKind::Image);
        partial.layer_item = Some(LayerItem::Effect { mask: Shape::default(), invert: false, blur: 6. });
        partial.effects.push(ClipEffect::Invert);
        project.tracks = vec![test_track(1, TrackKind::Video, vec![source]), test_track(2, TrackKind::Video, vec![partial])];
        let image = assets.0.join("alpha.png");
        render_preview_frame_mode(&project, 0, &image, StillOptions {
            full_size: true, preserve_alpha: true, usage: RenderUsage::Paused,
        }).unwrap();
        let raw = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&image)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]).output().unwrap();
        assert!(raw.status.success());
        assert_eq!(raw.stdout[(32*96+20)*4+3], 0);
        assert_eq!(&raw.stdout[(32*96+48)*4..][..4], &[0, 0, 0, 255]);
    }

    #[test]
    fn camera_shake_keeps_local_time_when_seeking_and_exporting() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-shake.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 128;
        project.height = 64;
        project.background_argb = 0xff000000;
        let mut item = crate::document::clip(1, "square", 2, 5, ClipKind::Image);
        item.shape = Some(Shape { kind: ShapeKind::Rectangle, width: 20., height: 20., color_argb: u32::MAX, ..Default::default() });
        let mut shake = crate::standard::ENTRIES.iter().find(|e|e.name=="CameraShakeEffect").unwrap().create();
        shake.values.fill(0.);
        shake.values[0] = 64.;
        item.effects.push(ClipEffect::Standard(Box::new(shake)));
        project.tracks = vec![test_track(1, TrackKind::Video, vec![item])];
        let movie = assets.0.join("shake.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        let frames = gray_pixels(&movie);
        let center = |gray: &[u8]| {
            let row = &gray[32*128..33*128];
            let start = row.iter().position(|&p| p > 128).unwrap();
            let end = row.iter().rposition(|&p| p > 128).unwrap();
            (start + end) / 2
        };
        let mut positions = Vec::new();
        for frame in [2, 5, 3, 2] {
            let still = assets.0.join(format!("{}.png", positions.len()));
            render_preview_frame_mode(&project, frame, &still, StillOptions {
                full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
            }).unwrap();
            let x = center(&gray_pixels(&still));
            let mp4 = center(&frames[frame as usize * 8192..]);
            assert!(x.abs_diff(mp4) <= 2, "frame {frame}: {x} vs {mp4}");
            positions.push(x);
        }
        assert_eq!(positions[0], positions[3]);
        assert!(positions.iter().any(|x| x.abs_diff(positions[0]) > 2));
    }

    #[test]
    fn random_line_exit_clears_the_last_frame() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("line-exit.png")).unwrap();
        let mut project = Project::sample();
        project.width = 96;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.background_argb = 0xff000000;
        let mut clip = crate::document::clip(1, "line", 0, 10, ClipKind::Image);
        clip.shape = Some(Shape { kind: ShapeKind::Background, color_argb: u32::MAX, ..Default::default() });
        let mut effect = crate::standard::ENTRIES.iter().find(|e| e.name == "InOutRandomLineEffect").unwrap().create();
        effect.values[..3].copy_from_slice(&[0., 1., 0.5]);
        clip.effects.push(ClipEffect::Standard(Box::new(effect)));
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let path = assets.0.join("exit.png");
        for (frame, visible) in [(0, true), (9, false)] {
            render_preview_frame(&project, frame, &path, false).unwrap();
            assert!(gray_pixels(&path).iter().all(|&p| (p > 128) == visible));
        }
    }

    #[test]
    fn camera_stack_preserves_depth_until_final_projection() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("camera-stack.png")).unwrap();
        let mut p = Project::sample();
        p.width = 160;
        p.height = 96;
        p.background_argb = 0xff000000;
        let mut clip = crate::document::clip(1, "square", 0, 2, ClipKind::Image);
        clip.shape = Some(Shape { width: 12., height: 12., color_argb: u32::MAX, ..Default::default() });
        for (x, z) in [(0., 500.), (15., 0.)] {
            let mut camera = crate::standard::ENTRIES.iter().find(|e| e.name == "CameraPositionEffect").unwrap().create();
            camera.values[0] = x;
            camera.values[2] = z;
            clip.effects.push(ClipEffect::Standard(Box::new(camera)));
        }
        p.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let still = assets.0.join("stack.png");
        render_preview_frame(&p, 0, &still, false).unwrap();
        let movie = assets.0.join("stack.mp4");
        export_project(&p, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        for file in [still, movie] {
            let pixels = gray_pixels(&file);
            let row = &pixels[48*160..49*160];
            let x = (row.iter().position(|&n| n > 128).unwrap() + row.iter().rposition(|&n| n > 128).unwrap()) / 2;
            assert!(x.abs_diff(50) <= 2, "{file:?}: center {x}");
        }
    }

    #[test]
    fn camera_translation_keeps_shape_outside_the_original_raster() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("camera.png")).unwrap();
        let mut project = Project::sample();
        project.width = 128;
        project.height = 64;
        project.background_argb = 0;
        let mut source = crate::document::clip(1, "square", 0, 3, ClipKind::Image);
        source.shape = Some(Shape { kind: ShapeKind::Rectangle, width: 20., height: 20., color_argb: 0xffffffff, ..Default::default() });
        let mut camera = crate::standard::ENTRIES.iter().find(|e|e.name=="CameraPositionEffect").unwrap().create();
        camera.values[0] = 32.;
        source.effects.push(ClipEffect::Standard(Box::new(camera)));
        project.tracks = vec![test_track(1, TrackKind::Video, vec![source])];
        let image = assets.0.join("camera.png");
        render_preview_frame_mode(&project, 0, &image, StillOptions {
            full_size: true, preserve_alpha: true, usage: RenderUsage::Paused,
        }).unwrap();
        let raw = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&image)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]).output().unwrap();
        assert!(raw.status.success());
        let alpha = |x: usize| raw.stdout[(32*128+x)*4+3];
        assert!(alpha(32) > 230 && alpha(64) < 15);
    }

    #[test]
    fn soft_blur_spreads_beyond_shape_bounds_in_preview_and_export() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-blur.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 96;
        project.height = 96;
        project.background_argb = 0;
        let mut circle = crate::document::clip(1, "circle", 0, 2, ClipKind::Image);
        circle.shape = Some(Shape { kind: ShapeKind::Ellipse, width: 40., height: 40., color_argb: 0xffff_ffff, ..Default::default() });
        circle.effects.push(ClipEffect::GaussianBlur { blur: 6., hard_border: false });
        project.tracks = vec![test_track(1, TrackKind::Video, vec![circle])];
        let preview = assets.0.join("blur.png");
        render_preview_frame_mode(&project, 0, &preview, StillOptions {
            full_size: true, preserve_alpha: true, usage: RenderUsage::Paused,
        }).unwrap();
        let movie = assets.0.join("blur.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        for (file, channel) in [(preview, 3), (movie, 0)] {
            let raw = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&file)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]).output().unwrap();
            assert!(raw.status.success(), "{}", String::from_utf8_lossy(&raw.stderr));
            let sample = |x: usize| raw.stdout[(48 * 96 + x) * 4 + channel];
            assert!(sample(48) > 225 && sample(67) > sample(70) && sample(70) > 35 && sample(85) < 15, "{file:?}");
        }
    }

    #[test]
    fn standard_visual_effects_render_and_preserve_alpha_and_dimensions() {
        for (effect, size) in [
            (ClipEffect::GaussianBlur { blur: 2., hard_border: true }, 16),
            (ClipEffect::GaussianBlur { blur: 0., hard_border: false }, 16),
            (ClipEffect::Blur { sigma: 2. }, 28),
        ] {
            let blurred = render("color=white:s=16x16,format=rgba", &[effect]);
            assert!(blurred.status.success(), "{}", String::from_utf8_lossy(&blurred.stderr));
            assert_eq!(blurred.stdout.len(), size * size * 4);
            let alpha = blurred.stdout[(size / 2 * size + 5) * 4 + 3];
            if size == 28 { assert!((30..145).contains(&alpha)); } else { assert_eq!(alpha, 255); }
        }

        let keyed = render(
            "nullsrc=s=2x1,format=rgba,geq=r='if(eq(X,0),255,0)':g=0:b='if(eq(X,0),0,255)':a=128",
            &[ClipEffect::ChromaKey { color_argb: 0xffff_0000, tolerance: 10.0, feather: false, invert: false }],
        );
        assert!(keyed.status.success(), "{}", String::from_utf8_lossy(&keyed.stderr));
        assert_eq!(keyed.stdout[3], 0);
        assert_eq!(keyed.stdout[7], 128);

        let inverted = render(
            "nullsrc=s=2x1,format=rgba,geq=r='if(eq(X,0),255,0)':g=0:b='if(eq(X,0),0,255)':a=128",
            &[ClipEffect::ChromaKey { color_argb: 0xffff_0000, tolerance: 10.0, feather: false, invert: true }],
        );
        assert!(inverted.status.success(), "{}", String::from_utf8_lossy(&inverted.stderr));
        assert_eq!(inverted.stdout[3], 128);
        assert_eq!(inverted.stdout[7], 0);

        let tinted = render(
            "nullsrc=s=1x1,format=rgba,geq=r=100:g=50:b=25:a=77",
            &[ClipEffect::Monocolorization { color_argb: 0xffff_0000, strength: 100.0, keep_brightness: false }],
        );
        assert!(tinted.status.success(), "{}", String::from_utf8_lossy(&tinted.stderr));
        assert_eq!(tinted.stdout, [255, 0, 0, 77]);

        let kept = render(
            "nullsrc=s=1x1,format=rgba,geq=r=100:g=50:b=25:a=77",
            &[ClipEffect::Monocolorization { color_argb: 0xffff_0000, strength: 100.0, keep_brightness: true }],
        );
        assert!(kept.status.success(), "{}", String::from_utf8_lossy(&kept.stderr));
        assert_eq!(kept.stdout, [59, 0, 0, 77]);
    }

    #[test]
    fn gamma_and_thresholded_sharpen_render_through_ffmpeg() {

        let gamma = render(
            "nullsrc=s=1x1,format=rgba,geq=r=64:g=64:b=64:a=64",
            &[ClipEffect::Gamma { gamma: 2.0, red: 1.0, green: 1.0, blue: 1.0 }],
        );
        assert!(gamma.status.success(), "{}", String::from_utf8_lossy(&gamma.stderr));
        assert_eq!(gamma.stdout, [128, 128, 128, 128]);

        let sharpen = render(
            "nullsrc=s=3x3,format=rgba,geq=r='if(eq(X,1)*eq(Y,1),200,100)':g=100:b=100:a=77",
            &[ClipEffect::Sharpen { sharpness: 1.0, threshold: 10.0 }],
        );
        assert!(sharpen.status.success(), "{}", String::from_utf8_lossy(&sharpen.stderr));
        assert_eq!(&sharpen.stdout[(4 * 4)..(4 * 4 + 4)], &[255, 100, 100, 77]);
    }

    #[test]
    fn exposure_and_linear_transfer_transform_rgba_in_stack_order() {
        let filters = clip_effect_filters(&[
            ClipEffect::Exposure { percent: 100.0 },
            ClipEffect::LinearTransfer { slope: [-100.0, 50.0, 0.0, 50.0], intercept: [100.0, 0.0, 40.0, 0.0] },
        ]);
        let output = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "nullsrc=s=1x1,format=rgba,geq=r=40:g=60:b=30:a=128", "-vf"])
            .arg(filters.trim_end_matches(','))
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .output()
            .expect("start FFmpeg");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.stdout, [175, 60, 102, 64]);
    }

    #[test]
    fn sepia_blends_clipped_color_without_changing_alpha() {
        let filters = clip_effect_filters(&[ClipEffect::Sepia { strength: 50., intensity: 100. }]);
        let output = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "nullsrc=s=2x1,format=rgba,geq=r='100+X*155':g='50+X*205':b='20+X*235':a=128", "-vf"])
            .arg(filters.trim_end_matches(','))
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .output().expect("start FFmpeg");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.stdout, [91, 61, 38, 128, 255, 255, 247, 128]);
    }

    #[test]
    fn posterize_quantizes_each_channel_at_its_own_threshold_and_preserves_alpha() {
        let filters = clip_effect_filters(&[ClipEffect::Posterize { red: 4.8, green: 3.0, blue: 16.0 }]);
        let output = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "nullsrc=s=4x1,format=rgba,geq=r='63+X':g='84+X':b='15+X':a='64+X'", "-vf"])
            .arg(filters.trim_end_matches(','))
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .output().expect("start FFmpeg");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.stdout, [0, 0, 0, 64, 85, 128, 17, 65, 85, 128, 17, 66, 85, 128, 17, 67]);
    }

    #[test]
    fn outline_only_and_shadow_respect_alpha_and_direction() {
        let source = "nullsrc=s=9x9,format=rgba,geq=r=230:g=0:b=0:a='255*eq(X,4)*eq(Y,4)':i=nearest";
        let pixel = |bytes: &[u8], width: usize, x: usize, y: usize| -> [u8; 4] {
            let offset = (y * width + x) * 4;
            bytes[offset..offset+4].try_into().unwrap()
        };
        let outline = render(source, &[ClipEffect::Outline {
            thickness: 1., opacity: 50., x: 0., y: 0., outline_only: true, color_argb: 0xff00_ff00,
        }]);
        assert!(outline.status.success(), "{}", String::from_utf8_lossy(&outline.stderr));
        assert_eq!(pixel(&outline.stdout, 11, 5, 5)[3], 0);
        assert_eq!(pixel(&outline.stdout, 11, 6, 5), [0, 255, 0, 128]);
        assert_eq!(pixel(&outline.stdout, 11, 7, 5)[3], 0);
        let shifted = render(source, &[ClipEffect::Outline {
            thickness: 1., opacity: 100., x: 1., y: -1., outline_only: true, color_argb: 0xff00_ff00,
        }]);
        assert!(shifted.status.success(), "{}", String::from_utf8_lossy(&shifted.stderr));
        assert_eq!(pixel(&shifted.stdout, 13, 6, 6)[3], 0);
        assert_eq!(pixel(&shifted.stdout, 13, 8, 5), [0, 255, 0, 255]);
        let mut animated = ClipEffect::Outline {
            thickness: 1., opacity: 100., x: 0., y: 0., outline_only: true, color_argb: 0xff00_ff00,
        };
        let keys = |value| vec![
            svvm_core::animation::Keyframe { frame: 0, value, interpolation: svvm_core::animation::InterpolationMode::Linear },
            svvm_core::animation::Keyframe { frame: 1, value, interpolation: svvm_core::animation::InterpolationMode::Linear },
        ];
        animated.set_channel(2, keys(1.));
        animated.set_channel(3, keys(-1.));
        let animated = render(source, &[animated]);
        assert!(animated.status.success(), "{}", String::from_utf8_lossy(&animated.stderr));
        assert_eq!(animated.stdout, shifted.stdout);
        let shadow = render(source, &[ClipEffect::Shadow {
            color_argb: 0xff00_00ff, x: -2., y: 3., opacity: 100., blur: 0.,
        }]);
        assert!(shadow.status.success(), "{}", String::from_utf8_lossy(&shadow.stderr));
        assert_eq!(pixel(&shadow.stdout, 13, 6, 7), [230, 0, 0, 255]);
        assert_eq!(pixel(&shadow.stdout, 13, 4, 10), [0, 0, 255, 255]);
        assert_eq!(pixel(&shadow.stdout, 13, 8, 4)[3], 0);
    }

    #[test]
    fn bloom_adds_colored_light_only_around_bright_opaque_pixels() {
        let source = "nullsrc=s=15x9,format=rgba,geq=r=255:g=255:b=255:a='255*eq(X,7)*eq(Y,4)':i=nearest";
        let result = render(source, &[ClipEffect::Bloom { strength: 100., threshold: 50., blur: 3.,
            fixed_size: false, colorize: true, color_argb: 0xff00_ff00 }]);
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        let center = (7 * 21 + 10) * 4;
        assert_eq!(result.stdout[3], 0);
        // FFmpeg's 8-bit premultiply/unpremultiply round trip may lose one level.
        assert!(result.stdout[center..center+4].iter().all(|&value| value >= 254));
        let halo = &result.stdout[center+4..center+8];
        assert!(halo[1] > 200 && halo[0] < 5 && halo[2] < 5 && halo[3] > 0, "{halo:?}");
        for fixed_size in [true, false] {
            let edge = render("color=white:s=16x16,format=rgba", &[ClipEffect::Bloom {
                strength: 100., threshold: 50., blur: 6., fixed_size, colorize: false, color_argb: u32::MAX,
            }]);
            assert!(edge.status.success(), "{}", String::from_utf8_lossy(&edge.stderr));
            if fixed_size {
                assert_eq!(edge.stdout.len(), 16 * 16 * 4);
                assert_eq!(edge.stdout[3], 255);
            } else {
                assert_eq!(edge.stdout.len(), 28 * 28 * 4);
                assert!((20..180).contains(&edge.stdout[(14 * 28 + 5) * 4 + 3]));
            }
        }
    }

    #[test]
    fn binarization_thresholds_luminance_and_preserves_alpha() {
        let source = "nullsrc=s=2x1,format=rgba,geq=r='if(eq(X,0),100,220)':g='if(eq(X,0),100,200)':b=100:a='if(eq(X,0),77,188)'";
        let black_white = render(
            source,
            &[ClipEffect::Binarization { threshold: 50.0, inverted: false, keep_color: false }],
        );
        assert!(black_white.status.success(), "{}", String::from_utf8_lossy(&black_white.stderr));
        assert_eq!(black_white.stdout, [0, 0, 0, 77, 255, 255, 255, 188]);

        let color = render(
            source,
            &[ClipEffect::Binarization { threshold: 50.0, inverted: false, keep_color: true }],
        );
        assert!(color.status.success(), "{}", String::from_utf8_lossy(&color.stderr));
        assert_eq!(color.stdout, [0, 0, 0, 77, 220, 200, 100, 188]);

        let inverted = render(
            source,
            &[ClipEffect::Binarization { threshold: 50.0, inverted: true, keep_color: false }],
        );
        assert!(inverted.status.success(), "{}", String::from_utf8_lossy(&inverted.stderr));
        assert_eq!(inverted.stdout, [255, 255, 255, 77, 0, 0, 0, 188]);

        let limit = render("nullsrc=s=2x1,format=rgba,geq=r='254+X':g=255:b=255:a=255",
            &[ClipEffect::Binarization { threshold: 100., inverted: false, keep_color: false }]);
        assert!(limit.status.success(), "{}", String::from_utf8_lossy(&limit.stderr));
        assert_eq!(limit.stdout, [0, 0, 0, 255, 255, 255, 255, 255]);
    }

    #[test]
    fn tint_multiplies_straight_rgb_and_alpha_without_double_attenuation() {
        let filters = clip_effect_filters(&[ClipEffect::Tint { color_argb: 0x8040_80ff }]);
        let output = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "nullsrc=s=1x1,format=rgba,geq=r=200:g=100:b=30:a=128", "-vf"])
            .arg(filters.trim_end_matches(','))
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .output().expect("start FFmpeg");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.stdout, [50, 50, 30, 64]);
    }

    use crate::document::{Clip, Track, TrackKind};
    #[test]
    fn controlled_export_cancellation_preserves_destination() {
        let sequence = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let directory = std::env::temp_dir().join(format!("svvm-export-control-{}-{sequence}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let output = directory.join("out.mp4");
        fs::write(&output, b"old").unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.tracks.clear();
        let settings = ExportSettings { video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32 };
        let cancel = AtomicBool::new(true);
        let result = export_project_controlled(&project, &output, settings, &cancel, |_| {
            panic!("pre-cancelled export should not report progress");
        });
        assert_eq!(result.unwrap_err(), EXPORT_CANCELLED);
        assert_eq!(fs::read(&output).unwrap(), b"old");
        cancel.store(false, Ordering::Relaxed);
        let mut rendered = 0;
        let result = export_project_controlled(&project, &output, settings, &cancel, |frame| {
            rendered = frame;
            cancel.store(true, Ordering::Relaxed);
        });
        assert!(rendered > 0);
        assert_eq!(result.unwrap_err(), EXPORT_CANCELLED);
        assert_eq!(fs::read(&output).unwrap(), b"old");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        cancel.store(false, Ordering::Relaxed);
        let mut progress = Vec::new();
        export_project_controlled(&project, &output, settings, &cancel, |frame| progress.push(frame)).unwrap();
        assert_eq!(progress.last(), Some(&10));
        assert!(progress.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(&fs::read(&output).unwrap()[4..8], b"ftyp");
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn wav_cancellation_after_progress_preserves_destination() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-wav-test.wav")).unwrap();
        let path = assets.0.join("mix.wav");
        fs::write(&path, b"existing output").unwrap();
        let project = Project::sample();
        let cancel = AtomicBool::new(false);
        let mut rendered = 0;
        let result = export_scene_wav(&project, 0, &path, &cancel, None, |frame| {
            rendered = frame;
            cancel.store(true, Ordering::Relaxed);
        });
        assert!(rendered > 0, "{result:?}");
        assert_eq!(result.unwrap_err(), EXPORT_CANCELLED);
        assert_eq!(fs::read(&path).unwrap(), b"existing output");
        assert_eq!(fs::read_dir(&assets.0).unwrap().count(), 1);
    }


    #[test]
    fn mp4_audio_follows_track_volume() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let directory = std::env::temp_dir().join(format!("svvm-track-volume-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let source = directory.join("tone.wav");
        let result = (|| {
            let fixture = Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "sine=frequency=440:duration=1", "-c:a", "pcm_s16le"])
                .arg(&source)
                .status()
                .unwrap();
            assert!(fixture.success());

            let mut project = Project::sample();
            project.width = 64;
            project.height = 64;
            project.frame_rate_num = 10;
            project.frame_rate_den = 1;
            project.audio_sample_rate = 44_100;
            let mut clip = image(1, 0, 10, &source);
            clip.kind = ClipKind::Audio;
            project.tracks = vec![test_track(1, TrackKind::Audio, vec![clip])];
            let settings = ExportSettings { video_bitrate_kbps: 1_000, audio_bitrate_kbps: 128 };
            let mut rms = |volume, name: &str| {
                project.tracks[0].volume = volume;
                let output = directory.join(name);
                export_project(&project, &output, settings).unwrap();
                let decoded = Command::new("ffmpeg")
                    .args(["-hide_banner", "-loglevel", "error", "-i"])
                    .arg(output)
                    .args(["-f", "f32le", "-ac", "1", "pipe:1"])
                    .output()
                    .unwrap();
                assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
                let samples = decoded.stdout.chunks_exact(4)
                    .map(|sample| f32::from_le_bytes(sample.try_into().unwrap()))
                    .collect::<Vec<_>>();
                (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt()
            };
            let full = rms(100.0, "full.mp4");
            let half = rms(50.0, "half.mp4");
            assert!((0.45..0.55).contains(&(half / full)), "full={full}, half={half}");
            let probe = |path: &Path, entry: &str| {
                let output = Command::new("ffprobe")
                    .args(["-v", "error", "-select_streams", "a:0", "-show_entries", entry,
                        "-of", "default=noprint_wrappers=1:nokey=1"])
                    .arg(path).output().unwrap();
                assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
                String::from_utf8(output.stdout).unwrap().trim().to_owned()
            };
            assert_eq!(probe(&directory.join("full.mp4"), "stream=sample_rate"), "44100");
            assert_eq!(probe(&directory.join("full.mp4"), "stream=channels"), "2");
            let wave = directory.join("range.wav");
            export_scene_wav(&project, 0, &wave, &AtomicBool::new(false),
                Some(crate::export_range::FrameRange { start: 1, end: 4 }), |_| {}).unwrap();
            assert_eq!(probe(&wave, "stream=sample_rate"), "44100");
            assert_eq!(probe(&wave, "stream=duration_ts"), "13230");
            project.audio_sample_rate = 192_000;
            let path = directory.join("unsupported.mp4");
            assert!(export_project(&project, &path, settings).unwrap_err().contains("192000 Hz"));
            assert!(!path.exists());
        })();
        let _ = fs::remove_dir_all(directory);
        result
    }

    fn image(id: u64, start_frame: u64, duration_frames: u64, source: &Path) -> Clip {
        Clip { portrait: None, source: Some(source.to_string_lossy().into_owned()),
        ..crate::document::clip(id, format!("image-{id}"), start_frame, duration_frames, ClipKind::Image) }
    }

    #[test]
    fn viewport_captions_match_translated_planes_at_the_edges() {
        use crate::document::{clip, TextVerticalAlign};
        use svvm_core::animation::{InterpolationMode, Keyframe};
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("edge-captions.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 256;
        project.height = 128;
        let captions = [
            (-120., -55., TextAlign::Left, TextVerticalAlign::Center),
            (116., 49., TextAlign::Right, TextVerticalAlign::Bottom),
            (-83., 37., TextAlign::Center, TextVerticalAlign::Top),
        ].into_iter().enumerate().map(|(i, (x, y, alignment, vertical_alignment))| {
            let mut c = clip(i as u64 + 1, "画面端の字幕 ABC\n123", i as u64 * 4, 4, ClipKind::Text);
            c.position_x = x;
            c.position_y = y;
            c.text_style = Some(TextStyle { alignment, vertical_alignment, font_size: 23, outline_width: 3,
                bold: true, fill: 0xffe0a0, ..Default::default() });
            c
        }).collect();
        project.tracks = vec![test_track(1, TrackKind::Text, captions)];
        let render = |scene: &Project, name: &str| {
            let path = assets.0.join(name);
            export_project(scene, &path, ExportSettings { video_bitrate_kbps: 2000, audio_bitrate_kbps: 96 }).unwrap();
            gray_pixels(&path)
        };
        let fixed = render(&project, "fixed.mp4");
        // A position curve taking the same value retains the full moving plane.
        for c in &mut project.tracks[0].clips {
            c.position_x_keyframes = [c.start_frame, c.start_frame + 3].map(|frame| Keyframe {
                frame, value: c.position_x, interpolation: InterpolationMode::Linear,
            }).into();
        }
        let translated = render(&project, "translated.mp4");
        assert_eq!(fixed.len(), 12 * 256 * 128);
        assert!(fixed == translated);
    }

    #[test]
    fn shared_caption_plane_matches_independent_layers_across_gaps_and_seeks() {
        use crate::document::clip;
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("subtitle-sequence.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 512;
        project.height = 144;
        project.frame_rate_num = 30000;
        project.frame_rate_den = 1001;
        let captions: Vec<_> = [
            (5, 8, "最初の行"), (13, 6, "Bob's: %{n} [1];\\\n字幕"), (24, 7, "二行目"),
            (31, 4, "abc שלום"), (35, 2, "別の書式"), (37, 8, "最後の字幕"),
        ].into_iter().enumerate().map(|(i, (start, len, text))| {
            let mut item = clip(i as u64 + 1, text, start, len, ClipKind::Text);
            item.text_style = Some(TextStyle { bold: true, outline_width: 2,
                font_family: "DejaVu Sans".into(), font_size: if i == 4 { 26 } else { 20 }, ..Default::default() });
            item
        }).collect();
        let render = |scene: &Project, file: &str| {
            let movie = assets.0.join(file);
            crate::scene_render::export(scene, 0, &movie,
                ExportSettings { video_bitrate_kbps: 2000, audio_bitrate_kbps: 96 },
                &AtomicBool::new(false), Some(FrameRange { start: 9, end: 40 }), |_| {}).unwrap();
            gray_pixels(&movie)
        };
        project.tracks = captions.iter().map(|c| test_track(c.id, TrackKind::Text, vec![c.clone()])).collect();
        let expected = render(&project, "independent.mp4");
        project.tracks = vec![test_track(1, TrackKind::Text, captions)];
        let actual = render(&project, "shared.mp4");
        assert_eq!(actual.len(), 31 * 512 * 144);
        for (i, (a, b)) in actual.chunks_exact(512 * 144).zip(expected.chunks_exact(512 * 144)).enumerate() {
            assert!(a == b, "caption mismatch at frame {}", i + 9);
        }
    }

    #[test]
    fn windows_match_single_graph_across_inactive_rgb_and_yuv_layers() {
        use crate::document::clip;
        use svvm_core::animation::{InterpolationMode, Keyframe};
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("window-color.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 48;
        project.background_argb = 0xff192563;
        let mut cards = Vec::new();
        for i in 0..48 {
            let mut c = clip(i + 1, "color", i, 1, ClipKind::Image);
            c.shape = Some(Shape { kind: ShapeKind::Ellipse, width: 39., height: 31.,
                color_argb: 0xd0f09031, ..Shape::default() });
            if i == 20 || i == 45 {
                c.scale_keyframes = [i, i + 1].map(|frame|
                    Keyframe { frame, value: 100., interpolation: InterpolationMode::Linear }).into();
            }
            cards.push(c);
        }
        project.tracks = vec![test_track(1, TrackKind::Video, cards)];
        let layers = project.tracks[0].clips.iter().map(|c| (&project.tracks[0], c)).collect();
        let settings = ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 128 };
        let direct = assets.0.join("direct.mp4");
        let windowed = assets.0.join("windows.mp4");
        export_graph(&project, &direct, settings, &AtomicBool::new(false), false, &Default::default(),
            None, 48, layers, &Default::default(), Pass::Direct, &mut |_| {}).unwrap();
        export_project(&project, &windowed, settings).unwrap();
        let decoded = |path| {
            let out = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-f", "framemd5", "pipe:1"]).output().unwrap();
            assert!(out.status.success());
            String::from_utf8(out.stdout).unwrap()
        };
        assert_eq!(decoded(windowed), decoded(direct));
    }

    #[test]
    fn windowed_export_keeps_frame_and_sample_order_and_cancels_atomically() {
        use crate::document::clip;
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("windows.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 32;
        project.height = 32;
        project.frame_rate_num = 30_000;
        project.frame_rate_den = 1001;
        let layers = (0..80).map(|i| {
            let mut item = clip(i + 1, "card", i * 5, 5, ClipKind::Image);
            item.shape = Some(Shape { kind: ShapeKind::Rectangle, width: 32., height: 32.,
                color_argb: if i % 2 == 0 { 0xffffffff } else { 0xff000000 }, ..Shape::default() });
            item
        }).collect();
        let tone = assets.0.join("tone.wav");
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
            "sine=frequency=440:duration=14:sample_rate=48000"]).arg(&tone).status().unwrap().success());
        let sound = Clip { kind: ClipKind::Audio, ..image(90, 0, 400, &tone) };
        project.tracks = vec![test_track(1, TrackKind::Video, layers), test_track(2, TrackKind::Audio, vec![sound])];
        let movie = assets.0.join("windowed.mp4");
        let range = FrameRange { start: 13, end: 387 };
        let settings = ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 128 };
        let cancel = AtomicBool::new(false);
        let run = |progress: &mut dyn FnMut(u64)| crate::scene_render::export(&project, 0, &movie, settings,
            &cancel, Some(range), progress);
        let mut last = 0;
        run(&mut |n| { assert!(n >= last); last = n; }).unwrap();
        assert_eq!(last, range.len());
        let pixels = gray_pixels(&movie);
        assert_eq!(pixels.len(), range.len() as usize * 1024);
        for (frame, data) in (range.start..range.end).zip(pixels.chunks_exact(1024)) {
            assert_eq!(data[528] > 128, frame / 5 % 2 == 0, "frame {frame}");
        }
        let audio = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&movie)
            .args(["-ac", "1", "-ar", "48000", "-f", "s16le", "pipe:1"]).output().unwrap();
        assert!(audio.status.success());
        let samples = range.samples(&project, 48000).unwrap();
        assert!((audio.stdout.len()/2).abs_diff((samples.end - samples.start) as usize) < 1024);
        for block in audio.stdout.chunks_exact(1024) {
            assert!(block.chunks_exact(2).any(|v| i16::from_le_bytes([v[0], v[1]]).unsigned_abs() > 500));
        }
        fs::write(&movie, b"previous").unwrap();
        let error = run(&mut |n| { if n > 0 { cancel.store(true, Ordering::Relaxed); } }).unwrap_err();
        assert_eq!(error, EXPORT_CANCELLED);
        assert_eq!(fs::read(movie).unwrap(), b"previous");
    }

    #[test]
    fn sparse_motion_matches_dense_across_half_pixel_and_zero_boundaries() {
        use crate::document::clip;
        use svvm_core::animation::{Keyframe, InterpolationMode};
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("slow-pan.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 96;
        project.height = 64;
        project.frame_rate_num = 30_000;
        project.frame_rate_den = 1_001;
        let layers = [96., 52., 17.].into_iter().enumerate().map(|(i, width)| {
            let mut c = clip(i as u64 + 1, "bar", 0, 121, ClipKind::Image);
            c.shape = Some(Shape { kind: ShapeKind::Rectangle, width, height: 18.,
                color_argb: if i == 2 { 0xffffffff } else { 0xff000000 }, ..Shape::default() });
            c
        }).collect();
        project.tracks = vec![test_track(1, TrackKind::Video, layers)];
        let mut render = |name: &str, keys: &[(u64, f32)]| {
            project.tracks[0].clips[2].position_x_keyframes = keys.iter().map(|&(frame, value)|
                Keyframe { frame, value, interpolation: InterpolationMode::Linear }).collect();
            let movie = assets.0.join(name);
            crate::scene_render::export(&project, 0, &movie,
                ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
                &AtomicBool::new(false), Some(FrameRange { start: 3, end: 119 }), |_| {}).unwrap();
            gray_pixels(&movie)
        };
        let sparse = render("sparse.mp4", &[(0, -45.), (120, -30.)]);
        let dense = render("dense.mp4", &[(0, -45.), (60, -37.5), (120, -30.)]);
        assert_eq!(sparse.len(), 116 * 96 * 64);
        assert!(sparse == dense, "slow translation changed a decoded pixel");
    }

    #[test]
    fn ranged_export_keeps_sparse_pose_boundaries_and_skips_missing_neighbors() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("poses.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 30_000;
        project.frame_rate_den = 1_001;
        let paths = ["white", "black"].map(|color| {
            let path = assets.0.join(format!("pose '{color}'.png"));
            assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
                &format!("color={color}:s=64x64"), "-frames:v", "1", "-threads", "1"])
                .arg(&path).status().unwrap().success());
            path
        });
        let poses = (0..1908).map(|i| Clip {
            group_id: Some(1 + i / 20), ..image(i + 1, i, 1, &paths[i as usize % 2])
        }).collect();
        let track = test_track(1, TrackKind::Video, poses);
        let mut inputs: Vec<_> = track.clips.iter().map(|c| (&track, c)).collect();
        let runs = stills::coalesce(&mut inputs, &project, &assets.0, &AtomicBool::new(false)).unwrap();
        assert_eq!(inputs.len(), 1);
        assert_eq!(runs[&1].clip.duration_frames, 1908);
        let manifest = runs[&1].manifest(&project, 1903..1907, &assets.0).unwrap();
        let names: Vec<_> = fs::read_to_string(manifest).unwrap().lines()
            .filter(|line| line.starts_with("file ")).map(|line| line.contains("white")).collect();
        assert_eq!(names, [false, true, false, true]);

        let missing = assets.0.join("missing.png");
        let mut clips = vec![image(1, 0, 1000, &missing)];
        for (i, (start, len)) in [(1000, 2), (1002, 1), (1003, 1), (1004, 2), (1006, 3)].into_iter().enumerate() {
            let mut clip = image(i as u64 + 2, start, len, &paths[i % 2]);
            clip.group_id = Some(1);
            clips.push(clip);
        }
        clips.push(image(7, 1009, 1, &missing));
        project.tracks = vec![test_track(1, TrackKind::Video, clips)];
        let movie = assets.0.join("range.mp4");
        crate::scene_render::export(&project, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
            &AtomicBool::new(false), Some(crate::export_range::FrameRange { start: 1001, end: 1009 }), |_| {}).unwrap();
        let frames = gray_pixels(&movie);
        let bright: Vec<_> = frames.chunks_exact(64 * 64).map(|f| f[2080] > 128).collect();
        assert_eq!(bright, [true, false, true, false, false, true, true, true]);
    }

    #[test]
    fn ranged_video_keeps_the_picture_held_across_a_seek() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("seek.mp4")).unwrap();
        let source = assets.0.join("silent.mkv");
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
            "color=black:s=64x64:r=3:d=4,drawbox=color=white:t=fill:enable='eq(n,6)'",
            "-c:v", "ffv1"]).arg(&source).status().unwrap().success());
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        let clip = Clip { kind: ClipKind::Video, ..image(1, 2, 40, &source) };
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let movie = assets.0.join("range.mp4");
        crate::scene_render::export(&project, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
            &AtomicBool::new(false), Some(crate::export_range::FrameRange { start: 24, end: 27 }), |_| {}).unwrap();
        let frames = gray_pixels(&movie);
        let bright: Vec<_> = frames.chunks_exact(4096).map(|f| f[2080] > 128).collect();
        assert_eq!(bright, [true, true, false]);
    }

    #[test]
    fn ranged_still_combines_overlapping_fades_with_absolute_frame_keys() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("fade.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.background_argb = 0xff000000;
        let mut clip = crate::document::clip(1, "white", 100, 10, ClipKind::Image);
        clip.shape = Some(Shape::default());
        clip.fade = crate::document::ClipFade { in_seconds: 0.8, out_seconds: 0.8 };
        clip.opacity_keyframes = [(100, 0.), (110, 100.)].map(|(frame, value)| svvm_core::animation::Keyframe {
            frame, value, interpolation: svvm_core::animation::InterpolationMode::Linear,
        }).to_vec();
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let movie = assets.0.join("range.mp4");
        crate::scene_render::export(&project, 0, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 },
            &AtomicBool::new(false), Some(crate::export_range::FrameRange { start: 104, end: 107 }), |_| {}).unwrap();
        let frames = gray_pixels(&movie);
        assert_eq!(frames.len(), 3 * 4096);
        for (f, expected) in frames.chunks_exact(4096).zip([51, 80, 77]) {
            assert!(f[2080].abs_diff(expected) < 5, "{} vs {expected}", f[2080]);
        }
    }

    #[test]
    fn animated_portraits_loop_and_resume_after_expression_in_preview_and_export() {
        use crate::document::{PortraitClip, PortraitRole};
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("animated-portrait.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        for (format, suffix) in [("gif", "gif"), ("apng", "png")] {
            let source = assets.0.join(format!("pose.{suffix}"));
            assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
                "color=black:s=64x64:r=5,drawbox=color=white:t=fill:enable='eq(n,1)'",
                "-frames:v", "2", "-threads", "1", "-f", format]).arg(&source).status().unwrap().success());
            crate::portrait::read(&source).unwrap();
            let mut base = image(1, 2, 10, &source);
            let mut expression = image(2, 5, 3, &source);
            for (clip, role) in [(&mut base, PortraitRole::Base), (&mut expression, PortraitRole::Expression)] {
                clip.portrait = Some(PortraitClip { character: "A".into(), role, hide_when_no_speech: false });
            }
            project.tracks = vec![test_track(1, TrackKind::Video, vec![base]), test_track(2, TrackKind::Video, vec![expression])];
            let movie = assets.0.join(format!("{format}.mp4"));
            export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
            let pixels = gray_pixels(&movie);
            for (frame, bright) in [(4, true), (5, false), (7, true), (8, true), (10, false)] {
                let preview = assets.0.join(format!("{format}-{frame}.png"));
                render_preview_frame_mode(&project, frame, &preview, StillOptions {
                    full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
                }).unwrap();
                for value in [pixels[frame as usize * 4096 + 2080], gray_pixels(&preview)[2080]] {
                    assert_eq!(value > 128, bright, "{format} frame {frame}: {value}");
                }
            }
        }
    }

    #[test]
    fn animated_effect_channels_match_seek_and_change_visible_pixels() {
        use svvm_core::animation::{InterpolationMode, Keyframe};
        use ClipEffect::*;
        let mut project = Project::sample();
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        let src = "nullsrc=s=20x20:r=10,format=gbrap,geq=r='70+3*X':g='30+Y*4':b='30+80*gt(X,10)':a='255*between(X,3,16)*between(Y,3,16)':i=nearest";
        let raw = |filters: String, count: &str| {
            let out = Command::new("ffmpeg")
                .args(["-v", "error", "-threads", "1", "-filter_complex_threads", "1", "-f", "lavfi", "-i", src,
                    "-filter_complex", &format!("[0:v]{filters}format=rgba[out]"), "-map", "[out]",
                    "-frames:v", count, "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
                .output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            out.stdout
        };
        for (mut effect, ranges) in [
            (Shadow { x: 0., y: 0., opacity: 0., blur: 0., color_argb: 0xff0000ff },
                vec![(-8., 7.), (0., 3.), (100., 60.), (0., 2.)]),
            (Outline { thickness: 0., opacity: 0., x: 0., y: 0., outline_only: false, color_argb: 0xff00ff00 },
                vec![(0., 5.), (90., 100.), (-4., 4.), (3., -3.)]),
            (Bloom { strength: 0., threshold: 100., blur: 0., fixed_size: false, colorize: false, color_argb: 0xffffffff },
                vec![(0., 180.), (80., 0.), (0., 9.)]),
            (ChromaticAberration { strength: 0. }, vec![(0., 100.)]),
            (FillForeground { color_argb: 0xff4080ff, opacity: 0., brush_only: false }, vec![(0., 100.)]),
            (FillBackground { color_argb: 0xffff6000, opacity: 0., round: 0., left: 0., right: 0.,
                top: 0., bottom: 0., background_only: false },
                vec![(0., 100.), (0., 10.), (-3., 4.), (4., -2.), (1., 10.), (3., 0.)]),
            (Mosaic { size: 1., shape: Default::default() }, vec![(1., 8.)]),
            (Mosaic { size: 1., shape: crate::document::MosaicShape::Circle }, vec![(1., 8.)]),
            (Mosaic { size: 1., shape: crate::document::MosaicShape::Triangle }, vec![(1., 8.)]),
            (Mosaic { size: 1., shape: crate::document::MosaicShape::Hexagon }, vec![(1., 8.)]),
            (Mosaic { size: 1., shape: crate::document::MosaicShape::Delaunay }, vec![(1., 8.)]),
            (Mosaic { size: 1., shape: crate::document::MosaicShape::Voronoi }, vec![(1., 8.)]),
            (Exposure { percent: 0. }, vec![(-50., 80.)]),
            (Monocolorization { color_argb: 0xffff0000, strength: 0., keep_brightness: false }, vec![(0., 100.)]),
            (ChromaKey { color_argb: 0xff000000, tolerance: 0., feather: true, invert: true }, vec![(0., 80.)]),
            (Sepia { strength: 0., intensity: 0. }, vec![(0., 100.), (50., 100.)]),
            (Binarization { threshold: 20., inverted: false, keep_color: false }, vec![(0., 100.)]),
            (Sharpen { sharpness: 0., threshold: 100. }, vec![(0., 5.), (100., 0.)]),
            (Brightness { amount: 0. }, vec![(-0.2, 0.3)]),
            (Saturation { amount: 0. }, vec![(-1., 1.)]),
            (Gamma { gamma: 1., red: 1., green: 1., blue: 1. }, vec![(1., 2.), (1., 0.5), (1., 3.), (1., 2.)]),
            (Posterize { red: 2., green: 2., blue: 2. }, vec![(2., 12.), (3., 7.), (4., 8.)]),
            (LinearTransfer { slope: [100.; 4], intercept: [0.; 4] },
                vec![(100., 0.), (80., 100.), (100., 150.), (100., 50.), (0., 40.), (0., -10.), (0., 10.), (0., 0.)]),
            (RoundCorner { radius: 1., blur: 1. }, vec![(1., 12.), (0., 25.)]),
            (Blur { sigma: 1. }, vec![(1., 5.)]),
        ] {
            for (i, (a, b)) in ranges.into_iter().enumerate() {
                effect.set_channel(i, vec![
                    Keyframe { frame: 0, value: a, interpolation: InterpolationMode::Linear },
                    Keyframe { frame: 2, value: b, interpolation: InterpolationMode::Linear },
                ]);
            }
            assert!(effect.validate(), "{effect:?}");
            let clip = crate::document::clip(42, "test", 0, 3, ClipKind::Image);
            let chain = |time| effect_chain(std::slice::from_ref(&effect), 1., &clip, &project, time, Path::new(".")).unwrap().0;
            let movie = raw(chain(None), "3");
            let len = movie.len() / 3;
            assert!(movie[..len].iter().zip(&movie[2*len..]).any(|(a,b)| a.abs_diff(*b) > 10), "{effect:?}");
            let still = raw(chain(Some(1)), "1");
            assert_eq!(still.len(), len, "{effect:?}");
            assert!(still.iter().zip(&movie[len..2*len]).all(|(a,b)| a.abs_diff(*b) <= 1), "{effect:?}");
        }
    }

    #[test]
    fn animated_gaussian_blur_matches_preview_at_absolute_frames_and_keeps_soft_edges() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-blur-animation.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 96;
        project.height = 96;
        project.frame_rate_num = 10;
        project.background_argb = 0xff000000;
        let mut item = crate::document::clip(1, "square", 3, 9, ClipKind::Image);
        item.shape = Some(Shape { width: 32., height: 32., ..Default::default() });
        item.effects.push(ClipEffect::AnimatedGaussianBlur {
            keys: [(3, 0.), (7, 12.), (11, 0.)].map(|(frame, value)| svvm_core::animation::Keyframe {
                frame, value, interpolation: svvm_core::animation::InterpolationMode::Bezier([0.3, 0., 0.7, 1.]),
            }).to_vec(),
            hard_border: false,
        });
        project.tracks = vec![test_track(1, TrackKind::Mixed, vec![item])];
        let movie = assets.0.join("blur.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        let decode = |path: &Path| {
            let result = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"]).output().unwrap();
            assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
            result.stdout
        };
        let pixels = decode(&movie);
        for frame in [3, 5, 7, 11] {
            let preview = assets.0.join(format!("{frame}.png"));
            render_preview_frame(&project, frame, &preview, false).unwrap();
            let still = decode(&preview);
            for index in [48 * 96 + 26, 26 * 96 + 48] {
                let expected = still[index];
                let actual = pixels[frame as usize * 96 * 96 + index];
                assert!(expected.abs_diff(actual) < 13, "frame {frame}: preview {expected}, encoded {actual}");
                match frame {
                    3 | 11 => assert!(expected < 5),
                    5 => assert!((20..60).contains(&expected)),
                    _ => assert!(expected > 60),
                }
            }
        }
    }

    #[test]
    fn animated_opacity_renders_at_project_frame_in_preview_and_export() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-animated-opacity.mp4")).unwrap();
        let source = assets.0.join("red.ppm");
        fs::write(&source, format!("P3\n64 64\n255\n{}", "255 0 0\n".repeat(64 * 64))).unwrap();
        let mut clip = image(1, 3, 6, &source);
        clip.opacity = 0.0;
        clip.effects = vec![
            ClipEffect::AnimatedOpacity {
                keys: vec![
                    svvm_core::animation::Keyframe { frame: 1, value: 0.0, interpolation: Default::default() },
                    svvm_core::animation::Keyframe { frame: 7, value: 100.0, interpolation: Default::default() },
                ],
                absolute: true,
            },
            ClipEffect::Configured {
                effect: Box::new(ClipEffect::Opacity { percent: 0.0, absolute: true }),
                enabled: false,
                remark: String::new(),
            },
        ];
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];

        let preview = assets.0.join("preview.png");
        render_preview_frame_mode(&project, 4, &preview, StillOptions {
            full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
        }).unwrap();
        let output = assets.0.join("output.mp4");
        export_project(&project, &output, ExportSettings {
            video_bitrate_kbps: 1_000,
            audio_bitrate_kbps: 32,
        }).unwrap();

        for (path, frame) in [(&preview, None), (&output, Some(4))] {
            let mut decode = Command::new("ffmpeg");
            decode.args(["-v", "error", "-i"]).arg(path);
            if let Some(frame) = frame {
                decode.args(["-vf", &format!("select=eq(n\\,{frame})")]);
            }
            let pixels = decode.args([
                "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1",
            ]).output().unwrap();
            assert!(pixels.status.success(), "{}", String::from_utf8_lossy(&pixels.stderr));
            let center = &pixels.stdout[(32 * 64 + 32) * 3..][..3];
            assert!((115..=140).contains(&center[0]), "{path:?}: expected half-opacity red, got {center:?}");
            assert!(center[1] < 20 && center[2] < 20, "expected red pixel, got {center:?}");
        }
    }

    fn test_track(id: u64, kind: TrackKind, clips: Vec<Clip>) -> Track {
        Track {
            id,
            name: format!("track-{id}"),
            kind,
            visible: true,
            muted: false,
            volume: 100.0,
            color_argb: crate::document::DEFAULT_TRACK_COLOR,
            audio: Default::default(),
            clips,
        }
    }


    #[test]
    fn native_zoom_covers_the_canvas_without_darkening_image_edges() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-zoom-edge.mp4")).unwrap();
        let source = assets.0.join("red.ppm");
        fs::write(&source, format!("P3\n4 3\n255\n{}", "255 0 0\n".repeat(12))).unwrap();
        let mut clip = image(1, 0, 2, &source);
        clip.native_image_size = true;
        clip.scale = 1600.;
        let mut project = Project::sample();
        project.width = 64;
        project.height = 48;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let movie = assets.0.join("zoom.mp4");
        let still = assets.0.join("zoom.png");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        render_preview_frame(&project, 0, &still, false).unwrap();
        for path in [movie, still] {
            let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&path)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
            assert_eq!(decoded.stdout.len(), 64*48*3);
            assert!(decoded.stdout.chunks_exact(3).all(|rgb| rgb[0] > 240), "{path:?}");
        }
    }

    #[test]
    fn extreme_zoom_samples_visible_pixels_and_tracks_position_without_huge_rasters() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-zoom.mp4")).unwrap();
        let source = assets.0.join("red.ppm");
        fs::write(&source, format!("P3\n16 12\n255\n{}", "255 0 0\n".repeat(16 * 12))).unwrap();
        let mut clip = image(1, 0, 2, &source);
        clip.native_image_size = true;
        clip.position_x = 50.;
        clip.scale_keyframes = [500., 100000.].into_iter().enumerate().map(|(frame, value)|
            svvm_core::animation::Keyframe { frame: frame as u64, value, interpolation: Default::default() }).collect();
        let mut project = Project::sample();
        project.width = 128;
        project.height = 72;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let movie = assets.0.join("zoom.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        for frame in 0..2 {
            let preview = assets.0.join(format!("{frame}.png"));
            render_preview_frame(&project, frame, &preview, false).unwrap();
            for (path, index) in [(&movie, frame), (&preview, 0)] {
                let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                    .args(["-vf", &format!("select=eq(n\\,{index})"), "-frames:v", "1", "-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
                    .output().unwrap();
                assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
                let red = |x: usize| decoded.stdout[(36 * 128 + x) * 3];
                assert!(red(110) > 200, "{path:?} frame {frame}");
                assert_eq!(red(64) > 200, frame == 1, "{path:?} frame {frame}");
            }
        }
    }

    #[test]
    fn rational_fps_abutting_media_and_text_end_on_exclusive_frame() {
        let sequence = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "svvm-export-test-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let image_path = directory.join("red.png");
        let output_path = directory.join("out.mp4");
        let result = (|| {
            let fixture = Command::new("ffmpeg")
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-threads",
                    "1",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=c=red:s=64x64",
                    "-frames:v",
                    "1",
                ])
                .arg(&image_path)
                .output()
                .map_err(|error| format!("Could not start FFmpeg fixture: {error}"))?;
            assert!(fixture.status.success(), "{}", String::from_utf8_lossy(&fixture.stderr));

            let fps_num = 30_000;
            let fps_den = 1_001;
            let boundary = 30;
            let project = Project {
                schema_version: 1,
                title: "Export frame gate".into(),
                camera: None,
                width: 64,
                height: 64,
                frame_rate_num: fps_num,
                background_argb: 0xFF00_0000,
                voice_characters: Default::default(),
                pronunciation: Default::default(),
                frame_rate_den: fps_den,
                audio_sample_rate: crate::document::DEFAULT_AUDIO_SAMPLE_RATE,
                rotation: 0.0,
                scale: 100.0,
                position_x: 0.0,
                position_y: 0.0,
                opacity: 100.0,
                current_frame: 0, grid: None,
                selected_timeline_index: 0,
                layout_xml: None,
                tool_states: None,
                characters: None,
                collapsed_groups: Vec::new(),
                tracks: vec![
                    test_track(
                        1,
                        TrackKind::Video,
                        vec![
                            image(1, 0, boundary, &image_path),
                            image(2, boundary + 1, 1, &image_path),
                        ],
                    ),
                    test_track(
                        2,
                        TrackKind::Text,
                        vec![crate::document::clip(3, "T%", 0, boundary, ClipKind::Text)],
                    ),
                ],
                additional_scenes: Vec::new(),
            };
            export_project(
                &project,
                &output_path,
                ExportSettings {
                    video_bitrate_kbps: 1_000,
                    audio_bitrate_kbps: 32,
                },
            )?;
            let decoded = Command::new("ffmpeg")
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-threads",
                    "1",
                    "-i",
                ])
                .arg(&output_path)
                .args([
                    "-frames:v",
                    "32",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgb24",
                    "-",
                ])
                .output()
                .map_err(|error| format!("Could not decode FFmpeg export: {error}"))?;
            assert!(
                decoded.status.success(),
                "{}",
                String::from_utf8_lossy(&decoded.stderr)
            );
            let frame_size = 64 * 64 * 3;
            assert_eq!(decoded.stdout.len(), frame_size * 32);
            let pixel = |frame: usize, index: usize| {
                &decoded.stdout[frame * frame_size + index..][..3]
            };
            assert!(
                pixel(29, 0)[0] > pixel(29, 0)[1] * 2,
                "frame before boundary should show red media"
            );
            assert!(
                (0..frame_size)
                    .step_by(3)
                    .any(|index| pixel(29, index).iter().all(|channel| *channel > 180)),
                "frame before boundary should show white text"
            );
            assert!(
                (0..frame_size).step_by(3).all(|index| pixel(30, index) == [0, 0, 0]),
                "media and text should stop at the exclusive boundary"
            );
            assert!(
                pixel(31, 0)[0] > pixel(31, 0)[1] * 2,
                "the next media item should render at its own start frame"
            );
            Ok::<(), String>(())
        })();
        let _ = fs::remove_dir_all(directory);
        result.unwrap();
    }

    #[test]
    fn hidden_media_is_skipped_without_shortening_output() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-hidden-media.mp4")).unwrap();
        let source = assets.0.join("red.ppm");
        fs::write(&source, b"P3\n1 1\n255\n255 0 0\n").unwrap();
        let mut clip = image(1, 0, 3, &source);
        clip.hidden = true;
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let preview = assets.0.join("hidden.png");
        render_preview_frame_mode(&project, 0, &preview, StillOptions {
            full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
        }).unwrap();

        fs::remove_file(source).unwrap();
        let output = assets.0.join("hidden.mp4");
        export_project(&project, &output, ExportSettings { video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32 }).unwrap();
        for (path, frames) in [(preview, 1), (output, 3)] {
            let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
            assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
            assert_eq!(decoded.stdout.len(), 64 * 64 * 3 * frames);
            assert!(decoded.stdout.iter().all(|&channel| channel == 0));
        }
    }
    #[test]
    fn muted_audio_on_typed_track_does_not_hide_video_or_open_audio_source() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-muted-audio-render.mp4")).unwrap();
        let source = assets.0.join("red.ppm");
        fs::write(&source, b"P3\n1 1\n255\n255 0 0\n").unwrap();

        let video = image(1, 0, 3, &source);
        let mut audio = image(2, 0, 3, &assets.0.join("missing-audio.wav"));
        audio.kind = ClipKind::Audio;
        let mut track = test_track(1, TrackKind::Audio, vec![video, audio]);
        track.muted = true;
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.tracks = vec![track];

        let output = assets.0.join("muted.mp4");
        export_project(&project, &output, ExportSettings {
            video_bitrate_kbps: 1_000,
            audio_bitrate_kbps: 32,
        }).unwrap();
        let decoded = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(output)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .output()
            .unwrap();
        assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
        assert!(decoded.stdout[0] > decoded.stdout[1] * 2, "muted track video should remain visible");
    }

    #[test]
    fn animated_video_retains_fractional_source_frames() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("fractional.mp4")).unwrap();
        let source = assets.0.join("source.nut");
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
            "nullsrc=s=32x32:r=60:d=0.2,geq=lum='if(mod(N,2),235,16)':cb=128:cr=128", "-c:v", "ffv1"])
            .arg(&source).status().unwrap().success());
        let mut clip = image(1, 0, 4, &source);
        clip.kind = ClipKind::Video;
        clip.speed_keyframes = vec![svvm_core::animation::Keyframe { frame: 0, value: 50., interpolation: Default::default() }];
        let mut project = Project::sample();
        project.width = 32;
        project.height = 32;
        project.frame_rate_num = 30;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let movie = assets.0.join("half.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        let frames = gray_pixels(&movie);
        for frame in 0..4 {
            let path = assets.0.join(format!("{frame}.png"));
            render_preview_frame(&project, frame, &path, false).unwrap();
            assert_eq!(gray_pixels(&path)[0] > 128, frame % 2 == 1, "preview {frame}");
            assert_eq!(frames[frame as usize * 1024] > 128, frame % 2 == 1, "movie {frame}");
        }
    }

    #[test]
    fn animated_video_export_samples_reverse_from_the_source_end() {
        use svvm_core::animation::{InterpolationMode, Keyframe};
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-animated-video.mp4")).unwrap();
        let source = assets.0.join("source.mkv");
        let generated = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error",
                "-f", "lavfi", "-i", "color=red:s=32x32:r=10:d=0.3",
                "-f", "lavfi", "-i", "color=blue:s=32x32:r=10:d=0.3",
                "-filter_complex", "[0:v][1:v]concat=n=2:v=1:a=0",
                "-c:v", "ffv1"])
            .arg(&source).output().unwrap();
        assert!(generated.status.success(), "{}", String::from_utf8_lossy(&generated.stderr));
        let mut clip = image(1, 0, 4, &source);
        clip.kind = ClipKind::Video;
        clip.speed_keyframes = vec![Keyframe {
            frame: 0, value: -100., interpolation: InterpolationMode::Step,
        }];
        let mut project = Project::sample();
        project.width = 32;
        project.height = 32;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let output = assets.0.join("reversed.mp4");
        export_project(&project, &output, ExportSettings {
            video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32,
        }).unwrap();
        for (frame, blue) in [(0, true), (3, false)] {
            let still = assets.0.join(format!("reverse-{frame}.png"));
            render_preview_frame(&project, frame, &still, false).unwrap();
            let pixel = Command::new("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-i"])
                .arg(still).args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
                .output().unwrap();
            assert!(pixel.status.success(), "{}", String::from_utf8_lossy(&pixel.stderr));
            assert!(if blue { pixel.stdout[2] > pixel.stdout[0] * 2 } else { pixel.stdout[0] > pixel.stdout[2] * 2 },
                "unexpected still sample at frame {frame}: {:?}", &pixel.stdout[..3]);
        }
        let decoded = Command::new("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(output).args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .output().unwrap();
        assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
        let frame_size = 32 * 32 * 3;
        assert_eq!(decoded.stdout.len(), frame_size * 4);
        for (frame, blue) in decoded.stdout.chunks_exact(frame_size).enumerate() {
            assert!(if frame < 3 { blue[2] > blue[0] * 2 } else { blue[0] > blue[2] * 2 },
                "unexpected reverse source sample in frame {frame}: {:?}", &blue[..3]);
        }
    }

    #[test]
    fn preview_and_export_apply_invert_to_the_selected_source_offset() {
        let directory = temporary_assets_path(&std::env::temp_dir().join("svvm-offset-test.mp4"));
        fs::create_dir(&directory).unwrap();
        let _cleanup = TemporaryAssets(directory.clone());
        let source = directory.join("source.mkv");
        let generated = Command::new("ffmpeg")
            .args([
                "-hide_banner", "-loglevel", "error",
                "-f", "lavfi", "-i", "color=red:s=64x64:r=10:d=0.5",
                "-f", "lavfi", "-i", "color=blue:s=64x64:r=10:d=0.5",
                "-filter_complex", "concat=n=2:v=1:a=0", "-c:v", "ffv1",
            ])
            .arg(&source)
            .output()
            .unwrap();
        assert!(generated.status.success(), "{}", String::from_utf8_lossy(&generated.stderr));

        let clip = Clip { portrait: None, kind: ClipKind::Video,
        source_start_frame: 5,
        effects: vec![ClipEffect::Invert],
        ..image(1, 1, 3, &source) };
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let preview = directory.join("preview.png");
        let output = directory.join("export.mp4");
        let ranged = directory.join("ranged.mp4");
        render_preview_frame(&project, 1, &preview, false).unwrap();
        export_project(
            &project,
            &output,
            ExportSettings { video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32 },
        ).unwrap();
        crate::scene_render::export(
            &project, 0,
            &ranged,
            ExportSettings { video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32 },
            &AtomicBool::new(false),
            Some(crate::export_range::FrameRange { start: 2, end: 3 }),
            |_| {},
        ).unwrap();

        for (path, frame) in [(preview, 0), (output, 1)] {
            let decoded = Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-i"])
                .arg(path)
                .args(["-vf", &format!("select=eq(n\\,{frame})"), "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
                .output()
                .unwrap();
            assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
            assert!(decoded.stdout.len() >= 3);
            let pixel = &decoded.stdout[..3];
            assert!(pixel[0] > 180 && pixel[2] < 60, "expected inverted yellow source: {pixel:?}");
        }
        let decoded = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(ranged)
            .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .output()
            .unwrap();
        assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
        assert_eq!(decoded.stdout.len(), 64 * 64 * 3, "end frame is exclusive");
        let pixel = &decoded.stdout[..3];
        assert!(pixel[0] > 180 && pixel[2] < 60, "ranged export retains source position: {pixel:?}");
    }

    #[test]
    fn clipped_visual_uses_previous_alpha_in_preview_and_export() {
        let directory = temporary_assets_path(&std::env::temp_dir().join("svvm-clipping-test.mp4"));
        fs::create_dir(&directory).unwrap();
        let _cleanup = TemporaryAssets(directory.clone());
        let write_ppm = |path: &Path, width: usize, height: usize, rgb: [u8; 3]| {
            let mut bytes = format!("P6\n{width} {height}\n255\n").into_bytes();
            bytes.extend((0..width * height).flat_map(|_| rgb));
            fs::write(path, bytes).unwrap();
        };
        let wide_red = directory.join("wide-red.ppm");
        let red = directory.join("red.ppm");
        let blue = directory.join("blue.ppm");
        write_ppm(&wide_red, 64, 64, [255, 0, 0]);
        write_ppm(&red, 32, 64, [255, 0, 0]);
        write_ppm(&blue, 64, 64, [0, 0, 255]);
        let mut clipped = image(3, 0, 4, &blue);
        clipped.clipping = true;
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.tracks = vec![
            test_track(1, TrackKind::Video, vec![image(1, 1, 2, &wide_red)]),
            test_track(2, TrackKind::Video, vec![image(2, 2, 1, &red)]),
            test_track(3, TrackKind::Video, vec![clipped]),
        ];
        let preview = directory.join("preview.png");
        let output = directory.join("clipped.mp4");
        export_project(&project, &output, ExportSettings {
            video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32,
        }).unwrap();
        let decode = |path: &Path| {
            let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
            assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
            decoded.stdout
        };
        let video = decode(&output);
        let frame_size = 64 * 64 * 3;
        assert_eq!(video.len(), 4 * frame_size);
        for (frame, rendered) in video.chunks_exact(frame_size).enumerate() {
            render_preview_frame(&project, frame as u64, &preview, false).unwrap();
            let still = decode(&preview);
            for pixels in [&still[..], rendered] {
                let pixel = |x: usize| &pixels[(32 * 64 + x) * 3..][..3];
                let inside = pixel(32);
                let outside = pixel(4);
                let expected_channel = if frame == 2 { 0 } else { 2 };
                assert!(inside[2] > 180 && inside[0] < 50, "frame {frame}, inside: {inside:?}");
                assert!(outside[expected_channel] > 180 && outside[2 - expected_channel] < 50,
                    "frame {frame}, outside: {outside:?}");
            }
        }
    }

    #[test]
    fn hidden_track_matte_matches_preview_at_signed_offsets() {
        let dir = TemporaryAssets::create(&std::env::temp_dir().join("matte.mp4")).unwrap();
        let blue = dir.0.join("blue.ppm");
        let mut bytes = b"P6\n64 64\n255\n".to_vec();
        bytes.extend((0..4096).flat_map(|_| [0, 0, 255]));
        fs::write(&blue, bytes).unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.background_argb = 0xff000000;
        project.tracks = vec![
            test_track(1, TrackKind::Video, vec![image(1, 0, 4, &blue)]),
            test_track(2, TrackKind::Video, vec![image(2, 1, 1, &blue)]),
        ];
        project.tracks[1].visible = false;
        for (offset, invert) in [(1, false), (-1, true)] {
            project.tracks[0].clips[0].matte = Some(crate::scene_render::Matte { track_id: 2, offset, invert });
            let output = dir.0.join(format!("{offset}.mp4"));
            export_project(&project, &output, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
            let decode = |path: &Path| {
                let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                    .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
                assert!(decoded.status.success());
                decoded.stdout
            };
            let movie = decode(&output);
            assert_eq!(movie.len(), 4 * 64 * 64 * 3);
            for frame in 0..4 {
                let path = dir.0.join("still.png");
                render_preview_frame(&project, frame, &path, false).unwrap();
                let expected = (frame as i32 + offset == 1) != invert;
                assert_eq!(decode(&path)[2] > 160, expected, "preview {offset} {frame}");
                assert_eq!(movie[frame as usize * 64 * 64 * 3 + 2] > 160, expected, "movie {offset} {frame}");
            }
        }
    }

    #[test]
    fn zero_scale_hides_media_and_keeps_empty_clipping_masks() {
        use crate::document::Shape;
        use svvm_core::animation::{Keyframe, InterpolationMode};
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-zero-scale.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.background_argb = 0xff000000;
        let shape = Shape { width: 32., height: 32., color_argb: 0xffffffff, ..Default::default() };
        let still = assets.0.join("white.pam");
        crate::shape_raster::write(&crate::document::clip(1, "still", 0, 1, ClipKind::Image), shape, 0, 0., &still).unwrap();
        let movie = assets.0.join("white.mp4");
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "color=white:s=64x64:d=1"])
            .arg(&movie).status().unwrap().success());
        for kind in ["shape", "image", "video", "mask"] {
            let mut source = image(1, 0, 2, &still);
            match kind {
                "video" => { source.kind = ClipKind::Video; source.source = Some(movie.to_string_lossy().into()); }
                "shape" | "mask" => { source.source = None; source.shape = Some(shape); }
                _ => source.native_image_size = true,
            }
            source.scale_keyframes = [0., 100.].into_iter().enumerate().map(|(frame, value)|
                Keyframe { frame: frame as u64, value, interpolation: InterpolationMode::Linear }).collect();
            project.tracks = vec![test_track(1, TrackKind::Video, vec![source])];
            if kind == "mask" {
                let mut clipped = image(2, 0, 2, &still);
                clipped.clipping = true;
                project.tracks.push(test_track(2, TrackKind::Video, vec![clipped]));
            }
            let preview = assets.0.join(format!("{kind}.png"));
            render_preview_frame(&project, 0, &preview, false).unwrap();
            let output = assets.0.join(format!("{kind}.mp4"));
            export_project(&project, &output, ExportSettings { video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32 }).unwrap();
            for path in [&preview, &output] {
                let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                    .args(["-pix_fmt", "gray", "-f", "rawvideo", "pipe:1"]).output().unwrap();
                assert!(decoded.status.success());
                assert!(decoded.stdout[..4096].iter().all(|&v| v < 8), "{path:?} leaked a pixel at 0%");
                if path == &output { assert!(decoded.stdout[4096 + 32 * 64 + 32] > 230, "{kind} stayed hidden"); }
            }
        }
    }

    fn gray_pixels(path: &Path) -> Vec<u8> {
        let raw = Command::new("ffmpeg").args(["-v","error","-i"]).arg(path)
            .args(["-f","rawvideo","-pix_fmt","gray","pipe:1"]).output().unwrap();
        assert!(raw.status.success(), "{}", String::from_utf8_lossy(&raw.stderr));
        raw.stdout
    }

    #[test]
    fn animated_corners_and_dents_change_video_coverage_without_resizing() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("corners.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.background_argb = 0xff000000;
        let mut rect = crate::document::clip(1, "rect", 0, 3, ClipKind::Image);
        rect.shape = Some(Shape { width: 56., height: 56., ..Shape::default() });
        let mut wedge = crate::document::clip(2, "wedge", 3, 3, ClipKind::Image);
        wedge.shape = Some(Shape { kind: ShapeKind::Wedge, ..rect.shape.unwrap() });
        let key = |frame, value| svvm_core::animation::Keyframe {
            frame, value, interpolation: svvm_core::animation::InterpolationMode::Linear,
        };
        rect.round_keyframes = vec![key(0, 0.), key(2, 28.)];
        wedge.dent_keyframes = vec![key(3, 0.), key(5, 100.)];
        project.tracks = vec![test_track(1, TrackKind::Video, vec![rect, wedge])];
        let movie = assets.0.join("corners.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
        let pixels = gray_pixels(&movie);
        let lit = |frame: usize, x: usize, y: usize| pixels[frame * 4096 + y * 64 + x] > 128;
        assert!(lit(0, 7, 7) && !lit(2, 7, 7) && lit(2, 32, 32));
        assert!(lit(3, 32, 32) && !lit(5, 32, 32));
    }


    #[test]
    fn fan_angles_animate_without_dimension_keys_in_preview_and_video() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-fan.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.background_argb = 0xff000000;
        let mut clip = crate::document::clip(1, "fan", 1, 5, ClipKind::Image);
        clip.shape = Some(Shape { kind: ShapeKind::Fan, width: 56., height: 56., ..Default::default() });
        let keys = |start, end| [(1,start), (5,end)].map(|(frame,value)| svvm_core::animation::Keyframe {
            frame, value, interpolation: svvm_core::animation::InterpolationMode::Linear,
        }).to_vec();
        clip.center_angle_keyframes = keys(0., 360.);
        clip.center_angle_base_keyframes = keys(-100., 100.);
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let movie = assets.0.join("fan.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
        let frames = gray_pixels(&movie);
        for (frame, expected) in [(1, [false; 4]), (2, [false,true,false,false]),
            (3, [false,false,true,true]), (5, [true; 4])]
        {
            let preview = assets.0.join(format!("{frame}.png"));
            render_preview_frame_mode(&project, frame, &preview, StillOptions {
                full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
            }).unwrap();
            let still = gray_pixels(&preview);
            for pixels in [&frames[frame as usize * 4096..], &still[..]] {
                assert_eq!([(16,28), (48,28), (27,48), (35,48)].map(|(x,y)| pixels[y*64+x]>128),
                    expected, "frame {frame}");
            }
        }
    }

    #[test]
    fn line_path_animation_uses_absolute_keys_in_preview_and_mask_video() {
        use crate::document::{LinePath, LinePoint};
        use svvm_core::animation::Keyframe;
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("path.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 80;
        project.height = 80;
        project.background_argb = 0xff000000;
        let shape = Shape { kind: ShapeKind::Line, line_thickness: 8., ..Default::default() };
        let mut path = LinePath::straight(56.);
        let mut apex = LinePoint::default();
        apex.channels[1] = [(2, -22.), (4, 16.)].map(|(frame, value)|
            Keyframe { frame, value, interpolation: Default::default() }).to_vec();
        path.points.insert(1, apex);
        let mut line = crate::document::clip(1, "line", 2, 3, ClipKind::Image);
        line.line_path = Some(Box::new(path));
        line.layer_item = Some(LayerItem::Effect { mask: shape, invert: false, blur: 0. });
        line.effects.push(ClipEffect::Invert);
        let mut base = crate::document::clip(2, "black", 0, 5, ClipKind::Image);
        base.shape = Some(Shape { kind: ShapeKind::Background, color_argb: 0xff000000, ..Default::default() });
        project.tracks = vec![test_track(1, TrackKind::Video, vec![base]), test_track(2, TrackKind::Video, vec![line.clone()])];
        let movie = assets.0.join("path.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        let video = gray_pixels(&movie);
        line.layer_item = None;
        line.effects.clear();
        line.shape = Some(shape);
        project.tracks = vec![test_track(1, TrackKind::Video, vec![line])];
        for (frame, y) in [(2, 18), (3, 37), (4, 56)] {
            let preview = assets.0.join(format!("point-{frame}.png"));
            render_preview_frame_mode(&project, frame as u64, &preview, StillOptions {
                full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
            }).unwrap();
            let still = gray_pixels(&preview);
            for pixels in [&video[frame*6400..], &still[..]] {
                for sample in [18, 37, 56] {
                    assert_eq!(pixels[sample*80+40] > 128, sample == y, "frame={frame}, y={sample}");
                }
            }
        }
    }

    #[test]
    fn line_animation_keeps_strokes_centered_in_preview_and_mask_video() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("line.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 80;
        project.height = 80;
        project.background_argb = 0xff000000;
        let shape = Shape { kind: ShapeKind::Line, width: 48., height: 6., ..Default::default() };
        let keys = |values: [f32; 3]| values.into_iter().enumerate().map(|(frame, value)| svvm_core::animation::Keyframe {
            frame: frame as u64, value, interpolation: svvm_core::animation::InterpolationMode::Linear,
        }).collect();
        let mut line = crate::document::clip(1, "line", 0, 3, ClipKind::Image);
        line.line_length_rate_keyframes = keys([50., 50., 100.]);
        line.line_dash_offset_keyframes = keys([0., 50., 0.]);
        line.line_thickness_keyframes = keys([6., 16., 6.]);
        line.layer_item = Some(LayerItem::Effect { mask: shape, invert: false, blur: 0. });
        line.effects.push(ClipEffect::Invert);
        let mut base = crate::document::clip(2, "black", 0, 3, ClipKind::Image);
        base.shape = Some(Shape { kind: ShapeKind::Background, color_argb: 0xff000000, ..Default::default() });
        project.tracks = vec![test_track(1, TrackKind::Video, vec![base]), test_track(2, TrackKind::Video, vec![line.clone()])];
        let movie = assets.0.join("line.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        let video = gray_pixels(&movie);
        line.layer_item = None;
        line.effects.clear();
        line.shape = Some(shape);
        project.tracks = vec![test_track(1, TrackKind::Video, vec![line])];
        for (frame, expected) in [[true, false, false], [false, true, true], [true, true, false]].into_iter().enumerate() {
            let preview = assets.0.join(format!("line-{frame}.png"));
            render_preview_frame_mode(&project, frame as u64, &preview, StillOptions {
                full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
            }).unwrap();
            let still = gray_pixels(&preview);
            for pixels in [&video[frame*6400..], &still[..]] {
                assert_eq!([(24, 40), (56, 40), (56, 45)].map(|(x, y)| pixels[y*80+x] > 128), expected, "frame={frame}");
            }
        }
    }

    #[test]
    fn superformula_channels_change_the_same_pixels_in_preview_and_export() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("superformula.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 80;
        project.height = 80;
        project.background_argb = 0xff000000;
        let shape = Shape { kind: ShapeKind::Superformula, width: 48., height: 48., ..Default::default() };
        let keys = |values: [f32; 3]| values.into_iter().enumerate().map(|(frame, value)| svvm_core::animation::Keyframe {
            frame: frame as u64, value, interpolation: svvm_core::animation::InterpolationMode::Linear,
        }).collect();
        let mut clip = crate::document::clip(1, "superformula", 0, 3, ClipKind::Image);
        clip.superformula_m_keyframes = keys([4., 4., 8.]);
        clip.superformula_n_keyframes = keys([1., 8., 8.]);
        for mask in [false, true] {
            if mask {
                clip.shape = None;
                clip.layer_item = Some(LayerItem::Effect { mask: shape, invert: false, blur: 0. });
                clip.effects.push(ClipEffect::Invert);
                let mut base = crate::document::clip(2, "black", 0, 3, ClipKind::Image);
                base.shape = Some(Shape { kind: ShapeKind::Background, color_argb: 0xff000000, ..Default::default() });
                project.tracks = vec![test_track(1, TrackKind::Video, vec![base]), test_track(2, TrackKind::Video, vec![clip.clone()])];
            } else {
                clip.shape = Some(shape);
                project.tracks = vec![test_track(1, TrackKind::Video, vec![clip.clone()])];
            }
            let movie = assets.0.join(format!("shape-{mask}.mp4"));
            export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
            let video = gray_pixels(&movie);
            for (frame, expected) in [[false, false], [true, true], [true, false]].into_iter().enumerate() {
                let preview = assets.0.join(format!("shape-{mask}-{frame}.png"));
                render_preview_frame_mode(&project, frame as u64, &preview, StillOptions {
                    full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
                }).unwrap();
                let still = gray_pixels(&preview);
                for pixels in [&video[frame*6400..], &still[..]] {
                    assert_eq!([54, 59].map(|p| pixels[p*80+p] > 128), expected, "mask={mask}, frame={frame}");
                }
            }
        }
    }

    #[test]
    fn arrow_rotates_around_its_head_in_video_and_mask() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-arrow.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 192;
        project.height = 192;
        project.background_argb = 0xff000000;
        let arrow = Shape { kind: ShapeKind::Arrow, width: 40., height: 40., round: 30.,
            arrow_bar_shape: crate::document::ArrowBarShape::Rectangle, ..Default::default() };
        let mut item = crate::document::clip(1, "arrow", 0, 1, ClipKind::Image);
        item.shape = Some(arrow);
        let mut mask = crate::document::clip(2, "mask", 1, 1, ClipKind::Image);
        mask.rotation = 90.;
        mask.layer_item = Some(LayerItem::Effect { mask: arrow, invert: false, blur: 0. });
        mask.effects.push(ClipEffect::Invert);
        project.tracks = vec![test_track(1, TrackKind::Video, vec![item, mask])];
        let movie = assets.0.join("arrows.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
        let frames = gray_pixels(&movie);
        for (frame, expected) in [(0,[true,false,true,false]), (1,[false,true,true,false])] {
            let preview = assets.0.join(format!("{frame}.png"));
            render_preview_frame_mode(&project, frame, &preview, StillOptions {
                full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
            }).unwrap();
            let still = gray_pixels(&preview);
            for pixels in [&frames[frame as usize * 192 * 192..], &still[..]] {
                let samples = [(96,165), (26,96), (96,96), (96,55)];
                assert_eq!(samples.map(|(x,y)| pixels[y*192+x] > 128), expected, "frame {frame}");
            }
        }
    }

    #[test]
    fn changing_shape_dimensions_keep_the_transformed_center_and_stroke() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-shape-dimensions.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 96;
        project.height = 96;
        project.background_argb = 0xff000000;
        let mut clip = crate::document::clip(1, "size", 1, 5, ClipKind::Image);
        clip.shape = Some(Shape { kind: ShapeKind::Rectangle, color_argb: 0xffffffff,
            stroke_thickness: Some(3.), ..Default::default() });
        clip.position_x = 8.;
        clip.position_y = -8.;
        clip.scale = 150.;
        let keys = |start, end| [(1,start), (5,end)].map(|(frame,value)| svvm_core::animation::Keyframe {
            frame, value, interpolation: svvm_core::animation::InterpolationMode::Linear,
        }).to_vec();
        clip.width_keyframes = keys(0., 48.);
        clip.height_keyframes = keys(48., 16.);
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let movie = assets.0.join("size.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
        let frames = gray_pixels(&movie);
        for (frame, expected) in [(1,[false;5]), (3,[false,true,true,false,false]), (5,[false,false,false,true,true])] {
            let preview = assets.0.join(format!("{frame}.png"));
            render_preview_frame_mode(&project, frame, &preview, StillOptions {
                full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
            }).unwrap();
            let still = gray_pixels(&preview);
            for pixels in [&frames[frame as usize * 96 * 96..], &still[..]] {
                let samples = [(56,40), (40,40), (56,18), (22,40), (56,30)];
                assert_eq!(samples.map(|(x,y)| pixels[y*96+x] > 128), expected, "frame {frame}");
            }
        }
    }

    #[test]
    fn animated_stroke_keeps_alpha_and_start_time_at_fractional_fps() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-animated-stroke.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 30000;
        project.frame_rate_den = 1001;
        project.background_argb = 0xff000000;
        let mut clip = crate::document::clip(1, "outline", 2, 5, ClipKind::Image);
        clip.shape = Some(Shape { kind: ShapeKind::Background, color_argb: 0xffffffff, ..Default::default() });
        clip.stroke_keyframes = [(2,0.), (6,32.)].map(|(frame,value)| svvm_core::animation::Keyframe {
            frame, value, interpolation: svvm_core::animation::InterpolationMode::Linear,
        }).into();
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let movie = assets.0.join("outline.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
        let frames = gray_pixels(&movie);
        for (frame, expected) in [(2,[false,false]), (4,[true,false]), (6,[true,true])] {
            let preview = assets.0.join(format!("{frame}.png"));
            render_preview_frame_mode(&project, frame, &preview, StillOptions {
                full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
            }).unwrap();
            let still = gray_pixels(&preview);
            for pixels in [&frames[frame as usize * 4096..], &still[..]] {
                assert_eq!([8, 24].map(|x| pixels[32 * 64 + x] > 128), expected, "frame {frame}");
            }
        }
    }

    #[test]
    fn shape_strokes_are_inset_and_keep_the_center_transparent() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-stroke.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 96;
        project.height = 64;
        project.background_argb = 0;
        let kinds = [ShapeKind::Background, ShapeKind::Rectangle, ShapeKind::Ellipse, ShapeKind::Star];
        let clips = kinds.into_iter().enumerate().map(|(i, kind)| {
            let mut clip = crate::document::clip(i as u64 + 1, "stroke", i as u64, 1, ClipKind::Image);
            let mut shape = Shape { kind, stroke_thickness: Some(if i == 3 { 0. } else { 5.5 }), ..Default::default() };
            if kind != ShapeKind::Background { shape.width = 64.; shape.height = 48.; }
            if kind == ShapeKind::Rectangle { shape.round = 12.; }
            clip.shape = Some(shape);
            clip
        }).collect();
        project.tracks = vec![test_track(1, TrackKind::Video, clips)];
        let movie = assets.0.join("shape.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
        let sample = |path: &Path| {
            let raw = Command::new("ffmpeg").args(["-v","error","-i"]).arg(path)
                .args(["-f","rawvideo","-pix_fmt","rgba","pipe:1"]).output().unwrap();
            assert!(raw.status.success(), "{}", String::from_utf8_lossy(&raw.stderr));
            raw.stdout
        };
        let frames = sample(&movie);
        for (i, kind) in kinds.into_iter().enumerate() {
            let preview = assets.0.join(format!("{i}.png"));
            render_preview_frame_mode(&project, i as u64, &preview, StillOptions {
                full_size: true, preserve_alpha: true, usage: RenderUsage::Paused,
            }).unwrap();
            let pixels = sample(&preview);
            let left = if kind == ShapeKind::Background { 0 } else { 16 };
            for x in [2, 18, 25, 48, 77, 93] {
                let lit = kind != ShapeKind::Star && (left..left+5).contains(&x.min(95-x));
                let at = (32*96+x)*4;
                for value in [pixels[at+3], frames[i*96*64*4+at]] {
                    assert!(if lit { value > 220 } else { value < 35 }, "{kind:?} x={x}: {value}");
                }
            }
            if kind == ShapeKind::Rectangle {
                assert!(pixels[(32*96+21)*4+3].abs_diff(128) <= 1);
                assert_eq!(pixels[(8*96+16)*4+3], 0);
            }
        }
    }

    #[test]
    fn generated_shape_uses_project_pixels_and_keeps_transparency() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-generated-shape.png")).unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.background_argb = 0;
        let mut shape = image(1, 0, 2, Path::new(""));
        shape.source = None;
        shape.shape = Some(crate::document::Shape {
            kind: crate::document::ShapeKind::Ellipse,
            width: 20.0,
            height: 12.0,
            round: 0.0,
            color_argb: 0x80ff_2200,
            ..Default::default()
        });
        shape.position_x = 8.0;
        let mut triangle = image(2, 0, 2, Path::new(""));
        triangle.source = None;
        triangle.shape = Some(crate::document::Shape {
            kind: crate::document::ShapeKind::Triangle,
            width: 20.0,
            height: 20.0,
            round: 3.0,
            color_argb: 0xff00_ff00,
            ..Default::default()
        });
        triangle.position_x = -20.0;
        triangle.position_y = -16.0;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![shape, triangle])];
        let preview = assets.0.join("shape.png");
        render_preview_frame_mode(&project, 0, &preview, StillOptions {
            full_size: true, preserve_alpha: true, usage: RenderUsage::Paused,
        }).unwrap();
        let output = assets.0.join("shape.mp4");
        export_project(&project, &output, ExportSettings {
            video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32,
        }).unwrap();
        for (file, alpha) in [(preview, true), (output, false)] {
            let raw = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(file)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
                .output().unwrap();
            assert!(raw.status.success(), "{}", String::from_utf8_lossy(&raw.stderr));
            let at = |x: usize, y: usize| &raw.stdout[(y * 64 + x) * 4..][..4];
            let center = at(40, 32);
            let corner = at(4, 8);
            let triangle_center = at(12, 17);
            assert!(triangle_center[1] >= 225, "{triangle_center:?}");
            let far = [at(16, 32), at(53, 32), at(41, 23), corner];
            if alpha {
                assert!(center[0] >= 245 && center[3].abs_diff(128) <= 2, "{center:?}");
                assert!(far.iter().all(|px| px[3] == 0), "{far:?}");
            } else {
                assert!(center[0].abs_diff(128) <= 18, "{center:?}");
                assert!(far.iter().all(|px| px[0] < 20), "{far:?}");
            }
        }
    }


    #[test]
    fn expanded_effects_preserve_fitted_and_native_bounds_in_preview_and_export() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-effect-bounds.mp4")).unwrap();
        let source = assets.0.join("red.ppm");
        fs::write(&source, format!("P3\n24 24\n255\n{}", "255 0 0\n".repeat(24 * 24))).unwrap();
        let mut project = Project::sample();
        project.width = 96;
        project.height = 96;
        project.background_argb = 0xff000000;
        for mode in ["shape", "native", "fit"] {
            let mut item = image(1, 0, 2, &source);
            match mode {
                "shape" => {
                    item.source = None;
                    item.shape = Some(Shape { width: 24., height: 24., color_argb: 0xffff0000, ..Default::default() });
                }
                "native" => item.native_image_size = true,
                _ => item.scale = 25.,
            }
            item.effects = vec![
                ClipEffect::Margin { left: 10., right: 0., top: 0., bottom: 0. },
                ClipEffect::Crop { left: 10., right: 0., top: 0., bottom: 0., center: false },
                ClipEffect::Outline { thickness: 4., opacity: 100., x: 0., y: 0., outline_only: false, color_argb: 0xff00ff00 },
                ClipEffect::Shadow { x: 12., y: 0., blur: 0., opacity: 100., color_argb: 0xff0000ff },
            ];
            project.tracks = vec![test_track(1, TrackKind::Mixed, vec![item])];
            let preview = assets.0.join(format!("{mode}.png"));
            render_preview_frame(&project, 0, &preview, false).unwrap();
            let movie = assets.0.join(format!("{mode}.mp4"));
            export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
            for path in [preview, movie] {
                let out = Command::new("ffmpeg").args(["-v","error","-i"]).arg(&path)
                    .args(["-frames:v","1","-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
                assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
                let at = |x: usize| &out.stdout[(48 * 96 + x) * 3..][..3];
                for (x, channel) in [(33,1), (39,0), (57,0), (62,1), (70,2)] {
                    assert!(at(x)[channel] > 150, "{path:?} x={x}: {:?}", at(x));
                }
                assert!(at(79).iter().all(|&v| v < 35));
            }
        }
    }

    #[test]
    fn animated_margin_and_crop_keep_pivot_and_full_cut_in_preview_and_movie() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-crop-keys.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.background_argb = 0xff000000;
        let mut item = crate::document::clip(1, "rect", 1, 3, ClipKind::Image);
        item.shape = Some(Shape { width: 32., height: 32., color_argb: 0xffffffff, ..Default::default() });
        let keys = |values: [f32; 3]| values.into_iter().enumerate().map(|(i, value)| svvm_core::animation::Keyframe {
            frame: 1 + i as u64, value, interpolation: svvm_core::animation::InterpolationMode::Linear,
        }).collect();
        let mut margin = ClipEffect::Margin { left: 0., right: 0., top: 0., bottom: 0. };
        margin.set_channel(0, keys([0., 8., 0.]));
        let mut crop = ClipEffect::Crop { left: 0., right: 0., top: 0., bottom: 0., center: false };
        crop.set_channel(0, keys([0., 16., 32.]));
        crop.set_channel(3, keys([0., 8., 0.]));
        item.effects = vec![margin, crop];
        project.tracks = vec![test_track(1, TrackKind::Mixed, vec![item])];
        for center in [false,true] {
            if let ClipEffect::Crop { center: setting, .. } = project.tracks[0].clips[0].effects[1].base_mut() {
                *setting = center;
            }
            let movie = assets.0.join(format!("crop-{center}.mp4"));
            export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
            let video = gray_pixels(&movie);
            assert_eq!(video.len(), 4*64*64);
            for frame in 1..=3 {
                let preview = assets.0.join("frame.png");
                render_preview_frame(&project, frame, &preview, false).unwrap();
                let still = gray_pixels(&preview);
                let offset = frame as usize * 4096;
                for pixels in [still.as_slice(), &video[offset..offset+4096]] {
                    let white = |x: usize, y: usize| pixels[y*64+x] > 180;
                    match frame {
                        1 => assert!(white(18,18) && white(46,46)),
                        2 => {
                            assert_eq!(white(18,32), center);
                            assert_eq!(white(46,32), !center);
                            assert_eq!(white(30,42), center);
                            assert!(white(32,32) && !white(32,46));
                        }
                        _ => assert!(pixels.iter().all(|&p| p < 30)),
                    }
                }
            }
        }
    }

    #[test]
    fn crop_then_flip_keeps_the_cropped_bounds_in_preview_and_export() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-crop-render.png")).unwrap();
        let source = assets.0.join("red.ppm");
        let mut ppm = b"P6\n64 64\n255\n".to_vec();
        ppm.extend([255, 0, 0].repeat(64 * 64));
        fs::write(&source, ppm).unwrap();

        let mut clip = image(1, 0, 2, &source);
        clip.effects = vec![
            ClipEffect::Crop { left: 8., right: 0., top: 0., bottom: 0., center: false },
            ClipEffect::FlipHorizontal,
        ];
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.background_argb = 0;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];

        let render = |project: &Project, stem: &str| {
            let preview = assets.0.join(format!("{stem}.png"));
            render_preview_frame_mode(project, 0, &preview, StillOptions {
                full_size: true,

                preserve_alpha: true,
                usage: RenderUsage::Paused,
            }).unwrap();
            let export = assets.0.join(format!("{stem}.mp4"));
            export_project(project, &export, ExportSettings {
                video_bitrate_kbps: 1_000,
                audio_bitrate_kbps: 32,
            }).unwrap();
            (preview, export)
        };
        let read_pixels = |path: &Path, format: &str| {
            let decoded = Command::new("ffmpeg")
                .args(["-v", "error", "-i"])
                .arg(path)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", format, "pipe:1"])
                .output()
                .unwrap();
            assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
            decoded.stdout
        };
        let (preview, export) = render(&project, "effect");
        let rgba = read_pixels(&preview, "rgba");
        assert!(rgba[(32 * 64 + 2) * 4 + 3] > 240);
        assert_eq!(rgba[(32 * 64 + 60) * 4 + 3], 0);
        let rgb = read_pixels(&export, "rgb24");
        assert!(rgb[(32 * 64 + 2) * 3] > 180);
        assert!(rgb[(32 * 64 + 60) * 3] < 30);

        project.tracks[0].clips[0].effects.pop();
        let undo = project.execute(crate::document::EditCommand::SetClipFlipHorizontal {
            clip_id: 1, flip_horizontal: true,
        }).unwrap();
        let (preview, export) = render(&project, "property");
        assert_eq!(read_pixels(&preview, "rgba"), rgba);
        assert_eq!(read_pixels(&export, "rgb24"), rgb);
        project.execute(undo).unwrap();
        let (preview, _) = render(&project, "undo");
        let rgba = read_pixels(&preview, "rgba");
        assert_eq!(rgba[(32 * 64 + 2) * 4 + 3], 0);
        assert!(rgba[(32 * 64 + 60) * 4 + 3] > 240);
    }

    #[test]
    fn reverse_video_matches_preview_across_offset_wrap_and_exhaustion() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("reverse.mp4")).unwrap();
        let source = assets.0.join("source.mkv");
        let generated = Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
            "nullsrc=s=32x32:r=4:d=1,geq=lum='48+48*N':cb=128:cr=128",
            "-f", "lavfi", "-i", "aevalsrc=0.2*gt(t\\,0.5)*sin(440*2*PI*t):d=1:s=48000",
            "-c:v", "ffv1", "-c:a", "pcm_s16le"]).arg(&source).output().unwrap();
        assert!(generated.status.success(), "{}", String::from_utf8_lossy(&generated.stderr));
        let mut project = Project::sample();
        project.width = 32;
        project.height = 32;
        project.frame_rate_num = 4;
        project.frame_rate_den = 1;
        project.background_argb = 0xff000000;
        let video = Clip { kind: ClipKind::Video, ..image(1, 1, 8, &source) };
        project.tracks = vec![test_track(1, TrackKind::Video, vec![video])];
        let pixels = gray_pixels(&source);
        let movie = assets.0.join("out.mp4");
        for (percent, offset, looped, order) in [
            (-100., 0, false, [3,2,1,0,-1,-1,-1,-1]),
            (-50., 5, true, [2,2,1,1,0,0,3,3]),
            (-200., 0, true, [3,1,3,1,3,1,3,1]),
        ] {
            let clip = &mut project.tracks[0].clips[0];
            clip.source_start_frame = offset;
            clip.playback.percent = percent;
            clip.playback.looped = looped;
            export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 96 }).unwrap();
            let frames = gray_pixels(&movie);
            assert_eq!(frames.len(), 9 * 1024);
            if !looped {
                let audio = Command::new("ffmpeg").args(["-v","error","-i"]).arg(&movie)
                    .args(["-ac","1","-ar","8000","-f","s16le","pipe:1"]).output().unwrap();
                assert!(audio.status.success());
                let peak = |start: usize| audio.stdout[start..start+2000].chunks_exact(2)
                    .map(|s| i16::from_le_bytes([s[0],s[1]]).unsigned_abs()).max().unwrap();
                assert!(peak(6000) > 1000 && peak(14000) < 50);
            }
            if !looped || percent == -50. {
                let range = crate::export_range::FrameRange { start: 5, end: 9 };
                let part = assets.0.join("part.mp4");
                crate::scene_render::export(&project, 0, &part,
                    ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 96 },
                    &AtomicBool::new(false), Some(range), |_| {}).unwrap();
                let trimmed = gray_pixels(&part);
                assert_eq!(trimmed.len(), 4 * 1024);
                assert!(trimmed.iter().zip(&frames[5 * 1024..]).all(|(a,b)| a.abs_diff(*b) <= 6));
            }
            for (index, original) in order.into_iter().enumerate() {
                let expected = if original < 0 { 0 } else { pixels[original as usize * 1024 + 528] };
                let actual = frames[(index+1) * 1024 + 528];
                assert!(actual.abs_diff(expected) <= 6, "export {percent}% frame {index}: {actual} != {expected}");
                if index % 2 == 0 || index == 7 {
                    let path = assets.0.join("seek.png");
                    render_preview_frame(&project, (index + 1) as u64, &path, false).unwrap();
                    let actual = gray_pixels(&path)[528];
                    assert!(actual.abs_diff(expected) <= 6, "preview {percent}% frame {index}: {actual} != {expected}");
                }
            }
        }
    }

    #[test]
    fn frozen_video_holds_prior_frame_while_opacity_moves_and_sound_stops() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("freeze.mp4")).unwrap();
        let source = assets.0.join("offset.mkv");
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
            "color=black:s=32x32:r=5:d=1,drawbox=c=white:t=fill:enable='eq(n,1)'",
            "-f", "lavfi", "-i", "sine=d=1", "-c:v", "ffv1", "-c:a", "pcm_s16le"])
            .arg(&source).status().unwrap().success());
        let mut project = Project::sample();
        project.width = 32;
        project.height = 32;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.background_argb = 0xff000000;
        let mut video = image(1, 2, 8, &source);
        video.kind = ClipKind::Video;
        video.source_start_frame = 13;
        video.playback = crate::document::ClipPlayback { percent: 0., looped: true, preserve_pitch: true };
        video.opacity_keyframes = [(2, 100.), (8, 40.)].map(|(frame,value)| svvm_core::animation::Keyframe {
            frame, value, interpolation: svvm_core::animation::InterpolationMode::Linear,
        }).to_vec();
        project.tracks = vec![test_track(1, TrackKind::Video, vec![video])];
        let movie = assets.0.join("freeze.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        assert_eq!(crate::media_audio::audio_stream_count(&movie).unwrap(), 0);
        assert!(crate::audio::mix_command(&project, 0, 4).unwrap().is_none());
        let frames = gray_pixels(&movie);
        for (frame, expected) in [(0, 0), (2, 255), (5, 179), (9, 102)] {
            let path = assets.0.join(format!("{frame}.png"));
            render_preview_frame_mode(&project, frame, &path, StillOptions {
                full_size: true, preserve_alpha: false, usage: RenderUsage::Paused,
            }).unwrap();
            let pixel = 16 * 32 + 16;
            for actual in [gray_pixels(&path)[pixel], frames[frame as usize * 1024 + pixel]] {
                assert!(actual.abs_diff(expected) <= 8, "frame {frame}: {actual} != {expected}");
            }
        }
    }

    #[test]
    fn half_speed_uses_the_prior_video_frame_at_subframe_seeks() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-retimed-frame.png")).unwrap();
        let source = assets.0.join("source.mkv");
        let generated = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i",
                "color=c=red:s=32x32:r=10:d=0.4,drawbox=c=blue:t=fill:enable='gte(t,0.2)'",
                "-c:v", "ffv1"]).arg(&source).output().unwrap();
        assert!(generated.status.success(), "{}", String::from_utf8_lossy(&generated.stderr));
        let mut project = Project::sample();
        project.width = 32;
        project.height = 32;
        project.frame_rate_num = 10;
        let mut video = image(1, 0, 10, &source);
        video.kind = ClipKind::Video;
        video.playback.percent = 50.0;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![video])];
        let preview = assets.0.join("frame.png");
        for (frame, expected) in [(3, [255, 0, 0]), (4, [0, 0, 255]), (7, [0, 0, 255]), (8, [0, 0, 0])] {
            render_preview_frame(&project, frame, &preview, false).unwrap();
            let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&preview)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
                .output().unwrap();
            assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
            let pixel = &decoded.stdout[(16 * 32 + 16) * 3..][..3];
            assert!(pixel.iter().zip(expected).all(|(&actual, want)| actual.abs_diff(want) <= 20),
                "frame {frame}: {pixel:?}");
        }
    }

    #[test]
    fn flip_brightness_and_saturation_apply_without_destroying_alpha() {
        let directory = temporary_assets_path(&std::env::temp_dir().join("svvm-flip-test.mp4"));
        fs::create_dir(&directory).unwrap();
        let _cleanup = TemporaryAssets(directory.clone());
        let raw = directory.join("pixels.rgba");
        let source = directory.join("source.png");
        let mut pixels = [0u8; 16 * 16 * 4];
        for y in 0..8 {
            for x in 0..8 {
                let offset = (y * 16 + x) * 4;
                pixels[offset..offset + 4].copy_from_slice(&[32, 0, 0, 255]);
            }
        }
        fs::write(&raw, pixels).unwrap();
        let generated = Command::new("ffmpeg").args(["-v", "error", "-f", "rawvideo",
            "-pixel_format", "rgba", "-video_size", "16x16", "-i"]).arg(&raw)
            .args(["-frames:v", "1", "-threads", "1"]).arg(&source).output().unwrap();
        assert!(generated.status.success(), "{}", String::from_utf8_lossy(&generated.stderr));
        let mut project = Project::sample();
        project.width = 16;
        project.height = 16;
        project.background_argb = 0;
        let mut clip = image(1, 0, 2, &source);
        clip.effects = vec![ClipEffect::FlipHorizontal, ClipEffect::FlipVertical,
            ClipEffect::Brightness { amount: 0.25 }, ClipEffect::Saturation { amount: -1.0 }];
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let preview = directory.join("preview.png");
        render_preview_frame_mode(&project, 0, &preview, StillOptions {
            full_size: true, preserve_alpha: true, usage: RenderUsage::Paused,
        }).unwrap();
        let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(preview)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-threads", "1", "pipe:1"])
            .output().unwrap();
        assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
        let pixel = |x: usize, y: usize| {
            let offset = (y * 16 + x) * 4;
            &decoded.stdout[offset..offset + 4]
        };
        for (x, y) in [(3, 3), (12, 3), (3, 12)] { assert_eq!(pixel(x, y)[3], 0); }
        let visible = pixel(12, 12);
        assert_eq!(visible[3], 255);
        assert!(visible[..3].iter().all(|channel| channel.abs_diff(71) <= 4),
            "expected a gray pixel with the +0.25 brightness offset: {visible:?}");
    }

    #[test]
    fn audio_track_selection_matches_preview_wav_and_mp4_for_shared_media() {
        let dir = TemporaryAssets::create(&std::env::temp_dir().join("tracks.mp4")).unwrap();
        let path = dir.0.join("source.mkv");
        let out = Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i","color=red:s=32x32:r=10:d=1",
            "-f","lavfi","-i","anullsrc=r=48000:cl=mono:d=1",
            "-f","lavfi","-i","sine=f=500:r=48000:d=1",
            "-map","0:v","-map","1:a","-map","2:a","-c:v","ffv1","-c:a","pcm_s16le"])
            .arg(&path).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let mut project = Project::sample();
        project.width = 32;
        project.height = 32;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        let clips = [0, 2, 1, 2, 3].into_iter().enumerate().map(|(i, audio_track_index)| {
            let mut clip = image(i as u64 + 1, i as u64 * 5, 5, &path);
            clip.kind = if i < 3 { ClipKind::Video } else { ClipKind::Audio };
            clip.audio_track_index = audio_track_index;
            if i == 1 { clip.playback.percent = -100.; }
            clip
        }).collect();
        project.tracks = vec![test_track(1, TrackKind::Mixed, clips)];
        let movie = dir.0.join("result.mp4");
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 96 }).unwrap();
        let mut decode = Command::new("ffmpeg");
        decode.args(["-v","error","-i"]).arg(&movie);
        let check = |mut cmd: Command| {
            let out = cmd.args(["-ac","1","-ar","8000","-f","s16le","pipe:1"]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            for i in 0..5 {
                let start = i * 8000 + 2000;
                let peak = out.stdout[start..start+4000].chunks_exact(2)
                    .map(|s| i16::from_le_bytes([s[0],s[1]]).unsigned_abs()).max().unwrap();
                assert!(if i % 2 == 1 { peak > 1000 } else { peak < 50 }, "segment {i}: {peak}");
            }
        };
        check(decode);
        let (command, _guard) = crate::audio::mix_command(&project, 0, 0).unwrap().unwrap().into_parts();
        check(command);
        let (command, _guard) = crate::audio::wav_command(&project, 0, None).unwrap().into_parts();
        check(command);
    }

    #[test]
    fn export_includes_video_audio_unless_video_track_is_muted() {
        let directory = temporary_assets_path(&std::env::temp_dir().join("svvm-video-audio-test.mp4"));
        fs::create_dir(&directory).unwrap();
        let _cleanup = TemporaryAssets(directory.clone());
        let source = directory.join("source.mkv");
        let generated = Command::new("ffmpeg")
            .args([
                "-hide_banner", "-loglevel", "error",
                "-f", "lavfi", "-i", "color=blue:s=64x64:r=10:d=1",
                "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100:duration=1",
                "-c:v", "ffv1", "-c:a", "pcm_s16le",
            ])
            .arg(&source)
            .output()
            .unwrap();
        assert!(generated.status.success(), "{}", String::from_utf8_lossy(&generated.stderr));

        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![
            Clip { kind: ClipKind::Video, ..image(1, 0, 10, &source) },
        ])];
        let settings = ExportSettings { video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32 };
        let stream_types = |path: &Path| {
            let result = Command::new("ffprobe")
                .args(["-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0"])
                .arg(path)
                .output()
                .unwrap();
            assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
            String::from_utf8_lossy(&result.stdout).lines().map(str::to_owned).collect::<Vec<_>>()
        };

        let output = directory.join("with-audio.mp4");
        export_project(&project, &output, settings).unwrap();
        let streams = stream_types(&output);
        assert!(streams.iter().any(|stream| stream == "audio"));
        assert!(streams.iter().any(|stream| stream == "video"));

        project.tracks[0].muted = true;
        let output = directory.join("muted.mp4");
        export_project(&project, &output, settings).unwrap();
        let streams = stream_types(&output);
        assert!(!streams.iter().any(|stream| stream == "audio"));
        assert!(streams.iter().any(|stream| stream == "video"));
        let silent_source = directory.join("silent.mkv");
        let generated = Command::new("ffmpeg")
            .args([
                "-hide_banner", "-loglevel", "error",
                "-f", "lavfi", "-i", "color=red:s=64x64:r=10:d=1",
                "-c:v", "ffv1",
            ])
            .arg(&silent_source)
            .output()
            .unwrap();
        assert!(generated.status.success(), "{}", String::from_utf8_lossy(&generated.stderr));
        project.tracks[0].muted = false;
        project.tracks[0].clips[0].source = Some(silent_source.to_string_lossy().into_owned());
        let output = directory.join("silent.mp4");
        export_project(&project, &output, settings).unwrap();
        let streams = stream_types(&output);
        assert!(streams.iter().any(|stream| stream == "video"));
        assert!(!streams.iter().any(|stream| stream == "audio"));

    }

    #[test]
    fn ffmpeg_keyframe_curves_match_scalar_interpolation() {
        use svvm_core::animation::{FadeMode::*, InterpolationMode::*};

        let mut project = Project::sample();
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        for mode in [
            Circ(In), Circ(Out), Circ(InOut), Circ(OutIn),
            Expo(In), Expo(Out), Expo(InOut), Expo(OutIn),
            Back(In), Back(Out), Back(InOut), Back(OutIn),
            Elastic(In), Elastic(Out), Elastic(InOut), Elastic(OutIn),
            Bounce(In), Bounce(Out), Bounce(InOut), Bounce(OutIn),
            Bezier([0.2, -0.1, 0.7, 1.2]),
            Spline, Acceleration,
            Random(0.0, 123),
            Random(2.5, 123),
        ] {
            let mut clip = crate::document::clip(1, "curve", 0, 10, ClipKind::Text);
            clip.opacity_keyframes = vec![
                svvm_core::animation::Keyframe { frame: 0, value: 0.0, interpolation: mode },
                svvm_core::animation::Keyframe { frame: 10, value: 100.0, interpolation: Linear },
            ];
            let expression = value_expression(&clip, TransformProperty::Opacity, &project, "T");
            let rendered = Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
                .arg(format!(
                    "nullsrc=s=1x1:r=10:d=1.1,format=gray,geq=lum='({expression})+75'"
                ))
                .args(["-frames:v", "11", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"])
                .output()
                .unwrap();
            assert!(rendered.status.success(), "{mode:?}: {}", String::from_utf8_lossy(&rendered.stderr));
            assert_eq!(rendered.stdout.len(), 11, "{mode:?}");
            for frame in 0..=10 {
                // Geq wraps out-of-range bytes; leave headroom for Elastic overshoot.
                let expected = (clip.value_at(TransformProperty::Opacity, frame) + 75.0).round() as i32;
                assert!((0..=255).contains(&expected));
                assert!(
                    (i32::from(rendered.stdout[frame as usize]) - expected).abs() <= 1,
                    "{mode:?} frame {frame}: FFmpeg {}, scalar {expected}",
                    rendered.stdout[frame as usize],
                );
            }
        }
    }

    #[test]
    fn ffmpeg_global_easing_tracks_irregular_knots_and_overshoot() {
        use svvm_core::animation::{InterpolationMode, Keyframe, sample_keys};
        for id in [10005, 10407, 10706, 10808, 10907] {
            let keys = [(2, 60.), (3, 160.), (7, 40.), (22, 190.)].map(|(frame, value)| Keyframe {
                frame, value, interpolation: InterpolationMode::GlobalEasing(id),
            });
            let expression = keyframes_expression_at_frame(&keys, "N");
            let output = Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i"])
                .arg(format!("nullsrc=s=1x1:r=25:d=1,format=gray,geq=lum='{expression}'"))
                .args(["-f","rawvideo","-pix_fmt","gray","pipe:1"]).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            assert_eq!(output.stdout.len(), 25);
            for (frame, actual) in output.stdout.into_iter().enumerate() {
                let expected = sample_keys(&keys, frame as u64);
                assert!((f32::from(actual) - expected).abs() <= 1.01, "{id} at {frame}: {actual}, expected {expected}");
            }
        }
    }

    #[test]
    fn ffmpeg_interpolation_bezier_matches_extrapolated_scalar_samples() {
        use svvm_core::animation::{InterpolationMode::*, Keyframe};

        let keys = vec![
            Keyframe { frame: 0, value: 0.0, interpolation: InterpolationBezier {
                x: 0.5, y: 0.5, controls: [0.25, 1.0, -0.25, 0.8],
            }},
            Keyframe { frame: 10, value: 100.0, interpolation: InterpolationBezier {
                x: 1.0, y: 1.0, controls: [0.25, -1.5, -0.25, -1.5],
            }},
            Keyframe { frame: 20, value: 200.0, interpolation: Linear },
        ];
        let mut project = Project::sample();
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        let expression = keyframes_expression(&keys, "T", &project);
        let output = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg(format!(
                "nullsrc=s=1x1:r=10:d=2.1,format=gray,geq=lum='({expression})+20'"
            ))
            .args(["-frames:v", "21", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.stdout.len(), 21);
        for (frame, actual) in output.stdout.iter().enumerate() {
            let expected = (svvm_core::animation::sample_keys(&keys, frame as u64) + 20.0).round() as i32;
            assert!(
                (i32::from(*actual) - expected).abs() <= 1,
                "frame {frame}: FFmpeg {actual}, scalar {expected}",
            );
        }
    }

    #[test]
    fn ffmpeg_velocity_and_repeat_keyframes_match_numeric_samples() {
        use svvm_core::animation::InterpolationMode::*;

        let mut project = Project::sample();
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        let check = |mode, left: f32, right: f32, expected: &[f32]| {
            let mut clip = crate::document::clip(1, "animation", 3, 7, ClipKind::Text);
            clip.opacity_keyframes = vec![
                svvm_core::animation::Keyframe { frame: 3, value: left, interpolation: mode },
                svvm_core::animation::Keyframe { frame: 9, value: right, interpolation: Linear },
            ];
            let expression = value_expression(&clip, TransformProperty::Opacity, &project, "T");
            let output = Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
                .arg(format!(
                    "nullsrc=s=1x1:r=10:d=1,setpts=PTS+3,format=gray,geq=lum='({expression})'"
                ))
                .args(["-frames:v", "7", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"])
                .output()
                .unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            assert_eq!(output.stdout.len(), expected.len());
            for (frame, (&actual, &expected)) in output.stdout.iter().zip(expected).enumerate() {
                assert!((f32::from(actual) - expected).abs() <= 1.0, "frame {frame}: {actual} != {expected}");
            }
        };

        check(Velocity, 20.0, 80.0, &[20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0]);
        check(Repeat(2.5), 0.0, 100.0, &[0.0, 90.45, 34.55, 34.55, 90.45, 0.0, 100.0]);
        check(Repeat(0.0), 10.0, 210.0, &[210.0, 10.0, 210.0, 10.0, 210.0, 10.0, 210.0]);
    }

    #[test]
    fn export_evaluates_bezier_scale_and_opacity_keyframes_in_ffmpeg() {
        let directory = temporary_assets_path(&std::env::temp_dir().join("svvm-keyframe-test.mp4"));
        fs::create_dir(&directory).unwrap();
        let _cleanup = TemporaryAssets(directory.clone());
        let source = directory.join("red.png");
        let generated = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=red:s=64x64", "-frames:v", "1"])
            .arg(&source).output().unwrap();
        assert!(generated.status.success());
        let mut clip = image(1, 0, 10, &source);
        clip.opacity_keyframes = vec![
            svvm_core::animation::Keyframe { frame: 0, value: 0.0, interpolation: svvm_core::animation::InterpolationMode::Bezier([0.0, 0.0, 1.0, 1.0]) },
            svvm_core::animation::Keyframe { frame: 10, value: 100.0, interpolation: svvm_core::animation::InterpolationMode::Linear },
        ];
        clip.scale_keyframes = vec![
            svvm_core::animation::Keyframe { frame: 0, value: 100.0, interpolation: svvm_core::animation::InterpolationMode::Bezier([0.0, 0.0, 1.0, 1.0]) },
            svvm_core::animation::Keyframe { frame: 10, value: 100.0, interpolation: svvm_core::animation::InterpolationMode::Linear },
        ];
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![clip])];
        let output = directory.join("out.mp4");
        export_project(&project, &output, ExportSettings { video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32 }).unwrap();
        let decoded = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(output)
            .args(["-vf", "select=eq(n\\,2)+eq(n\\,5)", "-fps_mode", "passthrough", "-frames:v", "2", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .output().unwrap();
        assert!(decoded.status.success());
        let frame_size = 64 * 64 * 3;
        assert_eq!(decoded.stdout.len(), 2 * frame_size);
        let early_red = decoded.stdout[0];
        let middle_red = decoded.stdout[frame_size];
        assert!((40..65).contains(&early_red), "Bezier opacity frame 2: {early_red}");
        assert!((110..145).contains(&middle_red), "Bezier opacity frame 5: {middle_red}");
    }

    #[test]
    fn vertical_caption_flows_down_then_left_in_preview_and_video() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-vertical.png")).unwrap();
        let mut clip = crate::document::clip(1, "<#ff0000>春夏\n<#00ff00>秋冬", 0, 5, ClipKind::Text);
        clip.text_style = Some(TextStyle {
            font_size: 36, vertical: true, line_spacing: 14, display_interval_ms: 100., ..Default::default()
        });
        let mut p = Project::sample();
        p.width = 176;
        p.height = 176;
        p.frame_rate_num = 10;
        p.frame_rate_den = 1;
        p.background_argb = 0xff000000;
        p.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
        let quadrants = |path: &Path| {
            let out = Command::new("ffmpeg").args(["-v","error","-i"]).arg(path)
                .args(["-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            out.stdout.chunks_exact(176*176*3).map(|frame| {
                let mut counts = [0;4];
                for (i, pixel) in frame.chunks_exact(3).enumerate() {
                    let left = i % 176 < 88;
                    if pixel[usize::from(left)] > 155 && pixel[usize::from(!left)] < 100 {
                        counts[usize::from(left)*2 + usize::from(i/176 >= 88)] += 1;
                    }
                }
                counts.map(|n| n > 30)
            }).collect::<Vec<_>>()
        };
        let preview = assets.0.join("vertical.png");
        render_preview_frame(&p, 4, &preview, false).unwrap();
        assert_eq!(quadrants(&preview), [[true;4]]);
        let video = assets.0.join("vertical.mp4");
        export_project(&p, &video, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
        let expected = [
            [true,false,false,false], [true,true,false,false], [true,true,false,false],
            [true,true,true,false], [true,true,true,true],
        ];
        assert_eq!(quadrants(&video), expected);
        let clip = &mut p.tracks[0].clips[0];
        clip.text_style.as_mut().unwrap().split_by_character = true;
        clip.name = clip.name.replace('\n', "\r\n");
        clip.duration_frames = 6;
        for (frame, expected) in [(0, expected[0]), (3, expected[1]), (4, expected[3]), (5, expected[4])] {
            render_preview_frame(&p, frame, &preview, false).unwrap();
            assert_eq!(quadrants(&preview), [expected], "split frame {frame}");
        }
    }

    #[test]
    fn caption_control_tags_change_ink_only_on_the_requested_frames() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-tags.png")).unwrap();
        let clip = crate::document::clip(1, "<r10><#ff0000>日<w0.2><#0000ff>月<c0.2><#00ff00>火", 0, 8, ClipKind::Text);
        let mut p = Project::sample();
        p.width = 192;
        p.height = 96;
        p.frame_rate_num = 10;
        p.frame_rate_den = 1;
        p.background_argb = 0xff000000;
        p.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
        for split in [false, true] {
            p.tracks[0].clips[0].text_style = Some(TextStyle { split_by_character: split, ..Default::default() });
            let path = assets.0.join(format!("tags-{split}.mp4"));
            export_project(&p, &path, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
            let out = Command::new("ffmpeg").args(["-v","error","-i"]).arg(&path)
                .args(["-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
            let masks = out.stdout.chunks_exact(192*96*3).map(|frame| {
                frame.chunks_exact(3).fold(0, |bits, rgb| bits | (rgb[0] > 180) as u8
                    | (((rgb[1] > 180) as u8) << 1) | (((rgb[2] > 180) as u8) << 2))
            }).collect::<Vec<_>>();
            assert_eq!(masks, [1,1,1,5,5,5,2,2]);
        }
    }

    #[test]
    fn caption_position_and_rotation_share_a_pivot_across_color_changes() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-rotated-caption.png")).unwrap();
        for vertical in [false, true] {
            let mut clip = crate::document::clip(1, "<pp+100,-100><rot90><#ff0000>日<#00ff00>月", 0, 2, ClipKind::Text);
            clip.text_style = Some(TextStyle { font_size: 40, vertical, ..Default::default() });
            let mut p = Project::sample();
            p.width = 224;
            p.height = 224;
            p.background_argb = 0xff000000;
            p.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
            let path = assets.0.join(format!("rotated-{vertical}.png"));
            render_preview_frame(&p, 0, &path, false).unwrap();
            let out = Command::new("ffmpeg").args(["-v","error","-i"]).arg(path)
                .args(["-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
            assert!(out.status.success());
            let expected = if vertical { [(172,72),(132,72)] } else { [(152,52),(152,92)] };
            for (channel, (x,y)) in expected.into_iter().enumerate() {
                let mut hits = 0;
                for (i, pixel) in out.stdout.chunks_exact(3).enumerate() {
                    if pixel[channel] > 155 && pixel[1-channel] < 90 &&
                        (i%224).abs_diff(x) < 16 && (i/224).abs_diff(y) < 16 { hits += 1; }
                }
                assert!(hits > 35, "vertical={vertical}, channel={channel}: {hits} pixels around {x},{y}");
            }
        }
    }

    #[test]
    fn caption_range_colors_follow_utf16_offsets_and_spacing() {
        use crate::document::TextDecoration;
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-runs.png")).unwrap();
        let mut clip = crate::document::clip(1, "𠮷日月", 0, 2, ClipKind::Text);
        clip.text_style = Some(TextStyle { font_size: 32, letter_spacing: 12., ..Default::default() });
        clip.decorations = vec![
            TextDecoration { start: 2, length: 1, foreground: Some(0xffff0000), ..Default::default() },
            TextDecoration { start: 3, length: 1, foreground: Some(0xff00ff00), ..Default::default() },
        ];
        let mut p = Project::sample();
        p.width = 224;
        p.height = 96;
        p.background_argb = 0xff000000;
        p.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
        let preview = assets.0.join("ranges.png");
        render_preview_frame(&p, 0, &preview, false).unwrap();
        let video = assets.0.join("ranges.mp4");
        export_project(&p, &video, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
        for path in [preview, video] {
            let out = Command::new("ffmpeg").args(["-v","error","-i"]).arg(&path)
                .args(["-frames:v","1","-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
            let mut red = vec![];
            let mut green = vec![];
            for (i, pixel) in out.stdout.chunks_exact(3).enumerate() {
                if pixel[0] > 150 && pixel[1] < 90 { red.push(i % 224); }
                if pixel[1] > 150 && pixel[0] < 90 { green.push(i % 224); }
            }
            assert!(red.len() > 20 && green.len() > 20, "{path:?}: {} red, {} green", red.len(), green.len());
            assert!(red.iter().sum::<usize>() / red.len() + 37 < green.iter().sum::<usize>() / green.len());
        }
    }

    #[test]
    fn typewriter_preserves_hidden_glyph_positions_and_clip_local_boundaries() {
        use crate::document::TypewriterDirection;
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-typewriter.png")).unwrap();
        let mut clip = crate::document::clip(1, "日月火", 2, 10, ClipKind::Text);
        clip.text_style = Some(TextStyle {
            font_size: 40, display_interval_ms: 100., hide_interval_ms: 100.,
            ..Default::default()
        });
        let mut p = Project::sample();
        p.width = 192;
        p.height = 96;
        p.frame_rate_num = 10;
        p.frame_rate_den = 1;
        p.background_argb = 0xff000000;
        p.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
        let read = |file: &Path| {
            let out = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(file)
                .args(["-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            out.stdout.chunks_exact(192*96).map(|frame| {
                let mut mask = 0;
                for (i, &v) in frame.iter().enumerate() {
                    if v > 150 {
                        let x = i % 192;
                        mask |= if x < 76 { 1 } else if x < 116 { 2 } else { 4 };
                    }
                }
                mask
            }).collect::<Vec<u8>>()
        };
        let video = assets.0.join("timed.mp4");
        export_project(&p, &video, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
        assert_eq!(read(&video), [0,0,1,3,7,7,7,7,7,7,6,4]);
        let preview = assets.0.join("timed.png");
        for (frame, mask) in [(2,1), (3,3), (10,6), (11,4)] {
            render_preview_frame(&p, frame, &preview, false).unwrap();
            assert_eq!(read(&preview), [mask]);
        }
        let style = p.tracks[0].clips[0].text_style.as_mut().unwrap();
        style.display_direction = TypewriterDirection::FromLast;
        style.hide_direction = TypewriterDirection::FromLast;
        for (frame, mask) in [(2,4), (11,1)] {
            render_preview_frame(&p, frame, &preview, false).unwrap();
            assert_eq!(read(&preview), [mask]);
        }
    }
    #[test]
    fn split_ruby_follows_last_parent_when_revealed_in_reverse() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-ruby.png")).unwrap();
        let mut project = Project::sample();
        project.width = 320;
        project.height = 180;
        project.background_argb = 0xff000000;
        let mut clip = crate::document::clip(1, "<rb東京,とうきょう,50,,,,,#ffffff>", 0, 20, ClipKind::Text);
        clip.text_style = Some(TextStyle {
            font_size: 48, fill: 0, outline_width: 0, split_by_character: true,
            display_direction: crate::document::TypewriterDirection::FromLast,
            display_interval_ms: 500., ..Default::default()
        });
        project.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
        let path = assets.0.join("reverse.png");
        for (frame, left) in [(0, false), (19, true)] {
            render_preview_frame(&project, frame, &path, false).unwrap();
            let pixels = gray_pixels(&path);
            let ink = |x| pixels.chunks_exact(320).any(|row| row[x..x+48].iter().any(|&p| p > 128));
            assert_eq!(ink(112), left);
            assert!(ink(160));
        }
    }

    #[test]
    fn split_caption_anchor_translation_and_delayed_opacity_are_applied_once() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-split.png")).unwrap();
        let mut clip = crate::document::clip(1, "日", 0, 10, ClipKind::Text);
        clip.text_style = Some(TextStyle { font_size: 40, alignment: TextAlign::Left,
            split_by_character: true, ..Default::default() });
        clip.opacity = 50.;
        let mut p = Project::sample();
        p.width = 320;
        p.height = 180;
        p.background_argb = 0xff000000;
        p.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
        let render = |project: &Project| {
            let path = assets.0.join("glyph.png");
            render_preview_frame(project, 4, &path, false).unwrap();
            let pixels = gray_pixels(&path);
            let first = pixels.iter().enumerate().filter(|(_, p)| **p > 75).map(|(i, _)| i % 320).min().unwrap();
            (first, *pixels.iter().max().unwrap())
        };
        let (origin, alpha) = render(&p);
        assert!((160..180).contains(&origin) && (115..140).contains(&alpha));
        p.tracks[0].clips[0].position_x = 60.;
        assert_eq!(render(&p), (origin + 60, alpha));
        let mut lazy = crate::standard::ENTRIES.iter().find(|e| e.spec.id == "DrawLazyEffectEffect").unwrap().create();
        lazy.values[..2].fill(1.);
        p.tracks[0].clips[0].effects.push(ClipEffect::Standard(Box::new(lazy)));
        let (x, baked) = render(&p);
        assert_eq!(x, origin + 60);
        assert!(baked.abs_diff(alpha) <= 2);
    }

    #[test]
    fn caption_anchor_and_bold_change_rendered_pixels() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-caption-pixels.png")).unwrap();
        let mut clip = image(1, 0, 1, Path::new(""));
        clip.kind = ClipKind::Text;
        clip.name = "字幕".into();
        clip.source = None;
        clip.text_style = Some(TextStyle {
            font_size: 32,
            fill: 0xFFFFFF,
            outline_width: 0,
            alignment: TextAlign::Left,
            vertical_alignment: crate::document::TextVerticalAlign::Top,
            ..TextStyle::default()
        });
        let mut project = Project::sample();
        project.width = 128;
        project.height = 128;
        project.background_argb = 0xFF00_0000;
        project.tracks = vec![test_track(1, TrackKind::Text, vec![clip.clone()])];

        let mut pixels = |style: TextStyle, name: &str| {
            project.tracks[0].clips[0].text_style = Some(style);
            let output = assets.0.join(format!("{name}.png"));
            render_preview_frame(&project, 0, &output, false).unwrap();
            let decoded = Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-i"])
                .arg(output)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
                .output().unwrap();
            assert!(decoded.status.success());
            let points: Vec<_> = decoded.stdout.chunks_exact(3).enumerate()
                .filter(|(_, pixel)| pixel[0] > 32 || pixel[1] > 32 || pixel[2] > 32)
                .map(|(index, _)| ((index % 128) as u32, (index / 128) as u32))
                .collect();
            let min_x = points.iter().map(|point| point.0).min().unwrap();
            let max_x = points.iter().map(|point| point.0).max().unwrap();
            let min_y = points.iter().map(|point| point.1).min().unwrap();
            let max_y = points.iter().map(|point| point.1).max().unwrap();
            (points.len(), min_x, max_x, min_y, max_y)
        };

        let style = clip.text_style.unwrap();
        let (regular_pixels, left, _, top, _) = pixels(style.clone(), "regular");
        let (_, _, right, _, bottom) = pixels(TextStyle {
            alignment: TextAlign::Right,
            vertical_alignment: crate::document::TextVerticalAlign::Bottom,
            ..style.clone()
        }, "anchored");
        let (bold_pixels, _, _, _, _) = pixels(TextStyle { bold: true, ..style }, "bold");
        // Ink lies on the requested side of the anchor; allow the font's side bearings.
        assert!((63..=69).contains(&left), "left anchor starts at x={left}");
        assert!((63..=69).contains(&top), "top anchor starts at y={top}");
        assert!((58..=64).contains(&right), "right anchor ends at x={right}");
        assert!((58..=64).contains(&bottom), "bottom anchor ends at y={bottom}");
        assert!(bold_pixels > regular_pixels, "bold coverage {bold_pixels} <= regular {regular_pixels}");
    }

    #[test]
    fn meiryo_caption_matches_native_line_origin_and_advance() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-meiryo.png")).unwrap();
        let mut project = Project::sample();
        project.width = 320;
        project.height = 180;
        project.background_argb = 0xff000000;
        let mut clip = crate::document::clip(1, "SVVM 42", 0, 1, ClipKind::Text);
        clip.text_style = Some(TextStyle {
            font_family: "メイリオ".into(), font_size: 22, fill: 0xffffff, outline_width: 0,
            alignment: TextAlign::Left, vertical_alignment: crate::document::TextVerticalAlign::Top,
            ..Default::default()
        });
        project.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
        let path = assets.0.join("caption.png");
        render_preview_frame(&project, 0, &path, false).unwrap();
        let pixels = gray_pixels(&path);
        let ink = pixels.iter().enumerate().filter(|(_, v)| **v > 140).map(|(i, _)| i);
        let top = ink.clone().next().unwrap() / 320;
        let right = ink.map(|i| i % 320).max().unwrap();
        // Expected ink bounds relative to LeftTop anchor (7 px below, 95 px wide).
        assert!(top.abs_diff(97) <= 2 && right.abs_diff(255) <= 4, "top={top}, right={right}");

        let clip = &mut project.tracks[0].clips[0];
        clip.name = "ずんだもん ABC 123".into();
        clip.position_x = -120.;
        clip.position_y = 45.;
        clip.text_style.as_mut().unwrap().font_size = 24;
        let preview = assets.0.join("mixed.png");
        let movie = assets.0.join("mixed.mp4");
        render_preview_frame(&project, 0, &preview, false).unwrap();
        export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 128 }).unwrap();
        for output in [preview, movie] {
            let right = gray_pixels(&output).iter().enumerate().filter(|(_, v)| **v > 140)
                .map(|(i, _)| i % 320).max().unwrap();
            assert!(right.abs_diff(267) <= 5, "translated caption ends at {right} in {output:?}");
        }
    }

    #[test]
    fn caption_font_family_changes_rendered_glyphs_and_keeps_punctuation_literal() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-font-pixels.png")).unwrap();
        let mut project = Project::sample();
        project.width = 320;
        project.height = 96;
        project.tracks = vec![test_track(1, TrackKind::Text, vec![
            crate::document::clip(1, "字幕 Sample 123", 0, 5, ClipKind::Text)
        ])];
        let mut render = |family: &str, bold, name: &str| {
            project.tracks[0].clips[0].text_style = Some(TextStyle {
                font_family: family.to_owned(), font_size: 36, bold, ..Default::default()
            });
            let path = assets.0.join(format!("{bold}-{name}"));
            render_preview_frame(&project, 0, &path, false).unwrap();
            fs::read(path).unwrap()
        };
        for bold in [false, true] {
            let sans = render("DejaVu Sans", bold, "sans.png");
            let serif = render("DejaVu Serif", bold, "serif.png");
            assert!(sans != serif, "different font families produced identical glyphs (bold={bold})");
            let fallback = render("MissingFont", bold, "missing.png");
            let japanese = render(crate::JAPANESE_FONT, bold, "japanese.png");
            assert!(fallback == japanese, "missing family lost Japanese glyphs (bold={bold})");
            let punctuation = render(r"MissingFont':foo=1,[];\\", bold, "literal.png");
            assert!(fallback == punctuation, "font name changed filter behavior");
        }
    }

    #[test]
    fn caption_scale_controls_ink_spacing_and_visibility_in_preview_and_video() {
        use svvm_core::animation::{InterpolationMode, Keyframe};
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-caption-scale.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 256;
        project.height = 256;
        project.background_argb = 0xff000000;
        let mut clip = crate::document::clip(1, "口\n口", 0, 3, ClipKind::Text);
        clip.text_style = Some(TextStyle {
            font_size: 32, outline_width: 4, outline: 0xffffff, line_spacing: 20, ..Default::default()
        });
        clip.scale_keyframes = [0., 50., 200.].into_iter().enumerate()
            .map(|(frame, value)| Keyframe { frame: frame as u64, value, interpolation: InterpolationMode::Linear }).collect();
        project.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
        let render = |project: &Project, stem: &str| {
            let path = assets.0.join(format!("{stem}.mp4"));
            export_project(project, &path, ExportSettings { video_bitrate_kbps: 2_000, audio_bitrate_kbps: 32 }).unwrap();
            let decode = |path: &Path| {
                let output = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                    .args(["-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"]).output().unwrap();
                assert!(output.status.success());
                output.stdout
            };
            let height = |data: &[u8]| {
                let mut rows = data.chunks_exact(256).enumerate().filter(|(_, row)| row.iter().any(|&v| v > 127)).map(|(y, _)| y);
                rows.next().map_or(0, |top| rows.last().unwrap_or(top) + 1 - top)
            };
            let video = decode(&path);
            let heights: Vec<_> = video.chunks_exact(256 * 256).map(height).collect();
            assert_eq!(heights.len(), 3);
            for (i, h) in heights.iter().enumerate() {
                let png = assets.0.join(format!("{stem}{i}.png"));
                render_preview_frame(project, i as u64, &png, false).unwrap();
                let preview = height(&decode(&png));
                assert!(h.abs_diff(preview) <= 6, "{stem} frame {i}: {heights:?} vs {preview}");
            }
            heights
        };
        let animated = render(&project, "animated");
        assert_eq!(animated[0], 0);
        assert!(animated[1] > 30 && animated[2].abs_diff(4 * animated[1]) < 8, "{animated:?}");
        let clip = &mut project.tracks[0].clips[0];
        clip.scale_keyframes.clear();
        clip.depth.z = 500.0;
        let projected = render(&project, "projected");
        assert!(projected[0].abs_diff(animated[2]) <= 6, "{projected:?} {animated:?}");
    }

    #[test]
    fn caption_shadow_preserves_fill_and_halves_only_shadow_intensity() {
        use crate::document::TextShadow;
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-shadow.png")).unwrap();
        let mut project = Project::sample();
        project.width = 160;
        project.height = 160;
        project.background_argb = 0xff000000;
        project.tracks = vec![test_track(1, TrackKind::Text, vec![
            crate::document::clip(1, "口", 0, 2, ClipKind::Text)
        ])];
        for (mode, peak) in [(TextShadow::Normal, 255i16), (TextShadow::Light, 127)] {
            project.tracks[0].clips[0].text_style = Some(TextStyle {
                font_size: 120, shadow: Some(mode), fill: 0x00ff00, fill_alpha: 128, outline: 0xff0000,
                ..Default::default()
            });
            let png = assets.0.join(format!("{peak}.png"));
            render_preview_frame(&project, 0, &png, false).unwrap();
            let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&png)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
            assert!(decoded.status.success());
            let max = |channel: usize| decoded.stdout.chunks_exact(3).map(|p| i16::from(p[channel])).max().unwrap();
            assert!((max(0) - peak).abs() <= 3, "{mode:?}: {}", max(0));
            assert!((max(1) - 128).abs() <= 3, "{mode:?}: {}", max(1));
        }
    }

    #[test]
    fn italic_caption_leans_right_without_skewing_background() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-italic.png")).unwrap();
        let mut project = Project::sample();
        project.width = 128;
        project.height = 128;
        project.background_argb = 0xff000080;
        project.tracks = vec![test_track(1, TrackKind::Text, vec![
            crate::document::clip(1, "I", 0, 5, ClipKind::Text)
        ])];
        for bold in [false, true] {
            project.tracks[0].clips[0].text_style = Some(TextStyle {
                font_size: 80, italic: true, bold, ..Default::default()
            });
            let path = assets.0.join(format!("{bold}.png"));
            render_preview_frame(&project, 0, &path, false).unwrap();
            let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&path)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
            assert!(decoded.status.success());
            let center = |y: usize| {
                let row = &decoded.stdout[y * 384..(y + 1) * 384];
                let xs = row.chunks_exact(3).enumerate().filter(|(_, p)| p[0] > 128).map(|(x, _)| x);
                (xs.clone().next().unwrap() + xs.last().unwrap()) / 2
            };
            assert!(center(48) > center(80) + 3, "top={} bottom={}", center(48), center(80));
            assert!(decoded.stdout[2] > 110);
        }
    }

    #[test]
    fn styled_caption_renders_in_preview_and_export() {
        let directory = temporary_assets_path(&std::env::temp_dir().join("svvm-caption-test.mp4"));
        fs::create_dir(&directory).unwrap();
        let _cleanup = TemporaryAssets(directory.clone());
        let mut clip = image(1, 0, 10, Path::new(""));
        clip.kind = ClipKind::Text;
        clip.name = "Caption".into();
        clip.source = None;
        clip.text_style = Some(TextStyle {
            font_family: "DejaVu Serif".into(),
            font_size: 18,
            fill: 0x00FF00,
            fill_alpha: 128,
            outline: 0x0000FF,
            outline_width: 2,
            shadow: None,
            border_join: Default::default(),
            line_spacing: 3,
            alignment: TextAlign::Center,
            bold: false,
            italic: true,
            underline: false,
            strikethrough: false,
            wrap_width: 0,
            vertical_alignment: Default::default(),
            ..Default::default()
        });
        let mut project = Project::sample();
        project.width = 128;
        project.height = 128;
        project.frame_rate_num = 10;
        project.background_argb = 0xff00_0000;
        project.frame_rate_den = 1;
        project.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
        let preview = directory.join("preview.png");
        render_preview_frame(&project, 0, &preview, false).unwrap();
        let output = directory.join("caption.mp4");
        export_project(&project, &output, ExportSettings { video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32 }).unwrap();
        for input in [preview, output] {
            let decoded = Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-i"])
                .arg(input)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
                .output().unwrap();
            assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
            let green = decoded.stdout.chunks_exact(3).map(|pixel| pixel[1]).max().unwrap();
            assert!((100..=150).contains(&green), "half-opacity green peak: {green}");
        }
    }

    #[test]
    fn reduced_text_preview_scales_shadow_in_project_pixels() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-reduced-text-shadow.png")).unwrap();
        let mut clip = crate::document::clip(1, "█", 0, 2, ClipKind::Text);
        clip.text_style = Some(TextStyle { font_size: 120, fill: 0xff0000, outline_width: 0, ..TextStyle::default() });
        clip.effects = vec![ClipEffect::Shadow {
            x: 40., y: 0., opacity: 100., blur: 0., color_argb: 0xff00_00ff,
        }];
        let mut project = Project::sample();
        project.width = 2560;
        project.height = 1440;
        project.background_argb = 0xff00_0000;
        project.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];

        for (full_size, width, height, expected_shift) in [
            (true, 2560usize, 1440usize, 40isize),
            (false, 1280, 720, 20),
        ] {
            let path = assets.0.join(format!("{full_size}.png"));
            render_preview_frame_mode(&project, 0, &path, StillOptions {
                full_size, preserve_alpha: false, usage: RenderUsage::Paused,
            }).unwrap();
            let frame = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
                .output().unwrap();
            assert!(frame.status.success(), "{}", String::from_utf8_lossy(&frame.stderr));
            let mut red_right = None;
            let mut blue_right = None;
            for (index, pixel) in frame.stdout.chunks_exact(3).enumerate() {
                let (x, y) = (index % width, index / width);
                if y >= height { break; }
                if pixel[0] > 180 && pixel[1] < 40 && pixel[2] < 40 {
                    red_right = Some(red_right.map_or(x, |right: usize| right.max(x)));
                } else if pixel[2] > 180 && pixel[0] < 40 && pixel[1] < 40 {
                    blue_right = Some(blue_right.map_or(x, |right: usize| right.max(x)));
                }
            }
            let shift = blue_right.unwrap() as isize - red_right.unwrap() as isize;
            assert!((shift - expected_shift).abs() <= 3, "{width}px preview shadow shift was {shift}px");
        }
    }

    #[test]
    fn caption_double_border_and_offset_shadow_follow_plain_and_rich_ink() {
        use crate::document::{TextDecoration, TextDropShadow, TextOuterOutline};
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("caption-layers.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 192;
        project.height = 128;
        project.background_argb = 0xff00_0000;
        let mut clip = crate::document::clip(1, "口", 0, 2, ClipKind::Text);
        clip.text_style = Some(TextStyle {
            font_size: 64, fill: 0xffffff, outline: 0xff0000, outline_width: 5,
            outer_outline: Some(TextOuterOutline { color_argb: 0xff00_ff00, width: 6 }),
            drop_shadow: Some(TextDropShadow { color_argb: 0x9900_00ff, x: -22, y: 6, blur: 2 }),
            ..Default::default()
        });
        project.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
        for rich in [false, true] {
            if rich {
                project.tracks[0].clips[0].decorations.push(TextDecoration {
                    start: 0, length: 1, foreground: Some(0xffff_ff00), ..Default::default()
                });
            }
            let png = assets.0.join(format!("{rich}.png"));
            let movie = assets.0.join(format!("{rich}.mp4"));
            render_preview_frame(&project, 0, &png, false).unwrap();
            export_project(&project, &movie, ExportSettings { video_bitrate_kbps: 2000, audio_bitrate_kbps: 64 }).unwrap();
            for input in [png, movie] {
                let frame = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&input)
                    .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
                assert!(frame.status.success(), "{}", String::from_utf8_lossy(&frame.stderr));
                let mut pixels = frame.stdout.chunks_exact(3);
                assert!(pixels.clone().any(|p| p[0] > 200 && p[1] > 200 && if rich { p[2] < 60 } else { p[2] > 200 }), "{input:?}: fill");
                let left = |channel: usize, min, max| pixels.clone().enumerate()
                    .filter(|(_, p)| (min..=max).contains(&p[channel]) && p[(channel + 1) % 3] < 45 && p[(channel + 2) % 3] < 45)
                    .map(|(i, _)| i % 192).min().unwrap_or_else(|| panic!("{input:?}: missing channel {channel}"));
                let (inner, outer, shadow) = (left(0, 190, 255), left(1, 190, 255), left(2, 120, 175));
                assert!((3..=9).contains(&(inner - outer)) && (16..=26).contains(&(outer - shadow)), "{input:?}: {inner}, {outer}, {shadow}");
                assert!(pixels.next().unwrap().iter().all(|v| *v < 10));
            }
        }
    }

    #[test]
    fn stacked_outline_and_shadow_effects_color_separate_regions_in_preview_and_export() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-decorations.mp4")).unwrap();
        let mut clip = crate::document::clip(1, "█", 0, 2, ClipKind::Text);
        clip.text_style = Some(TextStyle { font_size: 36, fill: 0xff0000, outline_width: 0, ..TextStyle::default() });
        clip.effects = vec![
            ClipEffect::Outline { thickness: 6., opacity: 100., x: 0., y: 0., color_argb: 0xff00_ff00, outline_only: false },
            ClipEffect::Bloom { strength: 10., threshold: 20., blur: 3., fixed_size: false,
                colorize: true, color_argb: 0xffff_9900 },
            ClipEffect::Shadow { x: 16., y: 0., opacity: 100., blur: 0., color_argb: 0xff00_00ff },
        ];
        let mut project = Project::sample();
        project.width = 160;
        project.height = 96;
        project.background_argb = 0xff00_0000;
        project.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
        let preview = assets.0.join("preview.png");
        render_preview_frame(&project, 0, &preview, false).unwrap();
        let output = assets.0.join("decorated.mp4");
        export_project(&project, &output, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
        for input in [preview, output] {
            let frame = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&input)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
            assert!(frame.status.success(), "{}", String::from_utf8_lossy(&frame.stderr));
            assert!(frame.stdout[..3].iter().all(|&v| v < 8), "effect replaced the scene background");
            for channel in 0..3 {
                assert!(frame.stdout.chunks_exact(3).any(|p| p[channel] > 190
                    && p[(channel + 1) % 3] < 60 && p[(channel + 2) % 3] < 60), "{input:?}: missing channel {channel}");
            }
        }
    }

    #[test]
    fn text_effects_invert_only_glyphs_with_effect_opacity_in_preview_and_export() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-text-effects.mp4")).unwrap();
        let mut clip = image(1, 0, 2, Path::new(""));
        clip.kind = ClipKind::Text;
        clip.name = "█".into();
        clip.source = None;
        clip.text_style = Some(TextStyle { font_size: 40, fill: 0xff0000, outline_width: 0, ..TextStyle::default() });
        clip.opacity = 10.0;
        clip.effects = vec![ClipEffect::Invert, ClipEffect::Opacity { percent: 50., absolute: true }];
        let mut project = Project::sample();
        project.width = 128;
        project.height = 128;
        project.background_argb = 0xff00_0000;
        project.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];
        let preview = assets.0.join("preview.png");
        render_preview_frame(&project, 0, &preview, false).unwrap();
        let output = assets.0.join("text.mp4");
        export_project(&project, &output, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
        for input in [preview, output] {
            let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(input)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
                .output().unwrap();
            assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
            assert!(decoded.stdout[..3].iter().all(|channel| *channel < 8));
            assert!(decoded.stdout.chunks_exact(3).any(|pixel| {
                pixel[0] < 20 && (105..=150).contains(&pixel[1]) && (105..=150).contains(&pixel[2])
            }), "expected cyan glyphs at half opacity");
        }
    }

    #[test]
    fn animated_depth_projects_crosses_and_returns_after_the_camera_plane() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-depth.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        let solid = |id, color: [u8; 3]| {
            let path = assets.0.join(format!("image{id}.ppm"));
            let mut data = b"P6\n64 64\n255\n".to_vec();
            data.extend(color.repeat(64 * 64));
            fs::write(&path, data).unwrap();
            image(id, 0, 5, &path)
        };
        let mut red = solid(1, [255,0,0]);
        red.scale = 50.;
        red.z_keyframes = [-500., 0., 500., 1000., 250.].into_iter().enumerate()
            .map(|(frame,value)| svvm_core::animation::Keyframe { frame: frame as u64, value, interpolation: Default::default() }).collect();
        let mut blue = solid(2, [0,0,255]);
        blue.scale = 12.;
        project.tracks = vec![test_track(1, TrackKind::Video, vec![red]), test_track(2, TrackKind::Video, vec![blue])];
        let decode = |path: &Path| {
            let out = Command::new("ffmpeg").args(["-v","error","-i"]).arg(path)
                .args(["-f","rawvideo","-pix_fmt","rgb24","pipe:1"]).output().unwrap();
            assert!(out.status.success());
            out.stdout
        };
        let path = assets.0.join("output.mp4");
        for ordered in [false, true] {
            project.tracks[0].clips[0].depth.ordered = ordered;
            export_project(&project, &path, ExportSettings {video_bitrate_kbps: 2000, audio_bitrate_kbps: 64}).unwrap();
            let movie = decode(&path);
            assert_eq!(movie.len(), 5*64*64*3);
            for (i, data) in movie.chunks_exact(64*64*3).enumerate() {
                let still = assets.0.join("frame.png");
                render_preview_frame(&project, i as u64, &still, false).unwrap();
                for pixels in [data, &decode(&still)] {
                    let red_at = |x: usize| pixels[3*(32*64+x)] > 180;
                    assert_eq!(red_at(32), ordered && matches!(i, 2|4), "center {ordered} {i}");
                    assert_eq!(red_at(18), matches!(i, 1|2|4), "near {ordered} {i}");
                    assert_eq!(red_at(5), i == 2, "edge {ordered} {i}");
                }
            }
        }
    }

    #[test]
    fn depth_sort_respects_disabled_ordering_ties_and_front_group() {
        let mut clips: Vec<_> = [(1, 20., true, false), (2, -0., true, false), (3, -50., false, false),
            (4, -10., true, false), (5, -100., true, true)].into_iter().map(|(id, z, ordered, top)| Clip { portrait: None, depth: crate::document::ClipDepth { z, ordered },
            always_on_top: top,
            ..crate::document::clip(id, "layer", 0, 1, ClipKind::Text) }).collect();
        clips.sort_by(draw_order);
        assert_eq!(clips.iter().map(|c| c.id).collect::<Vec<_>>(), [4, 2, 3, 1, 5]);
    }

    #[test]
    fn normal_text_follows_layer_order_and_top_flag_switches_it_in_both_renderers() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-layer-order.png")).unwrap();
        let source = assets.0.join("red.ppm");
        let mut picture = b"P6\n64 64\n255\n".to_vec();
        picture.extend([255, 0, 0].repeat(64 * 64));
        fs::write(&source, picture).unwrap();
        let mut text = image(1, 0, 2, Path::new(""));
        text.kind = ClipKind::Text;
        text.source = None;
        text.name = "M".into();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.tracks = vec![test_track(1, TrackKind::Text, vec![text]),
            test_track(2, TrackKind::Video, vec![image(2, 0, 2, &source)])];
        let settings = ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 };
        for top in [false, true] {
            project.tracks[0].clips[0].always_on_top = top;
            let png = assets.0.join("frame.png");
            let mp4 = assets.0.join("frame.mp4");
            render_preview_frame(&project, 0, &png, false).unwrap();
            export_project(&project, &mp4, settings).unwrap();
            for path in [png, mp4] {
                let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                    .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
                    .output().unwrap();
                assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
                assert!(decoded.stdout[0] > 220, "background is not red");
                assert_eq!(decoded.stdout.chunks_exact(3).any(|rgb| rgb.iter().all(|&channel| channel > 210)), top);
            }
        }
    }

    #[test]
    fn overlapping_visual_fades_scale_caption_coverage_once() {
        let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-faded-caption.png")).unwrap();
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.background_argb = 0;
        project.frame_rate_num = 10;
        let mut clip = image(1, 2, 12, Path::new(""));
        clip.kind = ClipKind::Text;
        clip.source = None;
        clip.name = "T".into();
        clip.opacity = 80.0;
        clip.fade = crate::document::ClipFade { in_seconds: 0.8, out_seconds: 1.2 };
        project.tracks = vec![test_track(1, TrackKind::Text, vec![clip])];

        for angle in [0.0, 90.0] {
            project.tracks[0].clips[0].rotation = angle;
            let path = assets.0.join(format!("{angle}.png"));
            render_preview_frame_mode(&project, 6, &path, StillOptions {
                full_size: true, preserve_alpha: true, usage: RenderUsage::Paused,
            }).unwrap();
            let raw = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
                .output().unwrap();
            assert!(raw.status.success(), "{}", String::from_utf8_lossy(&raw.stderr));
            let peak = raw.stdout.chunks_exact(4).map(|pixel| pixel[3]).max().unwrap();
            assert!(peak.abs_diff(102) <= 3, "{angle}°: {peak}");
        }
    }

    #[test]
    fn vertical_positions_render_downward_in_preview_and_export() {
        let directory = temporary_assets_path(&std::env::temp_dir().join("svvm-position-y-test.mp4"));
        fs::create_dir(&directory).unwrap();
        let _cleanup = TemporaryAssets(directory.clone());
        let source = directory.join("red.png");
        let generated = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=red:s=32x32", "-frames:v", "1"])
            .arg(&source)
            .output()
            .unwrap();
        assert!(generated.status.success(), "{}", String::from_utf8_lossy(&generated.stderr));

        let mut media = image(1, 0, 10, &source);
        media.position_y_keyframes = vec![
            svvm_core::animation::Keyframe { frame: 0, value: -16.0, interpolation: svvm_core::animation::InterpolationMode::Linear },
            svvm_core::animation::Keyframe { frame: 8, value: 16.0, interpolation: svvm_core::animation::InterpolationMode::Linear },
        ];
        let mut text = image(2, 0, 10, Path::new(""));
        text.kind = ClipKind::Text;
        text.name = "T".into();
        text.source = None;
        text.position_y = 20.0;
        text.text_style = Some(TextStyle {
            font_family: String::new(),
            font_size: 18,
            fill: 0x00FF00,
            fill_alpha: u8::MAX,
            outline: 0,
            outline_width: 0,
            shadow: None,
            border_join: Default::default(),
            line_spacing: 0,
            alignment: TextAlign::Center,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            wrap_width: 0,
            vertical_alignment: Default::default(),
            ..Default::default()
        });
        let mut project = Project::sample();
        project.width = 64;
        project.height = 64;
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.background_argb = 0xFF00_0000;
        project.tracks = vec![
            test_track(1, TrackKind::Video, vec![media]),
            test_track(2, TrackKind::Text, vec![text]),
        ];
        let output = directory.join("output.mp4");
        export_project(
            &project,
            &output,
            ExportSettings { video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32 },
        ).unwrap();

        for (frame, upper_red, lower_red) in [(0, true, false), (8, false, true)] {
            let preview = directory.join(format!("preview-{frame}.png"));
            render_preview_frame(&project, frame, &preview, false).unwrap();
            for (input, selected_frame) in [(&preview, 0), (&output, frame)] {
                let decoded = Command::new("ffmpeg")
                    .args(["-hide_banner", "-loglevel", "error", "-i"])
                    .arg(input)
                    .args(["-vf", &format!("select=eq(n\\,{selected_frame})"), "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
                    .output()
                    .unwrap();
                assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
                let pixel = |x: usize, y: usize| &decoded.stdout[(y * 64 + x) * 3..][..3];
                assert_eq!(pixel(32, 8)[0] > 150, upper_red, "frame {frame}, top");
                assert_eq!(pixel(32, 56)[0] > 150, lower_red, "frame {frame}, bottom");
                assert!(
                    (32..64).any(|y| (0..64).any(|x| {
                        let [red, green, _] = <[u8; 3]>::try_from(pixel(x, y)).unwrap();
                        green > 120 && green.saturating_sub(red) > 30
                    })),
                    "text should render below center in frame {frame}"
                );
                assert!(
                    (0..32).all(|y| (0..64).all(|x| pixel(x, y)[1] < 100)),
                    "text should not render above center in frame {frame}"
                );
            }
        }
    }
}

fn rotation_filter(degrees: impl std::fmt::Display, animated: bool) -> String {
    let angle = format!("(({degrees})*PI/180)");
    if animated {
        // FFmpeg fixes the output dimensions at graph initialization.
        format!(",rotate=a='{angle}':ow='ceil(hypot(iw,ih))':oh='ow':c=none")
    } else {
        format!(",rotate=a='{angle}':ow='ceil(rotw({angle}))':oh='ceil(roth({angle}))':c=none")
    }
}

pub(crate) fn value_expression(
    clip: &crate::document::Clip,
    property: TransformProperty,
    project: &Project,
    time: &str,
) -> String {
    let keyframes = clip.keyframes(property);
    if keyframes.is_empty() {
        return format!("{:.6}", clip.value_at(property, clip.start_frame));
    }
    keyframes_expression(keyframes, time, project)
}

pub(crate) fn keyframes_expression(
    keyframes: &[svvm_core::animation::Keyframe],
    time: &str,
    project: &Project,
) -> String {
    let frame = format!("round(({time})*{}/{})", project.frame_rate_num, project.frame_rate_den);
    keyframes_expression_at_frame(keyframes, &frame)
}

pub(crate) fn keyframes_expression_at_frame(keyframes: &[svvm_core::animation::Keyframe], frame: &str) -> String {
    if let Some(curve) = keyframes[0].interpolation.global_curve() {
        let first = keyframes[0];
        let last = keyframes[keyframes.len() - 1];
        let progress = format!("(({frame}-{})/{})", first.frame, last.frame - first.frame);
        let rate = transition_ease(curve, &progress);
        let value = clamped_spline_expression(keyframes);
        return format!("if(lte({frame},{}),{},if(gte({frame},{}),{},(st(5,{rate});{value})))",
            first.frame, first.value, last.frame, last.value);
    }
    if let Some(segments) = svvm_core::animation::interpolation_bezier_segments(keyframes) {
        return interpolation_bezier_expression(keyframes, segments, frame);
    }
    // FFmpeg limits expression nesting. A balanced tree keeps dense curves
    // logarithmic in depth without losing the neighbors needed by splines.
    fn branch(keyframes: &[svvm_core::animation::Keyframe], frame: &str, i: usize, end: usize) -> String {
        if end - i > 1 {
            let mid = i + (end - i) / 2;
            let left = branch(keyframes, frame, i, mid);
            let right = branch(keyframes, frame, mid, end);
            return format!("if(lt({frame},{}),{left},{right})", keyframes[mid].frame);
        }
        let left = keyframes[i];
        let Some(&right) = keyframes.get(i + 1) else { return format!("{:.6}", left.value); };
        let progress = format!("(({frame}-{})/{})", left.frame, right.frame - left.frame);
        let progress = match left.interpolation {
            svvm_core::animation::InterpolationMode::Linear
            | svvm_core::animation::InterpolationMode::Velocity
            | svvm_core::animation::InterpolationMode::GlobalEasing(_)
            | svvm_core::animation::InterpolationMode::InterpolationBezier { .. } => progress,
            svvm_core::animation::InterpolationMode::Repeat(period) => {
                let offset = format!("({frame}-{})", left.frame);
                if period == 0.0 {
                    format!("eq(mod({offset},2),0)")
                } else {
                    format!("((1-cos(2*PI*mod({offset},{period})/{period}))/2)")
                }
            }
            svvm_core::animation::InterpolationMode::Random(period, seed) => {
                random_expression(&format!("({frame}-{})", left.frame), period, seed)
            }
            svvm_core::animation::InterpolationMode::Spline | svvm_core::animation::InterpolationMode::Acceleration => {
                use svvm_core::animation::InterpolationMode::*;
                let progress = match left.interpolation.spline_timing(i, keyframes.len()) {
                    SineInOut => format!("((1-cos(PI*{progress}))/2)"),
                    SineIn => format!("(1-cos(PI/2*{progress}))"),
                    SineOut => format!("sin(PI/2*{progress})"),
                    _ => progress,
                };
                let [a, b, c, d] = svvm_core::animation::spline_coefficients(keyframes, i);
                let mut value = format!("({a}+{progress}*({b}+{progress}*({c}+{progress}*{d})))");
                if i == 0 { value.push_str(&format!("/(1+0.5*{progress}*(1-{progress})^2)")); }
                return value;
            }
            svvm_core::animation::InterpolationMode::Bezier(handles) => bezier_expression(&progress, handles),
            svvm_core::animation::InterpolationMode::Step => "0".into(),
            svvm_core::animation::InterpolationMode::Smoothstep => format!("({progress}*{progress}*(3-2*{progress}))"),
            svvm_core::animation::InterpolationMode::SineIn => format!("(1-cos(PI/2*{progress}))"),
            svvm_core::animation::InterpolationMode::SineOut => format!("sin(PI/2*{progress})"),
            svvm_core::animation::InterpolationMode::SineInOut =>
                format!("((1-cos(PI*{progress}))/2)"),
            svvm_core::animation::InterpolationMode::Power(degree, direction) => {
                use svvm_core::animation::FadeMode::*;
                let n = degree as i32;
                match direction {
                    In => format!("pow({progress},{n})"),
                    Out => format!("(1-pow(1-{progress},{n}))"),
                    InOut => format!("if(lt({progress},0.5),pow(2*{progress},{n})/2,1-pow(2-2*{progress},{n})/2)"),
                    OutIn => format!("(0.5+sgn(2*{progress}-1)*pow(abs(2*{progress}-1),{n})/2)"),
                }
            }
            svvm_core::animation::InterpolationMode::SineOutIn =>
                format!("if(lt({progress},0.5),sin(PI*{progress})/2,1-sin(PI*{progress})/2)"),
            svvm_core::animation::InterpolationMode::Circ(mode) =>
                easing_expression(&progress, crate::document::FadeEasing::Circ, mode),
            svvm_core::animation::InterpolationMode::Expo(mode) =>
                easing_expression(&progress, crate::document::FadeEasing::Expo, mode),
            svvm_core::animation::InterpolationMode::Back(mode) =>
                easing_expression(&progress, crate::document::FadeEasing::Back, mode),
            svvm_core::animation::InterpolationMode::Elastic(mode) =>
                easing_expression(&progress, crate::document::FadeEasing::Elastic, mode),
            svvm_core::animation::InterpolationMode::Bounce(mode) =>
                easing_expression(&progress, crate::document::FadeEasing::Bounce, mode),
            svvm_core::animation::InterpolationMode::Jump(mode) => crate::audio::jump_curve(&progress, mode),
        };

        format!("({:.6}+({:.6}-{:.6})*{progress})", left.value, right.value, left.value)
    }
    let expression = branch(keyframes, frame, 0, keyframes.len());
    let first = keyframes[0];
    format!(
        "if(lt({frame},{:.0}),{:.6},{expression})",
        first.frame,
        first.value
    )
}


fn interpolation_bezier_expression(
    keys: &[svvm_core::animation::Keyframe],
    segments: &[svvm_core::animation::Keyframe],
    frame: &str,
) -> String {
    use svvm_core::animation::InterpolationMode::InterpolationBezier;
    let first = keys[0].frame;
    let last = keys.last().unwrap().frame;
    let progress = format!("(({frame}-{first:.0})/({last:.0}-{first:.0}))");
    let mut expression = String::new();
    for (index, key) in segments.iter().enumerate().rev() {
        let InterpolationBezier { x, y, controls } = key.interpolation else { unreachable!() };
        let (start_x, start_y) = if index == 0 {
            (0., 0.)
        } else {
            let InterpolationBezier { x, y, .. } = segments[index - 1].interpolation else { unreachable!() };
            (x, y)
        };
        let ([ax, bx, cx], y_coefficients) =
            svvm_core::animation::interpolation_bezier_polynomial([start_x, start_y], [x, y], controls);
        let x_at = format!("((({ax:.9}*ld(1)+{bx:.9})*ld(1)+{cx:.9})*ld(1))");
        let dx = format!("((3*{ax:.9}*ld(1)+2*{bx:.9})*ld(1)+{cx:.9})");
        let [y0, y1, y2, y3] = y_coefficients;
        let y_at = format!(
            "((1-ld(1))^3*{y0:.9}+3*(1-ld(1))^2*ld(1)*{y1:.9}+3*(1-ld(1))*ld(1)^2*{y2:.9}+ld(1)^3*{y3:.9})"
        );
        let solve = (0..5).map(|_| format!(
            "st(1,if(lt(abs({x_at}-(ld(0)-{start_x:.9})),0.000001)+lt(abs({dx}),0.000001),ld(1),clip(ld(1)-({x_at}-(ld(0)-{start_x:.9}))/{dx},0,1)));"
        )).collect::<String>();
        let value = clamped_spline_expression(keys);
        let segment = format!(
            "(st(1,clip((ld(0)-{start_x:.9})/{:.9},0,1));{solve}st(5,{y_at});{value})",
            x - start_x,
        );
        let condition = format!("lt(ld(0),{x:.9})");
        expression = if expression.is_empty() { segment }
            else { format!("if({condition},{segment},{expression})") };
    }
    format!(
        "if(lte({frame},{first:.0}),{:.6},if(gte({frame},{last:.0}),{:.6},(st(0,{progress});{expression})))",
        keys.first().unwrap().value,
        keys.last().unwrap().value,
    )
}

fn clamped_spline_expression(keys: &[svvm_core::animation::Keyframe]) -> String {
    fn branch(keys: &[svvm_core::animation::Keyframe], i: isize, end: isize) -> String {
        if end - i > 1 {
            let mid = i + (end - i) / 2;
            return format!("if(lt(ld(3),{mid}),{},{})", branch(keys, i, mid), branch(keys, mid, end));
        }
        let [a, b, c, d] = svvm_core::animation::clamped_spline_coefficients(keys, i);
        format!("({a:.9}+ld(4)*({b:.9}+ld(4)*({c:.9}+ld(4)*{d:.9})))")
    }
    let expression = branch(keys, -1, keys.len() as isize);
    format!(
        "(st(2,ld(5)*{});if(lte(ld(2),-1),{:.6},if(gte(ld(2),{}),{:.6},(st(3,floor(ld(2)));st(4,ld(2)-ld(3));{expression}))))",
        keys.len() - 1,
        keys[0].value,
        keys.len(),
        keys.last().unwrap().value,
    )
}

fn bezier_expression(progress: &str, [x1, y1, x2, y2]: [f32; 4]) -> String {
    fn x_error(t: &str, x: &str, x1: f32, x2: f32) -> String {
        format!(
            "(3*(1-{t})^2*{t}*{x1:.9}+3*(1-{t})*{t}^2*{x2:.9}+{t}^3-{x})"
        )
    }
    fn x_slope(t: &str, x1: f32, x2: f32) -> String {
        format!(
            "(3*(1-{t})^2*{x1:.9}+6*(1-{t})*{t}*({x2:.9}-{x1:.9})+3*{t}^2*(1-{x2:.9}))"
        )
    }

    let mut steps = vec![format!("st(0,{progress})"), format!("st(1,{progress})")];
    for _ in 0..5 {
        let error = x_error("ld(1)", "ld(0)", x1, x2);
        let slope = x_slope("ld(1)", x1, x2);
        steps.push(format!(
            "st(1,if(lt(abs({error}),0.000001),ld(1),clip(ld(1)-{error}/{slope},0,1)))"
        ));
    }
    steps.push(format!(
        "(3*(1-ld(1))^2*ld(1)*{y1:.9}+3*(1-ld(1))*ld(1)^2*{y2:.9}+ld(1)^3)"
    ));
    format!("({})", steps.join(";"))
}

fn random_expression(offset: &str, period: f64, seed: u32) -> String {
    fn noise(index: &str, seed: u32) -> String {
        let value = format!("sin((({index})+{seed})*12.9898)*43758.5453");
        format!("(({value})-floor({value}))")
    }
    if period == 0.0 {
        return noise(offset, seed);
    }
    let step = format!("floor(({offset})/{period})");
    let t = format!("mod(({offset})/{period},1)");
    let points = (-1..=2)
        .map(|delta| noise(&format!("({step}{delta:+})"), seed))
        .collect::<Vec<_>>();
    let [p0, p1, p2, p3] = points.as_slice() else { unreachable!() };
    format!(
        "(st(0,{p0});st(1,{p1});st(2,{p2});st(3,{p3});st(4,{t});0.5*(2*ld(1)+(-ld(0)+ld(2))*ld(4)+(2*ld(0)-5*ld(1)+4*ld(2)-ld(3))*ld(4)^2+(-ld(0)+3*ld(1)-3*ld(2)+ld(3))*ld(4)^3))"
    )
}


fn easing_expression(
    progress: &str,
    easing: crate::document::FadeEasing,
    mode: svvm_core::animation::FadeMode,
) -> String {
    use svvm_core::animation::FadeMode::*;
    let input = match mode {
        In => progress.to_owned(),
        Out => format!("(1-{progress})"),
        InOut => format!("(2*min({progress},1-{progress}))"),
        OutIn => format!("abs(2*{progress}-1)"),
    };
    let curve = crate::audio::easing_shape(easing, &input);
    let curve = format!("if(gt({input},0)*lt({input},1),{curve},{input})");
    match mode {
        In => curve,
        Out => format!("(1-{curve})"),
        InOut => format!("(0.5+sgn({progress}-0.5)*(1-{curve})/2)"),
        OutIn => format!("(0.5+sgn({progress}-0.5)*{curve}/2)"),
    }
}

fn temporary_assets_path(output: &Path) -> PathBuf {
    let parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // macOS clocks tick in microseconds, so concurrent exports can share a timestamp.
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    parent.join(format!(
        ".dynamic-aero-render-{}-{nonce}-{sequence}",
        std::process::id()
    ))
}

pub(crate) fn escape_filter_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "\\\\")
        .replace(':', "\\:")
        .replace('\'', "\\'\\''")
        .replace(',', "\\,")
        .replace('[', "\\[")
        .replace(']', "\\]")
        .replace(';', "\\;")
}
