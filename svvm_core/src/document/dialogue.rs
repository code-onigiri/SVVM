use super::{Clip, ClipKind, EditCommand, ItemReplacement, Project};
use std::path::Path;

pub fn pose_files() -> impl Iterator<Item = &'static str> {
    ["closed.png", "open.png", "blink-closed.png", "blink-open.png"].into_iter()
        .chain(VOWEL_POSES.into_iter().flat_map(|(normal, _, blink, _)| [normal, blink]))
}

pub fn pose_file(path: &Path) -> Option<&'static str> {
    if !matches!(path.extension()?.to_str()?, "png" | "apng" | "gif") { return None; }
    let stem = path.file_stem()?.to_str()?;
    pose_files().find(|file| file.strip_suffix(".png") == Some(stem))
}

pub const VOWEL_POSES: [(&str, &str, &str, &str); 5] = [
    ("a.png", "Mouth a", "blink-a.png", "Blink (mouth a)"),
    ("i.png", "Mouth i", "blink-i.png", "Blink (mouth i)"),
    ("u.png", "Mouth u", "blink-u.png", "Blink (mouth u)"),
    ("e.png", "Mouth e", "blink-e.png", "Blink (mouth e)"),
    ("o.png", "Mouth o", "blink-o.png", "Blink (mouth o)"),
];

pub fn editor_pair<'a>(project: &'a Project, selected: &Clip) -> Option<(&'a Clip, &'a Clip)> {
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

pub struct Dialogue<'a> {
    pub audio: (u64, &'a Clip),
    pub caption: (u64, &'a Clip),
    pub poses: Vec<(u64, &'a Clip)>,
    pub base: Option<(u64, &'a Clip)>,
}

pub fn dialogue(project: &Project, voice_id: u64) -> Result<Dialogue<'_>, String> {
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
pub fn generated_pose(clip: &Clip) -> bool {
    if !matches!(clip.kind, ClipKind::Image) { return false; }
    let Some(source) = clip.source.as_deref().map(Path::new) else { return false };
    if clip.manual_pose {
        return is_pose_name(&clip.name);
    }
    pose_matches(source, &clip.name)
}

pub fn is_pose_name(name: &str) -> bool {
    matches!(name, "Mouth open" | "Mouth closed" | "Blink (mouth open)" | "Blink (mouth closed)")
        || VOWEL_POSES.iter().any(|(_, pose, _, blink)| name == *pose || name == *blink)
}

pub fn pose_name(source: &Path) -> Option<&'static str> {
    match pose_file(source)? {
        "open.png" => Some("Mouth open"),
        "closed.png" => Some("Mouth closed"),
        "blink-open.png" => Some("Blink (mouth open)"),
        "blink-closed.png" => Some("Blink (mouth closed)"),
        file => VOWEL_POSES.iter().find_map(|(normal_file, normal_pose, blink_file, blink_pose)| {
            (file == *normal_file).then_some(*normal_pose)
                .or_else(|| (file == *blink_file).then_some(*blink_pose))
        }),
    }
}

pub fn pose_matches(source: &Path, name: &str) -> bool {
    let Some(actual) = pose_name(source) else { return false };
    actual == name || VOWEL_POSES.iter().any(|(_, pose, _, blink_pose)| {
        (name == *pose && actual == "Mouth open") || (name == *blink_pose && actual == "Blink (mouth open)")
    })
}

pub fn matching_poses(first: &Clip, next: &Clip) -> bool {
    first.group_id.is_some() && first.group_id == next.group_id
        && first.preview_locked == next.preview_locked
        && first.start_frame.checked_add(first.duration_frames) == Some(next.start_frame)
        && same_pose(first, next)
}

pub fn same_pose(first: &Clip, pose: &Clip) -> bool {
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



pub fn portrait_voice_id(project: &Project, selected: &Clip) -> Option<u64> {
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



pub fn portrait_run(project: &Project, id: u64) -> Option<&[Clip]> {
    for track in &project.tracks {
        let Some(index) = track.clips.iter().position(|clip| clip.id == id) else { continue };
        let clips = &track.clips;
        let mut start = index;
        let mut end = index + 1;
        while start > 0 && matching_poses(&clips[start - 1], &clips[start]) {
            start -= 1;
        }
        while end < clips.len() && matching_poses(&clips[end - 1], &clips[end]) {
            end += 1;
        }
        return (end - start > 1 || linked_single_pose(project, &clips[index])).then_some(&clips[start..end]);
    }
    None
}

/// Expand a display edit to one undoable change for the entire portrait run.
/// Other commands and clips outside a run pass through unchanged.
pub fn display_command(project: &Project, command: EditCommand) -> EditCommand {
    let clip_id = match command {
        EditCommand::SetClipFade { clip_id, .. } | EditCommand::SetClipDepth { clip_id, .. }
        | EditCommand::SetClipBlend { clip_id, .. } | EditCommand::SetClipHidden { clip_id, .. }
        | EditCommand::SetClipFlipHorizontal { clip_id, .. }
        | EditCommand::SetClipClipping { clip_id, .. } | EditCommand::SetClipAlwaysOnTop { clip_id, .. } => clip_id,
        _ => return command,
    };
    let Some(run) = portrait_run(project, clip_id) else { return command };
    let first = &run[0];
    let display = ItemReplacement::ImageDisplay {
        depth: if let EditCommand::SetClipDepth { depth, .. } = command { depth } else { first.depth },
        blend: if let EditCommand::SetClipBlend { blend, .. } = command { blend } else { first.blend },
        fade: if let EditCommand::SetClipFade { fade, .. } = command { fade } else { first.fade },
        hidden: if let EditCommand::SetClipHidden { hidden, .. } = command { hidden } else { first.hidden },
        flip_horizontal: if let EditCommand::SetClipFlipHorizontal { flip_horizontal, .. } = command { flip_horizontal } else { first.flip_horizontal },
        clipping: if let EditCommand::SetClipClipping { clipping, .. } = command { clipping } else { first.clipping },
        always_on_top: if let EditCommand::SetClipAlwaysOnTop { always_on_top, .. } = command { always_on_top } else { first.always_on_top },
    };
    EditCommand::ReplaceItemFields { changes: run.iter().map(|pose| (pose.id, display.clone())).collect() }
}

pub fn linked_single_pose(project: &Project, clip: &Clip) -> bool {
    clip.group_id.is_some() && generated_pose(clip)
        && editor_pair(project, clip).is_some_and(|(voice, _)| {
            voice.start_frame == clip.start_frame && voice.duration_frames == clip.duration_frames
        })
}

