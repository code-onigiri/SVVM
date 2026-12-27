//! Scene graph evaluation independent of media decoding and rendering.
pub mod geometry;
pub mod group;

use crate::{
    camera::{CameraView, Projection, project},
    document::{Clip, ClipEffect, ClipKind, Project, TransformProperty},
    export_range::scene_frames,
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Matte {
    pub track_id: u64,
    pub offset: i32,
    pub invert: bool,
}

pub fn has_group_audio(project: &Project) -> bool {
    std::iter::once(project).chain(&project.additional_scenes).flat_map(|s| &s.tracks)
        .filter(|t| t.visible).flat_map(|t| &t.clips).any(|c| !c.hidden
            && matches!(c.layer_item, Some(crate::document::LayerItem::Group { .. }))
            && c.effects.iter().filter_map(ClipEffect::active).any(ClipEffect::is_audio))
}

// YMM resolves video and audio composite ownership independently.
pub fn audio_groups(project: &Project) -> Result<std::borrow::Cow<'_, Project>, String> {
    if !has_group_audio(project) { return Ok(std::borrow::Cow::Borrowed(project)); }
    let mut grouped = group::expand(project, true)?;
    // A visual tail is silence, not a shorter scene. Its duration also sets the
    // loop and reverse boundaries of references to this scene.
    preserve_audio_duration(project, &mut grouped)?;
    for (original, audio) in project.additional_scenes.iter().zip(&mut grouped.additional_scenes) {
        preserve_audio_duration(original, audio)?;
    }
    Ok(std::borrow::Cow::Owned(grouped))
}

fn preserve_audio_duration(original: &Project, audio: &mut Project) -> Result<(), String> {
    let end = crate::export_range::scene_frames(original);
    if crate::export_range::scene_frames(audio) < end {
        let ids = audio.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id);
        let id = match ids.clone().max().unwrap_or(0).checked_add(1) {
            Some(next) => next,
            None => {
                let used: std::collections::HashSet<_> = ids.collect();
                (1..).find(|id| !used.contains(id)).ok_or("No clip IDs left")?
            }
        };
        let mut tail = crate::document::clip(id, "", end - 1, 1, ClipKind::Audio);
        tail.hidden = true;
        audio.tracks[0].clips.push(tail);
    }
    Ok(())
}

pub fn project_clip(clip: &Clip, frame: u64, view: Option<&CameraView<'_>>) -> Option<Projection> {
    let depth = if view.is_none() && clip.z_keyframes.is_empty() { clip.depth } else { clip.depth_at(frame) };
    project(view, depth.z, || [
        clip.value_at(TransformProperty::PositionX, frame),
        clip.value_at(TransformProperty::PositionY, frame),
        clip.value_at(TransformProperty::Scale, frame),
    ])
}

pub fn apply_camera(project: &mut Project, frame: u64) {
    let Some(camera) = project.camera.take() else { return };
    let view = CameraView::new(&camera, frame, project.width);
    for (layer, track) in project.tracks.iter_mut().enumerate() {
        for clip in &mut track.clips {
            if clip.hidden || matches!(clip.kind, ClipKind::Audio)
                || frame < clip.start_frame || frame >= clip.start_frame.saturating_add(clip.duration_frames)
                || !view.targets(layer, clip.is_caption()) { continue; }
            let Some(Projection { x, y, scale, blur }) = project_clip(clip, frame, Some(&view)) else {
                clip.hidden = true;
                continue;
            };
            clip.scale = scale;
            clip.position_x = x;
            clip.position_y = y;
            clip.scale_keyframes.clear();
            clip.position_x_keyframes.clear();
            clip.position_y_keyframes.clear();
            clip.projected_z = clip.draw_z(frame);
            clip.depth.z = 0.;
            clip.z_keyframes.clear();
            if blur > 0. {
                clip.effects.push(ClipEffect::GaussianBlur { blur, hard_border: false });
            }
        }
    }
}

pub fn validate_mattes(scene: &Project) -> Result<(), String> {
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

pub fn has_references(scene: &Project) -> bool {
    scene.tracks.iter().filter(|track| track.visible)
        .flat_map(|track| &track.clips).any(|clip| !clip.hidden && (clip.scene_ref.is_some() || clip.transition.is_some() || clip.matte.is_some()))
}

/// Dependency-first order for a validated project and an existing root scene.
pub fn render_order(project: &Project, root: usize, range: Option<crate::export_range::FrameRange>) -> Vec<usize> {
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

pub struct SceneTiming {
    pub duration: u64,
    pub fps_num: u32,
    pub fps_den: u32,
    pub frames: u64,
}

impl SceneTiming {
    /// Trim a reference to the available child frames, retaining its original fade duration.
    /// Returns `None` if the child contributes no frames.
    pub fn trim(clip: &mut Clip, parent: &Project, child: &Project) -> Option<Self> {
        let frames = scene_frames(child);
        let numerator = u128::from(frames) * u128::from(child.frame_rate_den) * u128::from(parent.frame_rate_num);
        let denominator = u128::from(child.frame_rate_num) * u128::from(parent.frame_rate_den);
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
            return None;
        }
        let duration = clip.duration_frames;
        if !clip.playback.looped { clip.duration_frames = duration.min(available); }
        Some(Self { duration, fps_num: child.frame_rate_num, fps_den: child.frame_rate_den, frames })
    }
}

/// Sample a reference on a visible track, excluding inactive and exhausted frames.
pub fn resolve_reference(clip: &Clip, frame: u64, parent: &Project, child: &Project) -> Option<u64> {
    let local = frame.checked_sub(clip.start_frame)?;
    if clip.hidden || local >= clip.duration_frames { return None; }
    let sampled = crate::speed::scene_frame(clip, local, parent, child);
    (sampled < scene_frames(child)).then_some(sampled)
}

fn scale_frames(frames: u64, from_num: u32, from_den: u32, to_num: u32, to_den: u32) -> u64 {
    let numerator = u128::from(frames) * u128::from(from_den) * u128::from(to_num);
    let denominator = u128::from(from_num) * u128::from(to_den);
    (numerator / denominator).min(u128::from(u64::MAX)) as u64
}

pub fn unwrapped_frame(local: u64, offset: u64, from: &Project, to: &Project, playback: crate::document::ClipPlayback) -> u64 {
    if playback.percent.abs() == 100. {
        scale_frames(local.saturating_add(offset), from.frame_rate_num, from.frame_rate_den, to.frame_rate_num, to.frame_rate_den)
    } else {
        let source = offset as f64 + local as f64 * playback.rate();
        (source * f64::from(from.frame_rate_den) * f64::from(to.frame_rate_num)
            / (f64::from(from.frame_rate_num) * f64::from(to.frame_rate_den))) as u64
    }
}

pub fn reference_frame(local: u64, offset: u64, from: &Project, to: &Project, playback: crate::document::ClipPlayback) -> u64 {
    let end = scene_frames(to);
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

#[cfg(test)]
mod tests {
    use super::{Project, scale_frames};

    #[test]
    fn references_resolve_in_dependency_order_and_stop_at_the_child_end() {
        use crate::document::{clip, track, TrackKind};
        use super::{ClipKind, render_order, resolve_reference};
        let mut parent = Project { frame_rate_num: 24, frame_rate_den: 1, ..Project::sample() };
        let mut reference = clip(1, "child", 10, 40, ClipKind::Video);
        reference.scene_ref = Some(1);
        reference.source_start_frame = 4;
        parent.tracks = vec![track(1, "parent", TrackKind::Mixed, vec![reference])];
        let mut child = Project { frame_rate_num: 30, frame_rate_den: 1, ..Project::sample() };
        child.tracks = vec![track(1, "child", TrackKind::Mixed, vec![clip(2, "image", 0, 30, ClipKind::Image)])];
        parent.additional_scenes = vec![child];
        assert_eq!(render_order(&parent, 0, None), [1, 0]);
        let sample = |frame| resolve_reference(&parent.tracks[0].clips[0], frame, &parent, &parent.additional_scenes[0]);
        assert_eq!(sample(9), None);
        assert_eq!(sample(10), Some(5));
        assert_eq!(sample(29), Some(28));
        assert_eq!(sample(30), None);
    }

    #[test]
    fn camera_projection_samples_z_and_clips_at_the_camera_plane() {
        use super::project_clip;
        use crate::document::{ClipKind, clip};
        use crate::animation::{InterpolationMode, Keyframe};
        use crate::camera::{CameraSettings, CameraView};
        let mut item = clip(1, "image", 0, 12, ClipKind::Image);
        item.position_x = 12.;
        item.position_y = -8.;
        item.scale = 30.;
        item.z_keyframes = [0., 1_000.].into_iter().enumerate().map(|(i, value)| Keyframe {
            frame: i as u64 * 10, value, interpolation: InterpolationMode::Linear,
        }).collect();
        let camera = CameraSettings { position: [4., -2., 100.], focal_length: 800., ..Default::default() };
        let view = CameraView::new(&camera, 5, 1920);
        let projected = project_clip(&item, 5, Some(&view)).unwrap();
        assert_eq!((projected.x, projected.y, projected.scale), (16., -12., 60.));
        let untracked = project_clip(&item, 5, None).unwrap();
        assert_eq!((untracked.x, untracked.y, untracked.scale), (24., -16., 60.));
        item.z_keyframes.clear();
        item.depth.z = 899.;
        assert!(project_clip(&item, 5, Some(&view)).is_none());
        assert!(project_clip(&item, 5, None).is_some());
        item.depth.z = 1000.;
        assert!(project_clip(&item, 5, None).is_none());
    }

    #[test]
    fn camera_applies_perspective_and_depth_of_field() {
        use super::{apply_camera, ClipEffect, ClipKind};
        use crate::document::{clip, track, TrackKind};
        use crate::camera::CameraSettings;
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
        project.tracks[0].clips[0].depth_test = true;
        apply_camera(&mut project, 0);
        let clip = &project.tracks[0].clips[0];
        assert!((clip.scale - 111.11111).abs() < 0.01);
        assert_eq!(clip.draw_z(0), 100.);
        assert_eq!(clip.depth.projection(), Some(1.));
        assert!((clip.position_x - 0.).abs() < 0.01);
        assert!(matches!(clip.effects.last(), Some(ClipEffect::GaussianBlur { blur, .. }) if (*blur - 2.).abs() < 0.01));
    }
 
    #[test]
    fn camera_seek_is_deterministic_and_respects_target_layers_and_captions() {
        use super::{apply_camera, ClipKind};
        use crate::document::{clip, track, TrackKind};
        use crate::camera::CameraSettings;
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
}
