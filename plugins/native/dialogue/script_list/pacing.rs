use super::*;
use crate::document::TimeAnchor;

pub(crate) fn edit(project: &Project, gap: u64) -> Result<Option<EditCommand>, String> {
    let clips = || project.tracks.iter().flat_map(|t| &t.clips);
    let captions: HashSet<_> = clips().filter(|c| c.is_caption()).filter_map(|c| c.group_id).collect();
    let mut lines: Vec<_> = clips().filter(|c| c.voice.is_some()).collect();
    lines.sort_unstable_by_key(|voice| voice.start_frame);
    if lines.len() < 2 {
        return Err("音声と字幕が連動するセリフが2件以上必要です。".into());
    }

    let range_error = "セリフの移動先がタイムラインの範囲外です。";
    let mut groups = HashMap::with_capacity(lines.len());
    let mut anchors = HashMap::new();
    let mut old_end = 0;
    let mut new_end: Option<u64> = None;
    for voice in lines {
        if !matches!(voice.kind, ClipKind::Audio) || voice.duration_frames == 0 || voice.start_frame < old_end {
            return Err("重なっているセリフや音声の範囲を確認してください。".into());
        }
        old_end = voice.start_frame.checked_add(voice.duration_frames).ok_or(range_error)?;
        let start = match new_end {
            None => voice.start_frame,
            Some(end) => end.checked_add(gap).ok_or(range_error)?,
        };
        new_end = Some(start.checked_add(voice.duration_frames).ok_or(range_error)?);
        let group = voice.group_id.ok_or("音声がグループ化されていません。")?;
        if !captions.contains(&group) || groups.insert(group, (voice, start)).is_some() {
            return Err("グループごとに音声1件と字幕が必要です。".into());
        }
        if start != voice.start_frame {
            anchors.insert(voice.id, (voice, start));
        }
    }

    let mut moves = Vec::new();
    let mut intervals = Vec::new();
    for track in &project.tracks {
        intervals.clear();
        let before = moves.len();
        for clip in &track.clips {
            let start = if let Some(&(voice, target)) = clip.group_id.and_then(|id| groups.get(&id)) {
                let offset = clip.start_frame.checked_sub(voice.start_frame)
                    .filter(|&n| n.checked_add(clip.duration_frames).is_some_and(|end| end <= voice.duration_frames))
                    .ok_or("発話の範囲をまたぐグループがあります。")?;
                if clip.time_anchor.is_some() {
                    return Err("セリフのグループ内に時間アンカーがあります。".into());
                }
                target + offset
            } else if let Some(TimeAnchor::Speech { voice_id, policy, offset, duration }) = clip.time_anchor
                && let Some(&(voice, target)) = anchors.get(&voice_id)
            {
                target + crate::anchors::speech_offset(clip, voice, policy, offset, duration)?
            } else {
                clip.start_frame
            };
            let moved = start != clip.start_frame;
            if moved {
                if clip.preview_locked {
                    return Err(format!("「{}」がロックされているため移動できません。", clip.name));
                }
                clip.validate_move(start)?;
                moves.push((clip.id, start));
            }
            intervals.push((start, start.saturating_add(clip.duration_frames), moved));
        }
        if moves.len() == before { continue; }
        // Only new placements must be clear. Unrelated clips may already overlap.
        intervals.sort_unstable();
        let (mut end, mut moved_end) = (0, 0);
        for &(start, stop, moved) in &intervals {
            if start < moved_end || (moved && start < end) {
                return Err(format!("「{}」で移動先のアイテムが重なります。", track.name));
            }
            end = end.max(stop);
            if moved { moved_end = stop; }
        }
    }
    // One simultaneous move lets each line occupy another's old slot, including on undo.
    Ok((!moves.is_empty()).then_some(EditCommand::MoveClips { moves }))
}

#[test]
fn pacing_preserves_linked_items_and_undo_and_rejects_conflicts() {
    use crate::document::{CaptionAnchor, History, Track, VoiceLine, clip};
    let mut project = Project::sample();
    project.tracks = (1..=4).map(Track::empty_layer).collect();
    for (id, start) in [(1, 5), (3, 15), (5, 25)] {
        let mut audio = clip(id, "声", start, 10, ClipKind::Audio);
        audio.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), text: "声".into(),
            spoken_text: "声".into(), speaker: 1, custom_reading: false, custom_style: false,
            timed_duration: None, custom_tuning: Default::default(), tuning: None, pronounce: None });
        audio.group_id = Some(id);
        let mut caption = clip(id + 1, "声", start, 10, ClipKind::Text);
        caption.group_id = Some(id);
        project.tracks[0].clips.push(audio);
        project.tracks[1].clips.push(caption);
    }
    let mut pose = clip(7, "Mouth open", 17, 4, ClipKind::Image);
    pose.group_id = Some(3);
    pose.shared_keyframes = vec![18];
    project.tracks[2].clips.push(pose);
    let mut effect = clip(8, "SE", 26, 2, ClipKind::Audio);
    effect.time_anchor = Some(TimeAnchor::Speech { voice_id: 5, policy: CaptionAnchor::Start, offset: 1, duration: 10 });
    project.tracks[3].clips.push(effect);
    let mut last = clip(11, "末尾", 34, 2, ClipKind::Audio);
    last.time_anchor = Some(TimeAnchor::Speech { voice_id: 5, policy: CaptionAnchor::End, offset: 19, duration: 20 });
    project.tracks[3].clips.push(last);
    let original = serde_json::to_value(&project).unwrap();
    let mut history = History::default();
    let command = edit(&project, 10).unwrap().unwrap();
    history.execute(&mut project, command).unwrap();
    for track in &project.tracks[..2] {
        assert_eq!(track.clips.iter().map(|c| c.start_frame).collect::<Vec<_>>(), [5, 25, 45]);
    }
    assert_eq!(project.tracks[2].clips[0].start_frame, 27);
    assert_eq!(project.tracks[2].clips[0].shared_keyframes, [28]);
    assert_eq!(project.tracks[3].clips[0].start_frame, 46);
    assert_eq!(project.tracks[3].clips[1].start_frame, 54);
    assert!(edit(&project, 10).unwrap().is_none());
    let close = edit(&project, 0).unwrap().unwrap();
    history.execute(&mut project, close).unwrap();
    assert_eq!(serde_json::to_value(&project).unwrap(), original);
    history.undo(&mut project).unwrap();
    history.undo(&mut project).unwrap();
    assert_eq!(serde_json::to_value(&project).unwrap(), original);
    assert!(edit(&project, u64::MAX).is_err());
    project.tracks[2].clips[0].preview_locked = true;
    assert!(edit(&project, 10).is_err());
    project.tracks[2].clips[0].preview_locked = false;
    project.tracks[3].clips.push(clip(9, "障害物", 47, 10, ClipKind::Audio));
    assert!(edit(&project, 10).is_err());
    project.tracks[3].clips.pop();
    let anchor = project.tracks[3].clips[0].time_anchor;
    for (offset, duration) in [(0, 0), (10, 10), (8, 10)] {
        project.tracks[3].clips[0].time_anchor = Some(TimeAnchor::Speech {
            voice_id: 5, policy: CaptionAnchor::Ratio, offset, duration,
        });
        assert!(edit(&project, 10).is_err());
    }
    project.tracks[3].clips[0].time_anchor = anchor;
    let captions = &mut project.tracks[1].clips;
    captions[1].duration_frames = 4;
    let mut tail = clip(10, "後半", 19, 6, ClipKind::Text);
    tail.group_id = Some(3);
    captions.insert(2, tail);
    let change = edit(&project, 10).unwrap().unwrap();
    history.execute(&mut project, change).unwrap();
    assert_eq!(project.tracks[1].clips[2].start_frame, 29);
}
