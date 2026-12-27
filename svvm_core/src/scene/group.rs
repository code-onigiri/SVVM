use std::borrow::Cow;

use crate::document::{Clip, ClipKind, LayerItem, Project};

pub fn prepare(project: &Project) -> Result<Cow<'_, Project>, String> {
    if has_composites(project) {
        let expanded = expand(project, false)?;
        expanded.validate()?;
        Ok(Cow::Owned(expanded))
    } else {
        Ok(Cow::Borrowed(project))
    }
}

#[derive(Clone, Copy)]
struct Composite<'a> {
    controller: &'a Clip,
    destination: usize,
    layer: usize,
    start: u64,
    end: u64,
    range: u32,
    group_only: bool,
    group_id: Option<u64>,
    composite: bool,
    audio_composite: bool,
    image_center: bool,
}

pub fn has_composites(project: &Project) -> bool {
    std::iter::once(project)
        .chain(&project.additional_scenes)
        .any(|scene| {
            scene
                .tracks
                .iter()
                .filter(|track| track.visible)
                .flat_map(|track| &track.clips)
                .any(|clip| {
                    !clip.hidden && matches!(&clip.layer_item, Some(LayerItem::Group { .. }))
                })
        })
}

fn layer_layout(source: &Project) -> Project {
    let mut layout = source.copy_layers(0);
    layout.tracks = source.tracks.iter().map(|track| crate::document::Track {
        name: track.name.clone(), clips: Vec::new(), ..*track
    }).collect();
    layout
}

fn audio_scene(source: &Project) -> Project {
    let mut scene = layer_layout(source);
    // Keep layer indices and control ranges even when a layer has no sound.
    for (track, original) in scene.tracks.iter_mut().zip(&source.tracks) {
        track.clips = original.clips.iter()
            .filter(|clip| matches!(clip.kind, ClipKind::Audio | ClipKind::Video)
                || matches!(clip.layer_item, Some(LayerItem::Group { .. })))
            .cloned()
            .map(|mut clip| {
                if let Some(LayerItem::Group { composite, audio_composite, .. }) = &mut clip.layer_item {
                    *composite = *audio_composite;
                    clip.effects.retain(crate::document::ClipEffect::is_audio);
                    clip.fade = Default::default();
                }
                clip
            }).collect();
    }
    scene
}

pub(super) fn expand(project: &Project, audio_only: bool) -> Result<Project, String> {
    let count = 1 + project.additional_scenes.len();
    let mut scenes = Vec::with_capacity(count);
    let mut generated = Vec::new();
    for original in std::iter::once(project).chain(&project.additional_scenes) {
        let audio = audio_only.then(|| audio_scene(original));
        let source = audio.as_ref().unwrap_or(original);
        let mut groups = composites(source);
        if groups.is_empty() {
            scenes.push(audio.unwrap_or_else(|| original.copy_layers(original.tracks.len())));
            continue;
        }
        // Original scene indices precede all generated children, including later siblings.
        let first_child = count + generated.len();
        let mut child_count = 0;
        for group in groups.iter_mut().filter(|g| g.composite) {
            child_count += 1;
            group.destination = child_count;
        }
        let mut destinations = Vec::with_capacity(1 + child_count);
        destinations.push(layer_layout(source));
        if child_count != 0 {
            let child = empty_scene(&destinations[0]);
            destinations.resize(1 + child_count, child);
        }
        route(source, &groups, first_child, &mut destinations)?;
        for group in groups.iter().rev().filter(|g| g.composite && g.image_center) {
            let (ancestors, children) = destinations.split_at_mut(group.destination);
            for clip in ancestors
                .iter_mut()
                .flat_map(|s| &mut s.tracks)
                .flat_map(|t| &mut t.clips)
                .filter(|clip| clip.scene_ref == Some(first_child + group.destination - 1))
            {
                center_composite(clip, &children[0]);
            }
        }
        let mut destinations = destinations.into_iter();
        scenes.push(destinations.next().unwrap());
        generated.extend(destinations);
    }
    let mut project = scenes.remove(0);
    scenes.append(&mut generated);
    project.additional_scenes = scenes;
    Ok(project)
}

fn composites(project: &Project) -> Vec<Composite<'_>> {
    project
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| track.visible)
        .flat_map(|(layer, track)| {
            track.clips.iter().filter_map(move |clip| {
                if clip.hidden {
                    return None;
                }
                let Some(LayerItem::Group {
                    range,
                    group_only,
                    composite,
                    audio_composite,
                    center,
                }) = &clip.layer_item
                else {
                    return None;
                };
                Some(Composite {
                    controller: clip,
                    destination: 0,
                    layer,
                    start: clip.start_frame,
                    end: clip.start_frame.saturating_add(clip.duration_frames),
                    range: *range,
                    group_only: *group_only,
                    group_id: clip.group_id,
                    composite: *composite,
                    audio_composite: *audio_composite,
                    image_center: center == "ImageCenter",
                })
            })
        })
        .collect()
}

fn empty_scene(source: &Project) -> Project {
    // Generated render targets need the empty layer layout, not a copy of
    // the editor state or the parent camera for every composite.
    Project {
        tracks: source.tracks.clone(),
        title: source.title.clone(),
        additional_scenes: Vec::new(),
        camera: None,
        voice_characters: Default::default(),
        pronunciation: Default::default(),
        layout_xml: None,
        tool_states: None,
        characters: None,
        collapsed_groups: Vec::new(),
        background_argb: source.background_argb & 0x00ff_ffff,
        scale: 100.,
        opacity: 100.,
        rotation: 0.,
        position_x: 0.,
        position_y: 0.,
        ..*source
    }
}

// A flattened scene is transformed about its screen center. For ImageCenter,
// add (I - transform) * pivot to keep the member bounds centered during zoom/rotation.
fn center_composite(clip: &mut Clip, child: &Project) {
    use crate::document::TransformProperty::*;
    use crate::animation::{InterpolationMode, Keyframe};
    if clip.scale == 100.
        && clip.rotation == 0.
        && !clip.flip_horizontal
        && clip.scale_keyframes.is_empty()
        && clip.rotation_keyframes.is_empty()
    {
        return;
    }
    let members = child
        .tracks
        .iter()
        .filter(|t| t.visible)
        .flat_map(|t| &t.clips)
        .filter(|c| !c.hidden && !matches!(c.kind, ClipKind::Audio))
        .collect::<Vec<_>>();
    if members.is_empty() {
        return;
    }
    let start = clip.start_frame;
    let end = start + clip.duration_frames;
    let mut frames = std::collections::BTreeSet::from([start, end]);
    frames.extend(clip.animation_frames().filter(|f| start < *f && *f < end));
    for member in &members {
        let stop = member.start_frame + member.duration_frames;
        frames.extend(member.animation_frames().filter(|f| start < *f && *f < end));
        for boundary in [member.start_frame, stop] {
            if start < boundary && boundary < end {
                frames.extend([boundary - 1, boundary]);
            }
        }
    }
    let mut x_keys = Vec::new();
    let mut y_keys = Vec::new();
    for frame in frames {
        let at = frame.min(end - 1);
        let mut bounds = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for member in members
            .iter()
            .filter(|c| c.start_frame <= at && at < c.start_frame + c.duration_frames)
        {
            let Some(projection) = member.depth_at(frame).projection() else { continue };
            let x = member.value_at(PositionX, frame) * projection;
            let y = member.value_at(PositionY, frame) * projection;
            // ponytail: use anchor bounds for text/media until their post-effect output bounds are available.
            let (w, h) = member
                .geometry_at(frame)
                .map_or((0., 0.), |s| super::geometry::shape_size(member, s, child, frame));
            let scale = member.value_at(Scale, frame) * projection / 200.;
            let (sin, cos) = member.value_at(Rotation, frame).to_radians().sin_cos();
            let dx = (w * cos.abs() + h * sin.abs()) * scale;
            let dy = (h * cos.abs() + w * sin.abs()) * scale;
            bounds = [
                bounds[0].min(x - dx),
                bounds[1].min(y - dy),
                bounds[2].max(x + dx),
                bounds[3].max(y + dy),
            ];
        }
        if !bounds[0].is_finite() {
            continue;
        }
        let x = (bounds[0] + bounds[2]) * 0.5;
        let y = (bounds[1] + bounds[3]) * 0.5;
        let scale = clip.value_at(Scale, frame) / 100.;
        let (sin, cos) = clip.value_at(Rotation, frame).to_radians().sin_cos();
        let flipped = if clip.flip_horizontal { -x } else { x };
        let key = |value| Keyframe {
            frame,
            value,
            interpolation: InterpolationMode::Linear,
        };
        x_keys.push(key(
            clip.value_at(PositionX, frame) + x - scale * (flipped * cos - y * sin)
        ));
        y_keys.push(key(
            clip.value_at(PositionY, frame) + y - scale * (flipped * sin + y * cos)
        ));
    }
    if !x_keys.is_empty() {
        clip.position_x_keyframes = x_keys;
        clip.position_y_keyframes = y_keys;
    }
}

fn route(
    source: &Project,
    groups: &[Composite<'_>],
    first_child: usize,
    destinations: &mut [Project],
) -> Result<(), String> {
    let mut next_id = source
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .map(|clip| clip.id)
        .max()
        .unwrap_or(0);
    let mut ids = vec![std::collections::HashSet::new(); destinations.len()];
    // composites() visits the same tracks and clips in order.
    let mut controllers = groups.iter().peekable();
    for (layer, track) in source.tracks.iter().enumerate() {
        for clip in &track.clips {
            let mut converted;
            let clip = if let Some(group) = controllers.next_if(|g| std::ptr::eq(g.controller, clip)) {
                if !group.composite { continue; }
                converted = clip.clone();
                converted.layer_item = None;
                converted.kind = ClipKind::Video;
                converted.source = None;
                converted.scene_ref = Some(first_child + group.destination - 1);
                converted.source_start_frame = group.start;
                if !group.audio_composite {
                    converted.effects.retain(|effect| !effect.is_audio());
                }
                &converted
            } else { clip };
            let end = clip
                .start_frame
                .checked_add(clip.duration_frames)
                .ok_or_else(|| format!("Clip {} exceeds the timeline range", clip.id))?;
            // Walk from the closest layer outwards so a group can itself extend an ancestor's range.
            let covers = |group: &Composite, at: usize, id: Option<u64>| {
                group.layer < at
                    && at <= group.layer.saturating_add(group.range as usize)
                    && (!group.group_only || group.group_id.is_some() && group.group_id == id)
            };
            let mut parents: Vec<&Composite> = Vec::new();
            if track.visible && !clip.hidden {
                for group in groups
                    .iter()
                    .rev()
                    .filter(|g| g.layer < layer && g.start < end && g.end > clip.start_frame)
                {
                    if covers(group, layer, clip.group_id)
                        || parents.iter().any(|p| covers(group, p.layer, p.group_id))
                    {
                        parents.push(group);
                    }
                }
            }
            if parents.is_empty() {
                // An unsplit clip keeps its unique source ID. Split IDs start above the maximum.
                destinations[0].tracks[layer].clips.push(clip.clone());
                continue;
            }
            let mut boundaries = vec![clip.start_frame, end];
            for group in &parents {
                if clip.start_frame < group.start && group.start < end {
                    boundaries.push(group.start);
                }
                if clip.start_frame < group.end && group.end < end {
                    boundaries.push(group.end);
                }
            }
            boundaries.sort_unstable();
            boundaries.dedup();
            for pair in boundaries.windows(2) {
                let (start, stop) = (pair[0], pair[1]);
                let mut active: Vec<&Composite> = Vec::new();
                for &group in &parents {
                    if group.start <= start
                        && start < group.end
                        && (covers(group, layer, clip.group_id)
                            || !group.composite && active.iter().any(|p| covers(group, p.layer, p.group_id)))
                        && (group.composite || !parents.iter().any(|parent| parent.composite
                            && parent.start <= start && start < parent.end
                            && parent.layer < group.layer && covers(parent, group.layer, group.group_id)
                            && !covers(parent, layer, clip.group_id)))
                    {
                        active.push(group);
                    }
                }
                let owner = active.iter().find(|group| group.composite);
                let controls = active.iter().take_while(|group| !group.composite);
                let destination = owner.map_or(0, |group| group.destination);
                let mut part = clip.clone();
                if start != clip.start_frame || stop != end {
                    trim_part(&mut part, clip, start, stop, source)?;
                }
                for control in controls {
                    apply_control(&mut part, control.controller, start);
                }
                if !ids[destination].insert(part.id) {
                    next_id = next_id.checked_add(1).ok_or("Clip ID range is exhausted")?;
                    while ids[destination].contains(&next_id) {
                        next_id = next_id.checked_add(1).ok_or("Clip ID range is exhausted")?;
                    }
                    part.id = next_id;
                    ids[destination].insert(part.id);
                }
                destinations[destination].tracks[layer].clips.push(part);
            }
        }
    }
    for scene in destinations {
        for track in &mut scene.tracks {
            track.clips.sort_by_key(|clip| (clip.start_frame, clip.id));
        }
    }
    Ok(())
}

fn trim_part(
    part: &mut Clip,
    original: &Clip,
    start: u64,
    end: u64,
    scene: &Project,
) -> Result<(), String> {
    use crate::document::TransformProperty;
    use crate::animation::{InterpolationMode, Keyframe};
    part.start_frame = start;
    part.duration_frames = end - start;
    if start != original.start_frame
        && (matches!(part.kind, ClipKind::Audio | ClipKind::Video) || part.scene_ref.is_some())
    {
        let offset = if crate::speed::animated(original) {
            crate::speed::advance(original, part, (start - original.start_frame) as f64);
            0.
        } else { (start - original.start_frame) as f64 * part.playback.rate() };
        let offset = offset.round().max(0.0);
        if !offset.is_finite() || offset >= u64::MAX as f64 {
            return Err(format!(
                "Clip {} source offset exceeds the timeline range",
                original.id
            ));
        }
        part.source_start_frame = part
            .source_start_frame
            .checked_add(offset as u64)
            .ok_or_else(|| {
                format!(
                    "Clip {} source offset exceeds the timeline range",
                    original.id
                )
            })?;
    }
    for property in TransformProperty::ALL {
        if !matches!(property, TransformProperty::Speed) {
            trim_keys(part.keyframes_mut(property), start, end);
        }
    }
    for effect in &mut part.effects {
        for keys in effect.channels_mut() {
            trim_keys(keys, start, end);
        }
    }
    part.shared_keyframes
        .retain(|frame| start <= *frame && *frame < end);
    if original.fade.in_seconds > 0.0 || original.fade.out_seconds > 0.0 {
        let mut frames = vec![start, end - 1];
        frames.extend(
            original
                .opacity_keyframes
                .iter()
                .map(|key| key.frame)
                .filter(|frame| start < *frame && *frame + 1 < end),
        );
        let fps = f64::from(scene.frame_rate_num) / f64::from(scene.frame_rate_den.max(1));
        if original.fade.in_seconds > 0.0 {
            let frame = original
                .start_frame
                .saturating_add((f64::from(original.fade.in_seconds) * fps).ceil() as u64);
            if start < frame && frame < end {
                frames.push(frame);
            }
        }
        if original.fade.out_seconds > 0.0 {
            let frame = original
                .start_frame
                .saturating_add(original.duration_frames)
                .saturating_sub((f64::from(original.fade.out_seconds) * fps).ceil() as u64);
            if start < frame && frame < end {
                frames.push(frame);
            }
        }
        frames.sort_unstable();
        frames.dedup();
        let duration = original.duration_frames as f64 / fps;
        part.opacity_keyframes = frames
            .into_iter()
            .map(|frame| {
                let elapsed = frame.saturating_sub(original.start_frame) as f64 / fps;
                let mut alpha = 1.0f64;
                if original.fade.in_seconds > 0.0 {
                    alpha = alpha.min(elapsed / f64::from(original.fade.in_seconds));
                }
                if original.fade.out_seconds > 0.0 {
                    alpha = alpha.min((duration - elapsed) / f64::from(original.fade.out_seconds));
                }
                Keyframe {
                    frame,
                    value: original.value_at(TransformProperty::Opacity, frame)
                        * alpha.clamp(0.0, 1.0) as f32,
                    interpolation: InterpolationMode::Linear,
                }
            })
            .collect();
        part.fade = Default::default();
    }
    Ok(())
}

fn trim_keys(keys: &mut Vec<crate::animation::Keyframe>, start: u64, end: u64) {
    if keys.is_empty() || crate::animation::global_timing(keys) {
        return;
    }
    let first = keys
        .partition_point(|key| key.frame < start)
        .saturating_sub(1);
    let last = (keys.partition_point(|key| key.frame < end) + 1).min(keys.len());
    keys.drain(last..);
    keys.drain(..first);
}

fn apply_control(part: &mut Clip, controller: &Clip, frame: u64) {
    use crate::document::TransformProperty;
    use crate::animation::{InterpolationMode, Keyframe};
    let audio = matches!(part.kind, ClipKind::Audio);
    let supports_audio = part.supports_audio_effects();
    part.effects.extend(
        controller
            .effects
            .iter()
            .filter(|effect| {
                if effect.is_audio() {
                    supports_audio
                } else {
                    !audio && effect.supports_visual_kind(part.kind)
                }
            })
            .cloned(),
    );
    if audio {
        return;
    }
    let mut frames = std::collections::BTreeSet::from([frame]);
    let transform_z = controller.depth.z != 0. || !controller.z_keyframes.is_empty()
        || (part.depth.z != 0. || !part.z_keyframes.is_empty())
            && (controller.scale != 100. || !controller.scale_keyframes.is_empty());
    for keys in [
        &part.position_x_keyframes,
        &part.position_y_keyframes,
        &part.scale_keyframes,
        &part.rotation_keyframes,
        &part.opacity_keyframes,
        &controller.position_x_keyframes,
        &controller.position_y_keyframes,
        &controller.scale_keyframes,
        &controller.rotation_keyframes,
        &controller.opacity_keyframes,
    ] {
        frames.extend(
            keys.iter().map(|key| key.frame).filter(|at| {
                part.start_frame <= *at && *at < part.start_frame + part.duration_frames
            }),
        );
    }
    let animated = |clip: &Clip| {
        [
            &clip.position_x_keyframes,
            &clip.position_y_keyframes,
            &clip.scale_keyframes,
            &clip.rotation_keyframes,
            &clip.opacity_keyframes,
        ]
        .iter()
        .any(|keys| !keys.is_empty())
    };
    if animated(part) || animated(controller) {
        frames.insert(part.start_frame + part.duration_frames - 1);
    }
    if !controller.rotation_keyframes.is_empty() {
        frames.insert(part.start_frame + part.duration_frames);
    }
    if transform_z && (!part.z_keyframes.is_empty() || !controller.z_keyframes.is_empty()) {
        frames.extend(part.z_keyframes.iter().chain(&controller.z_keyframes).map(|k| k.frame)
            .filter(|at| (part.start_frame..part.start_frame + part.duration_frames).contains(at)));
        frames.insert(part.start_frame + part.duration_frames - 1);
    }
    if !controller.rotation_keyframes.is_empty() {
        fn refine_rotation_path(
            part: &Clip,
            controller: &Clip,
            start: u64,
            end: u64,
            frames: &mut std::collections::BTreeSet<u64>,
        ) {
            use crate::document::TransformProperty::{PositionX, PositionY, Rotation, Scale};
            if end - start <= 1 {
                return;
            }
            let midpoint = start + (end - start) / 2;
            let position = |frame| {
                let scale = controller.value_at(Scale, frame) / 100.0;
                let radians = controller.value_at(Rotation, frame).to_radians();
                let (sin, cos) = radians.sin_cos();
                let x = part.value_at(PositionX, frame);
                let y = part.value_at(PositionY, frame);
                (
                    controller.value_at(PositionX, frame) + scale * (x * cos - y * sin),
                    controller.value_at(PositionY, frame) + scale * (x * sin + y * cos),
                )
            };
            let (x0, y0) = position(start);
            let (x1, y1) = position(end);
            let (xm, ym) = position(midpoint);
            let t = (midpoint - start) as f32 / (end - start) as f32;
            if (xm - x0 - (x1 - x0) * t).hypot(ym - y0 - (y1 - y0) * t) > 0.25
                || (controller.value_at(Rotation, end) - controller.value_at(Rotation, start)).abs() > 90. {
                frames.insert(midpoint);
                refine_rotation_path(part, controller, start, midpoint, frames);
                refine_rotation_path(part, controller, midpoint, end, frames);
            }
        }
        let anchors = frames.iter().copied().collect::<Vec<_>>();
        for pair in anchors.windows(2) {
            refine_rotation_path(part, controller, pair[0], pair[1], &mut frames);
        }
    }
    let mut positions = Vec::with_capacity(frames.len());
    for at in frames {
        let scale = controller.value_at(TransformProperty::Scale, at) / 100.0;
        let radians = controller
            .value_at(TransformProperty::Rotation, at)
            .to_radians();
        let (sin, cos) = radians.sin_cos();
        let x = part.value_at(TransformProperty::PositionX, at);
        let y = part.value_at(TransformProperty::PositionY, at);
        positions.push((
            at,
            controller.value_at(TransformProperty::PositionX, at) + scale * (x * cos - y * sin),
            controller.value_at(TransformProperty::PositionY, at) + scale * (x * sin + y * cos),
            part.value_at(TransformProperty::Scale, at) * scale,
            part.value_at(TransformProperty::Rotation, at)
                + controller.value_at(TransformProperty::Rotation, at),
            part.value_at(TransformProperty::Opacity, at)
                * controller.value_at(TransformProperty::Opacity, at)
                / 100.0,
            controller.depth_at(at).z + scale * part.depth_at(at).z,
        ));
    }
    let keyframes = |select: fn(&(u64, f32, f32, f32, f32, f32, f32)) -> f32| {
        positions
            .iter()
            .map(|value| Keyframe {
                frame: value.0,
                value: select(value),
                interpolation: InterpolationMode::Linear,
            })
            .collect::<Vec<_>>()
    };
    if transform_z {
        part.depth.z = positions[0].6;
        part.z_keyframes = if positions.iter().all(|p| p.6 == part.depth.z) {
            Vec::new()
        } else { keyframes(|p| p.6) };
    }
    if positions.len() == 1 {
        let value = positions[0];
        part.position_x = value.1;
        part.position_y = value.2;
        part.scale = value.3;
        part.rotation = value.4;
        part.opacity = value.5;
    } else {
        part.position_x_keyframes = keyframes(|value| value.1);
        part.position_y_keyframes = keyframes(|value| value.2);
        part.scale_keyframes = keyframes(|value| value.3);
        part.rotation_keyframes = keyframes(|value| value.4);
        part.opacity_keyframes = keyframes(|value| value.5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{TrackKind, clip};
    use crate::animation::{InterpolationMode, Keyframe};

    #[test]
    fn audio_routing_counts_visual_layers_and_preserves_nested_recordings() {
        let mut project = crate::document::empty_timeline("root".into(), [640, 360], [30, 1], 0, 48000);
        let mut child = project.clone();
        let mut video = clip(1, "recording", 0, 30, ClipKind::Video);
        video.audio_track_index = 2;
        child.tracks[0].clips.push(video);
        project.additional_scenes.push(child);
        let mut group = clip(1, "group", 0, 30, ClipKind::Image);
        group.layer_item = Some(LayerItem::Group {
            range: 1, group_only: false, composite: false, audio_composite: true, center: "ScreenCenter".into(),
        });
        project.tracks[0].clips.push(group);
        project.tracks.push(crate::document::Track::empty_layer(2));
        project.tracks[1].clips.push(clip(2, "caption", 0, 30, ClipKind::Text));
        project.tracks[1].clips.push(clip(3, "portrait", 0, 30, ClipKind::Image));
        project.tracks.push(crate::document::Track::empty_layer(3));
        let mut reference = clip(4, "child", 0, 30, ClipKind::Video);
        reference.scene_ref = Some(1);
        project.tracks[2].clips.push(reference);
        let result = expand(&project, true).unwrap();
        assert_eq!(result.tracks[0].clips[0].scene_ref, Some(2));
        assert!(result.tracks[1].clips.is_empty());
        assert_eq!(result.tracks[2].clips[0].scene_ref, Some(1));
        assert_eq!(result.scene(1).unwrap().tracks[0].clips[0].audio_track_index, 2);
    }

    #[test]
    fn generated_scenes_follow_all_originals_and_route_to_their_own_members() {
        let mut project = crate::document::empty_timeline("root".into(), [640, 360], [30, 1], 0, 48000);
        project.tracks.push(crate::document::Track::empty_layer(2));
        let mut group = clip(1, "group", 0, 30, ClipKind::Image);
        group.layer_item = Some(LayerItem::Group {
            range: 1, group_only: false, composite: true, audio_composite: false, center: "ScreenCenter".into(),
        });
        project.tracks[0].clips.push(group);
        project.tracks[1].clips.push(clip(2, "first", 0, 30, ClipKind::Text));
        project.layout_xml = Some("<layout/>".into());
        project.tool_states = Some(serde_json::json!({"panel": "timeline"}));
        let mut sibling = project.clone();
        sibling.tracks[1].clips[0].name = "second".into();
        project.additional_scenes.push(sibling);
        let expanded = prepare(&project).unwrap();
        for (index, name) in ["first", "second"].into_iter().enumerate() {
            let parent = expanded.scene(index).unwrap();
            let child = parent.tracks[0].clips[0].scene_ref.unwrap();
            assert_eq!(child, index + 2);
            assert_eq!(parent.layout_xml, project.layout_xml);
            assert_eq!(parent.tool_states, project.tool_states);
            let child = expanded.scene(child).unwrap();
            assert_eq!(child.tracks[1].clips[0].name, name);
            assert!(child.layout_xml.is_none() && child.tool_states.is_none());
        }
    }

    #[test]
    fn composite_routes_only_active_selected_layers_and_keeps_outside_spans() {
        let mut project = Project::sample();
        project.tracks.truncate(3);
        for track in &mut project.tracks {
            track.kind = TrackKind::Mixed;
            track.clips.clear();
        }
        let mut group = clip(1, "Group", 10, 10, ClipKind::Image);
        group.scale = 150.0;
        group.position_x = 24.0;
        group.layer_item = Some(LayerItem::Group {
            range: 2,
            group_only: true,
            composite: true,
            audio_composite: true,
            center: "ScreenCenter".into(),
        });
        group.group_id = Some(7);
        project.tracks[0].clips.push(group);
        let mut member = clip(2, "Member", 0, 30, ClipKind::Image);
        member.group_id = Some(7);
        member.fade.in_seconds = 1.0;
        member.opacity_keyframes = vec![
            Keyframe {
                frame: 5,
                value: 100.0,
                interpolation: InterpolationMode::Linear,
            },
            Keyframe {
                frame: 25,
                value: 50.0,
                interpolation: InterpolationMode::Linear,
            },
        ];
        project.tracks[1].clips.push(member);
        let audio = Clip {
            source: Some("group-audio.wav".into()),
            group_id: Some(7),
            ..clip(4, "Group audio", 0, 30, ClipKind::Audio)
        };
        project.tracks[1].clips.push(audio);
        project.tracks[2]
            .clips
            .push(clip(3, "Other", 0, 30, ClipKind::Image));

        let expanded = expand(&project, false).unwrap();
        let group_clip = &expanded.tracks[0].clips[0];
        assert_eq!(group_clip.scene_ref, Some(1));
        assert_eq!(group_clip.source_start_frame, 10);
        assert_eq!((group_clip.scale, group_clip.position_x), (150.0, 24.0));
        assert_eq!(
            expanded.tracks[1]
                .clips
                .iter()
                .filter(|clip| clip.name == "Member")
                .map(|clip| (clip.start_frame, clip.duration_frames))
                .collect::<Vec<_>>(),
            [(0, 10), (20, 10)]
        );
        assert_eq!(expanded.tracks[2].clips[0].duration_frames, 30);
        let child = &expanded.additional_scenes[0];
        assert_eq!(child.background_argb >> 24, 0);
        assert_eq!(child.tracks[1].clips.len(), 2);
        assert!(
            child.tracks[1]
                .clips
                .iter()
                .any(|clip| matches!(clip.kind, ClipKind::Audio))
        );
        let grouped = child.tracks[1]
            .clips
            .iter()
            .find(|clip| clip.id == 2)
            .unwrap();
        assert_eq!((grouped.start_frame, grouped.duration_frames), (10, 10));
        assert_eq!(grouped.fade, Default::default());
        assert!(
            grouped
                .opacity_keyframes
                .iter()
                .any(|key| key.frame == 10 && key.value > 20.0 && key.value < 30.0)
        );
        assert_eq!(
            child.tracks[1]
                .clips
                .iter()
                .find(|clip| matches!(clip.kind, ClipKind::Audio))
                .unwrap()
                .start_frame,
            10
        );
        assert!(child.tracks[2].clips.is_empty());
    }

    #[test]
    fn nested_controls_apply_animated_visual_values_and_targeted_effects() {
        use crate::document::ClipEffect;
        let mut project = Project::sample();
        project.tracks.truncate(3);
        for track in &mut project.tracks {
            track.kind = TrackKind::Mixed;
            track.clips.clear();
        }
        let mut group = clip(20, "Control", 0, 20, ClipKind::Image);
        group.scale_keyframes = vec![
            Keyframe {
                frame: 0,
                value: 100.0,
                interpolation: InterpolationMode::Linear,
            },
            Keyframe {
                frame: 10,
                value: 200.0,
                interpolation: InterpolationMode::Linear,
            },
        ];
        group.opacity_keyframes = vec![
            Keyframe {
                frame: 0,
                value: 100.0,
                interpolation: InterpolationMode::Linear,
            },
            Keyframe {
                frame: 10,
                value: 50.0,
                interpolation: InterpolationMode::Linear,
            },
        ];
        group.effects = vec![ClipEffect::Invert, ClipEffect::Volume { percent: 50.0 }];
        group.depth.z = 15.;
        group.layer_item = Some(LayerItem::Group {
            range: 1,
            group_only: false,
            composite: false,
            audio_composite: false,
            center: "ScreenCenter".into(),
        });
        project.tracks[0].clips.push(group);
        let mut inner = clip(21, "Inner", 0, 20, ClipKind::Image);
        inner.layer_item = Some(LayerItem::Group {
            range: 1,
            group_only: false,
            composite: false,
            audio_composite: false,
            center: "ScreenCenter".into(),
        });
        project.tracks[1].clips.push(inner);
        let mut visual = clip(22, "Visual", 0, 20, ClipKind::Image);
        visual.position_x = 10.0;
        visual.depth.z = 50.;
        project.tracks[2].clips.push(visual);
        let mut audio = clip(23, "Audio", 0, 20, ClipKind::Audio);
        audio.effects = vec![ClipEffect::Volume { percent: 80.0 }];
        project.tracks[2].clips.push(audio);

        let expanded = expand(&project, false).unwrap();
        let visual = &expanded.tracks[2].clips[0];
        assert_eq!(visual.scale_keyframes.last().unwrap().value, 200.0);
        assert_eq!(visual.opacity_keyframes.last().unwrap().value, 50.0);
        assert_eq!((visual.depth_at(0).z, visual.depth_at(10).z), (65., 115.));
        assert!(
            visual
                .effects
                .iter()
                .any(|effect| matches!(effect, ClipEffect::Invert))
        );
        assert!(!visual.effects.iter().any(ClipEffect::is_audio));
        let audio = &expanded.tracks[2].clips[1];
        assert_eq!(audio.scale, 100.0);
        assert!(
            audio
                .effects
                .iter()
                .any(|effect| matches!(effect, ClipEffect::Volume { percent: 50.0 }))
        );
        assert!(
            audio
                .effects
                .iter()
                .any(|effect| matches!(effect, ClipEffect::Volume { percent: 80.0 }))
        );
    }

    #[test]
    fn composite_zoom_keeps_an_off_center_member_in_place() {
        let mut child = Project::sample();
        child.tracks.truncate(1);
        let mut member = clip(1, "member", 0, 15, ClipKind::Image);
        member.position_x = 120.;
        member.position_y = -30.;
        child.tracks[0].clips = vec![member];
        let mut group = clip(2, "group", 0, 15, ClipKind::Video);
        group.scale = 150.;
        center_composite(&mut group, &child);
        assert_eq!(
            group.value_at(crate::document::TransformProperty::PositionX, 5),
            -60.
        );
        assert_eq!(
            group.value_at(crate::document::TransformProperty::PositionY, 5),
            15.
        );
    }

    #[test]
    fn composite_membership_does_not_extend_through_control_range() {
        let mut project = Project::sample();
        project.tracks.truncate(3);
        for track in &mut project.tracks {
            track.kind = TrackKind::Mixed;
            track.clips.clear();
        }
        let mut composite = clip(30, "Composite", 0, 20, ClipKind::Image);
        composite.scale = 200.0;
        composite.layer_item = Some(LayerItem::Group {
            range: 1,
            group_only: false,
            composite: true,
            audio_composite: false,
            center: "ScreenCenter".into(),
        });
        project.tracks[0].clips.push(composite);
        let mut control = clip(31, "Control", 0, 20, ClipKind::Image);
        control.position_x = 10.0;
        control.layer_item = Some(LayerItem::Group {
            range: 1,
            group_only: false,
            composite: false,
            audio_composite: false,
            center: "ScreenCenter".into(),
        });
        project.tracks[1].clips.push(control);
        project.tracks[2]
            .clips
            .push(clip(32, "Outside", 0, 20, ClipKind::Image));

        let expanded = expand(&project, false).unwrap();
        assert_eq!(expanded.additional_scenes[0].tracks[2].clips.len(), 0);
        assert_eq!(expanded.tracks[2].clips[0].position_x, 0.0);
        assert_eq!(expanded.tracks[2].clips[0].scale, 100.0);
    }

    #[test]
    fn animated_group_rotation_keeps_curved_child_motion() {
        use crate::document::TransformProperty;
        let mut group = clip(40, "Control", 0, 20, ClipKind::Image);
        group.rotation_keyframes = vec![
            Keyframe {
                frame: 0,
                value: 0.0,
                interpolation: InterpolationMode::Linear,
            },
            Keyframe {
                frame: 20,
                value: 180.0,
                interpolation: InterpolationMode::Linear,
            },
        ];
        let mut child = clip(41, "Child", 0, 20, ClipKind::Image);
        child.position_x = 100.0;
        apply_control(&mut child, &group, 0);

        assert!(child.value_at(TransformProperty::PositionX, 10).abs() < 0.01);
        assert!((child.value_at(TransformProperty::PositionY, 10) - 100.0).abs() < 0.01);
    }

    #[test]
    fn non_composite_group_controls_split_and_transform_children() {
        let mut project = Project::sample();
        project.tracks.truncate(2);
        for track in &mut project.tracks {
            track.kind = TrackKind::Mixed;
            track.clips.clear();
        }
        let mut group = clip(10, "Control", 5, 5, ClipKind::Image);
        group.scale = 200.0;
        group.position_x = 10.0;
        group.layer_item = Some(LayerItem::Group {
            range: 1,
            group_only: false,
            composite: false,
            audio_composite: false,
            center: "ScreenCenter".into(),
        });
        project.tracks[0].clips.push(group);
        let mut child = clip(11, "Child", 0, 15, ClipKind::Image);
        child.scale = 50.0;
        child.position_x = 5.0;
        project.tracks[1].clips.push(child);

        let expanded = expand(&project, false).unwrap();
        assert!(expanded.additional_scenes.is_empty());
        assert!(
            expanded.tracks[0]
                .clips
                .iter()
                .all(|clip| clip.layer_item.is_none())
        );
        let children = &expanded.tracks[1].clips;
        assert_eq!(children.len(), 3);
        let active = children.iter().find(|clip| clip.start_frame == 5).unwrap();
        assert_eq!(
            (active.duration_frames, active.scale, active.position_x),
            (5, 100.0, 20.0)
        );
    }
}
