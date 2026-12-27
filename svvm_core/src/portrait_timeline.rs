use std::{borrow::Cow, path::Path};
use crate::document::{Clip, PortraitRole, Project};

pub fn base_material(clip: &Clip) -> Option<(&str, &Path)> {
    let portrait = clip.portrait.as_ref()?;
    let path = Path::new(clip.source.as_deref()?);
    (portrait.role == PortraitRole::Base && crate::document::pose_file(path)? == "closed.png")
        .then_some((&portrait.character, path.parent()?))
}

pub fn follows_group(base: &Clip, group: Option<u64>) -> bool {
    !base.single_dialogue || base.group_id.is_none() || base.group_id == group
}

fn matches_material(base: &Clip, dir: &Path, pose: &Clip) -> bool {
    follows_group(base, pose.group_id) && ((base.follow_expressions && !pose.manual_pose)
        || pose.source.as_deref().and_then(|path| Path::new(path).parent()) == Some(dir))
}

pub fn covers_pose(base: &Clip, pose: &Clip, character: &str) -> bool {
    !base.hidden && base.start_frame <= pose.start_frame
        && base.start_frame + base.duration_frames >= pose.start_frame + pose.duration_frames
        && base_material(base).is_some_and(|(name, dir)| name == character && matches_material(base, dir, pose))
}

pub fn active_base(project: &Project, pose: &Clip, frame: u64) -> Option<(usize, u64)> {
    let group = pose.group_id?;
    if frame < pose.start_frame || frame >= pose.start_frame.saturating_add(pose.duration_frames) { return None; }
    overlapping_base(project, pose, group, frame, frame.saturating_add(1))
}

pub fn linked_base(project: &Project, run: &[Clip]) -> Option<(usize, u64)> {
    let first = run.first()?;
    let last = run.last()?;
    let frame = project.current_frame;
    if let Some(pose) = run.iter().find(|p| p.start_frame <= frame && frame < p.start_frame + p.duration_frames)
        && let Some(base) = active_base(project, pose, frame) {
        return Some(base);
    }
    overlapping_base(project, first, first.group_id?, first.start_frame, last.start_frame + last.duration_frames)
}

fn overlapping_base(project: &Project, pose: &Clip, group: u64, start: u64, end: u64) -> Option<(usize, u64)> {
    if pose.hidden || pose.portrait.is_some() || !crate::document::generated_pose(pose) {
        return None;
    }
    let visible = || project.tracks.iter().enumerate().filter(|(_, track)| track.visible);
    let mut voices = visible().flat_map(|(_, track)| &track.clips)
        .filter(|clip| !clip.hidden && clip.group_id == Some(group) && clip.voice.is_some());
    let voice = voices.next()?;
    let start = start.max(voice.start_frame);
    let end = end.min(voice.start_frame.saturating_add(voice.duration_frames));
    if voices.next().is_some() || start >= end { return None; }
    let character = voice.voice.as_ref()?.character.as_str();
    visible().rev().find_map(|(layer, track)| {
        track.clips.iter().rev().find(|base| !base.hidden && base.start_frame < end
            && start < base.start_frame.saturating_add(base.duration_frames)
            && base_material(base).is_some_and(|(name, dir)| name == character && matches_material(base, dir, pose)))
            .map(|base| (layer, base.id))
    })
}

// The placed portrait owns the transform. Only borrow the generated source
// while both clips are visible; never rewrite the editable timeline.
fn sync_mouths(project: &Project) -> Result<Cow<'_, Project>, String> {
    let visible = || project.tracks.iter().filter(|track| track.visible)
        .flat_map(|track| &track.clips).filter(|clip| !clip.hidden);
    let bases = visible().filter_map(|clip| {
        let (name, dir) = base_material(clip)?;
        Some((clip, name, dir))
    }).collect::<Vec<_>>();
    if bases.is_empty() { return Ok(Cow::Borrowed(project)); }

    let mut voices = std::collections::HashMap::new();
    for (layer, voice) in project.tracks.iter().enumerate().filter(|(_, track)| track.visible)
        .flat_map(|(layer, track)| track.clips.iter().filter(|clip| !clip.hidden && clip.voice.is_some()).map(move |clip| (layer, clip)))
    {
        if let Some(group) = voice.group_id {
            voices.entry(group).and_modify(|v| *v = None).or_insert(Some((voice, layer)));
        }
    }
    let end = |clip: &Clip| clip.start_frame.saturating_add(clip.duration_frames);
    let mut spans = std::collections::HashMap::new();
    for pose in visible().filter(|clip| clip.portrait.is_none() && crate::document::generated_pose(clip)) {
        let Some(Some((voice, voice_layer))) = pose.group_id.and_then(|id| voices.get(&id)) else { continue };
        for &(base, character, dir) in &bases {
            if character != voice.voice.as_ref().unwrap().character || !matches_material(base, dir, pose) { continue; }
            let start = base.start_frame.max(pose.start_frame).max(voice.start_frame);
            let stop = end(base).min(end(pose)).min(end(voice));
            if start >= stop { continue; }
            spans.entry(base.id).or_insert_with(Vec::new).push((start, stop, Some(pose), *voice_layer));
            spans.entry(pose.id).or_insert_with(Vec::new).push((start, stop, None, *voice_layer));
        }
    }
    if spans.is_empty() { return Ok(Cow::Borrowed(project)); }
    let mut next_id = project.tracks.iter().flat_map(|track| &track.clips).map(|clip| clip.id).max().unwrap();
    let mut resolved = project.clone();
    for track in &mut resolved.tracks {
        if !track.clips.iter().any(|clip| spans.contains_key(&clip.id)) { continue; }
        let mut clips = Vec::new();
        for clip in std::mem::take(&mut track.clips) {
            let Some(intervals) = spans.get(&clip.id) else { clips.push(clip); continue };
            if intervals.iter().any(|&(start, stop, pose, _)| pose.is_none() && start == clip.start_frame && stop == end(&clip)) {
                let mut hidden = clip;
                hidden.hidden = true;
                clips.push(hidden);
                continue;
            }
            let mut edges = vec![clip.start_frame, end(&clip)];
            for &(start, stop, _, _) in intervals { edges.extend([start, stop]); }
            edges.sort_unstable();
            edges.dedup();
            for pair in edges.windows(2) {
                let mut part = clip.clone();
                if pair[0] != clip.start_frame {
                    next_id = next_id.checked_add(1).ok_or("立ち絵のアイテムIDが不足しています。")?;
                    part.id = next_id;
                }
                part.portrait_fade_span = Some((clip.start_frame, clip.duration_frames));
                part.start_frame = pair[0];
                part.duration_frames = pair[1] - pair[0];
                if let Some((_, _, pose, _)) = intervals.iter()
                    .filter(|&&(a, b, _, _)| a <= pair[0] && pair[0] < b)
                    .max_by_key(|&&(_, _, _, voice_layer)| voice_layer)
                {
                    match pose {
                        Some(pose) => part.source.clone_from(&pose.source),
                        None => part.hidden = true,
                    }
                }
                clips.push(part);
            }
        }
        clips.sort_by_key(|clip| (clip.start_frame, clip.id));
        track.clips = clips;
    }
    Ok(Cow::Owned(resolved))
}

// Generated mouth poses are stored in the original dialogue's time. Keep those
// editable runs intact when a speed curve visits a syllable more than once.
fn retime_poses(project: &Project) -> Result<Option<Project>, String> {
    let mut changed = None;
    let mut next = project.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).max().unwrap_or(0);
    for voice in project.tracks.iter().filter(|t| t.visible).flat_map(|t| &t.clips)
        .filter(|c| c.voice.is_some() && !c.hidden && c.group_id.is_some() && crate::speed::animated(c))
    {
        for (layer, track) in project.tracks.iter().enumerate().filter(|(_, t)| t.visible) {
            let mut poses = track.clips.iter().filter(|c| c.group_id == voice.group_id && !c.manual_pose
                && !c.hidden && c.portrait.is_none() && crate::document::generated_pose(c)).collect::<Vec<_>>();
            if poses.is_empty() { continue; }
            poses.sort_by_key(|p| p.start_frame);
            let end = voice.start_frame + voice.duration_frames;
            let last = poses.last().unwrap();
            if poses[0].start_frame != voice.start_frame || last.start_frame + last.duration_frames != end
                || poses.windows(2).any(|pair| !crate::document::matching_poses(pair[0], pair[1])) { continue; }
            let map = crate::speed::Map::new(voice)?;
            let reverse = crate::speed::reverse(voice);
            let mut runs: Vec<Clip> = Vec::new();
            let mut previous = None;
            let closed = poses.iter().copied().find(|p| p.name == "Mouth closed");
            for local in 0..voice.duration_frames {
                let pos = map.position(voice, local as f64, voice.duration_frames as f64);
                let frame = crate::speed::sampled_frame(pos, reverse);
                let pose = if frame < voice.duration_frames && map.rate(local as f64) != 0. {
                    let index = poses.partition_point(|p| p.start_frame <= voice.start_frame + frame);
                    Some(poses[index - 1])
                } else { closed };
                let id = pose.map(|p| p.id);
                if previous == Some(id) {
                    runs.last_mut().unwrap().duration_frames += 1;
                    continue;
                }
                if runs.len() >= 4096 { return Err("可変速による口パクの切り替えが多すぎます。セリフを分割してください。".into()); }
                let mut part = pose.unwrap_or(poses[0]).clone();
                if pose.is_none() { part.hidden = true; }
                next = next.checked_add(1).ok_or("立ち絵のアイテムIDが不足しています。")?;
                part.id = next;
                part.start_frame = voice.start_frame + local;
                part.duration_frames = 1;
                runs.push(part);
                previous = Some(id);
            }
            let clips = &mut changed.get_or_insert_with(|| project.clone()).tracks[layer].clips;
            clips.retain(|c| !poses.iter().any(|p| p.id == c.id));
            clips.extend(runs);
            clips.sort_by_key(|c| (c.start_frame, c.id));
        }
    }
    Ok(changed)
}

/// Replace active face-item image sources on their matching base portrait intervals.
pub fn resolve(project: &Project) -> Result<Cow<'_, Project>, String> {
    if let Some(retimed) = retime_poses(project)? {
        return Ok(Cow::Owned(resolve_faces(&retimed)?.into_owned()));
    }
    resolve_faces(project)
}

/// Resolve one scene for still rendering only. Layer indices are stable, but
/// inactive clips and other scenes may be absent; filter draws at `frame`.
pub fn preview(project: &Project, frame: u64) -> Result<Cow<'_, Project>, String> {
    let mut active = Vec::new();
    let mut off_frame_voices = Vec::new();
    let mut poses = Vec::new();
    let mut faces = Vec::new();
    let mut base = false;
    let mut needs_resolution = false;
    for (layer, track) in project.tracks.iter().enumerate().filter(|(_, t)| t.visible) {
        for clip in track.clips.iter().filter(|c| !c.hidden) {
            if clip.start_frame > frame || frame >= clip.start_frame.saturating_add(clip.duration_frames) {
                // A second voice anywhere in the group prevents mouth substitution.
                if clip.voice.is_some() && let Some(group) = clip.group_id {
                    off_frame_voices.push(group);
                }
                continue;
            }
            active.push((layer, clip));
            if let Some(portrait) = &clip.portrait {
                base |= portrait.role == PortraitRole::Base;
                needs_resolution |= portrait.role == PortraitRole::Expression || portrait.hide_when_no_speech;
            }
            if let Some(name) = face_character(clip) {
                faces.push((clip, name, layer));
            }
            if let Some(group) = clip.group_id {
                if clip.voice.is_some() && crate::speed::animated(clip) {
                    return resolve(project);
                }
                if crate::document::generated_pose(clip) {
                    // The fade interval belongs to the entire contiguous pose run.
                    if clip.fade != Default::default() { return resolve(project); }
                    if clip.portrait.is_none() { poses.push((group, clip)); }
                }
            }
        }
    }
    // All candidates overlap at this frame, so no interval splitting is needed.
    let mut mouths = Vec::new();
    if base {
        needs_resolution |= faces.iter().any(|(c, _, _)| c.voice.is_some() && c.voice_face.is_some());
        for (group, pose) in poses {
            let mut voices = faces.iter().filter(|(c, _, _)| c.voice.is_some() && c.group_id == Some(group));
            let Some(&(voice, _, layer)) = voices.next() else { continue };
            if voices.next().is_some() || off_frame_voices.contains(&group) { continue; }
            let character = &voice.voice.as_ref().unwrap().character;
            if active.iter().any(|(_, c)| base_material(c).is_some_and(|(name, dir)| {
                name == character && matches_material(c, dir, pose)
            })) {
                mouths.push((pose, character, layer));
            }
        }
    }
    if !needs_resolution && mouths.is_empty() { return Ok(Cow::Borrowed(project)); }

    let mut still = crate::document::empty_timeline(
        String::new(), [project.width, project.height], [project.frame_rate_num, project.frame_rate_den],
        project.background_argb, project.audio_sample_rate,
    );
    still.current_frame = frame;
    still.camera.clone_from(&project.camera);
    still.scale = project.scale;
    still.rotation = project.rotation;
    still.position_x = project.position_x;
    still.position_y = project.position_y;
    still.opacity = project.opacity;
    still.tracks = project.tracks.iter().map(|track| crate::document::Track {
        name: String::new(),
        clips: Vec::new(),
        ..*track
    }).collect();
    for (layer, original) in active {
        if original.is_expression() || mouths.iter().any(|(pose, _, _)| pose.id == original.id) {
            continue;
        }
        let mut clip = original.clone();
        if clip.portrait.as_ref().is_some_and(|p| p.role == PortraitRole::Base) {
            if let Some((name, dir)) = base_material(original)
                && let Some((pose, _, _)) = mouths.iter()
                    .filter(|(pose, character, _)| name == *character && matches_material(original, dir, pose))
                    .max_by_key(|(_, _, layer)| *layer)
            {
                clip.source.clone_from(&pose.source);
            }
            apply_face(&mut clip, frame, &faces)?;
        }
        still.tracks[layer].clips.push(clip);
    }
    Ok(Cow::Owned(still))
}

fn face_character(clip: &Clip) -> Option<&str> {
    clip.portrait.as_ref()
        .filter(|p| p.role == PortraitRole::Expression)
        .map(|p| p.character.as_str())
        .or_else(|| clip.voice.as_ref().map(|line| line.character.as_str()))
}

fn apply_face(base: &mut Clip, frame: u64, faces: &[(&Clip, &str, usize)]) -> Result<(), String> {
    let portrait = base.portrait.as_ref().unwrap();
    let mut matching = faces.iter().rev().filter(|(clip, name, _)| {
        *name == portrait.character && clip.start_frame <= frame
            && frame < clip.start_frame.saturating_add(clip.duration_frames)
    });
    if portrait.hide_when_no_speech {
        base.hidden = !matching.clone().any(|(clip, _, _)| clip.voice.is_some());
    }
    let Some(&(expression, _, _)) = matching.next() else { return Ok(()) };
    if expression.voice.is_some() {
        let Some(face) = &expression.voice_face else { return Ok(()) };
        if let Some(source) = &face.source {
            base.source = Some(source.clone());
            base.face_start = Some(expression.start_frame);
        }
        base.effects.extend(face.effects.iter().cloned());
    } else {
        let source = expression.source.as_ref().ok_or_else(|| {
            format!("Portrait expression {} has no image source", expression.id)
        })?;
        if !expression.follow_expressions {
            base.source = Some(source.clone());
            base.face_start = Some(expression.start_frame);
        }
        base.effects.extend(expression.effects.iter().cloned());
    }
    Ok(())
}

fn resolve_faces(project: &Project) -> Result<Cow<'_, Project>, String> {
    let mut timeline = sync_mouths(project)?;
    let mut expressions = Vec::new();
    let mut needs_resolution = false;
    for (layer, track) in project.tracks.iter().enumerate().filter(|(_, track)| track.visible) {
        let mut has_fade = false;
        for clip in &track.clips {
            has_fade = has_fade || (clip.group_id.is_some() && clip.fade != Default::default()
                && crate::document::generated_pose(clip));
            if clip.hidden { continue; }
            if let Some(portrait) = &clip.portrait {
                if portrait.role == PortraitRole::Expression {
                    expressions.push(clip);
                }
                needs_resolution |= portrait.hide_when_no_speech;
            }
            needs_resolution |= clip.voice.is_some() && clip.voice_face.is_some();
        }
        if !has_fade { continue; }
        let mut parts = timeline.to_mut().tracks[layer].clips.iter_mut().peekable();
        for run in track.clips.chunk_by(crate::document::matching_poses) {
            let first = &run[0];
            if run.len() < 2 || first.fade == Default::default() { continue; }
            let last = run.last().unwrap();
            let end = last.start_frame + last.duration_frames;
            while let Some(part) = parts.next_if(|c| c.start_frame < end) {
                if part.start_frame >= first.start_frame && part.group_id == first.group_id {
                    part.portrait_fade_span = Some((first.start_frame, end - first.start_frame));
                }
            }
        }
    }
    if expressions.is_empty() && !needs_resolution { return Ok(timeline); }

    // A higher voice selects the default face even without a face of its own.
    let faces = project.tracks.iter().enumerate().filter(|(_, track)| track.visible)
        .flat_map(|(layer, track)| track.clips.iter().filter(|c| !c.hidden)
            .filter_map(move |clip| Some((clip, face_character(clip)?, layer))))
        .collect::<Vec<_>>();
    let mut resolved = timeline.into_owned();
    let mut next_id = resolved.tracks.iter().flat_map(|track| &track.clips).map(|clip| clip.id).max().unwrap_or(0);
    // Render fragments keep the absolute animation curves and group IDs. An editor
    // split would regroup later mouth frames and validate unrelated scenes.
    let mut edges = Vec::new();
    for track in resolved.tracks.iter_mut().filter(|track| track.visible) {
        if !track.clips.iter().any(|c| c.portrait.as_ref().is_some_and(|p| p.role == PortraitRole::Base)) {
            continue;
        }
        let mut clips = Vec::with_capacity(track.clips.len());
        for mut base in std::mem::take(&mut track.clips) {
            let Some(portrait) = base.portrait.as_ref().filter(|p| p.role == PortraitRole::Base && !base.hidden) else {
                clips.push(base);
                continue;
            };
            let end = base.start_frame.saturating_add(base.duration_frames);
            base.portrait_fade_span.get_or_insert((base.start_frame, base.duration_frames));
            edges.clear();
            for &(face, character, layer) in &faces {
                if character != portrait.character { continue; }
                let stop = face.start_frame.saturating_add(face.duration_frames);
                if stop <= base.start_frame || face.start_frame >= end { continue; }
                if face.voice.is_some() && face.voice_face.is_none() && !portrait.hide_when_no_speech
                    && !expressions.iter().any(|expression| {
                        expression.portrait.as_ref().unwrap().character == character
                            && expression.start_frame < stop
                            && expression.start_frame + expression.duration_frames > face.start_frame
                    })
                    && !faces.iter().any(|(lower, lower_character, lower_layer)| {
                        *lower_layer < layer && lower.voice_face.is_some()
                            && *lower_character == character
                            && lower.start_frame < stop
                            && lower.start_frame.saturating_add(lower.duration_frames) > face.start_frame
                    }) { continue; }
                for boundary in [face.start_frame, stop] {
                    if base.start_frame < boundary && boundary < end { edges.push(boundary); }
                }
            }
            edges.sort_unstable();
            edges.dedup();
            for &boundary in &edges {
                let mut left = base.clone();
                left.duration_frames = boundary - base.start_frame;
                apply_face(&mut left, base.start_frame, &faces)?;
                clips.push(left);
                next_id = next_id.checked_add(1).ok_or("立ち絵のアイテムIDが不足しています。")?;
                base.id = next_id;
                base.start_frame = boundary;
                base.duration_frames = end - boundary;
            }
            let frame = base.start_frame;
            apply_face(&mut base, frame, &faces)?;
            clips.push(base);
        }
        track.clips = clips;
    }

    if !expressions.is_empty() {
        for track in resolved.tracks.iter_mut().filter(|track| track.visible) {
            for clip in track.clips.iter_mut().filter(|clip| clip.is_expression()) {
                clip.hidden = true;
            }
        }
    }
    Ok(Cow::Owned(resolved))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{ClipEffect, ClipKind, PortraitClip, TrackKind, VoiceFace, VoiceLine, clip, track};

    #[test]
    fn preview_matches_resolved_portraits_at_boundaries() {
        let mut base = clip(1, "base", 0, 10, ClipKind::Image);
        base.source = Some("a/closed.png".into());
        base.position_x = 72.;
        base.portrait = Some(PortraitClip {
            character: "A".into(), role: PortraitRole::Base, hide_when_no_speech: true,
        });
        let mut open = clip(2, "Mouth open", 2, 3, ClipKind::Image);
        open.source = Some("a/open.png".into());
        open.group_id = Some(7);
        let closed = Clip {
            id: 3, name: "Mouth closed".into(), source: base.source.clone(), start_frame: 5, ..open.clone()
        };
        let mut voice = clip(4, "voice", 2, 6, ClipKind::Audio);
        voice.group_id = Some(7);
        voice.voice = Some(VoiceLine {
            source: Default::default(), character: "A".into(), text: "a".into(), spoken_text: "a".into(),
            custom_reading: false, timed_duration: None, custom_tuning: Default::default(),
            speaker: 0, custom_style: false, tuning: None, pronounce: None,
        });
        let mut expression = clip(5, "expression", 3, 4, ClipKind::Image);
        expression.portrait = Some(PortraitClip {
            character: "A".into(), role: PortraitRole::Expression, hide_when_no_speech: false,
        });
        expression.source = Some("smile.png".into());
        expression.effects.push(ClipEffect::Grayscale);
        let higher = Clip {
            id: 6, start_frame: 4, duration_frames: 2, group_id: None,
            voice_face: Some(Box::new(VoiceFace {
                source: Some("laugh.png".into()), effects: vec![ClipEffect::ChromaticAberration { strength: 2. }],
            })), ..voice.clone()
        };
        let mut project = Project::sample();
        project.tracks = vec![
            track(1, "", TrackKind::Mixed, vec![base]),
            track(2, "", TrackKind::Mixed, vec![open, closed]),
            track(3, "", TrackKind::Mixed, vec![voice.clone()]),
            track(4, "", TrackKind::Mixed, vec![expression]),
            track(5, "", TrackKind::Mixed, vec![higher]),
        ];
        let check = |project: &Project| {
            let resolved = resolve(project).unwrap();
            for frame in 0..10 {
                let images = |scene: &Project| scene.tracks.iter().enumerate()
                    .flat_map(|(layer, t)| t.clips.iter().filter(move |c| !c.hidden
                        && matches!(c.kind, ClipKind::Image)
                        && c.start_frame <= frame && frame < c.start_frame + c.duration_frames)
                        .map(move |c| (layer, c.source.clone(), c.position_x, c.face_start, c.effects.clone())))
                    .collect::<Vec<_>>();
                assert_eq!(images(&preview(project, frame).unwrap()), images(&resolved), "frame {frame}");
            }
        };
        check(&project);
        assert!(matches!(preview(&project, 10).unwrap(), Cow::Borrowed(_)));
        project.tracks[2].clips[0].speed_reverse = Some(true);
        check(&project);
        project.tracks[2].clips[0].speed_reverse = None;
        project.tracks[2].clips.push(Clip { id: 7, start_frame: 12, ..voice.clone() });
        check(&project);

        // The higher voice wins over both the higher pose track and the
        // expression, even when the voice has no explicit face.
        project.tracks[2].clips.pop();
        let blink = Clip {
            id: 8, name: "Blink (mouth open)".into(), source: Some("a/blink-open.png".into()),
            group_id: Some(8), ..project.tracks[1].clips[0].clone()
        };
        project.tracks.insert(1, track(6, "", TrackKind::Mixed, vec![blink]));
        project.tracks.push(track(7, "", TrackKind::Mixed, vec![Clip {
            id: 9, group_id: Some(8), duration_frames: 3, ..voice
        }]));
        check(&project);
    }
}

