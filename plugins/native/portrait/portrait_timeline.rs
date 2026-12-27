
use crate::document::{Clip, PortraitRole, Project};
use std::path::Path;

pub(crate) fn portrait_track(project: &Project, pose: &Clip, single_dialogue: bool) -> Result<crate::document::Track, String> {
    let (audio, _) = crate::regenerate::editor_pair(project, pose).ok_or("対応するセリフがありません。")?;
    let character = &audio.voice.as_ref().unwrap().character;
    let folder = Path::new(pose.source.as_deref().ok_or("立ち絵の素材がありません。")?)
        .parent().ok_or("立ち絵の素材フォルダーがありません。")?;
    let closed = crate::lipsync::pose_path(folder, "closed.png");
    if !closed.is_file() { return Err("素材フォルダーに閉じ口画像（closed.png / .apng / .gif）がありません。".into()); }
    let all = || project.tracks.iter().flat_map(|t| &t.clips);
    let mut start = audio.start_frame;
    let mut end = start + audio.duration_frames;
    if !single_dialogue {
        let groups: std::collections::HashSet<_> = project.tracks.iter().filter(|t| t.visible)
            .flat_map(|t| &t.clips).filter(|c| !c.hidden && c.voice.as_ref().is_some_and(|v| v.character == *character))
            .filter_map(|c| c.group_id).collect();
        for clip in project.tracks.iter().filter(|t| t.visible).flat_map(|t| &t.clips) {
            if !clip.hidden && clip.group_id.is_some_and(|group| groups.contains(&group))
                && !clip.manual_pose && crate::regenerate::generated_pose(clip) {
                start = start.min(clip.start_frame);
                end = end.max(clip.start_frame + clip.duration_frames);
            }
        }
    }
    if all().any(|c| base_material(c).is_some_and(|(name, _)| name == character)
        && (!single_dialogue || follows_group(c, audio.group_id))
        && c.start_frame < end && start < c.start_frame + c.duration_frames) {
        return Err("この区間にはすでに同じキャラクターの立ち絵があります。".into());
    }
    let mut base = portrait_base(pose, character, closed);
    base.id = all().map(|c| c.id).max().unwrap_or(0).checked_add(1).ok_or("アイテムIDが不足しています。")?;
    base.group_id = if single_dialogue { audio.group_id } else { None };
    base.single_dialogue = single_dialogue;
    base.start_frame = start;
    base.duration_frames = end - start;
    let id = project.tracks.iter().map(|t| t.id).max().unwrap_or(0).checked_add(1).ok_or("レイヤーIDが不足しています。")?;
    Ok(crate::document::track(id, "立ち絵", crate::document::TrackKind::Video, vec![base]))
}

fn portrait_base(pose: &Clip, character: &str, closed: std::path::PathBuf) -> Clip {
    use crate::document::PortraitClip;
    let mut base = pose.clone();
    base.name = character.to_owned();
    base.group_id = None;
    base.manual_pose = false;
    base.follow_expressions = true;
    base.source = Some(closed.to_string_lossy().into_owned());
    base.portrait = Some(PortraitClip { character: character.to_owned(), role: PortraitRole::Base, hide_when_no_speech: false });
    base
}

pub(super) fn add_continuous(project: &Project, tracks: &mut Vec<crate::document::Track>) -> Result<(), String> {
    use crate::document::{TrackKind, track};
    if tracks.len() < 3 { return Ok(()); }
    let existing = project.tracks.iter().flat_map(|t| &t.clips)
        .filter_map(|c| base_material(c).map(|(name, _)| name)).collect::<std::collections::HashSet<_>>();
    let clips = || tracks.iter().flat_map(|t| &t.clips);
    let speakers = clips().filter(|c| !c.hidden).filter_map(|c| Some((c.group_id?, c.voice.as_ref()?.character.as_str())))
        .collect::<std::collections::HashMap<_, _>>();
    let mut bases = std::collections::BTreeMap::<&str, Clip>::new();
    let mut last_id = 0;
    for pose in clips() {
        last_id = last_id.max(pose.id);
        if pose.hidden || !crate::regenerate::generated_pose(pose) { continue; }
        let Some(&name) = pose.group_id.and_then(|g| speakers.get(&g)) else { continue };
        if existing.contains(name) { continue; }
        let base = bases.entry(name).or_insert_with(|| {
            let closed = crate::lipsync::pose_path(Path::new(pose.source.as_deref().unwrap()).parent().unwrap(), "closed.png");
            portrait_base(pose, name, closed)
        });
        let end = (base.start_frame + base.duration_frames).max(pose.start_frame + pose.duration_frames);
        base.start_frame = base.start_frame.min(pose.start_frame);
        base.duration_frames = end - base.start_frame;
    }
    let mut layer = tracks.iter().map(|t| t.id).max().unwrap();
    for mut base in bases.into_values().collect::<Vec<_>>() {
        layer = layer.checked_add(1).ok_or("レイヤーIDが不足しています。")?;
        last_id = last_id.checked_add(1).ok_or("アイテムIDが不足しています。")?;
        base.id = last_id;
        tracks.push(track(layer, "立ち絵", TrackKind::Video, vec![base]));
    }
    Ok(())
}

pub(crate) fn extensions(project: &Project, added: &[crate::document::Track]) -> Vec<(u64, u64, u64)> {
    let mut durations = Vec::new();
    let pose_groups = std::cell::OnceCell::new();
    for layer in project.tracks.iter().filter(|t| t.visible) {
        for base in layer.clips.iter().filter(|c| c.follow_expressions && !c.single_dialogue && !c.hidden && !c.preview_locked) {
            let Some((character, _)) = base_material(base) else { continue };
            let end = base.start_frame + base.duration_frames;
            // Only follow a tail still attached to the last existing line. Respect manual trims.
            let lines = || project.tracks.iter().filter(|t| t.visible).flat_map(|t| &t.clips)
                .filter(|c| !c.hidden && c.voice.as_ref().is_some_and(|v| v.character == character));
            if lines().map(|c| c.start_frame + c.duration_frames).max() != Some(end) { continue; }
            let clips = || added.iter().flat_map(|t| &t.clips);
            let groups = pose_groups.get_or_init(|| clips().filter(|p| crate::regenerate::generated_pose(p))
                .filter_map(|p| p.group_id).collect::<std::collections::HashSet<_>>());
            let Some(until) = clips().filter(|c| c.start_frame >= end && c.group_id.is_some_and(|id| groups.contains(&id))
                && c.voice.as_ref().is_some_and(|v| v.character == character))
                .map(|c| c.start_frame + c.duration_frames).max() else { continue };
            if layer.clips.iter().any(|c| c.id != base.id && c.start_frame < until && c.start_frame + c.duration_frames > end) {
                continue;
            }
            durations.push((layer.id, base.id, until - base.start_frame));
        }
    }
    durations
}

pub(super) fn speech_bounce(project: &Project, base: &Clip) -> Result<crate::document::EditCommand, String> {
    use crate::document::{EditCommand, TransformProperty};
    let portrait = base.portrait.as_ref().ok_or("立ち絵を選択してください")?;
    if base.preview_locked || base.manual_pose || !base.position_y_keyframes.is_empty() || base.is_expression() {
        return Err("既存の演出は上書きできません".into());
    }
    let end = base.start_frame + base.duration_frames;
    let span = (u64::from(project.frame_rate_num) / (4 * u64::from(project.frame_rate_den))).max(2);
    let mut lines = project.tracks.iter().filter(|t| t.visible && !t.muted).flat_map(|t| &t.clips)
        .filter(|c| !c.hidden && c.start_frame >= base.start_frame && c.start_frame < end
            && c.voice.as_ref().is_some_and(|v| v.character == portrait.character))
        .map(|c| (c.start_frame, (c.start_frame + c.duration_frames).min(end) - 1)).collect::<Vec<_>>();
    lines.sort_unstable();
    let mut commands = Vec::new();
    let mut free = base.start_frame;
    for (start, last) in lines {
        let stop = (start + span).min(last);
        if start < free || stop - start < 2 { continue; }
        free = stop + 1;
        let y = base.position_y;
        for (frame, value) in [(start, y), (start + (stop-start)/2, y - project.height as f32 * 0.02), (stop, y)] {
            commands.push(EditCommand::SetKeyframe { clip_id: base.id, property: TransformProperty::PositionY, frame, value: Some(value) });
        }
    }
    if commands.is_empty() { return Err("立ち絵の区間に同じ話者の発話がありません".into()); }
    Ok(EditCommand::Batch(commands))
}

pub(super) fn breathing(project: &Project, base: &Clip) -> Result<crate::document::EditCommand, String> {
    use crate::document::{EditCommand, TransformProperty};
    if base.portrait.is_none() { return Err("立ち絵を選択してください".into()); }
    if base.preview_locked || base.manual_pose || !base.scale_keyframes.is_empty() || base.is_expression() {
        return Err("既存の演出は上書きできません".into());
    }
    if base.duration_frames == 0 { return Err("立ち絵の長さがありません".into()); }
    let half_wave = (u64::from(project.frame_rate_num) * 3 / (u64::from(project.frame_rate_den) * 2)).max(1);
    let last = base.start_frame + base.duration_frames - 1;
    let mut commands = Vec::new();
    let mut frame = base.start_frame;
    while frame <= last {
        let phase = (frame - base.start_frame) / half_wave;
        let value = base.scale + if phase % 2 == 1 { base.scale.abs() * 0.01 } else { 0.0 };
        commands.push(EditCommand::SetKeyframe { clip_id: base.id, property: TransformProperty::Scale, frame, value: Some(value) });
        frame = frame.saturating_add(half_wave);
        if frame == u64::MAX { break; }
    }
    if commands.last().is_some_and(|command| matches!(command, EditCommand::SetKeyframe { frame, .. } if *frame != last)) {
        commands.push(EditCommand::SetKeyframe { clip_id: base.id, property: TransformProperty::Scale, frame: last,
            value: Some(base.scale + if ((last - base.start_frame) / half_wave) % 2 == 1 { base.scale.abs() * 0.01 } else { 0.0 }) });
    }
    Ok(EditCommand::Batch(commands))
}

pub(super) fn gaze(project: &Project, base: &Clip) -> Result<crate::document::EditCommand, String> {
    use crate::document::{EditCommand, TransformProperty};
    let portrait = base.portrait.as_ref().ok_or("立ち絵を選択してください")?;
    if base.preview_locked || base.manual_pose || !base.position_x_keyframes.is_empty() || base.is_expression() {
        return Err("既存の演出は上書きできません".into());
    }
    let end = base.start_frame.saturating_add(base.duration_frames);
    let mut lines = project.tracks.iter().filter(|t| t.visible && !t.muted).flat_map(|t| &t.clips)
        .filter(|c| !c.hidden && c.start_frame < end && c.start_frame.saturating_add(c.duration_frames) > base.start_frame)
        .filter_map(|c| c.voice.as_ref().filter(|v| v.character != portrait.character)
            .map(|voice| (c.start_frame.max(base.start_frame), c.start_frame.saturating_add(c.duration_frames).min(end), voice.character.as_str())))
        .collect::<Vec<_>>();
    if lines.is_empty() { return Err("相手の話者が見つかりません".into()); }
    lines.sort_unstable_by_key(|line| line.0);
    let other_portraits = project.tracks.iter().filter(|t| t.visible && !t.muted).flat_map(|t| &t.clips)
        .filter(|c| !c.hidden && c.portrait.as_ref().is_some_and(|p| p.role == PortraitRole::Base && p.character != portrait.character))
        .collect::<Vec<_>>();
    let mut commands = Vec::new();
    for (start, end, character) in lines {
        if start >= end { continue; }
        let target_x = other_portraits.iter().find(|c| c.portrait.as_ref().is_some_and(|p| p.character == character
            && c.start_frame < end && c.start_frame.saturating_add(c.duration_frames) > start))
            .map_or(0.0, |c| c.position_x);
        let delta = target_x - base.position_x;
        let lean = delta.signum() * 3.0;
        let last = end - 1;
        for (frame, value) in [(start, base.position_x), (start + (last - start) / 2, base.position_x + lean), (last, base.position_x)] {
            commands.push(EditCommand::SetKeyframe { clip_id: base.id, property: TransformProperty::PositionX, frame, value: Some(value) });
        }
    }
    if commands.is_empty() { return Err("相手の発話区間がありません".into()); }
    Ok(EditCommand::Batch(commands))
}

use svvm_core::portrait_timeline::{base_material, follows_group};
pub(crate) use svvm_core::portrait_timeline::{active_base, covers_pose, linked_base, resolve};

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use super::*;
    use crate::document::{ClipKind, PortraitClip, Track, TrackKind, clip};
    use svvm_core::animation::Keyframe;

    #[test]
    fn idle_breathing_and_gaze_preserve_existing_keys_and_use_speaker_intervals() {
        use crate::document::{PortraitRole, VoiceLine};
        let mut project = Project::sample();
        project.frame_rate_num = 30;
        project.frame_rate_den = 1;
        let mut base = clip(1, "base", 20, 900, ClipKind::Image);
        base.portrait = Some(PortraitClip { character: "A".into(), role: PortraitRole::Base, hide_when_no_speech: false });
        let breath = breathing(&project, &base).unwrap();
        assert!(matches!(&breath, crate::document::EditCommand::Batch(keys)
            if keys.iter().all(|command| matches!(command, crate::document::EditCommand::SetKeyframe { frame, property: crate::document::TransformProperty::Scale, .. } if *frame < 920))
                && keys.len() > 8));
        let mut voice = clip(2, "other", 40, 10, ClipKind::Audio);
        voice.voice = Some(VoiceLine { source: Default::default(), pronounce: None, character: "B".into(),
            text: "hi".into(), spoken_text: "hi".into(), speaker: 1, custom_style: false,
            custom_reading: false, timed_duration: None, custom_tuning: Default::default(), tuning: None });
        project.tracks[0].clips.push(voice);
        let movement = gaze(&project, &base).unwrap();
        assert!(matches!(&movement, crate::document::EditCommand::Batch(keys)
            if keys.len() == 3 && keys.iter().all(|command| matches!(command,
                crate::document::EditCommand::SetKeyframe { property: crate::document::TransformProperty::PositionX, frame, .. } if (40..50).contains(frame)))));
        base.manual_pose = true;
        assert!(breathing(&project, &base).is_err());
        assert!(gaze(&project, &base).is_err());
        base.manual_pose = false;
        base.position_x_keyframes.push(Keyframe { frame: 21, value: 2.0, interpolation: Default::default() });
        assert!(gaze(&project, &base).is_err());
    }

    #[test]
    fn continuous_track_bridges_silence_without_duplicating_or_replacing_dialogues() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("continuous.png")).unwrap();
        std::fs::write(dir.0.join("closed.png"), []).unwrap();
        let mut project = Project::sample();
        project.tracks = (1..=3).map(Track::empty_layer).collect();
        for (start, character) in [(5, "A"), (25, "A"), (45, "B")] {
            let mut voice = clip(start, "line", start, 10, ClipKind::Audio);
            voice.group_id = Some(start);
            voice.voice = Some(crate::document::VoiceLine { source: Default::default(),
                pronounce: None,
                character: character.into(), text: "test".into(), spoken_text: "test".into(),
                speaker: 3, custom_style: false, custom_reading: false, timed_duration: None,
                custom_tuning: Default::default(), tuning: None,
            });
            let mut caption = clip(start + 1, "test", start, 10, ClipKind::Text);
            caption.group_id = Some(start);
            let mut pose = clip(start + 2, "Mouth open", start, 10, ClipKind::Image);
            pose.source = Some(dir.0.join("open.png").to_string_lossy().into_owned());
            pose.group_id = Some(start);
            pose.position_x = start as f32;
            project.tracks[0].clips.push(voice);
            project.tracks[1].clips.push(caption);
            project.tracks[2].clips.push(pose);
        }
        let mut empty = project.clone();
        let mut incoming = std::mem::take(&mut empty.tracks);
        add_continuous(&empty, &mut incoming).unwrap();
        assert_eq!(incoming.len(), 5);
        let mut animated = project.clone();
        animated.tracks = incoming.clone();
        let command = speech_bounce(&animated, &animated.tracks[3].clips[0]).unwrap();
        let mut history = crate::document::History::default();
        history.execute(&mut animated, command).unwrap();
        let base = &animated.tracks[3].clips[0];
        assert_eq!(base.position_y_keyframes.len(), 6);
        assert!(speech_bounce(&animated, base).is_err());
        history.undo(&mut animated).unwrap();
        assert!(animated.tracks[3].clips[0].position_y_keyframes.is_empty());
        let mut auto_history = crate::document::History::default();
        crate::dialogue::place_tracks(&mut empty, &mut auto_history, incoming, false, 0).unwrap();
        let rendered = resolve(&empty).unwrap();
        assert_eq!(rendered.tracks[3].clips.iter().map(|c| (c.start_frame, c.duration_frames))
            .collect::<Vec<_>>(), [(5, 10), (15, 10), (25, 10)]);
        assert!(rendered.tracks[3].clips[1].source.as_ref().unwrap().ends_with("closed.png"));
        assert_eq!(rendered.tracks[4].clips[0].name, "B");
        assert!(rendered.tracks[2].clips.iter().all(|c| c.hidden));
        let mut next = project.tracks.clone();
        add_continuous(&empty, &mut next).unwrap();
        assert_eq!(next.len(), 3);
        auto_history.undo(&mut empty).unwrap();
        assert!(empty.tracks.iter().all(|t| t.clips.is_empty()));
        let smile = dir.0.join("smile");
        std::fs::create_dir(&smile).unwrap();
        std::fs::write(smile.join("closed.png"), []).unwrap();
        project.tracks[2].clips[0].source = Some(smile.join("open.png").to_string_lossy().into_owned());
        let single = portrait_track(&project, &project.tracks[2].clips[1], true).unwrap();
        assert_eq!((single.clips[0].start_frame, single.clips[0].duration_frames), (25, 10));
        assert_eq!(single.clips[0].group_id, project.tracks[0].clips[1].group_id);
        let track = portrait_track(&project, &project.tracks[2].clips[1], false).unwrap();
        let base = &track.clips[0];
        assert_eq!((base.start_frame, base.duration_frames, base.position_x, base.group_id), (5, 30, 25., None));
        let mut history = crate::document::History::default();
        history.execute(&mut project, crate::document::EditCommand::AddTracks { tracks: vec![track] }).unwrap();
        assert!(portrait_track(&project, &project.tracks[2].clips[0], false).unwrap_err().contains("すでに"));
        let resolved = resolve(&project).unwrap();
        assert_eq!(resolved.tracks[3].clips.iter().map(|c| (c.start_frame, c.source.as_ref().unwrap().ends_with("closed.png")))
            .collect::<Vec<_>>(), [(5, false), (15, true), (25, false)]);
        assert!(!resolved.tracks[2].clips[2].hidden);
        assert!(resolved.tracks[2].clips[0].hidden);
        assert_eq!(resolved.tracks[3].clips[0].source, project.tracks[2].clips[0].source);
        assert_eq!(active_base(&project, &project.tracks[2].clips[0], 5), Some((3, project.tracks[3].clips[0].id)));
        let restored: Project = serde_json::from_value(serde_json::to_value(&project).unwrap()).unwrap();
        assert!(resolve(&restored).unwrap().tracks[2].clips[0].hidden);
        let mut added = project.tracks[..3].to_vec();
        for layer in &mut added {
            layer.id += 100;
            layer.clips.truncate(1);
            layer.clips[0].start_frame = 50;
            layer.clips[0].id += 100;
            layer.clips[0].group_id = Some(100);
        }
        let mut isolated = project.clone();
        isolated.tracks[3] = single;
        assert!(extensions(&isolated, &added).is_empty());
        let rendered = resolve(&isolated).unwrap();
        assert!(!rendered.tracks[2].clips[0].hidden);
        assert!(rendered.tracks[2].clips[1].hidden);
        // Same speaker, simultaneous lines with different expressions on separate layers.
        for i in 0..3 {
            let mut layer = Track::empty_layer(10 + i as u64);
            let mut part = isolated.tracks[i].clips.remove(0);
            part.start_frame = 25;
            layer.clips.push(part);
            isolated.tracks.push(layer);
        }
        isolated.current_frame = 0;
        let pose = &isolated.tracks[6].clips[0];
        assert_eq!(linked_base(&isolated, std::slice::from_ref(pose)), None);
        assert!(!resolve(&isolated).unwrap().tracks[6].clips[0].hidden);
        let second = portrait_track(&isolated, pose, true).unwrap();
        isolated.tracks.push(second);
        let rendered = resolve(&isolated).unwrap();
        for (pose_layer, base_layer) in [(2, 3), (6, 7)] {
            let pose = &isolated.tracks[pose_layer].clips[0];
            let base = &rendered.tracks[base_layer].clips[0];
            assert_eq!(base.source, pose.source);
            assert!(rendered.tracks[pose_layer].clips[0].hidden);
            assert_eq!(active_base(&isolated, pose, 0), None);
            assert_eq!(active_base(&isolated, pose, 25), Some((base_layer, base.id)));
            assert_eq!(linked_base(&isolated, std::slice::from_ref(pose)), Some((base_layer, base.id)));
            assert!(portrait_track(&isolated, pose, true).is_err());
        }
        for preferred in [0, 3] {
            crate::dialogue::place_tracks(&mut project, &mut history, added.clone(), false, preferred).unwrap();
            assert_eq!(project.tracks[3].clips.len(), 1);
            assert_eq!(project.tracks[3].clips[0].duration_frames, 55);
            history.undo(&mut project).unwrap();
            assert_eq!(project.tracks[3].clips[0].duration_frames, 30);
            history.redo(&mut project).unwrap();
            assert_eq!(project.tracks[3].clips[0].duration_frames, 55);
            history.undo(&mut project).unwrap();
        }
        project.tracks[3].clips[0].preview_locked = true;
        assert!(extensions(&project, &added).is_empty());
        project.tracks[3].clips[0].preview_locked = false;
        project.tracks[3].clips[0].duration_frames = 28;
        assert!(extensions(&project, &added).is_empty());
        project.tracks[3].clips[0].duration_frames = 30;
        project.tracks[3].clips.push(clip(200, "other", 40, 5, ClipKind::Image));
        assert!(extensions(&project, &added).is_empty());
        project.tracks[3].clips.pop();
        history.undo(&mut project).unwrap();
        assert_eq!(project.used_layers(), 3);
        assert!(matches!(resolve(&project).unwrap(), Cow::Borrowed(_)));
    }

    #[test]
    fn overlapping_mouths_follow_voice_layer_not_pose_track_order() {
        let mut project = Project::sample();
        let mut base = clip(1, "base", 0, 10, ClipKind::Image);
        base.source = Some("A/closed.png".into());
        base.follow_expressions = true;
        base.portrait = Some(PortraitClip {
            character: "A".into(), role: PortraitRole::Base, hide_when_no_speech: false,
        });
        let voice = |id, group| {
            let mut clip = clip(id, "line", 0, 10, ClipKind::Audio);
            clip.group_id = Some(group);
            clip.voice = Some(crate::document::VoiceLine { source: Default::default(),
                pronounce: None, character: "A".into(), text: "line".into(), spoken_text: "line".into(),
                custom_reading: false, custom_style: false, timed_duration: None,
                custom_tuning: Default::default(), speaker: 3, tuning: None,
            });
            clip
        };
        let mut high_pose = clip(4, "Mouth open", 0, 10, ClipKind::Image);
        high_pose.source = Some("B/open.png".into());
        high_pose.group_id = Some(20);
        let mut low_pose = clip(5, "Mouth open", 0, 10, ClipKind::Image);
        low_pose.source = Some("A/open.png".into());
        low_pose.group_id = Some(10);
        project.tracks = vec![
            Track::empty_layer(1),
            Track::empty_layer(2),
            Track::empty_layer(3),
            Track::empty_layer(4),
            Track::empty_layer(5),
        ];
        project.tracks[0].clips.push(base);
        project.tracks[1].clips.push(voice(2, 10));
        project.tracks[2].clips.push(voice(3, 20));
        project.tracks[3].clips.push(high_pose);
        project.tracks[4].clips.push(low_pose);

        let resolved = resolve(&project).unwrap();
        assert_eq!(resolved.tracks[0].clips[0].source.as_deref(), Some("B/open.png"));
    }

    #[test]
    fn continuous_portrait_uses_only_overlapping_mouth_frames_and_keeps_expression_priority() {
        let mut project = Project::sample();
        let mut base = clip(1, "base", 4, 8, ClipKind::Image);
        base.source = Some("A/closed.png".into());
        base.position_x = 150.;
        base.portrait = Some(PortraitClip { character: "A".into(), role: PortraitRole::Base, hide_when_no_speech: false });
        let mut voice = clip(2, "line", 0, 15, ClipKind::Audio);
        voice.group_id = Some(3);
        voice.source = Some("voice.wav".into());
        voice.voice = Some(crate::document::VoiceLine { source: Default::default(),
            pronounce: None,
            character: "A".into(), text: "line".into(), spoken_text: "line".into(),
            custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(),
            speaker: 3, tuning: None,
        });
        let mut mouth = clip(3, "Mouth open", 0, 8, ClipKind::Image);
        mouth.source = Some("A/open.png".into());
        mouth.group_id = Some(3);
        let mut blink = clip(4, "Blink (mouth closed)", 8, 7, ClipKind::Image);
        blink.source = Some("A/blink-closed.png".into());
        blink.group_id = Some(3);
        let mut face = clip(5, "happy", 6, 1, ClipKind::Image);
        face.source = Some("happy.png".into());
        face.portrait = Some(PortraitClip { character: "A".into(), role: PortraitRole::Expression, hide_when_no_speech: false });
        project.tracks = vec![
            crate::document::track(1, "base", TrackKind::Video, vec![base]),
            crate::document::track(2, "voice", TrackKind::Audio, vec![voice]),
            crate::document::track(3, "poses", TrackKind::Video, vec![mouth, blink]),
            crate::document::track(4, "face", TrackKind::Video, vec![face]),
        ];
        {
            let resolved = resolve(&project).unwrap();
            for part in &resolved.tracks[0].clips {
                assert_eq!(part.portrait_fade_span, Some((4, 8)));
            }
            for frame in 0..15 {
                let pose = &project.tracks[2].clips[usize::from(frame >= 8)];
                assert_eq!(active_base(&project, pose, frame), (4..12).contains(&frame).then_some((0, 1)));
                let shown: Vec<_> = resolved.tracks.iter().flat_map(|t| &t.clips)
                    .filter(|c| !c.hidden && matches!(c.kind, ClipKind::Image)
                        && c.start_frame <= frame && frame < c.start_frame + c.duration_frames)
                    .map(|c| (c.source.as_deref().unwrap(), c.position_x)).collect();
                let image = match frame { 6 => "happy.png", 0..=7 => "A/open.png", _ => "A/blink-closed.png" };
                assert_eq!(shown, [(image, if (4..12).contains(&frame) { 150. } else { 0. })]);
            }
        }
        assert_eq!(project.tracks[0].clips[0].source.as_deref(), Some("A/closed.png"));
        project.tracks.pop();
        project.tracks[1].clips[0].speed_keyframes = [(0, 200.), (6, -100.)].into_iter()
            .map(|(frame, value)| svvm_core::animation::Keyframe { frame, value, interpolation: svvm_core::animation::InterpolationMode::Step }).collect();
        {
            let resolved = resolve(&project).unwrap();
            let source = |frame| resolved.tracks[0].clips.iter().find(|c| c.start_frame <= frame && frame < c.start_frame + c.duration_frames)
                .unwrap().source.as_deref().unwrap();
            assert_eq!(source(4), "A/blink-closed.png");
            assert_eq!(source(10), "A/blink-closed.png");
            assert_eq!(source(11), "A/open.png");
        }
        project.tracks[1].clips[0].speed_keyframes.clear();
        project.tracks[0].clips[0].source = Some("B/closed.png".into());
        assert!(matches!(resolve(&project).unwrap(), Cow::Borrowed(_)));
        project.tracks[0].clips[0].source = Some("A/closed.png".into());
        project.tracks[1].clips[0].voice.as_mut().unwrap().character = "B".into();
        assert!(matches!(resolve(&project).unwrap(), Cow::Borrowed(_)));
    }

    #[test]
    fn timed_expression_replaces_base_source_without_losing_base_motion() {
        let mut project = Project::sample();
        let mut base = clip(1, "base", 0, 20, ClipKind::Image);
        base.source = Some("base.png".into());
        base.portrait = Some(PortraitClip {
            character: "A".into(),
            role: PortraitRole::Base,
            hide_when_no_speech: false,
        });
        base.position_x = 12.0;
        base.position_x_keyframes = vec![
            Keyframe {
                frame: 0,
                value: 12.0,
                interpolation: Default::default(),
            },
            Keyframe {
                frame: 20,
                value: 80.0,
                interpolation: Default::default(),
            },
        ];
        let mut face = clip(2, "happy", 5, 4, ClipKind::Image);
        face.source = Some("happy.png".into());
        face.portrait = Some(PortraitClip {
            character: "A".into(),
            role: PortraitRole::Expression,
            hide_when_no_speech: false,
        });
        project.tracks = vec![
            Track {
                audio: Default::default(),
                id: 1,
                name: "portrait".into(),
                kind: TrackKind::Video,
                visible: true,
                muted: false,
                color_argb: 0,
                volume: 100.0,
                clips: vec![base],
            },
            Track {
                audio: Default::default(),
                id: 2,
                name: "face".into(),
                kind: TrackKind::Video,
                visible: true,
                muted: false,
                color_argb: 0,
                volume: 100.0,
                clips: vec![face],
            },
        ];
        let Cow::Owned(resolved) = resolve(&project).unwrap() else {
            panic!("expected resolved project")
        };
        let bases = &resolved.tracks[0].clips;
        assert_eq!(
            bases
                .iter()
                .map(|clip| (clip.start_frame, clip.duration_frames))
                .collect::<Vec<_>>(),
            [(0, 5), (5, 4), (9, 11)]
        );
        assert_eq!(bases[1].source.as_deref(), Some("happy.png"));
        assert_eq!(
            bases[1].position_x_keyframes,
            project.tracks[0].clips[0].position_x_keyframes
        );
        assert!(resolved.tracks[1].clips.iter().all(|clip| clip.hidden));

        let mut voice = clip(3, "line", 6, 2, ClipKind::Audio);
        voice.source = Some("line.wav".into());
        voice.voice = Some(crate::document::VoiceLine { source: Default::default(),
            pronounce: None,
            character: "A".into(), text: "line".into(), spoken_text: "line".into(),
            custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(),
            speaker: 3, tuning: None,
        });
        project.tracks.push(crate::document::track(3, "voice", TrackKind::Audio, vec![voice]));
        let visible = |project: &Project| {
            resolve(project).unwrap().tracks[0].clips.iter()
                .filter(|c| c.source.as_deref() == Some("happy.png"))
                .flat_map(|c| c.start_frame..c.start_frame + c.duration_frames)
                .collect::<Vec<_>>()
        };
        assert_eq!(visible(&project), [5, 8]);
        project.tracks.swap(1, 2);
        assert_eq!(visible(&project), [5, 6, 7, 8]);
        project.tracks[0].clips[0].group_id = Some(9);
        project.tracks[1].clips[0].group_id = Some(9);
        project.additional_scenes.push(Project::sample());
        let multi = resolve(&project).unwrap();
        assert_eq!(visible(&project), [5, 6, 7, 8]);
        assert!(multi.tracks[0].clips.iter().all(|part| part.group_id == Some(9)
            && part.portrait_fade_span == Some((0, 20))));
        assert_eq!(multi.tracks[1].clips[0].group_id, Some(9));
        assert_eq!(multi.additional_scenes.len(), 1);
        assert_eq!(project.tracks[0].clips.len(), 1);
    }

    #[test]
    fn hide_when_no_speech_splits_by_matching_visible_voice_and_preserves_expression_priority() {
        let mut project = Project::sample();
        let mut base = clip(1, "base", 0, 20, ClipKind::Image);
        base.source = Some("base.png".into());
        base.portrait = Some(PortraitClip {
            character: "A".into(),
            role: PortraitRole::Base,
            hide_when_no_speech: true,
        });
        let mut expression = clip(2, "happy", 5, 4, ClipKind::Image);
        expression.source = Some("happy.png".into());
        expression.portrait = Some(PortraitClip {
            character: "A".into(),
            role: PortraitRole::Expression,
            hide_when_no_speech: false,
        });
        let mut voice = clip(3, "line", 6, 2, ClipKind::Audio);
        voice.voice = Some(crate::document::VoiceLine { source: Default::default(),
            pronounce: None,
            character: "A".into(), text: "line".into(), spoken_text: "line".into(),
            custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(),
            speaker: 3, tuning: None,
        });
        project.tracks = vec![
            Track {
                audio: Default::default(),
                id: 1,
                name: "portrait".into(),
                kind: TrackKind::Video,
                visible: true,
                muted: false,
                color_argb: 0,
                volume: 100.0,
                clips: vec![base],
            },
            Track {
                audio: Default::default(),
                id: 3,
                name: "voice".into(),
                kind: TrackKind::Audio,
                visible: true,
                muted: false,
                color_argb: 0,
                volume: 100.0,
                clips: vec![voice],
            },
            Track {
                audio: Default::default(),
                id: 2,
                name: "face".into(),
                kind: TrackKind::Video,
                visible: true,
                muted: false,
                color_argb: 0,
                volume: 100.0,
                clips: vec![expression],
            },
        ];
        let Cow::Owned(resolved) = resolve(&project).unwrap() else {
            panic!("expected resolved project")
        };
        let base = &resolved.tracks[0].clips;
        assert_eq!(
            base.iter().map(|clip| (clip.start_frame, clip.duration_frames, clip.hidden)).collect::<Vec<_>>(),
            [(0, 5, true), (5, 1, true), (6, 2, false), (8, 1, true), (9, 11, true)]
        );
        assert_eq!(base[2].source.as_deref(), Some("happy.png"));

        project.tracks[1].visible = false;
        assert!(resolve(&project).unwrap().tracks[0].clips.iter().all(|clip| clip.hidden));
        project.tracks[1].visible = true;
        project.tracks[2].visible = false;
        let Cow::Owned(resolved) = resolve(&project).unwrap() else {
            panic!("expected resolved project")
        };
        assert_eq!(
            resolved.tracks[0].clips.iter()
                .map(|clip| (clip.start_frame, clip.duration_frames, clip.hidden))
                .collect::<Vec<_>>(),
            [(0, 6, true), (6, 2, false), (8, 12, true)]
        );
    }

    #[test]
    fn orphan_expression_is_hidden_without_shortening_the_timeline() {
        let mut project = Project::sample();
        let mut face = clip(2, "happy", 5, 40, ClipKind::Image);
        face.portrait = Some(PortraitClip {
            character: "missing".into(),
            role: PortraitRole::Expression,
            hide_when_no_speech: false,
        });
        project.tracks[0].clips = vec![face];

        let Cow::Owned(resolved) = resolve(&project).unwrap() else {
            panic!("expected resolved project")
        };
        let face = &resolved.tracks[0].clips[0];
        assert!(face.hidden);
        assert_eq!((face.start_frame, face.duration_frames), (5, 40));
    }

    #[test]
    fn voice_face_resolves_over_portrait_without_overriding_expressions() {
        use crate::document::{ClipEffect, VoiceFace, VoiceLine};

        let mut project = Project::sample();
        let mut base = clip(1, "base", 0, 16, ClipKind::Image);
        base.source = Some("base.png".into());
        base.portrait = Some(PortraitClip {
            character: "A".into(),
            role: PortraitRole::Base,
            hide_when_no_speech: false,
        });
        let voice_line = || VoiceLine { source: Default::default(), character: "A".into(), text: "line".into(), spoken_text: "line".into(),
        custom_reading: false, custom_style: false, timed_duration: None,
        custom_tuning: Default::default(), speaker: 3, tuning: None, pronounce: None };
        let mut voice = clip(2, "speech", 2, 6, ClipKind::Audio);
        voice.source = Some("speech.wav".into());
        voice.voice = Some(voice_line());
        voice.voice_face = Some(Box::new(VoiceFace {
            source: Some("voice-face.png".into()),
            effects: vec![ClipEffect::Grayscale],
        }));
        let mut effect_only = clip(3, "effect-only speech", 8, 2, ClipKind::Audio);
        effect_only.source = Some("effect-only.wav".into());
        effect_only.voice = Some(voice_line());
        effect_only.voice_face = Some(Box::new(VoiceFace {
            source: None,
            effects: vec![ClipEffect::Invert],
        }));
        let mut normal_voice = clip(4, "ordinary speech", 12, 2, ClipKind::Audio);
        normal_voice.source = Some("ordinary.wav".into());
        normal_voice.voice = Some(voice_line());
        let mut higher_voice = clip(6, "higher ordinary speech", 7, 1, ClipKind::Audio);
        higher_voice.source = Some("higher.wav".into());
        higher_voice.voice = Some(voice_line());
        let mut expression = clip(5, "happy", 4, 2, ClipKind::Image);
        expression.source = Some("expression.png".into());
        expression.portrait = Some(PortraitClip {
            character: "A".into(),
            role: PortraitRole::Expression,
            hide_when_no_speech: false,
        });
        project.tracks = vec![
            Track {
                audio: Default::default(),
                id: 1, name: "portrait".into(), kind: TrackKind::Video,
                visible: true, muted: false, color_argb: 0, volume: 100.0,
                clips: vec![base],
            },
            Track {
                audio: Default::default(),
                id: 2, name: "voice".into(), kind: TrackKind::Audio,
                visible: true, muted: false, color_argb: 0, volume: 100.0,
                clips: vec![voice, effect_only, normal_voice],
            },
            Track {
                audio: Default::default(),
                id: 3, name: "expression".into(), kind: TrackKind::Video,
                visible: true, muted: false, color_argb: 0, volume: 100.0,
                clips: vec![expression],
            },
            Track {
                audio: Default::default(),
                id: 4, name: "higher voice".into(), kind: TrackKind::Audio,
                visible: true, muted: false, color_argb: 0, volume: 100.0,
                clips: vec![higher_voice],
            },
        ];

        let resolved = resolve(&project).unwrap();
        let parts = &resolved.tracks[0].clips;
        assert_eq!(
            parts.iter().map(|part| {
                (part.start_frame, part.duration_frames, part.source.as_deref())
            }).collect::<Vec<_>>(),
            [
                (0, 2, Some("base.png")),
                (2, 2, Some("voice-face.png")),
                (4, 2, Some("expression.png")),
                (6, 1, Some("voice-face.png")),
                (7, 1, Some("base.png")),
                (8, 2, Some("base.png")),
                (10, 6, Some("base.png")),
            ]
        );
        assert_eq!(parts[1].effects, [ClipEffect::Grayscale]);
        assert!(parts[2].effects.is_empty());
        assert_eq!(parts[3].effects, [ClipEffect::Grayscale]);
        assert!(parts[4].effects.is_empty());
        assert_eq!(parts[5].effects, [ClipEffect::Invert]);
        assert!(parts[6..].iter().all(|part| part.effects.is_empty()));
        assert_eq!(resolved.tracks[1].clips[0].source.as_deref(), Some("speech.wav"));
        assert_eq!(resolved.tracks[1].clips[2].source.as_deref(), Some("ordinary.wav"));
        assert!(resolved.tracks[2].clips.iter().all(|part| part.hidden));
    }

    #[test]
    fn partial_expression_spans_successive_matching_bases() {
        let mut project = Project::sample();
        let base = |id, start| {
            let mut clip = clip(id, "base", start, 4, ClipKind::Image);
            clip.source = Some("base.png".into());
            clip.portrait = Some(PortraitClip {
                character: "A".into(),
                role: PortraitRole::Base,
                hide_when_no_speech: false,
            });
            clip
        };
        let mut expression = clip(3, "happy", 6, 6, ClipKind::Image);
        expression.source = Some("happy.png".into());
        expression.portrait = Some(PortraitClip {
            character: "A".into(),
            role: PortraitRole::Expression,
            hide_when_no_speech: false,
        });
        project.tracks = vec![
            Track {
                audio: Default::default(),
                id: 1,
                name: "portrait".into(),
                kind: TrackKind::Video,
                visible: true,
                muted: false,
                color_argb: 0,
                volume: 100.0,
                clips: vec![base(1, 4), base(2, 10)],
            },
            Track {
                audio: Default::default(),
                id: 2,
                name: "face".into(),
                kind: TrackKind::Video,
                visible: true,
                muted: false,
                color_argb: 0,
                volume: 100.0,
                clips: vec![expression],
            },
        ];

        let Cow::Owned(resolved) = resolve(&project).unwrap() else {
            panic!("expected resolved project")
        };
        assert_eq!(
            resolved.tracks[0]
                .clips
                .iter()
                .map(|clip| (clip.start_frame, clip.duration_frames, clip.source.as_deref()))
                .collect::<Vec<_>>(),
            [
                (4, 2, Some("base.png")),
                (6, 2, Some("happy.png")),
                (10, 2, Some("happy.png")),
                (12, 2, Some("base.png")),
            ]
        );
        assert!(resolved.tracks[1].clips[0].hidden);
        assert_eq!(
            (resolved.tracks[1].clips[0].start_frame, resolved.tracks[1].clips[0].duration_frames),
            (6, 6)
        );
    }
}
