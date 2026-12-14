use std::collections::BTreeSet;

use crate::document::{Clip, EditCommand, Project};

use super::Gallery;

fn clips(view: &Gallery) -> impl Iterator<Item = &crate::document::Clip> {
    view.project.tracks.iter().flat_map(|track| &track.clips)
}

// Fold only whole companion layers; unrelated clips and editable empty layers stay visible.
pub(super) fn folded_layers(project: &Project, selected: Option<u64>, compact: bool) -> Vec<usize> {
    let mut voices = std::collections::HashMap::new();
    let mut bases = Vec::new();
    for track in &project.tracks {
        if !compact && !track.visible { continue; }
        for clip in &track.clips {
            if !compact && clip.portrait.is_some() { bases.push(clip); }
            if clip.voice.is_none() || (!compact && clip.hidden) { continue; }
            if let Some(group) = clip.group_id {
                voices.entry(group).and_modify(|v| *v = None).or_insert(Some(clip));
            }
        }
    }
    if !compact && bases.is_empty() { return Vec::new(); }
    let mut captions = BTreeSet::new();
    for clip in project.tracks.iter().flat_map(|t| &t.clips) {
        let Some(group) = clip.group_id else { continue };
        let Some(Some(voice)) = voices.get(&group) else { continue };
        if clip.preview_locked || (clip.is_caption() && (clip.start_frame != voice.start_frame
            || clip.duration_frames != voice.duration_frames || !captions.insert(group)))
            || (clip.id != voice.id && !clip.is_caption() && !matches!(clip.kind, crate::document::ClipKind::Image)) {
            voices.remove(&group);
        }
    }
    voices.retain(|group, voice| voice.is_some() && captions.contains(group));
    project.tracks.iter().enumerate().filter_map(|(index, track)| {
        ((compact || track.visible) && !track.clips.is_empty() && track.clips.iter().all(|clip| {
            if Some(clip.id) == selected || clip.preview_locked { return false; }
            let Some(Some(voice)) = clip.group_id.and_then(|group| voices.get(&group)) else { return false };
            let end = voice.start_frame.saturating_add(voice.duration_frames);
            (compact && clip.is_caption())
                || (crate::regenerate::generated_pose(clip) && clip.start_frame >= voice.start_frame
                    && clip.start_frame.saturating_add(clip.duration_frames) <= end
                    && (compact || (!clip.hidden && !clip.manual_pose && clip.portrait.is_none()
                        && bases.iter().any(|base| crate::portrait_timeline::covers_pose(
                            base, clip, &voice.voice.as_ref().unwrap().character)))))
        })).then_some(index)
    }).collect()
}

#[derive(Clone, Copy)]
pub(super) enum Direction { Left, Right, Up, Down }

impl Direction {
    pub(super) fn target<'a>(self, project: &'a Project, selected: u64, origin: u64, visible: u64, folded: &[usize]) -> Option<(usize, &'a Clip)> {
        let all = || project.tracks.iter().enumerate().filter(|(layer, _)| folded.binary_search(layer).is_err()).flat_map(|(layer, track)|
            track.clips.chunk_by(crate::regenerate::matching_poses).map(move |run| (layer, run)));
        let (layer, current) = all().find(|(_, run)| run.iter().any(|clip| clip.id == selected))?;
        let run_end = |run: &[Clip]| {
            let last = &run[run.len() - 1];
            last.start_frame.saturating_add(last.duration_frames)
        };
        let start = current[0].start_frame;
        let end = run_end(current);
        let visible_end = origin.saturating_add(visible);
        let row = |index| index - folded.partition_point(|&hidden| hidden < index);
        all().filter_map(|(index, run)| {
            let clip = &run[0];
            let frame = clip.start_frame;
            let layer_distance = row(layer).abs_diff(row(index));
            let score = match (self, index.cmp(&layer)) {
                (Self::Left, _) if frame < start => (0, layer_distance, start - frame),
                (Self::Right, _) if frame > start => (0, layer_distance, frame - start),
                (Self::Up, std::cmp::Ordering::Less) | (Self::Down, std::cmp::Ordering::Greater) => {
                    let clip_end = run_end(run);
                    if frame < end && start < clip_end {
                        let on_screen = frame < visible_end && origin < clip_end;
                        (u8::from(!on_screen), layer_distance, frame)
                    } else {
                        (2, layer_distance, frame.saturating_sub(end).max(start.saturating_sub(clip_end)))
                    }
                }
                _ => return None,
            };
            Some(((score, clip.id), (index, clip)))
        }).min_by_key(|(score, _)| *score).map(|(_, item)| item)
    }
}

// Newly inserted group members are implicitly selected. Only the representative
// should receive inspector changes, just like clicking that item on the timeline.
pub(super) fn select_added(view: &mut Gallery, ids: BTreeSet<u64>, focus: Option<u64>) {
    super::select_only(view, focus.or_else(|| ids.first().copied()));
    let mut groups = BTreeSet::new();
    groups.extend(super::selected_clip_in_project(view).and_then(|(_, clip)| clip.group_id));
    for clip in view.project.tracks.iter().flat_map(|track| &track.clips) {
        if Some(clip.id) != view.selected_clip && ids.contains(&clip.id)
            && clip.group_id.is_none_or(|id| groups.insert(id)) {
            view.extra_clips.insert(clip.id);
        }
    }
}

pub(super) fn split_focus(project: &Project, edit: &EditCommand, id: u64, frame: u64) -> Option<u64> {
    let EditCommand::SplitClips { parts, group_changes, .. } = edit else { return None };
    let target = if let Some(run) = portrait_run(project, id) {
        let pose = run.iter().find(|pose| contains_frame(pose, frame))?;
        // At a mouth change the right-hand image already exists, only its group changes.
        if pose.start_frame == frame && group_changes.iter().any(|&(id, ..)| id == pose.id) {
            return Some(pose.id);
        }
        pose.id
    } else { id };
    parts.iter().find(|(_, original, _)| original.id == target).map(|(_, _, right)| right.id)
}

pub(super) fn portrait_run(project: &Project, id: u64) -> Option<&[Clip]> {
    for track in &project.tracks {
        let Some(index) = track.clips.iter().position(|clip| clip.id == id) else { continue };
        let clips = &track.clips;
        let mut start = index;
        let mut end = index + 1;
        while start > 0 && crate::regenerate::matching_poses(&clips[start - 1], &clips[start]) {
            start -= 1;
        }
        while end < clips.len() && crate::regenerate::matching_poses(&clips[end - 1], &clips[end]) {
            end += 1;
        }
        return (end - start > 1 || linked_single_pose(project, &clips[index])).then_some(&clips[start..end]);
    }
    None
}

pub(super) fn linked_single_pose(project: &Project, clip: &Clip) -> bool {
    clip.group_id.is_some() && crate::regenerate::generated_pose(clip)
        && crate::regenerate::editor_pair(project, clip).is_some_and(|(voice, _)| {
            voice.start_frame == clip.start_frame && voice.duration_frames == clip.duration_frames
        })
}

pub(super) fn transform_targets(view: &Gallery) -> BTreeSet<u64> {
    if view.extra_clips.is_empty() && let Some(id) = view.selected_clip {
        if let Some(run) = portrait_run(&view.project, id) {
            return run.iter().map(|clip| clip.id).collect();
        }
        if let Some((_, clip)) = super::selected_clip_in_project(view)
            && clip.group_id.is_some() && (clip.is_caption() || clip.single_dialogue || crate::regenerate::generated_pose(clip))
            && clips(view).any(|other| other.group_id == clip.group_id && other.voice.is_some()) {
            return BTreeSet::from([id]);
        }
    }
    if view.extra_clips.is_empty() { return selected(view); }
    let mut targets = explicit_selection(view);
    for run in view.project.tracks.iter().flat_map(|track| track.clips.chunk_by(crate::regenerate::matching_poses)) {
        if run.len() > 1 && run.iter().any(|clip| targets.contains(&clip.id)) {
            targets.extend(run.iter().map(|clip| clip.id));
        }
    }
    targets
}

pub(super) fn explicit_selection(view: &Gallery) -> BTreeSet<u64> {
    view.selected_clip.iter().chain(&view.extra_clips).copied().collect()
}

pub(super) fn selected(view: &Gallery) -> BTreeSet<u64> {
    if view.selected_clip.is_none() && view.extra_clips.is_empty() { return BTreeSet::new(); }
    collect_ids(&view.project, true, |clip| view.selected_clip == Some(clip.id) || view.extra_clips.contains(&clip.id))
}

fn collect_ids(
    project: &crate::document::Project,
    grouped: bool,
    matches: impl Fn(&crate::document::Clip) -> bool,
) -> BTreeSet<u64> {
    let clips = || project.tracks.iter().flat_map(|track| &track.clips);
    let mut ids = BTreeSet::new();
    let mut groups = BTreeSet::new();
    for clip in clips().filter(|clip| matches(clip)) {
        ids.insert(clip.id);
        if grouped { groups.extend(clip.group_id); }
    }
    if !groups.is_empty() {
        ids.extend(clips().filter(|clip| clip.group_id.is_some_and(|group| groups.contains(&group))).map(|clip| clip.id));
    }
    ids
}

fn contains_frame(clip: &crate::document::Clip, frame: u64) -> bool {
    frame >= clip.start_frame && frame - clip.start_frame < clip.duration_frames
}

pub(super) fn has_overlapping(view: &Gallery) -> bool {
    clips(view).any(|clip| contains_frame(clip, view.project.current_frame))
}

fn overlapping(project: &crate::document::Project, frame: u64, grouped: bool) -> BTreeSet<u64> {
    collect_ids(project, grouped, |clip| contains_frame(clip, frame))
}

pub(super) fn overlapping_groups(view: &Gallery) -> BTreeSet<u64> {
    overlapping(&view.project, view.project.current_frame, true)
}

pub(super) fn select_overlapping(view: &mut Gallery) -> bool {
    let ids = overlapping(&view.project, view.project.current_frame, false);
    if ids.is_empty() { return false; }
    let (primary, extras) = selection_parts(view.selected_clip, ids);
    super::select_only(view, primary);
    view.extra_clips = extras;
    true
}

pub(super) fn unselect_removed(view: &mut Gallery, removed: &BTreeSet<u64>) {
    view.extra_clips.retain(|id| !removed.contains(id));
    if view.selected_clip.is_some_and(|id| removed.contains(&id)) {
        view.selected_clip = view.extra_clips.pop_first();
    }
}

pub(super) fn select_at_playhead(view: &mut Gallery, side: Option<bool>) -> bool {
    let boundary = side.map(|right| (view.project.current_frame, right));
    let (primary, extras) = matching_ids(&view.project, view.selected_clip, boundary, None);
    super::select_only(view, primary);
    view.extra_clips = extras;
    primary.is_some()
}

pub(super) fn select_layer_side(view: &mut Gallery, track_id: u64, right: bool) -> bool {
    let boundary = Some((view.project.current_frame, right));
    let (primary, extras) = matching_ids(&view.project, view.selected_clip, boundary, Some(track_id));
    super::select_only(view, primary);
    view.extra_clips = extras;
    primary.is_some()
}

pub(super) fn can_select_selected_side(view: &Gallery, right: bool) -> bool {
    let selected = explicit_selection(view);
    !selected_side_ids(&view.project, &selected, right).is_empty()
}

pub(super) fn select_selected_side(view: &mut Gallery, right: bool) -> bool {
    let selected = explicit_selection(view);
    if selected.is_empty() { return false; }

    let adjacent = selected_side_ids(&view.project, &selected, right);
    if adjacent.is_empty() { return false; }
    let (primary, extras) = selection_parts(view.selected_clip, selected.union(&adjacent).copied().collect());
    super::select_only(view, primary);
    view.extra_clips = extras;
    true
}

fn selected_side_ids(project: &Project, selected: &BTreeSet<u64>, right: bool) -> BTreeSet<u64> {
    let mut ids = BTreeSet::new();
    for track in &project.tracks {
        let boundary = track.clips.iter()
            .filter(|clip| selected.contains(&clip.id))
            .map(|clip| clip.start_frame.saturating_add(clip.duration_frames))
            .max();
        let Some(boundary) = boundary else { continue };
        ids.extend(track.clips.iter()
            .filter(|clip| (clip.start_frame >= boundary) == right)
            .map(|clip| clip.id));
    }
    ids
}

fn matching_ids(
    project: &crate::document::Project,
    primary: Option<u64>,
    boundary: Option<(u64, bool)>,
    track_id: Option<u64>,
) -> (Option<u64>, BTreeSet<u64>) {
    let ids: BTreeSet<_> = project.tracks.iter()
        .filter(|track| track_id.is_none_or(|id| track.id == id))
        .flat_map(|track| &track.clips)
        .filter(|clip| boundary.is_none_or(|(frame, right)| (clip.start_frame >= frame) == right))
        .map(|clip| clip.id).collect();
    selection_parts(primary, ids)
}

fn selection_parts(primary: Option<u64>, mut ids: BTreeSet<u64>) -> (Option<u64>, BTreeSet<u64>) {
    let primary = match primary {
        Some(id) if ids.remove(&id) => Some(id),
        _ => ids.pop_first(),
    };
    (primary, ids)
}

#[test]
fn select_all_keeps_primary_and_includes_hidden_items_but_not_other_scenes() {
    let mut project = crate::document::Project::sample();
    project.tracks.truncate(2);
    project.tracks[0].clips.truncate(1);
    project.tracks[1].clips.truncate(1);
    project.tracks[1].clips[0].hidden = true;
    project.additional_scenes.push(crate::document::Project::sample());
    let first = project.tracks[0].clips[0].id;
    let second = project.tracks[1].clips[0].id;
    assert_eq!(matching_ids(&project, Some(second), None, None), (Some(second), BTreeSet::from([first])));
    project.tracks[0].clips[0].start_frame = 10;
    project.tracks[1].clips[0].start_frame = 20;
    assert_eq!(matching_ids(&project, Some(second), Some((20, false)), None), (Some(first), BTreeSet::new()));
    assert_eq!(matching_ids(&project, Some(first), Some((20, true)), None), (Some(second), BTreeSet::new()));
    assert_eq!(matching_ids(&project, Some(first), Some((10, false)), None), (None, BTreeSet::new()));
    assert_eq!(matching_ids(&project, Some(second), Some((10, true)), Some(project.tracks[1].id)), (Some(second), BTreeSet::new()));
    project.tracks.clear();
    assert_eq!(matching_ids(&project, Some(second), None, None), (None, BTreeSet::new()));
}

#[test]
fn playhead_selection_is_half_open_and_grouped_operations_include_off_cursor_members() {
    let mut project = crate::document::Project::sample();
    project.tracks.truncate(3);
    for (track, start) in project.tracks.iter_mut().zip([0, 10, 25]) {
        track.clips.truncate(1);
        let clip = &mut track.clips[0];
        clip.start_frame = start;
        clip.duration_frames = 10;
        clip.group_id = (start != 0).then_some(7);
    }
    let [before, at, later] = std::array::from_fn(|i| project.tracks[i].clips[0].id);
    assert_eq!(overlapping(&project, 9, false), BTreeSet::from([before]));
    assert_eq!(overlapping(&project, 10, false), BTreeSet::from([at]));
    assert_eq!(overlapping(&project, 10, true), BTreeSet::from([at, later]));
    assert!(overlapping(&project, 20, true).is_empty());
}

#[test]
fn neighbors_prioritize_horizontal_layer_and_visible_vertical_overlap() {
    let mut project = Project::sample();
    let seed = project.tracks[0].clips[0].clone();
    project.tracks.truncate(4);
    for (track, clips) in project.tracks.iter_mut().zip([
        &[(1, 80, 60)][..], &[(2, 50, 160), (3, 260, 10)], &[(4, 95, 20)], &[(5, 160, 20)],
    ]) {
        track.clips = clips.iter().map(|&(id, start_frame, duration_frames)| Clip { portrait: None, id, start_frame, duration_frames, ..seed.clone() }).collect();
    }
    let id = |dir: Direction, current| dir.target(&project, current, 155, 50, &[]).map(|(_, clip)| clip.id);
    assert_eq!(Direction::Down.target(&project, 3, 155, 50, &[2]).unwrap().1.id, 5);
    assert_eq!(Direction::Up.target(&project, 5, 155, 50, &[1, 2]).unwrap().1.id, 1);
    assert!(Direction::Right.target(&project, 1, 155, 50, &[1, 2, 3]).is_none());
    assert_eq!(id(Direction::Left, 3), Some(2));
    assert_eq!(id(Direction::Right, 2), Some(3));
    assert_eq!(id(Direction::Right, 4), Some(5));
    assert_eq!(id(Direction::Down, 2), Some(5)); // Visible overlap outranks the nearer layer.
    assert_eq!(id(Direction::Up, 5), Some(2));
    assert_eq!(id(Direction::Down, 3), Some(4)); // No overlap: closest layer outranks nearest time.
    assert_eq!(id(Direction::Up, 1), None);

    project.tracks[0].clips.push(Clip { id: 6, start_frame: 300, duration_frames: 10, ..seed.clone() });
    project.tracks[1].clips[1].start_frame = 200;
    project.tracks[1].clips.push(Clip { id: 7, start_frame: 210, duration_frames: 10, ..seed.clone() });
    project.tracks[1].clips.push(Clip { id: 8, start_frame: 250, duration_frames: 10, ..seed });
    let selected = BTreeSet::from([1, 2, 3, 4]);
    assert_eq!(selected_side_ids(&project, &selected, true), BTreeSet::from([6, 7, 8]));
    assert_eq!(selected_side_ids(&project, &selected, false), BTreeSet::from([1, 2, 3, 4]));
    assert_eq!(selected_side_ids(&project, &BTreeSet::from([2]), true), BTreeSet::from([7, 8]));
    assert_eq!(selected_side_ids(&project, &BTreeSet::from([2]), false), BTreeSet::from([2, 3]));
}

pub(super) fn toggle(view: &mut Gallery, id: u64) -> bool {
    let Some(clicked) = clips(view).find(|clip| clip.id == id) else { return false };
    let group = clicked.group_id;
    let primary = view.selected_clip;
    let mut selection = explicit_selection(view);
    // Keep the clicked representative; movement and deletion expand groups on demand.
    let previous = selection.len();
    if let Some(group) = group {
        for member in clips(view).filter(|clip| clip.group_id == Some(group)) {
            selection.remove(&member.id);
        }
    } else {
        selection.remove(&id);
    }
    if selection.len() == previous {
        selection.insert(id);
        view.status = "Clip selected";
    } else {
        view.status = "Clip selection cleared";
    }
    let (primary, extras) = selection_parts(primary, selection);
    super::select_only(view, primary);
    view.extra_clips = extras;
    true
}

pub(super) fn can_group(view: &Gallery) -> bool {
    groupable(view, &selected(view))
}

fn groupable(view: &Gallery, ids: &BTreeSet<u64>) -> bool {
    ids.len() >= 2 && {
        let mut groups = clips(view).filter(|clip| ids.contains(&clip.id)).map(|clip| clip.group_id);
        !groups.next().is_some_and(|group| group.is_some() && groups.all(|other| other == group))
    }
}

pub(super) fn link_dialogue(project: &Project, voice: &Clip) -> Option<EditCommand> {
    voice.voice.as_ref()?;
    if voice.group_id.is_some() || voice.preview_locked { return None; }
    let clips = || project.tracks.iter().flat_map(|track| &track.clips);
    let start = voice.start_frame;
    let end = start.checked_add(voice.duration_frames)?;
    let mut captions = clips().filter(|clip| clip.is_caption()
        && clip.start_frame == start && clip.duration_frames == voice.duration_frames);
    let caption = captions.next()?;
    if captions.next().is_some() || caption.group_id.is_some() || caption.preview_locked { return None; }

    let group = Some(clips().filter_map(|c| c.group_id).max().unwrap_or(0).checked_add(1)?);
    let mut groups = vec![(voice.id, group), (caption.id, group)];
    let mut layer = None;
    let mut cursor = start;
    for track in &project.tracks {
        for clip in track.clips.iter().filter(|clip| crate::regenerate::generated_pose(clip)
            && clip.start_frame < end && clip.start_frame.saturating_add(clip.duration_frames) > start) {
            if clip.preview_locked || clip.group_id.is_some() || clip.start_frame != cursor
                || *layer.get_or_insert(track.id) != track.id { return None; }
            cursor = cursor.checked_add(clip.duration_frames)?;
            groups.push((clip.id, group));
        }
    }
    if layer.is_some() && cursor != end { return None; }
    Some(EditCommand::SetClipGroups { groups })
}

pub(super) fn make_group(view: &mut Gallery) -> bool {
    let ids = selected(view);
    if !groupable(view, &ids) {
        return false;
    }
    let Some(group_id) = clips(view).filter_map(|clip| clip.group_id).max().unwrap_or(0).checked_add(1) else {
        view.status = "Could not group clips";
        return false;
    };
    let groups = ids.into_iter().map(|id| (id, Some(group_id))).collect();
    match view.history.execute(&mut view.project, EditCommand::SetClipGroups { groups }) {
        Ok(()) => { view.status = "Clips grouped"; true }
        Err(_) => { view.status = "Could not group clips"; false }
    }
}

pub(super) fn can_ungroup(view: &Gallery) -> bool {
    let ids = selected(view);
    clips(view).any(|clip| ids.contains(&clip.id) && clip.group_id.is_some())
}

pub(super) fn break_groups(view: &mut Gallery) -> bool {
    let ids = selected(view);
    let groups: Vec<_> = clips(view).filter(|clip| ids.contains(&clip.id) && clip.group_id.is_some())
        .map(|clip| (clip.id, None)).collect();
    if groups.is_empty() { return false; }
    match view.history.execute(&mut view.project, EditCommand::SetClipGroups { groups }) {
        Ok(()) => {
            view.selected_clip = view.selected_clip.filter(|id| ids.contains(id)).or_else(|| ids.iter().next().copied());
            view.extra_clips = ids.into_iter().filter(|id| Some(*id) != view.selected_clip).collect();
            view.status = "Clips ungrouped";
            true
        }
        Err(_) => { view.status = "Could not ungroup clips"; false }
    }
}
