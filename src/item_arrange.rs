use std::collections::{BTreeMap, BTreeSet};

use crate::document::{Clip, EditCommand, Project};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    PositionAndLengthAbove,
    PositionAndLengthBelow,
    HeadAbove,
    HeadBelow,
    TailAbove,
    TailBelow,
    AlignLeft,
    AlignCenter,
    AlignRight,
    HorizontalRow,
    VerticalRow,
    Left,
    Right,
    Up,
    Down,
    PreviousSecond,
    NextSecond,
}

pub(super) const ALIGN: &[(Action, &'static str)] = &[
    (
        Action::PositionAndLengthAbove,
        "位置と長さを上のアイテムに合わせる",
    ),
    (
        Action::PositionAndLengthBelow,
        "位置と長さを下のアイテムに合わせる",
    ),
    (Action::HeadAbove, "先頭を上のアイテムに合わせる"),
    (Action::HeadBelow, "先頭を下のアイテムに合わせる"),
    (Action::TailAbove, "末尾を上のアイテムに合わせる"),
    (Action::TailBelow, "末尾を下のアイテムに合わせる"),
    (Action::AlignLeft, "左揃え"),
    (Action::AlignCenter, "中央揃え"),
    (Action::AlignRight, "右揃え"),
    (Action::HorizontalRow, "横一列"),
    (Action::VerticalRow, "縦一列"),
];

pub(super) const MOVE: &[(Action, &'static str)] = &[
    (Action::Left, "左へ移動"),
    (Action::Right, "右へ移動"),
    (Action::Up, "上のレイヤーへ移動"),
    (Action::Down, "下のレイヤーへ移動"),
    (Action::PreviousSecond, "前の秒へ移動"),
    (Action::NextSecond, "次の秒へ移動"),
];

pub(super) fn edit(
    project: &Project,
    selected: &BTreeSet<u64>,
    action: Action,
    _frame: u64,
) -> Result<Option<EditCommand>, String> {
    plan(project, selected, action)
}

pub(super) fn available(
    project: &Project,
    selected: &BTreeSet<u64>,
    action: Action,
    _frame: u64,
) -> bool {
    plan(project, selected, action).is_ok_and(|command| command.is_some())
}

fn plan(
    project: &Project,
    selected: &BTreeSet<u64>,
    action: Action,
) -> Result<Option<EditCommand>, String> {
    let clips: Vec<_> = project
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter().map(move |clip| (track.id, clip)))
        .collect();
    let chosen: Vec<_> = clips
        .iter()
        .copied()
        .filter(|(_, clip)| selected.contains(&clip.id))
        .collect();
    if chosen.is_empty() {
        return Ok(None);
    }
    let chosen_ids = selected;

    if matches!(
        action,
        Action::AlignLeft
            | Action::AlignCenter
            | Action::AlignRight
            | Action::HorizontalRow
            | Action::VerticalRow
    ) {
        if chosen.iter().any(|(_, clip)| clip.preview_locked) {
            return Ok(None);
        }
        let mut ordered = chosen.clone();
        ordered.sort_by_key(|(track, clip)| (clip.start_frame, *track, clip.id));
        let first_track = ordered[0].0;
        let [left, right] = ordered.iter().fold(
            [u64::MAX, 0],
            |[left, right], (_, clip)| [
                left.min(clip.start_frame),
                right.max(clip.start_frame.saturating_add(clip.duration_frames)),
            ],
        );
        let mut placements = Vec::with_capacity(ordered.len());
        match action {
            Action::AlignLeft | Action::AlignCenter | Action::AlignRight => {
                for &(track, clip) in &ordered {
                    let start = match action {
                        Action::AlignLeft => left,
                        Action::AlignRight => right.saturating_sub(clip.duration_frames),
                        Action::AlignCenter => {
                            let center = left + (right - left) / 2;
                            center.saturating_sub(clip.duration_frames / 2)
                        }
                        _ => unreachable!(),
                    };
                    clip.validate_move(start)?;
                    let mut changed = clip.clone();
                    changed.move_to(start);
                    placements.push((track, changed));
                }
            }
            Action::HorizontalRow => {
                let mut start = left;
                for (_, clip) in &ordered {
                    clip.validate_move(start)?;
                    let mut changed = (*clip).clone();
                    changed.move_to(start);
                    placements.push((first_track, changed));
                    start = start.saturating_add(clip.duration_frames);
                }
            }
            Action::VerticalRow => {
                let Some(first_layer) = project.tracks.iter().position(|track| track.id == first_track) else {
                    return Ok(None);
                };
                if first_layer + ordered.len() > project.tracks.len() {
                    return Ok(None);
                }
                for (index, (_, clip)) in ordered.iter().enumerate() {
                    clip.validate_move(left)?;
                    let mut changed = (*clip).clone();
                    changed.move_to(left);
                    placements.push((project.tracks[first_layer + index].id, changed));
                }
            }
            _ => unreachable!(),
        }
        let removed: BTreeSet<_> = ordered.iter().map(|(_, clip)| clip.id).collect();
        if placements.iter().any(|(track, clip)| {
            placements.iter().any(|(other_track, other)| {
                track == other_track
                    && clip.id != other.id
                    && intersects(clip.start_frame, clip.duration_frames, other.start_frame, other.duration_frames)
            }) || clips.iter().any(|(other_track, other)| {
                track == other_track
                    && !removed.contains(&other.id)
                    && intersects(clip.start_frame, clip.duration_frames, other.start_frame, other.duration_frames)
            })
        }) {
            return Ok(None);
        }
        if placements.iter().all(|(track, clip)| {
            ordered.iter().any(|(old_track, old)| {
                track == old_track
                    && clip.id == old.id
                    && clip.start_frame == old.start_frame
            })
        }) {
            return Ok(None);
        }
        let remove = ordered.iter().map(|(track, clip)| (*track, clip.id)).collect();
        return Ok(Some(EditCommand::ReplaceClips {
            remove,
            insert: placements,
            moves: Default::default(),
        }));
    }

    if matches!(
        action,
        Action::Left | Action::Right | Action::PreviousSecond | Action::NextSecond
    ) {
        let delta = match action {
            Action::Left | Action::Right => 1,
            Action::PreviousSecond => second_delta(project, &clips, &chosen, &chosen_ids, false),
            Action::NextSecond => second_delta(project, &clips, &chosen, &chosen_ids, true),
            _ => unreachable!(),
        };
        if delta == 0 {
            return Ok(None);
        }
        let signed = match action {
            Action::Left | Action::PreviousSecond => -(i128::from(delta)),
            _ => i128::from(delta),
        };
        let moves = chosen
            .iter()
            .map(|(_, clip)| {
                let start = u64::try_from(i128::from(clip.start_frame) + signed).map_err(|_| {
                    format!(
                        "Clip {} or its keyframes would exceed the timeline range",
                        clip.id
                    )
                })?;
                clip.validate_move(start)?;
                Ok((clip.id, start))
            })
            .collect::<Result<Vec<_>, String>>()?;
        if moves
            .iter()
            .zip(&chosen)
            .any(|((_, start), (track_id, clip))| {
                let end = start.saturating_add(clip.duration_frames);
                clips.iter().any(|(other_track, other)| {
                    !chosen_ids.contains(&other.id)
                        && *other_track == *track_id
                        && *start < other.start_frame.saturating_add(other.duration_frames)
                        && other.start_frame < end
                })
            })
        {
            return Ok(None);
        }
        return Ok(Some(EditCommand::MoveClips { moves }));
    }

    if matches!(action, Action::Up | Action::Down) {
        let step: isize = if action == Action::Up { -1 } else { 1 };
        let tracks: BTreeMap<_, _> = project
            .tracks
            .iter()
            .enumerate()
            .map(|(i, track)| (track.id, i))
            .collect();
        if chosen.iter().any(|(track_id, _)| {
            tracks
                .get(track_id)
                .and_then(|i| i.checked_add_signed(step))
                .is_none_or(|i| i >= project.tracks.len())
        }) {
            return Ok(None);
        }
        let blocked = chosen.iter().any(|(track_id, clip)| {
            let target_id = project.tracks[tracks[track_id].checked_add_signed(step).unwrap()].id;
            clips.iter().any(|(other_track, other)| {
                *other_track == target_id
                    && !chosen_ids.contains(&other.id)
                    && intersects(
                        clip.start_frame,
                        clip.duration_frames,
                        other.start_frame,
                        other.duration_frames,
                    )
            })
        });
        return Ok((!blocked).then_some(EditCommand::DragClips {
            moves: chosen
                .iter()
                .map(|(_, clip)| (clip.id, clip.start_frame))
                .collect(),
            layers: step,
        }));
    }

    let runs: Vec<_> = project.tracks.iter().enumerate().flat_map(|(layer, track)| {
        track.clips.chunk_by(crate::regenerate::matching_poses).map(move |run| (layer, run))
    }).collect();
    let mut remove = Vec::new();
    let mut insert = Vec::new();
    for &(layer, run) in &runs {
        if !selected.contains(&run[0].id) { continue; }
        let [start, end] = crate::timeline_snap::edges(run);
        let Some([target_start, target_end]) = neighbor(&runs, selected, layer, start, end, action) else { continue };
        let (new_start, new_end) = match action {
            Action::PositionAndLengthAbove | Action::PositionAndLengthBelow => (target_start, target_end),
            Action::HeadAbove | Action::HeadBelow => (target_start, end),
            Action::TailAbove | Action::TailBelow => (start, target_end),
            _ => unreachable!(),
        };
        if new_start >= new_end || (new_start, new_end) == (start, end) { continue; }
        let track = project.tracks[layer].id;
        for clip in run {
            remove.push((track, clip.id));
            let offset = clip.start_frame - start;
            if offset >= new_end - new_start { continue; }
            let mut changed = clip.clone();
            let at = new_start + offset;
            changed.duration_frames = if clip.id == run.last().unwrap().id {
                new_end - at
            } else {
                clip.duration_frames.min(new_end - at)
            };
            changed.validate_move(at)?;
            changed.move_to(at);
            insert.push((track, changed));
        }
    }
    if insert.is_empty() { return Ok(None); }
    let removed: BTreeSet<_> = remove.iter().map(|&(_, id)| id).collect();
    if insert.iter().any(|(track, clip)| {
        insert.iter().any(|(other_track, other)| track == other_track && clip.id != other.id
            && intersects(clip.start_frame, clip.duration_frames, other.start_frame, other.duration_frames))
        || clips.iter().any(|(other_track, other)| track == other_track && !removed.contains(&other.id)
            && intersects(clip.start_frame, clip.duration_frames, other.start_frame, other.duration_frames))
    }) { return Ok(None); }
    Ok(Some(EditCommand::ReplaceClips { remove, insert, moves: Default::default() }))
}

fn second_delta(
    project: &Project,
    clips: &[(u64, &Clip)],
    chosen: &[(u64, &Clip)],
    chosen_ids: &BTreeSet<u64>,
    forward: bool,
) -> u64 {
    let fps = ((u64::from(project.frame_rate_num) + u64::from(project.frame_rate_den) / 2)
        / u64::from(project.frame_rate_den.max(1)))
    .max(1);
    chosen
        .iter()
        .map(|(track_id, clip)| {
            let end = clip.start_frame.saturating_add(clip.duration_frames);
            let gap = clips
                .iter()
                .filter(|(other_track, other)| {
                    *other_track == *track_id && !chosen_ids.contains(&other.id)
                })
                .filter_map(|(_, other)| {
                    if forward && end <= other.start_frame {
                        Some(other.start_frame - end)
                    } else if !forward
                        && other.start_frame.saturating_add(other.duration_frames)
                            <= clip.start_frame
                    {
                        Some(clip.start_frame - other.start_frame - other.duration_frames)
                    } else {
                        None
                    }
                })
                .min()
                .unwrap_or(fps);
            gap.min(fps)
        })
        .min()
        .unwrap_or(0)
}

fn neighbor(
    runs: &[(usize, &[Clip])],
    selected: &BTreeSet<u64>,
    layer: usize,
    start: u64,
    end: u64,
    action: Action,
) -> Option<[u64; 2]> {
    let above = matches!(action, Action::PositionAndLengthAbove | Action::HeadAbove | Action::TailAbove);
    runs.iter().filter_map(|&(row, run)| {
        if selected.contains(&run[0].id) || row == layer || (row < layer) != above { return None; }
        let [a, b] = crate::timeline_snap::edges(run);
        (start < b && a <= end).then_some((row.abs_diff(layer), [a, b]))
    }).min_by_key(|(distance, [a, _])| (*distance, *a)).map(|(_, edges)| edges)
}

fn intersects(a: u64, a_len: u64, b: u64, b_len: u64) -> bool {
    a < b.saturating_add(b_len) && b < a.saturating_add(a_len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{History, Project};

    #[test]
    fn aligns_whole_pose_runs_as_sources_and_targets_and_restores_cut_poses() {
        use crate::document::{clip, ClipKind, Track};
        let mut project = Project::sample();
        project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2)];
        project.tracks[0].clips.push(clip(1, "reference", 5, 12, ClipKind::Text));
        for (id, start, name, file) in [(2,10,"Mouth closed","closed.png"), (3,15,"Mouth open","open.png"),
            (4,20,"Mouth closed","closed.png")] {
            let mut pose = clip(id, name, start, 5, ClipKind::Image);
            pose.group_id = Some(1);
            pose.source = Some(file.into());
            project.tracks[1].clips.push(pose);
        }
        let mut history = History::default();
        let before = serde_json::to_value(&project).unwrap();
        let poses = BTreeSet::from([2,3,4]);
        for (action, expected) in [
            (Action::PositionAndLengthAbove, vec![(5,5),(10,5),(15,2)]),
            (Action::HeadAbove, vec![(5,5),(10,5),(15,10)]),
            (Action::TailAbove, vec![(10,5),(15,2)]),
        ] {
            let command = edit(&project, &poses, action, 0).unwrap().unwrap();
            history.execute(&mut project, command).unwrap();
            assert_eq!(project.tracks[1].clips.iter().map(|c| (c.start_frame,c.duration_frames)).collect::<Vec<_>>(), expected);
            history.undo(&mut project).unwrap();
            assert_eq!(serde_json::to_value(&project).unwrap(), before);
        }
        let command = edit(&project, &BTreeSet::from([1]), Action::PositionAndLengthBelow, 0).unwrap().unwrap();
        history.execute(&mut project, command).unwrap();
        let reference = &project.tracks[0].clips[0];
        assert_eq!((reference.start_frame, reference.duration_frames), (10,15));
    }

    #[test]
    fn multiple_dialogues_align_to_their_respective_reference_clips() {
        use crate::document::{clip, ClipKind, Track};
        let mut project = Project::sample();
        project.tracks = (1..=4).map(Track::empty_layer).collect();
        let mut selected = BTreeSet::new();
        for base in [10, 50] {
            project.tracks[0].clips.push(clip(base, "reference", base, 12, ClipKind::Text));
            for (layer, kind, name, offset) in [(1, ClipKind::Audio, "voice", 0), (2, ClipKind::Text, "caption", 0),
                (3, ClipKind::Image, "Mouth closed", 0), (3, ClipKind::Image, "Mouth open", 5)] {
                let id = base + layer as u64 + offset;
                let mut item = clip(id, name, base + 1 + offset, if layer == 3 { 5 } else { 10 }, kind);
                item.group_id = Some(base);
                if layer == 3 { item.source = Some(if offset == 0 { "closed.png" } else { "open.png" }.into()); }
                project.tracks[layer].clips.push(item);
                selected.insert(id);
            }
        }
        let mut history = History::default();
        let before = serde_json::to_value(&project).unwrap();
        let edit = edit(&project, &selected, Action::PositionAndLengthAbove, 0).unwrap().unwrap();
        history.execute(&mut project, edit).unwrap();
        for track in &project.tracks[1..] {
            assert_eq!(track.clips.chunk_by(crate::regenerate::matching_poses)
                .map(crate::timeline_snap::edges).collect::<Vec<_>>(), [[10,22],[50,62]]);
        }
        history.undo(&mut project).unwrap();
        assert_eq!(serde_json::to_value(&project).unwrap(), before);
    }

    #[test]
    fn alignment_uses_items_on_other_tracks_and_movement_respects_collisions() {
        let mut project = Project::sample();
        project.tracks.truncate(2);
        let selected = BTreeSet::from([200]);
        let command = edit(&project, &selected, Action::PositionAndLengthAbove, 0)
            .unwrap()
            .unwrap();
        let mut history = History::default();
        history.execute(&mut project, command).unwrap();
        assert_eq!(project.tracks[1].clips[0].duration_frames, 181);

        let blocked = BTreeSet::from([100]);
        assert!(!available(&project, &blocked, Action::Right, 0));
        assert!(
            edit(&project, &blocked, Action::Right, 0)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn alignments_and_rows_are_undoable_and_reject_locked_or_colliding_items() {
        use crate::document::{clip, ClipKind, Track};

        let base = || {
            let mut project = Project::sample();
            project.tracks = (1..=3).map(Track::empty_layer).collect();
            for (id, track, start, duration) in [(1, 1, 10, 3), (2, 2, 20, 4), (3, 3, 30, 5)] {
                project.tracks[(track - 1) as usize]
                    .clips
                    .push(clip(id, "item", start, duration, ClipKind::Text));
            }
            project
        };
        let selected = BTreeSet::from([1, 2, 3]);
        for (action, expected) in [
            (Action::AlignLeft, vec![(1, 10), (2, 10), (3, 10)]),
            (Action::AlignCenter, vec![(1, 21), (2, 20), (3, 20)]),
            (Action::AlignRight, vec![(1, 32), (2, 31), (3, 30)]),
            (Action::HorizontalRow, vec![(1, 10), (1, 13), (1, 17)]),
            (Action::VerticalRow, vec![(1, 10), (2, 10), (3, 10)]),
        ] {
            let mut project = base();
            let before = serde_json::to_value(&project).unwrap();
            let command = edit(&project, &selected, action, 0).unwrap().unwrap();
            let mut history = History::default();
            history.execute(&mut project, command).unwrap();
            let actual = project
                .tracks
                .iter()
                .flat_map(|track| track.clips.iter().map(move |clip| (track.id, clip.start_frame)))
                .collect::<Vec<_>>();
            assert_eq!(actual, expected);
            history.undo(&mut project).unwrap();
            assert_eq!(serde_json::to_value(&project).unwrap(), before);
        }

        let mut project = base();
        project.tracks[0].clips[0].preview_locked = true;
        assert!(edit(&project, &selected, Action::AlignLeft, 0).unwrap().is_none());

        let mut project = base();
        project.tracks[0].clips.push(clip(4, "obstacle", 11, 2, ClipKind::Text));
        assert!(edit(&project, &selected, Action::HorizontalRow, 0).unwrap().is_none());
    }
}
