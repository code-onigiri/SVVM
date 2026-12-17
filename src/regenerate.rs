use crate::document::{Clip, ClipKind, EditCommand, Project, Track};
use std::path::Path;

pub(crate) fn editor_pair<'a>(project: &'a Project, selected: &Clip) -> Option<(&'a Clip, &'a Clip)> {
    let group = selected.group_id?;
    let mut audio = None;
    let mut caption = None;
    for clip in project.tracks.iter().flat_map(|track| &track.clips).filter(|c| c.group_id == Some(group)) {
        if clip.preview_locked { return None; }
        match clip.kind {
            ClipKind::Audio if clip.voice.is_some() && audio.is_none() => audio = Some(clip),
            ClipKind::Text if clip.timer.is_none() && caption.is_none() => caption = Some(clip),
            ClipKind::Image => {}
            _ => return None,
        }
    }
    let (audio, caption) = (audio?, caption?);
    (audio.start_frame == caption.start_frame && audio.duration_frames == caption.duration_frames
        && (selected.id == audio.id || selected.id == caption.id || portrait_voice_id(project, selected) == Some(audio.id)))
        .then_some((audio, caption))
}

struct Dialogue<'a> {
    audio: (u64, &'a Clip),
    caption: (u64, &'a Clip),
    poses: Vec<(u64, &'a Clip)>,
    base: Option<(u64, &'a Clip)>,
}

fn dialogue(project: &Project, voice_id: u64) -> Result<Dialogue<'_>, String> {
    let all = || project.tracks.iter().flat_map(|track| track.clips.iter().map(move |clip| (track.id, clip)));
    let audio = all().find(|(_, clip)| clip.id == voice_id && matches!(clip.kind, ClipKind::Audio) && clip.voice.is_some())
        .ok_or("再生成する音声が見つかりません。")?;
    let group = audio.1.group_id.ok_or("音声がグループ化されていません。")?;
    let audio_end = audio.1.start_frame.checked_add(audio.1.duration_frames).ok_or("音声範囲がタイムラインを超えています。")?;
    let mut caption = None;
    let mut poses = Vec::new();
    let mut base = None;
    for (track, clip) in all().filter(|(_, c)| c.group_id == Some(group)) {
        if clip.id == voice_id {
            if clip.preview_locked { return Err("グループ内にロックされたアイテムがあります。".into()); }
            continue;
        }
        match clip.kind {
            ClipKind::Text if clip.timer.is_none() && caption.is_none() && clip.start_frame == audio.1.start_frame
                && clip.duration_frames == audio.1.duration_frames => {
                    if clip.preview_locked { return Err("グループ内にロックされたアイテムがあります。".into()); }
                    caption = Some((track, clip));
                }
            ClipKind::Image if clip.single_dialogue && clip.portrait.as_ref().is_some_and(|p|
                p.role == crate::document::PortraitRole::Base && p.character == audio.1.voice.as_ref().unwrap().character) => {
                if clip.preview_locked || base.is_some() || clip.start_frame != audio.1.start_frame
                    || clip.duration_frames != audio.1.duration_frames {
                    return Err("セリフに連動する立ち絵の範囲とロックを確認してください。".into());
                }
                base = Some((track, clip));
            }
            // A group can contain independent images. Only generated mouth/blink runs
            // inside the dialogue are eligible for replacement.
            ClipKind::Image => {
                if is_pose_name(&clip.name) {
                    let pose_end = clip.start_frame.checked_add(clip.duration_frames).ok_or("立ち絵範囲がタイムラインを超えています。")?;
                    if clip.start_frame < audio_end && pose_end > audio.1.start_frame {
                        if clip.preview_locked { return Err("グループ内にロックされたアイテムがあります。".into()); }
                        poses.push((track, clip));
                    }
                }
            }
            _ => return Err("セリフ以外のアイテムが含まれるか、字幕と音声の範囲が異なります。".into()),
        }
    }
    let caption = caption.ok_or("対応する字幕がありません。")?;
    poses.sort_unstable_by_key(|(_, clip)| clip.start_frame);
    if let Some(&(track, first)) = poses.first()
        && (poses.iter().any(|(layer, pose)| *layer != track || !same_pose(first, pose))
            || poses.windows(2).any(|pair| pair[0].1.start_frame + pair[0].1.duration_frames != pair[1].1.start_frame)
            || first.start_frame < audio.1.start_frame
            || poses.last().is_some_and(|(_, last)| last.start_frame + last.duration_frames > audio_end))
    {
        return Err("立ち絵の一部が手動で変更されているため再生成できません。".into());
    }
    Ok(Dialogue { audio, caption, poses, base })
}

// Only replace generated runs. Never discard a hand-edited pose or an unrelated grouped image.
pub(crate) fn generated_pose(clip: &Clip) -> bool {
    if !matches!(clip.kind, ClipKind::Image) { return false; }
    let Some(source) = clip.source.as_deref().map(Path::new) else { return false };
    if clip.manual_pose {
        return is_pose_name(&clip.name);
    }
    pose_matches(source, &clip.name)
}

pub(crate) fn is_pose_name(name: &str) -> bool {
    matches!(name, "Mouth open" | "Mouth closed" | "Blink (mouth open)" | "Blink (mouth closed)")
        || crate::lipsync::VOWEL_POSES.iter().any(|(_, pose, _, blink)| name == *pose || name == *blink)
}

pub(crate) fn pose_name(source: &Path) -> Option<&'static str> {
    match crate::lipsync::pose_file(source)? {
        "open.png" => Some("Mouth open"),
        "closed.png" => Some("Mouth closed"),
        "blink-open.png" => Some("Blink (mouth open)"),
        "blink-closed.png" => Some("Blink (mouth closed)"),
        file => crate::lipsync::VOWEL_POSES.iter().find_map(|(normal_file, normal_pose, blink_file, blink_pose)| {
            (file == *normal_file).then_some(*normal_pose)
                .or_else(|| (file == *blink_file).then_some(*blink_pose))
        }),
    }
}

pub(crate) fn pose_matches(source: &Path, name: &str) -> bool {
    let Some(actual) = pose_name(source) else { return false };
    actual == name || crate::lipsync::VOWEL_POSES.iter().any(|(_, pose, _, blink_pose)| {
        (name == *pose && actual == "Mouth open") || (name == *blink_pose && actual == "Blink (mouth open)")
    })
}

pub(crate) fn matching_poses(first: &Clip, next: &Clip) -> bool {
    first.group_id.is_some() && first.group_id == next.group_id
        && first.preview_locked == next.preview_locked
        && generated_pose(first) && generated_pose(next)
        && first.start_frame.checked_add(first.duration_frames) == Some(next.start_frame)
        && same_pose(first, next)
}

fn same_pose(first: &Clip, pose: &Clip) -> bool {
    if !generated_pose(first) || !generated_pose(pose) { return false; }
    let source = Path::new(pose.source.as_deref().unwrap());
    let unchanged = |clip: &Clip| {
        clip.remark.is_empty()
            && clip.transition.is_none() && clip.transition_before_effects.is_empty()
            && clip.transition_after_effects.is_empty()
            && clip.animation_frames().next().is_none()
    };
    unchanged(first) && unchanged(pose)
        && first.fade == pose.fade
        && pose.effects == first.effects
        && first.manual_pose == pose.manual_pose
        && (first.manual_pose || source.parent() == first.source.as_deref().and_then(|path| Path::new(path).parent()))
        && pose.source_start_frame == first.source_start_frame
        && pose.portrait == first.portrait
        && pose.position_x == first.position_x && pose.position_y == first.position_y
        && pose.scale == first.scale && pose.rotation == first.rotation && pose.opacity == first.opacity
        && pose.flip_horizontal == first.flip_horizontal && pose.native_image_size == first.native_image_size
        && pose.depth == first.depth && pose.blend == first.blend && pose.hidden == first.hidden
        && pose.always_on_top == first.always_on_top && pose.clipping == first.clipping
        && pose.item_color == first.item_color
}

pub(crate) fn trim_head(project: &Project, voice_id: u64, frame: u64) -> Result<EditCommand, String> {
    let prior = dialogue(project, voice_id)?;
    let voice = prior.audio.1;
    let start = voice.start_frame;
    let end = start + voice.duration_frames;
    if frame >= end { return Err("セリフの長さは1フレーム以上必要です".into()); }
    let offset = if crate::speed::animated(voice) { 0 } else {
        crate::document::source_frame_offset(start.abs_diff(frame), voice.playback)?
    };
    let source = if frame < start {
        voice.source_start_frame.checked_sub(offset)
    } else {
        voice.source_start_frame.checked_add(offset)
    }.ok_or("音声素材の範囲外です")?;
    let mut remove = Vec::new();
    let mut insert = Vec::new();
    for (track, original) in [prior.audio, prior.caption].into_iter().chain(prior.base).chain(prior.poses) {
        remove.push((track, original.id));
        let until = original.start_frame + original.duration_frames;
        if until <= frame { continue; }
        let mut clip = original.clone();
        clip.start_frame = if original.start_frame == start { frame } else { original.start_frame.max(frame) };
        clip.duration_frames = until - clip.start_frame;
        if clip.id == voice_id {
            clip.source_start_frame = source;
            if crate::speed::animated(voice) {
                crate::speed::advance(voice, &mut clip, frame as f64 - start as f64);
            }
        }
        insert.push((track, clip));
    }
    Ok(EditCommand::ReplaceClips { remove, insert, moves: Default::default() })
}

pub(crate) fn retake_sources(project: &Project, voice_id: u64) -> Result<(&Clip, Option<&str>), String> {
    let prior = dialogue(project, voice_id)?;
    if prior.audio.1.playback.looped {
        return Err("ループ再生の音声は再生成できません。".into());
    }
    let folder = prior.poses.first().and_then(|(_, clip)| clip.source.as_deref())
        .and_then(|path| Path::new(path).parent()).and_then(Path::to_str);
    if prior.poses.iter().any(|(_, pose)| pose.manual_pose && pose.source.as_deref().is_some_and(|source| {
        let path = Path::new(source);
        !pose_matches(path, &pose.name) || path.parent().and_then(Path::to_str) != folder
    })) {
        return Err("個別に選んだ口パク画像は自動で再生成できません。先に立ち絵フォルダーを変更してください。".into());
    }
    Ok((prior.audio.1, folder))
}

pub(crate) fn portrait_voice_id(project: &Project, selected: &Clip) -> Option<u64> {
    let group = selected.group_id?;
    if !matches!(selected.kind, ClipKind::Image | ClipKind::Audio | ClipKind::Text) { return None; }
    let mut voices = project.tracks.iter().flat_map(|track| &track.clips)
        .filter(|clip| clip.group_id == Some(group) && matches!(clip.kind, ClipKind::Audio) && clip.voice.is_some());
    let voice_id = voices.next()?.id;
    if voices.next().is_some() { return None; }
    let dialogue = dialogue(project, voice_id).ok()?;
    (!dialogue.poses.is_empty() && (selected.id == voice_id
        || selected.id == dialogue.caption.1.id
        || dialogue.base.is_some_and(|(_, base)| base.id == selected.id)
        || dialogue.poses.iter().any(|(_, clip)| clip.id == selected.id)))
        .then_some(voice_id)
}

pub(crate) fn portrait_info(project: &Project, voice_id: u64) -> Option<(std::path::PathBuf, bool)> {
    let poses = dialogue(project, voice_id).ok()?.poses;
    let folder = Path::new(poses.first()?.1.source.as_deref()?).parent()?;
    let blink = poses.iter().any(|(_, clip)| {
        matches!(clip.name.as_str(), "Blink (mouth open)" | "Blink (mouth closed)")
            || crate::lipsync::VOWEL_POSES.iter().any(|(_, _, _, name)| clip.name == *name)
    });
    Some((folder.to_owned(), blink))
}

pub(crate) fn portrait_replacement(project: &Project, voice_id: u64, images: &crate::lipsync::Images) -> Result<EditCommand, String> {
    let prior = dialogue(project, voice_id)?;
    if prior.poses.is_empty() { return Err("このセリフに立ち絵がありません。".into()); }
    // Retain the edited timing even when the dialogue moved since the last blink.
    let changes = prior.poses.into_iter().map(|(_, clip)| (clip.id, clip.name.as_str()))
        .chain(prior.base.map(|(_, base)| (base.id, "Mouth closed")))
        .map(|(id, name)| {
            let path = images.pose(name).ok_or("変更先に対応するまばたき画像がありません。")?;
            Ok((0, crate::document::MediaTarget::Clip(id), path.to_owned()))
        }).collect::<Result<_, String>>()?;
    Ok(EditCommand::ReplaceMediaSources { changes })
}

pub(crate) fn replacement(project: &Project, voice_id: u64, mut generated: Vec<Track>, ripple: bool) -> Result<EditCommand, String> {
    let prior = dialogue(project, voice_id)?;
    let [audio, captions, images @ ..] = generated.as_mut_slice() else { return Err("音声と字幕の生成に失敗しました。".into()) };
    let fresh = audio.clips.pop().ok_or("音声がありません。")?;
    let text = captions.clips.pop().ok_or("字幕がありません。")?;
    let character_changed = prior.audio.1.voice.as_ref().map(|voice| &voice.character)
        != fresh.voice.as_ref().map(|voice| &voice.character);
    if !character_changed && prior.poses.is_empty() != images.is_empty() {
        return Err("元のセリフと立ち絵の有無が異なります。キャラクター設定を確認してください。".into());
    }
    let mut voice = prior.audio.1.clone();
    voice.duration_frames = fresh.duration_frames;
    voice.source_start_frame = fresh.source_start_frame;
    voice.playback = fresh.playback;
    voice.source = fresh.source;
    voice.recorded = false;
    voice.voice = fresh.voice;
    if character_changed { voice.voice_face = fresh.voice_face; }
    voice.name = fresh.name;
    let mut caption = prior.caption.1.clone();
    crate::caption_layout::refit_dialogue(&mut caption, &text.name, project.width, project.height);
    caption.decorations = crate::document::remap_decorations(&caption.name, &text.name, &caption.decorations);
    caption.name = text.name;
    caption.duration_frames = voice.duration_frames;
    let mut moves = std::collections::HashMap::new();
    let mut extended_base = None;
    let boundary = voice.start_frame + prior.audio.1.duration_frames;
    let delta = i128::from(voice.duration_frames) - i128::from(prior.audio.1.duration_frames);
    if delta != 0 {
        let active = prior.base.or_else(|| {
            let (_, pose) = prior.poses.last()?;
            let (layer, id) = crate::portrait_timeline::active_base(project, pose, boundary - 1)?;
            let track = &project.tracks[layer];
            Some((track.id, track.clips.iter().find(|clip| clip.id == id)?))
        });
        if let Some((track_id, base)) = active {
            let attached = base.single_dialogue && base.start_frame == voice.start_frame
                && base.duration_frames == prior.audio.1.duration_frames;
            if attached || (ripple && base.start_frame <= voice.start_frame) {
                if base.preview_locked { return Err("連動中の立ち絵がロックされています。".into()); }
                let mut resized = base.clone();
                let shift = |frame: u64| u64::try_from(i128::from(frame) + delta)
                    .map_err(|_| "立ち絵の移動先がタイムラインの範囲外です。");
                resized.duration_frames = shift(base.duration_frames)?;
                if delta < 0 && base.animation_frames().any(|f| f >= voice.start_frame + voice.duration_frames && f < boundary) {
                    return Err("短縮する範囲に立ち絵のキーフレームがあります。移動してから再生成してください。".into());
                }
                for frame in resized.animation_frames_mut().filter(|f| **f >= boundary) {
                    *frame = shift(*frame)?;
                }
                extended_base = Some((track_id, resized));
            }
        }
    }
    if ripple && delta != 0 {
        let mut groups = std::collections::HashMap::new();
        for clip in project.tracks.iter().flat_map(|track| &track.clips) {
            let later = clip.start_frame >= boundary;
            if let Some(group) = clip.group_id && groups.insert(group, later).is_some_and(|side| side != later) {
                return Err("セリフの終端をまたぐグループがあります。グループを分けてから再生成してください。".into());
            }
            if later {
                let start = u64::try_from(i128::from(clip.start_frame) + delta).map_err(|_| "移動先がタイムラインの範囲外です。")?;
                moves.insert(clip.id, start);
            }
        }
    }
    let mut remove = vec![(prior.audio.0, voice.id), (prior.caption.0, caption.id)];
    let mut insert = vec![(prior.audio.0, voice), (prior.caption.0, caption)];
    if character_changed && let Some((track, old)) = prior.base {
        remove.push((track, old.id));
        if let Some(pose) = images.first().and_then(|t| t.clips.first()) {
            let mut base = extended_base.map_or_else(|| old.clone(), |(_, base)| base);
            let character = &insert[0].1.voice.as_ref().unwrap().character;
            base.name.clone_from(character);
            base.portrait.as_mut().unwrap().character.clone_from(character);
            base.source = pose.source.as_deref().and_then(|path| Path::new(path).parent())
                .map(|folder| crate::lipsync::pose_path(folder, "closed.png").to_string_lossy().into_owned());
            insert.push((track, base));
        }
    } else if let Some((track, base)) = extended_base {
        remove.push((track, base.id));
        insert.push((track, base));
    }
    remove.extend(prior.poses.iter().map(|(track, pose)| (*track, pose.id)));
    if let Some(images) = images.first_mut() {
        let first = images.clips.first_mut().ok_or("立ち絵が生成されませんでした。")?;
        if let Some(&(track, template)) = prior.poses.first() {
            // Preserve selection, layer and placement. ReplaceClips checks conflicts atomically.
            first.id = template.id;
            insert.extend(images.clips.drain(..).map(|pose| (track, Clip {
                id: pose.id, source: pose.source, name: pose.name,
                start_frame: pose.start_frame, duration_frames: pose.duration_frames, ..template.clone()
            })));
        } else {
            let start = insert[0].1.start_frame;
            let end = start + insert[0].1.duration_frames;
            let layer = project.tracks.iter().find(|track| {
                track.id != prior.audio.0 && track.id != prior.caption.0 && track.visible
                    && track.clips.iter().all(|clip| {
                        let other = moves.get(&clip.id).copied().unwrap_or(clip.start_frame);
                        other >= end || other.saturating_add(clip.duration_frames) <= start
                    })
            }).ok_or("立ち絵を配置できる空きレイヤーがありません。")?;
            insert.extend(images.clips.drain(..).map(|pose| (layer.id, Clip {
                group_id: prior.audio.1.group_id, ..pose
            })));
        }
    }
    Ok(EditCommand::ReplaceClips { remove, insert, moves })
}

#[cfg(test)]
#[test]
fn ripple_retake_preserves_gaps_keys_and_history_without_splitting_groups() {
    use crate::document::{clip, History, Keyframe, VoiceLine};
    let mut project = Project::sample();
    let line = |duration| {
        let mut audio = Track::empty_layer(1);
        let mut text = Track::empty_layer(2);
        audio.clips.push(Clip { portrait: None, voice: Some(VoiceLine { source: Default::default(), character: "A".into(), speaker: 3, text: "声".into(), spoken_text: "声".into(),
            custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(), tuning: None, pronounce: None }),
        source: Some("voice.wav".into()), group_id: Some(1),
        ..clip(1, "A", 0, duration, ClipKind::Audio) });
        text.clips.push(Clip { portrait: None, group_id: Some(1), ..clip(2, "声", 0, duration, ClipKind::Text) });
        vec![audio, text]
    };
    project.tracks = line(10);
    project.tracks[0].clips[0].voice.as_mut().unwrap().timed_duration = Some(10);
    project.tracks[0].clips[0].playback.percent = 150.;
    let mut history = History::default();
    let edit = replacement(&project, 1, line(10), false).unwrap();
    history.execute(&mut project, edit).unwrap();
    assert_eq!(project.tracks[0].clips[0].playback.percent, 100.);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].playback.percent, 150.);
    project.tracks[0].clips[0].voice.as_mut().unwrap().timed_duration = Some(12);
    project.tracks[0].clips[0].source_start_frame = 2;
    assert!(retake_sources(&project, 1).is_ok());
    let edit = replacement(&project, 1, line(10), false).unwrap();
    history.execute(&mut project, edit).unwrap();
    assert_eq!(project.tracks[0].clips[0].source_start_frame, 0);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[0].source_start_frame, 2);
    project.tracks = line(10);
    let pair = |project: &Project| editor_pair(project, &project.tracks[0].clips[0]).map(|(a, c)| (a.id, c.id));
    assert_eq!(pair(&project), Some((1, 2)));
    project.tracks[1].clips[0].preview_locked = true;
    assert_eq!(pair(&project), None);
    project.tracks[1].clips[0].preview_locked = false;
    project.tracks[1].clips[0].duration_frames = 9;
    assert_eq!(pair(&project), None);
    project.tracks[1].clips[0].duration_frames = 10;
    let mut later = clip(3, "次", 12, 10, ClipKind::Text);
    later.group_id = Some(2);
    later.shared_keyframes.push(15);
    later.scale_keyframes.push(Keyframe { frame: 15, value: 50., interpolation: Default::default() });
    project.tracks[1].clips.push(later);
    let mut bgm = Track::empty_layer(3);
    bgm.clips.push(clip(4, "BGM", 0, 50, ClipKind::Audio));
    project.tracks.push(bgm);
    assert!(editor_pair(&project, &project.tracks[2].clips[0]).is_none());
    project.tracks[1].clips[1].group_id = Some(1);
    assert_eq!(pair(&project), None);
    project.tracks[1].clips[1].group_id = Some(2);
    let mut history = History::default();
    for duration in [20, 6] {
        let edit = replacement(&project, 1, line(duration), true).unwrap();
        history.execute(&mut project, edit).unwrap();
        let next = &project.tracks[1].clips[1];
        assert_eq!((next.start_frame, next.shared_keyframes[0], next.scale_keyframes[0].frame),
            (duration + 2, duration + 5, duration + 5));
        assert_eq!(project.tracks[2].clips[0].start_frame, 0);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[1].clips[1].scale_keyframes[0].frame, 15);
        assert_eq!(project.tracks[0].clips[0].duration_frames, 10);
    }
    project.tracks[2].clips[0].group_id = Some(2);
    assert!(replacement(&project, 1, line(20), true).is_err());
}
#[test]
fn portrait_folder_action_rejects_locked_or_ambiguous_groups() {
    use crate::document::{clip, VoiceLine};
    let voice = Clip { portrait: None, group_id: Some(9),
    voice: Some(VoiceLine { source: Default::default(), character: "A".into(), text: "声".into(), spoken_text: "声".into(),
        custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(), speaker: 3, tuning: None, pronounce: None }),
    ..clip(1, "A", 0, 10, ClipKind::Audio) };
    let caption = Clip { portrait: None, group_id: Some(9), ..clip(2, "声", 0, 10, ClipKind::Text) };
    let pose = |id, name: &str, source: &str, start| Clip { portrait: None, group_id: Some(9), source: Some(source.into()),
    ..clip(id, name, start, 5, ClipKind::Image) };
    let closed = pose(3, "Mouth closed", "portrait/closed.png", 0);
    let open = pose(4, "Mouth open", "portrait/open.png", 5);
    let selected = open.clone();
    let mut project = Project::sample();
    project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2), Track::empty_layer(3)];
    project.tracks[0].clips = vec![voice.clone()];
    project.tracks[1].clips = vec![caption];
    project.tracks[2].clips = vec![closed, open];
    let mut unrelated = pose(5, "Decoration", "portrait/decoration.png", 40);
    unrelated.duration_frames = 20;
    project.tracks[2].clips.push(unrelated);
    assert_eq!(portrait_voice_id(&project, &selected), Some(1));
    assert_eq!(editor_pair(&project, &selected).map(|(a, c)| (a.id, c.id)), Some((1, 2)));
    let mut fresh = project.tracks.clone();
    fresh[0].clips[0].source = Some("new.wav".into());
    fresh[2].clips = vec![Clip { duration_frames: 10, ..pose(10, "Mouth open", "portrait/open.png", 0) }];
    for image in &mut project.tracks[2].clips[..2] {
        image.position_x = 33.;
        image.rotation = 15.;
        image.opacity = 80.;
    }
    let mut history = crate::document::History::default();
    let mut shared = project.clone();
    shared.tracks[2].clips.pop();
    let mut base = clip(6, "A", 0, 30, ClipKind::Image);
    base.source = Some("portrait/closed.png".into());
    base.portrait = Some(crate::document::PortraitClip {
        role: crate::document::PortraitRole::Base, character: "A".into(), hide_when_no_speech: false,
    });
    base.shared_keyframes = vec![2, 10, 22];
    shared.tracks.push(Track::empty_layer(4));
    shared.tracks[3].clips.push(base);
    for (duration, ripple, expected, keys) in [(16, true, 36, [2, 16, 28]), (6, true, 26, [2, 6, 18]), (16, false, 30, [2, 10, 22])] {
        let mut generated = fresh.clone();
        for track in &mut generated { track.clips[0].duration_frames = duration; }
        let edit = replacement(&shared, 1, generated, ripple).unwrap();
        history.execute(&mut shared, edit).unwrap();
        assert_eq!(shared.tracks[3].clips[0].duration_frames, expected);
        assert_eq!(shared.tracks[3].clips[0].shared_keyframes, keys);
        history.undo(&mut shared).unwrap();
        assert_eq!(shared.tracks[3].clips[0].duration_frames, 30);
        assert_eq!(shared.tracks[3].clips[0].shared_keyframes, [2, 10, 22]);
    }
    shared.tracks[3].clips[0].single_dialogue = true;
    shared.tracks[3].clips[0].group_id = Some(9);
    shared.tracks[3].clips[0].duration_frames = 10;
    shared.tracks[3].clips[0].shared_keyframes = vec![2, 10];
    assert_eq!(portrait_voice_id(&shared, &shared.tracks[3].clips[0]), Some(1));
    let trim = trim_head(&shared, 1, 1).unwrap();
    history.execute(&mut shared, trim).unwrap();
    assert_eq!(shared.tracks[3].clips[0].start_frame, 1);
    assert_eq!(shared.tracks[3].clips[0].duration_frames, 9);
    history.undo(&mut shared).unwrap();
    let mut changed = fresh.clone();
    changed[0].clips[0].voice.as_mut().unwrap().character = "B".into();
    changed[2].clips[0].source = Some("other/open.png".into());
    let edit = replacement(&shared, 1, changed.clone(), false).unwrap();
    history.execute(&mut shared, edit).unwrap();
    assert_eq!(shared.tracks[3].clips[0].source.as_deref(), Some("other/closed.png"));
    assert_eq!(shared.tracks[3].clips[0].portrait.as_ref().unwrap().character, "B");
    history.undo(&mut shared).unwrap();
    changed.pop();
    let edit = replacement(&shared, 1, changed, false).unwrap();
    history.execute(&mut shared, edit).unwrap();
    assert!(shared.tracks[3].clips.is_empty());
    history.undo(&mut shared).unwrap();
    let mut longer = fresh.clone();
    for track in &mut longer { track.clips[0].duration_frames = 16; }
    let edit = replacement(&shared, 1, longer, false).unwrap();
    history.execute(&mut shared, edit).unwrap();
    assert_eq!(shared.tracks[3].clips[0].duration_frames, 16);
    assert_eq!(shared.tracks[3].clips[0].shared_keyframes, [2, 16]);
    history.undo(&mut shared).unwrap();
    assert_eq!(shared.tracks[3].clips[0].duration_frames, 10);
    let edit = replacement(&project, 1, fresh, false).unwrap();
    history.execute(&mut project, edit).unwrap();
    let item = &project.tracks[2].clips[0];
    assert_eq!((item.id, item.duration_frames, item.position_x, item.rotation, item.opacity), (3, 10, 33., 15., 80.));
    assert_eq!(item.source.as_deref(), Some("portrait/open.png"));
    assert_eq!(project.tracks[2].clips[1].id, 5);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[2].clips[0].source.as_deref(), Some("portrait/closed.png"));
    assert_eq!(project.tracks[2].clips[1].id, 4);
    project.tracks[2].clips[0].duration_frames = 4;
    assert!(retake_sources(&project, 1).is_err());
    project.tracks[2].clips[0].duration_frames = 5;
    project.tracks[2].clips[1].position_x = 0.;
    project.tracks[2].clips[0].position_x = 1.;
    assert!(retake_sources(&project, 1).is_err());
    assert_eq!(portrait_voice_id(&project, &selected), None);
    project.tracks[2].clips[0].position_x = 0.;
    project.tracks[2].clips[0].preview_locked = true;
    assert_eq!(portrait_voice_id(&project, &selected), None);
    project.tracks[2].clips[0].preview_locked = false;
    project.tracks[0].clips.push(Clip { portrait: None, id: 5, ..voice });
    assert_eq!(portrait_voice_id(&project, &selected), None);
}

#[test]
fn character_switch_can_remove_portraits_and_undo() {
    use crate::document::{clip, History, VoiceLine};

    let voice = |character: &str| VoiceLine { source: Default::default(), character: character.into(), speaker: 3, text: "声".into(), spoken_text: "声".into(),
    custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(), tuning: None, pronounce: None };
    let mut project = Project::sample();
    project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2), Track::empty_layer(3)];
    project.tracks[0].clips.push(Clip { group_id: Some(1), voice: Some(voice("A")),
        ..clip(1, "A", 0, 10, ClipKind::Audio) });
    project.tracks[1].clips.push(Clip { group_id: Some(1), ..clip(2, "声", 0, 10, ClipKind::Text) });
    project.tracks[2].clips.push(Clip { group_id: Some(1), source: Some("A/closed.png".into()),
        ..clip(3, "Mouth closed", 0, 10, ClipKind::Image) });

    let generated = |character: &str| {
        let mut audio = Track::empty_layer(11);
        audio.clips.push(Clip { group_id: Some(1), voice: Some(voice(character)),
            ..clip(11, character, 0, 10, ClipKind::Audio) });
        let mut text = Track::empty_layer(12);
        text.clips.push(Clip { group_id: Some(1), ..clip(12, "声", 0, 10, ClipKind::Text) });
        vec![audio, text]
    };

    let mut history = History::default();
    let edit = replacement(&project, 1, generated("B"), false).unwrap();
    history.execute(&mut project, edit).unwrap();
    assert_eq!(project.tracks[2].clips.len(), 0);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[2].clips[0].id, 3);

    // Unchanged characters retain the safeguard against silently losing a portrait.
    assert!(replacement(&project, 1, generated("A"), false).is_err());
}

#[test]
fn character_switch_appearance_uses_a_layer_free_after_ripple_and_undo() {
    use crate::document::{clip, History, VoiceLine};

    let voice = |character: &str| VoiceLine { source: Default::default(), character: character.into(), speaker: 3, text: "声".into(), spoken_text: "声".into(),
    custom_reading: false, custom_style: false, timed_duration: None, custom_tuning: Default::default(), tuning: None, pronounce: None };
    let mut project = Project::sample();
    project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2), Track::empty_layer(3), Track::empty_layer(4)];
    project.tracks[0].clips.push(Clip { group_id: Some(1), voice: Some(voice("A")),
        ..clip(1, "A", 0, 10, ClipKind::Audio) });
    project.tracks[1].clips.push(Clip { group_id: Some(1), ..clip(2, "声", 0, 10, ClipKind::Text) });
    project.tracks[2].clips.push(clip(3, "later", 10, 5, ClipKind::Image));
    let mut audio = Track::empty_layer(11);
    audio.clips.push(Clip { group_id: Some(1), voice: Some(voice("B")),
        ..clip(11, "B", 0, 15, ClipKind::Audio) });
    let mut text = Track::empty_layer(12);
    text.clips.push(Clip { group_id: Some(1), ..clip(12, "声", 0, 15, ClipKind::Text) });
    let mut image = Track::empty_layer(13);
    image.clips.push(Clip { group_id: Some(99), source: Some("B/open.png".into()),
        ..clip(13, "Mouth open", 0, 15, ClipKind::Image) });

    let mut blocked = project.clone();
    blocked.tracks[3].clips.push(clip(4, "occupied", 0, 5, ClipKind::Image));
    let error = replacement(&blocked, 1, vec![audio.clone(), text.clone(), image.clone()], false).unwrap_err();
    assert!(error.contains("空きレイヤー"));

    let mut history = History::default();
    let edit = replacement(&project, 1, vec![audio, text, image], true).unwrap();
    history.execute(&mut project, edit).unwrap();
    let portrait = &project.tracks[2].clips[0];
    assert_eq!((portrait.id, portrait.group_id, portrait.start_frame), (13, Some(1), 0));
    assert_eq!(project.tracks[2].clips[1].start_frame, 15);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[2].clips.len(), 1);
    assert_eq!(project.tracks[2].clips[0].start_frame, 10);
    assert_eq!(project.tracks[0].clips[0].duration_frames, 10);
}

#[test]
fn vowel_pose_fallbacks_are_valid_but_cross_eye_state_fallbacks_are_not() {
    use crate::lipsync::VOWEL_POSES;
    use crate::document::clip;
    for (normal, pose, blink, blink_pose) in VOWEL_POSES {
        assert!(pose_matches(Path::new(normal), pose));
        assert!(pose_matches(Path::new("open.png"), pose));
        assert!(!pose_matches(Path::new("closed.png"), pose));
        assert!(pose_matches(Path::new(blink), blink_pose));
        assert!(pose_matches(Path::new("blink-open.png"), blink_pose));
        assert!(!pose_matches(Path::new("blink-closed.png"), blink_pose));
        assert!(is_pose_name(pose));
        assert!(is_pose_name(blink_pose));

        let fallback = Clip { source: Some("open.png".into()), ..clip(1, pose, 0, 1, ClipKind::Image) };
        assert!(generated_pose(&fallback));
        let mismatch = Clip { source: Some("closed.png".into()), ..fallback };
        assert!(!generated_pose(&mismatch));
    }
}

#[test]
fn adjacent_generated_poses_match_only_when_safe_to_merge() {
    use crate::document::clip;
    let pose = |id, name: &str, source: &str, start| Clip {
        portrait: None, group_id: Some(7), source: Some(source.into()),
        ..clip(id, name, start, 5, ClipKind::Image)
    };
    let first = pose(1, "Mouth closed", "/portrait/closed.png", 0);
    let next = pose(2, "Mouth open", "/portrait/open.png", 5);
    assert!(generated_pose(&first));
    assert!(matching_poses(&first, &next));

    let mut ungrouped = next.clone();
    ungrouped.group_id = None;
    assert!(!matching_poses(&first, &ungrouped));
    let mut locked = next.clone();
    locked.preview_locked = true;
    assert!(!matching_poses(&first, &locked));
    let mut locked_first = first.clone();
    locked_first.preview_locked = true;
    assert!(matching_poses(&locked_first, &locked));
    let mut separated = next.clone();
    separated.start_frame += 1;
    assert!(!matching_poses(&first, &separated));
    let unrelated = pose(3, "Decoration", "/portrait/decoration.png", 5);
    assert!(!generated_pose(&unrelated));
    assert!(!matching_poses(&first, &unrelated));

    let mut edited_first = first.clone();
    edited_first.scale_keyframes.push(crate::document::Keyframe { frame: 0, value: 120., interpolation: Default::default() });
    assert!(!matching_poses(&edited_first, &next));
    let mut edited_next = next.clone();
    edited_next.remark = "手動編集".into();
    assert!(!matching_poses(&first, &edited_next));
    let mut edited_first = first.clone();
    edited_first.remark = "手動編集".into();
    assert!(!matching_poses(&edited_first, &next));
}
