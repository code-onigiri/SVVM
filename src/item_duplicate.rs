use crate::document::{History, Project};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn available(project: &Project, selected: &BTreeSet<u64>) -> bool {
    project
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .any(|clip| selected.contains(&clip.id))
}

pub(super) fn edit(
    project: &mut Project,
    history: &mut History,
    selected: &BTreeSet<u64>,
    primary: Option<u64>,
) -> Result<Vec<u64>, String> {
    let mut copies: Vec<_> = project
        .tracks
        .iter()
        .enumerate()
        .flat_map(|(layer, track)| {
            track
                .clips
                .iter()
                .filter(|clip| selected.contains(&clip.id))
                .map(move |clip| (layer, clip.clone()))
        })
        .collect();
    if copies.is_empty() {
        return Ok(Vec::new());
    }
    let first = copies[0].0;
    let target_layer = copies.iter().find(|(_, clip)| Some(clip.id) == primary).map_or(first, |(layer, _)| *layer);

    let mut group_counts = BTreeMap::<u64, usize>::new();
    for (_, clip) in &copies {
        if let Some(group) = clip.group_id {
            *group_counts.entry(group).or_default() += 1;
        }
    }
    let mut next_group = project
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .filter_map(|clip| clip.group_id)
        .max()
        .unwrap_or(0);
    let mut group_map = BTreeMap::new();
    for (_, clip) in &mut copies {
        if let Some(group) = clip.group_id {
            if group_counts[&group] < 2 {
                clip.group_id = None;
            } else {
                let new_group = if let Some(&new_group) = group_map.get(&group) {
                    new_group
                } else {
                    next_group = next_group
                        .checked_add(1)
                        .ok_or("Group ID range exhausted")?;
                    group_map.insert(group, next_group);
                    next_group
                };
                clip.group_id = Some(new_group);
            }
        }
    }

    let mut last_id = project
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .map(|clip| clip.id)
        .max()
        .unwrap_or(0);
    let mut ids = Vec::with_capacity(copies.len());
    for (layer, clip) in &mut copies {
        last_id = last_id.checked_add(1).ok_or("Clip ID range exhausted")?;
        clip.id = last_id;
        *layer -= first;
        ids.push(last_id);
    }
    crate::item_placement::add(project, history, target_layer, copies)?;
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Keyframe;

    #[test]
    fn duplicate_keeps_keyframes_and_regroups_the_copied_group() {
        let mut project = Project::sample();
        project.tracks[0].clips[0].group_id = Some(8);
        project.tracks[1].clips[0].group_id = Some(8);
        for track in &mut project.tracks[3..] {
            track.clips.clear();
        }
        project.tracks[0].clips[0].position_x_keyframes = vec![Keyframe {
            frame: 42,
            value: 3.0,
            interpolation: crate::document::InterpolationMode::Linear,
        }];
        let mut history = History::default();
        let selected = BTreeSet::from([100, 200]);
        let ids = edit(&mut project, &mut history, &selected, Some(200)).unwrap();
        assert_eq!(ids.len(), 2);
        let copies: Vec<_> = project
            .tracks
            .iter()
            .flat_map(|track| &track.clips)
            .filter(|clip| ids.contains(&clip.id))
            .collect();
        assert_eq!(copies[0].group_id, copies[1].group_id);
        assert_ne!(copies[0].group_id, Some(8));
        assert_eq!(
            copies
                .iter()
                .find(|clip| clip.id == ids[0])
                .unwrap()
                .position_x_keyframes[0]
                .frame,
            42
        );
        assert!(history.undo(&mut project).unwrap());
        assert!(
            project
                .tracks
                .iter()
                .flat_map(|track| &track.clips)
                .all(|clip| !ids.contains(&clip.id))
        );
    }

    #[test]
    fn duplicate_uses_an_unoccupied_layer_without_moving_the_source() {
        let mut project = Project::sample();
        let selected = BTreeSet::from([100]);
        project.tracks.truncate(3);
        let ids = edit(&mut project, &mut History::default(), &selected, None).unwrap();
        let copy = &project.tracks[3].clips[0];
        assert_eq!((copy.start_frame, copy.id), (0, ids[0]));
        assert_eq!(project.tracks[0].clips[0].id, 100);
    }
}
