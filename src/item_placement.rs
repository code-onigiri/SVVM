use crate::document::{Clip, EditCommand, History, Project};

const LAST_LAYER: usize = 999;
const FULL: &str = "配置できる空きレイヤーがありません。";

fn intersects(a: &Clip, b: &Clip) -> bool {
    a.start_frame < b.start_frame.saturating_add(b.duration_frames)
        && b.start_frame < a.start_frame.saturating_add(a.duration_frames)
}

// Layer numbers are relative to the batch, not track IDs. Preserve gaps between rows.
pub(super) fn add(project: &mut Project, history: &mut History, preferred: usize, mut clips: Vec<(usize, Clip)>) -> Result<(), String> {
    // Sorted sequential media and ordinary copies already have disjoint intervals.
    if !clips.is_sorted_by(|(a, left), (b, right)| {
        a < b || (a == b && left.start_frame.saturating_add(left.duration_frames) <= right.start_frame)
    }) {
        // Timeline.ResolveItemCollisionInItems moves the earlier entry first.
        for i in 0..clips.len() {
            while clips.iter().enumerate().any(|(j, (layer, other))|
                i != j && *layer == clips[i].0 && intersects(other, &clips[i].1)) {
                if clips[i].0 >= LAST_LAYER { return Err(FULL.into()); }
                clips[i].0 += 1;
            }
        }
    }
    let height = clips.iter().map(|(row, _)| *row).max().ok_or("アイテムがありません。")?;
    let limit = LAST_LAYER.checked_sub(height).ok_or(FULL)? + 1;
    let start = (preferred..limit).chain(0..preferred.min(limit)).find(|&top| {
        clips.iter().all(|(offset, clip)| project.tracks.get(top + offset).is_none_or(|track|
            !track.clips.iter().any(|other| intersects(clip, other))))
    }).ok_or(FULL)?;
    for (row, _) in &mut clips { *row += start; }
    commit(project, history, clips)
}

// Files dropped together start at the same time but can fit different gaps.
pub(super) fn stack(project: &mut Project, history: &mut History, preferred: usize, mut clips: Vec<(usize, Clip)>) -> Result<(), String> {
    let mut occupied = [false; LAST_LAYER + 1];
    for (row, clip) in &mut clips {
        *row = (preferred..=LAST_LAYER).chain(0..preferred.min(LAST_LAYER + 1)).find(|&index| {
            !occupied[index] && project.tracks.get(index).is_none_or(|track|
                !track.clips.iter().any(|other| intersects(clip, other)))
        }).ok_or(FULL)?;
        occupied[*row] = true;
    }
    commit(project, history, clips)
}

fn commit(project: &mut Project, history: &mut History, clips: Vec<(usize, Clip)>) -> Result<(), String> {
    let edit = placement_edit(project, history, clips)?;
    history.execute(project, edit)
}

pub(super) fn placement_edit(project: &mut Project, history: &History, clips: Vec<(usize, Clip)>) -> Result<EditCommand, String> {
    let bottom = clips.iter().map(|(row, _)| *row).max().ok_or("アイテムがありません。")?;
    if bottom >= project.tracks.len() {
        project.ensure_layer_space(bottom - project.used_layers(), history);
        if bottom >= project.tracks.len() { return Err(FULL.into()); }
    }
    let clips = clips.into_iter().map(|(row, clip)| (project.tracks[row].id, clip)).collect();
    Ok(EditCommand::AddClips { clips })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{clip, ClipKind, Track};

    fn item(id: u64, frame: u64) -> Clip { clip(id, "T", frame, 10, ClipKind::Text) }

    #[test]
    fn whole_sequence_checks_later_intervals_and_reuses_first_gap() {
        let mut project = Project::sample();
        project.tracks = (1..=4).map(Track::empty_layer).collect();
        project.tracks[1].clips.push(item(1, 29));
        project.tracks[2].clips.extend([item(2, 0), item(3, 30)]);
        project.tracks[3].clips.push(item(4, 10));
        let mut history = History::default();
        add(&mut project, &mut history, 1, vec![(0, item(5, 10)), (0, item(6, 20))]).unwrap();
        let ids = |p: &Project| p.tracks[2].clips.iter().map(|c| c.id).collect::<Vec<_>>();
        assert_eq!(ids(&project), [2, 5, 6, 3]);
        history.undo(&mut project).unwrap();
        assert_eq!(ids(&project), [2, 3]);
        history.redo(&mut project).unwrap();
        assert_eq!(ids(&project), [2, 5, 6, 3]);
    }

    #[test]
    fn vertical_files_use_individual_gaps_in_selection_order_and_undo_together() {
        let mut project = Project::sample();
        project.tracks = (1..=3).map(Track::empty_layer).collect();
        project.tracks[1].clips.push(item(1, 8));
        let mut history = History::default();
        let mut short = item(3, 0);
        short.duration_frames = 8;
        stack(&mut project, &mut history, 1, vec![(0, item(2, 0)), (0, short)]).unwrap();
        assert_eq!(project.tracks[2].clips[0].id, 2);
        assert_eq!(project.tracks[1].clips[0].id, 3);
        history.undo(&mut project).unwrap();
        assert_eq!(project.tracks[1].clips[0].id, 1);
        assert!(project.tracks[2].clips.is_empty());
    }

    #[test]
    fn splits_internal_conflicts_wraps_at_last_row_and_refuses_full_timeline() {
        let mut project = Project::sample();
        project.tracks = (1..=1000).map(Track::empty_layer).collect();
        for track in &mut project.tracks[2..] { track.clips.push(item(track.id, 0)); }
        let mut history = History::default();
        add(&mut project, &mut history, 999, vec![(0, item(1, 0)), (0, item(2, 0))]).unwrap();
        assert_eq!((project.tracks[0].clips[0].id, project.tracks[1].clips[0].id), (2, 1));
        assert!(add(&mut project, &mut history, 0, vec![(0, item(1001, 0))]).is_err());
        history.undo(&mut project).unwrap();
        assert!(project.tracks[..2].iter().all(|track| track.clips.is_empty()));
        assert!(!history.can_undo());
    }
}
