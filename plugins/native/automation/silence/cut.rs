use super::*;
use crate::document::{split_clip_keys, split_clip_right};

pub(crate) fn last_clip_id(project: &Project) -> u64 {
    project.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).max().unwrap_or(0)
}

pub(crate) fn edit(project: &Project, id: u64, ranges: &[(u64, u64)]) -> Result<EditCommand, String> {
    edit_with_last_id(project, id, ranges, last_clip_id(project))
}

pub(crate) fn edit_with_last_id(project: &Project, id: u64, ranges: &[(u64, u64)], mut last_id: u64) -> Result<EditCommand, String> {
    let (track, clip) = target(project, id)?;
    if ranges.is_empty() {
        return Err("削除する区間を選択してください。".into());
    }
    let end = clip.start_frame.checked_add(clip.duration_frames).ok_or("クリップの終了位置が上限を超えます。")?;
    clip.source_start_frame.checked_add(clip.duration_frames).ok_or("素材の終了位置が上限を超えます。")?;
    let mut previous = clip.start_frame;
    for &(from, to) in ranges {
        if from < previous || from >= to || to > end {
            return Err("削除区間はクリップ内で重ならないように開始位置順に指定してください。".into());
        }
        previous = to;
    }

    let mut insert = Vec::new();
    let mut start = clip.start_frame;
    let mut packed = start;
    // Split in original timeline coordinates, then move the retained keys with their slice.
    for (from, to) in ranges.iter().copied().chain([(end, end)]) {
        if start < from {
            let part_id = if insert.is_empty() { id } else {
                last_id = last_id.checked_add(1).ok_or("クリップIDの上限に達しました。")?;
                last_id
            };
            let mut part = if start == clip.start_frame {
                clip.clone()
            } else {
                let right = split_clip_right(clip, start, part_id)?;
                // The playback helper converts offsets through f64 even at normal speed.
                if right.source_start_frame != clip.source_start_frame + (start - clip.start_frame) {
                    return Err("素材の開始位置を正確に表現できません。".into());
                }
                right
            };
            if from < end {
                part.duration_frames = from - start;
                split_clip_keys(&mut part, from, true);
            }
            if start != packed {
                part.validate_move(packed)?;
                part.move_to(packed);
            }
            packed += part.duration_frames;
            insert.push((track, part));
        }
        start = to;
    }
    if insert.is_empty() {
        return Err("クリップ全体をカットすることはできません。".into());
    }
    Ok(EditCommand::ReplaceClips { remove: vec![(track, id)], insert, moves: Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{clip, track, History, TrackKind};
    use svvm_core::animation::Keyframe;

    fn recording() -> Project {
        let mut project = Project::sample();
        let mut take = clip(3, "take", 20, 60, ClipKind::Video);
        take.source = Some("take.mp4".into());
        take.source_start_frame = 100;
        project.tracks = vec![track(1, "video", TrackKind::Mixed, vec![
            take, clip(9, "next", 80, 10, ClipKind::Video),
        ])];
        project
    }

    #[test]
    fn packs_source_slices_and_keyframes_without_moving_neighbors_and_undoes_once() {
        let mut project = recording();
        project.tracks[0].clips[0].volume_keyframes = [35, 45, 67, 72].into_iter()
            .map(|frame| Keyframe { frame, value: frame as f32, interpolation: Default::default() }).collect();
        let before = serde_json::to_value(&project.tracks).unwrap();
        let command = edit(&project, 3, &[(20, 30), (40, 50), (75, 80)]).unwrap();
        let mut history = History::default();
        history.execute(&mut project, command).unwrap();
        let parts = &project.tracks[0].clips;
        assert_eq!(parts.iter().map(|c| (c.id, c.start_frame, c.duration_frames, c.source_start_frame))
            .collect::<Vec<_>>(), [(3, 20, 10, 110), (10, 30, 25, 130), (9, 80, 10, 0)]);
        assert_eq!(parts[1].volume_keyframes.iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>(),
            [(25, 45.), (47, 67.), (52, 72.)]);
        assert!(history.undo(&mut project).unwrap());
        assert_eq!(serde_json::to_value(&project.tracks).unwrap(), before);
    }

    #[test]
    fn rejects_invalid_ranges_and_unrepresentable_slices() {
        let mut project = recording();
        for ranges in [&[][..], &[(19, 25)], &[(75, 81)], &[(30, 30)], &[(45, 40)],
            &[(25, 40), (39, 50)], &[(40, 50), (25, 30)], &[(20, 45), (45, 80)]] {
            assert!(edit(&project, 3, ranges).is_err(), "{ranges:?}");
        }
        project.tracks[0].clips[1].id = u64::MAX;
        assert!(edit(&project, 3, &[(30, 40)]).is_err());
        assert!(edit(&project, 3, &[(20, 40)]).is_ok());
        project.tracks[0].clips[0].volume_keyframes.push(Keyframe {
            frame: 20, value: 80., interpolation: Default::default(),
        });
        assert!(edit(&project, 3, &[(20, 50)]).is_err());
        project.tracks[0].clips[0].source_start_frame = u64::MAX - 1;
        assert!(edit(&project, 3, &[(20, 40)]).is_err());
    }
}
