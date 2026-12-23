use std::collections::{BTreeMap, BTreeSet};

use super::document::{EditCommand, Project};

/// Builds a ripple-delete edit without changing the project.
pub(crate) fn delete(
    project: &Project,
    selected: &BTreeSet<u64>,
    all_tracks: bool,
    playhead: u64,
) -> Option<(EditCommand, u64)> {
    if selected.is_empty() {
        return None;
    }

    let groups: BTreeSet<u64> = project
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .filter(|clip| selected.contains(&clip.id))
        .filter_map(|clip| clip.group_id)
        .collect();
    let mut deleted = BTreeSet::new();
    for track in &project.tracks {
        for clip in &track.clips {
            if selected.contains(&clip.id) || clip.group_id.is_some_and(|id| groups.contains(&id)) {
                deleted.insert((track.id, clip.id));
            }
        }
    }
    if deleted.is_empty() {
        return None;
    }

    let mut intervals = Vec::new();
    for track in &project.tracks {
        for clip in &track.clips {
            if deleted.contains(&(track.id, clip.id)) && clip.duration_frames > 0 {
                intervals.push((clip.start_frame, clip.start_frame.saturating_add(clip.duration_frames)));
            }
        }
    }
    let intervals = merged(intervals);
    let earliest = intervals.first().map_or(playhead, |&(start, _)| start);
    let mut moves = Vec::new();

    if all_tracks {
        let mut occupied = Vec::new();
        for track in &project.tracks {
            for clip in &track.clips {
                if !deleted.contains(&(track.id, clip.id)) && clip.duration_frames > 0 {
                    occupied.push((clip.start_frame, clip.start_frame.saturating_add(clip.duration_frames)));
                }
            }
        }
        let occupied = merged(occupied);
        let closed = gaps_with_prefix(subtract(&intervals, &occupied));
        for track in &project.tracks {
            for clip in &track.clips {
                if deleted.contains(&(track.id, clip.id)) {
                    continue;
                }
                let shift = before(&closed, clip.start_frame);
                if shift != 0 {
                    moves.push((clip.id, clip.start_frame.saturating_sub(shift)));
                }
            }
        }
        let index = closed.partition_point(|&(_, end, _)| end <= playhead);
        let partial = closed.get(index).map_or(0, |&(start, _, _)| playhead.saturating_sub(start));
        let new_playhead = playhead - before(&closed, playhead) - partial;
        Some((EditCommand::RippleDelete { clips: deleted.into_iter().collect(), moves }, new_playhead))
    } else {
        let mut by_track: BTreeMap<u64, Vec<(u64, u64)>> = BTreeMap::new();
        for track in &project.tracks {
            for clip in &track.clips {
                if deleted.contains(&(track.id, clip.id)) && clip.duration_frames > 0 {
                    by_track.entry(track.id).or_default().push((clip.start_frame, clip.start_frame.saturating_add(clip.duration_frames)));
                }
            }
        }
        let closed: BTreeMap<_, _> = by_track.into_iter()
            .map(|(id, ranges)| (id, gaps_with_prefix(merged(ranges)))).collect();
        for track in &project.tracks {
            let ranges = closed.get(&track.id);
            for clip in &track.clips {
                if deleted.contains(&(track.id, clip.id)) {
                    continue;
                }
                let shift = ranges.map_or(0, |ranges| before(ranges, clip.start_frame));
                if shift != 0 {
                    moves.push((clip.id, clip.start_frame.saturating_sub(shift)));
                }
            }
        }
        Some((EditCommand::RippleDelete { clips: deleted.into_iter().collect(), moves }, playhead.min(earliest)))
    }
}

/// Whether selected clips span any timeline range not occupied by another clip.
pub(crate) fn can_delete_isolated(project: &Project, selected: &BTreeSet<u64>) -> bool {
    isolated_ranges(project, selected).is_some_and(|(_, _, gaps)| !gaps.is_empty())
}

/// Builds an edit that removes isolated portions of selected clips and closes the resulting gaps.
pub(crate) fn delete_isolated(
    project: &Project,
    selected: &BTreeSet<u64>,
) -> Result<(EditCommand, BTreeSet<u64>), String> {
    let (_, _, gaps) = isolated_ranges(project, selected)
        .filter(|(_, _, gaps)| !gaps.is_empty())
        .ok_or("選択範囲に削除できる孤立区間がありません。")?;

    let mut simulation = project.clone();
    let mut split_ids = selected.clone();
    for frame in gaps.iter().flat_map(|&(start, end)| [start, end]) {
        if let Some((edit, added)) = simulation.split_clips(frame, Some(&split_ids))? {
            simulation.execute(edit)?;
            split_ids.extend(added);
        }
    }

    let closed = gaps_with_prefix(gaps);
    let mut remove = Vec::new();
    let mut insert = Vec::new();
    let mut new_selection = BTreeSet::new();
    let mut moves = std::collections::HashMap::new();
    for track in &project.tracks {
        for clip in &track.clips {
            if selected.contains(&clip.id) {
                remove.push((track.id, clip.id));
            } else {
                let shift = before(&closed, clip.start_frame);
                if shift != 0 { moves.insert(clip.id, clip.start_frame - shift); }
            }
        }
    }
    for track in simulation.tracks {
        for mut clip in track.clips.into_iter().filter(|clip| split_ids.contains(&clip.id)) {
            let index = closed.partition_point(|&(_, end, _)| end <= clip.start_frame);
            if closed.get(index).is_some_and(|&(start, _, _)| start <= clip.start_frame) { continue; }
            let start = clip.start_frame - before(&closed, clip.start_frame);
            clip.validate_move(start)?;
            clip.move_to(start);
            new_selection.insert(clip.id);
            insert.push((track.id, clip));
        }
    }
    let command = if insert.is_empty() {
        EditCommand::RippleDelete { clips: remove, moves: moves.into_iter().collect() }
    } else {
        EditCommand::ReplaceClips { remove, insert, moves }
    };
    Ok((command, new_selection))
}

/// Finds uncovered intervals inside the selected clips' combined extent.
fn isolated_ranges(project: &Project, selected: &BTreeSet<u64>) -> Option<(u64, u64, Vec<(u64, u64)>)> {
    let clips = project.tracks.iter().flat_map(|track| &track.clips).collect::<Vec<_>>();
    let selected_clips = clips.iter().filter(|clip| selected.contains(&clip.id)).copied().collect::<Vec<_>>();
    if selected_clips.is_empty() {
        return None;
    }
    let from = selected_clips.iter().map(|clip| clip.start_frame).min()?;
    let to = selected_clips.iter().map(|clip| clip.start_frame.saturating_add(clip.duration_frames)).max()?;
    let occupied = merged(clips.iter()
        .filter(|clip| !selected.contains(&clip.id) && clip.duration_frames > 0)
        .filter_map(|clip| {
            let start = clip.start_frame.max(from);
            let end = clip.start_frame.saturating_add(clip.duration_frames).min(to);
            (start < end).then_some((start, end))
        }).collect());
    if occupied.is_empty() { return None; }
    let mut gaps = Vec::new();
    let mut cursor = from;
    for (start, end) in occupied {
        if cursor < start {
            gaps.push((cursor, start));
        }
        cursor = cursor.max(end);
    }
    // YMM only enables this action when there is a gap before another item.
    if gaps.is_empty() { return None; }
    if cursor < to { gaps.push((cursor, to)); }
    Some((from, to, gaps))
}

/// Returns the left edge of the gap containing `at`, including its left edge.
pub(crate) fn gap_start(project: &Project, track: Option<u64>, at: u64) -> Option<u64> {
    gap_bounds(project, track, at).map(|(start, _)| start)
}

/// Builds an edit that closes every gap, or the selected gap, in a timeline scope.
pub(crate) fn gap(project: &Project, track: Option<u64>, at: Option<u64>) -> Option<EditCommand> {
    let moves = if let Some(frame) = at {
        let (start, end) = gap_bounds(project, track, frame)?;
        let delta = end - start;
        selected_clips(project, track)
            .filter(|clip| clip.start_frame >= end)
            .map(|clip| (clip.id, clip.start_frame.saturating_sub(delta)))
            .collect::<Vec<_>>()
    } else {
        close_all_gaps(project, track)
    };
    (!moves.is_empty()).then_some(EditCommand::MoveClips { moves })
}

pub(crate) fn can_gap(project: &Project, track: Option<u64>, at: Option<u64>) -> bool {
    at.map_or_else(|| has_gaps(project, track), |frame| gap_bounds(project, track, frame).is_some())
}

fn space_targets(project: &Project, at: u64) -> impl Iterator<Item = &crate::document::Clip> {
    project.tracks.iter().flat_map(|track| track.clips.chunk_by(crate::regenerate::matching_poses))
        .filter(move |run| run[0].start_frame >= at).flatten()
}

pub(crate) fn can_add_space(project: &Project, at: u64) -> bool {
    space_targets(project, at).next().is_some()
}

pub(crate) fn add_space(project: &Project, at: u64, frames: u64) -> Result<Option<EditCommand>, String> {
    if frames == 0 {
        return Err("1フレーム以上の長さを入力してください。".into());
    }
    let moves: Vec<_> = space_targets(project, at)
        .map(|clip| clip.start_frame.checked_add(frames).map(|start| (clip.id, start))
            .ok_or("空白を追加するとタイムラインの上限を超えます。"))
        .collect::<Result<_, _>>()?;
    Ok((!moves.is_empty()).then_some(EditCommand::MoveClips { moves }))
}

#[test]
fn inserting_space_does_not_cut_a_grouped_portrait_at_a_mouth_change() {
    use crate::document::{clip, ClipKind, History, Track};
    let mut project = Project::sample();
    project.tracks = vec![Track::empty_layer(1)];
    for (id, start, name, file) in [(1, 10, "Mouth closed", "closed.png"), (2, 20, "Mouth open", "open.png")] {
        let mut pose = clip(id, name, start, 10, ClipKind::Image);
        pose.group_id = Some(1);
        pose.source = Some(file.into());
        project.tracks[0].clips.push(pose);
    }
    for frame in [11, 20] {
        assert!(!can_add_space(&project, frame));
        assert!(add_space(&project, frame, 5).unwrap().is_none());
    }
    let mut history = History::default();
    let edit = add_space(&project, 10, 5).unwrap().unwrap();
    history.execute(&mut project, edit).unwrap();
    let starts = |p: &Project| p.tracks[0].clips.iter().map(|clip| clip.start_frame).collect::<Vec<_>>();
    assert_eq!(starts(&project), [15, 25]);
    history.undo(&mut project).unwrap();
    assert_eq!(starts(&project), [10, 20]);
    project.tracks[0].clips[1].group_id = None;
    let edit = add_space(&project, 20, 5).unwrap().unwrap();
    history.execute(&mut project, edit).unwrap();
    assert_eq!(starts(&project), [10, 25]);
}

#[cfg(test)]
#[test]
fn inserting_space_leaves_spanning_clips_and_shifts_a_clip_starting_at_cursor() {
    use crate::document::{History, Project};
    let mut project = Project::sample();
    let track = &mut project.tracks[0];
    track.clips[0].start_frame = 8;
    track.clips[0].duration_frames = 10;
    track.clips[1].start_frame = 12;
    project.tracks.truncate(1);
    let mut history = History::default();
    assert!(add_space(&project, 12, 0).is_err());
    assert!(add_space(&project, 12, u64::MAX).is_err());
    assert!(add_space(&project, 13, 5).unwrap().is_none());
    let edit = add_space(&project, 12, 5).unwrap().unwrap();
    history.execute(&mut project, edit).unwrap();
    assert_eq!(project.tracks[0].clips[0].start_frame, 8);
    assert_eq!(project.tracks[0].clips[1].start_frame, 17);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks[0].clips[1].start_frame, 12);
}

fn selected_clips<'a>(project: &'a Project, track: Option<u64>) -> impl Iterator<Item = &'a super::document::Clip> {
    project.tracks.iter().filter(move |item| track.map_or(true, |id| item.id == id)).flat_map(|item| &item.clips)
}

fn gap_bounds(project: &Project, track: Option<u64>, at: u64) -> Option<(u64, u64)> {
    let mut left = 0;
    let mut right = u64::MAX;
    for clip in selected_clips(project, track).filter(|clip| clip.duration_frames > 0) {
        let start = clip.start_frame;
        let end = start.saturating_add(clip.duration_frames);
        if start <= at && at < end {
            return None;
        }
        if end <= at {
            left = left.max(end);
        }
        if start > at {
            right = right.min(start);
        }
    }
    (right != u64::MAX && left < right).then_some((left, right))
}

fn has_gaps(project: &Project, track: Option<u64>) -> bool {
    let mut clips: Vec<_> = selected_clips(project, track).collect();
    clips.sort_unstable_by_key(|clip| clip.start_frame);
    let mut end = 0;
    clips.into_iter().any(|clip| {
        let gap = end < clip.start_frame;
        end = end.max(clip.start_frame + clip.duration_frames);
        gap
    })
}

fn close_all_gaps(project: &Project, track: Option<u64>) -> Vec<(u64, u64)> {
    let mut clips: Vec<_> = selected_clips(project, track).collect();
    clips.sort_unstable_by_key(|clip| clip.start_frame);
    let (mut end, mut removed) = (0u64, 0u64);
    let mut moves = Vec::new();
    for clip in clips {
        let virtual_start = clip.start_frame.saturating_sub(removed);
        if virtual_start > end {
            removed = removed.saturating_add(virtual_start - end);
        }
        let start = clip.start_frame.saturating_sub(removed);
        if start != clip.start_frame {
            moves.push((clip.id, start));
        }
        end = end.max(start.saturating_add(clip.duration_frames));
    }
    moves
}

fn gaps_with_prefix(gaps: Vec<(u64, u64)>) -> Vec<(u64, u64, u64)> {
    let mut total = 0;
    gaps.into_iter().map(|(start, end)| {
        total += end - start;
        (start, end, total)
    }).collect()
}

fn before(gaps: &[(u64, u64, u64)], frame: u64) -> u64 {
    let index = gaps.partition_point(|&(_, end, _)| end <= frame);
    if index == 0 { 0 } else { gaps[index - 1].2 }
}

fn merged(mut ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    ranges.sort_unstable();
    let mut result: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        if let Some(last) = result.last_mut().filter(|last| start <= last.1) {
            last.1 = last.1.max(end);
        } else if start < end {
            result.push((start, end));
        }
    }
    result
}

fn subtract(ranges: &[(u64, u64)], occupied: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut result = Vec::new();
    let mut j = 0;
    for &(start, end) in ranges {
        let mut cursor = start;
        while j < occupied.len() && occupied[j].1 <= cursor { j += 1; }
        let mut i = j;
        while i < occupied.len() && occupied[i].0 < end {
            if occupied[i].0 > cursor { result.push((cursor, occupied[i].0.min(end))); }
            cursor = cursor.max(occupied[i].1);
            if cursor >= end { break; }
            i += 1;
        }
        if cursor < end { result.push((cursor, end)); }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Clip, ClipKind, Track, TrackKind};

    fn clip(id: u64, start_frame: u64, duration_frames: u64, group_id: Option<u64>) -> Clip {
        Clip { portrait: None, source_start_frame: 7, scale: 1.0, opacity: 1.0, group_id, hidden: true,
        ..crate::document::clip(id, "", start_frame, duration_frames, ClipKind::Video) }
    }

    fn project(tracks: Vec<Track>) -> Project {
        Project {
            schema_version: 1, title: String::new(), width: 1, height: 1, frame_rate_num: 30,
            camera: None,
            frame_rate_den: 1, scale: 1.0, rotation: 0.0, position_x: 0.0, position_y: 0.0,
            audio_sample_rate: crate::document::DEFAULT_AUDIO_SAMPLE_RATE,
            opacity: 1.0, background_argb: 0, pronunciation: BTreeMap::new(),
            voice_characters: BTreeMap::new(), tracks, additional_scenes: Vec::new(),
            current_frame: 0, grid: None,
            selected_timeline_index: 0, layout_xml: None, tool_states: None, characters: None,
            collapsed_groups: Vec::new(),
        }
    }

    fn track(id: u64, clips: Vec<Clip>) -> Track {
        Track { id, name: String::new(), kind: TrackKind::Video, visible: false, muted: false,
            audio: Default::default(),
            color_argb: crate::document::DEFAULT_TRACK_COLOR, volume: 100.0, clips }
    }

    #[test]
    fn isolated_delete_never_erases_a_lone_selection_or_trailing_only_gap() {
        let p = project(vec![track(1, vec![clip(1, 0, 20, None)]),
            track(2, vec![clip(2, 0, 5, None)])]);
        assert!(!can_delete_isolated(&p, &BTreeSet::from([1, 2])));
        assert!(!can_delete_isolated(&p, &BTreeSet::from([1])));
    }

    #[test]
    fn delete_isolated_splits_across_layers_and_undo_restores_every_clip() {
        use crate::document::History;
        let mut p = project(vec![
            track(1, vec![clip(1, 0, 20, None)]),
            track(2, vec![clip(2, 5, 5, None), clip(3, 24, 2, None)]),
        ]);
        let before = p.tracks.iter().flat_map(|t| t.clips.iter())
            .map(|c| (c.id, c.start_frame, c.duration_frames)).collect::<BTreeSet<_>>();
        let selected = BTreeSet::from([1]);
        assert!(can_delete_isolated(&p, &selected));
        let (edit, new_selection) = delete_isolated(&p, &selected).unwrap();
        let mut history = History::default();
        history.execute(&mut p, edit).unwrap();
        assert_eq!(new_selection.len(), 1);
        assert_eq!(p.tracks[0].clips.iter().map(|c| (c.start_frame, c.duration_frames)).collect::<Vec<_>>(), [(0, 5)]);
        assert_eq!(p.tracks[1].clips.iter().map(|c| (c.start_frame, c.duration_frames)).collect::<Vec<_>>(), [(0, 5), (9, 2)]);
        history.undo(&mut p).unwrap();
        let after = p.tracks.iter().flat_map(|t| t.clips.iter())
            .map(|c| (c.id, c.start_frame, c.duration_frames)).collect::<BTreeSet<_>>();
        assert_eq!(after, before);
    }

    #[test]
    fn ripple_delete_and_gap_geometry() {
        let p = project(vec![
            track(1, vec![clip(1, 2, 6, Some(9)), clip(2, 4, 6, None), clip(3, 15, 2, None)]),
            track(2, vec![clip(4, 5, 5, None), clip(5, 12, 2, None), clip(6, 20, 1, None)]),
        ]);
        let selected = BTreeSet::from([1]);
        let (EditCommand::RippleDelete { clips, moves }, frame) = delete(&p, &selected, true, 16).unwrap() else { panic!() };
        assert_eq!(clips, vec![(1, 1)]);
        assert_eq!(moves, vec![(2, 2), (3, 13), (4, 3), (5, 10), (6, 18)]);
        assert_eq!(frame, 14);

        assert_eq!(gap_start(&p, None, 0), Some(0));
        assert_eq!(gap_start(&p, None, 2), None);
        assert_eq!(gap_start(&p, None, 11), Some(10));
        assert_eq!(gap_start(&p, Some(1), 11), Some(10));
        assert_eq!(gap_start(&p, None, 22), None);
        assert!(can_gap(&p, None, None));
        assert!(gap(&p, None, Some(4)).is_none());
        assert!(!can_gap(&p, None, Some(4)));
        let Some(EditCommand::MoveClips { moves }) = gap(&p, Some(1), Some(10)) else { panic!() };
        assert_eq!(moves, vec![(3, 10)]);
        let selected = BTreeSet::from([1, 2]);
        let (EditCommand::RippleDelete { clips, moves }, frame) = delete(&p, &selected, false, 16).unwrap() else { panic!() };
        assert_eq!(clips, vec![(1, 1), (1, 2)]);
        assert_eq!(moves, vec![(3, 7)]);
        assert_eq!(frame, 2);
        let p = project(vec![track(1, vec![clip(10, 5, 2, None), clip(11, 10, 2, None)])]);
        let Some(EditCommand::MoveClips { moves }) = gap(&p, Some(1), None) else { panic!() };
        assert_eq!(moves, vec![(10, 0), (11, 2)]);
    }
}
