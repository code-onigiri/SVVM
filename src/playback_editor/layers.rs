use crate::document::Project;
use std::collections::BTreeSet;

const MAX_LAYER: usize = 999;

pub(super) fn destinations(
    project: &Project,
    selected: &BTreeSet<u64>,
    delta: i128,
    runs: &[(usize, &[crate::document::Clip])],
) -> Result<Vec<(u64, usize)>, &'static str> {
    with_lengths(project, selected, runs, runs.iter().map(|(_, run)| {
        i128::from(super::run_duration(run)).checked_add(delta)
            .and_then(|n| u64::try_from(n).ok()).filter(|&n| n > 0)
            .ok_or("長さが上限を超えています。")
    }))
}

pub(super) fn with_lengths(
    project: &Project, selected: &BTreeSet<u64>, runs: &[(usize, &[crate::document::Clip])],
    lengths: impl Iterator<Item = Result<u64, &'static str>>,
) -> Result<Vec<(u64, usize)>, &'static str> {
    let mut moving = Vec::with_capacity(runs.len());
    for (&(layer, run), duration) in runs.iter().zip(lengths) {
        let clip = &run[0];
        if layer > MAX_LAYER { return Err("レイヤー数が上限を超えています。"); }
        let duration = duration?;
        let end = clip.start_frame.checked_add(duration).ok_or("終了位置が範囲外です。")?;
        moving.push((clip.id, layer, clip.start_frame, end));
    }
    let free = |layer: usize, start, end| project.tracks.get(layer).is_none_or(|track| {
        !track.clips.iter().any(|other| other.start_frame < end
            && start < other.start_frame.saturating_add(other.duration_frames)
            && !selected.contains(&other.id))
    });
    let shifts = |first: usize, last: usize| (0..=(MAX_LAYER - last) as isize)
        .chain((1..=first as isize).map(|n| -n));
    let shift = shifts(moving[0].1, moving.last().unwrap().1)
        .find(|&delta| moving.iter().all(|&(_, layer, start, end)| free(layer.wrapping_add_signed(delta), start, end)))
        .ok_or("移動先のレイヤーがありません。")?;
    for (_, layer, ..) in &mut moving { *layer = layer.wrapping_add_signed(shift); }

    // After shifting as a group, newly extended neighbours may overlap one another.
    for i in 0..moving.len() {
        let (id, base, start, end) = moving[i];
        let fits = |&layer: &usize| free(layer, start, end) && !moving.iter().any(|&(other, row, a, b)|
            id != other && row == layer && start < b && a < end);
        moving[i].1 = (base..=MAX_LAYER).chain((0..base).rev()).find(fits)
            .ok_or("移動先のレイヤーがありません。")?;
    }
    Ok(moving.into_iter().map(|(id, layer, ..)| (id, layer)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{clip, track, Clip, ClipKind, TrackKind};

    fn project(layers: Vec<Vec<Clip>>) -> Project {
        let mut project = Project::sample();
        project.tracks = layers.into_iter().enumerate()
            .map(|(i, clips)| track(i as u64 + 1, "", TrackKind::Mixed, clips)).collect();
        project
    }

    fn item(id: u64, start: u64, length: u64) -> Clip {
        clip(id, "", start, length, ClipKind::Text)
    }

    #[test]
    fn moves_group_together_then_separates_new_internal_collisions() {
        let project = project(vec![vec![item(1, 0, 10), item(2, 10, 10), item(3, 20, 10)]]);
        let selected = BTreeSet::from([1, 2]);
        // The group shifts off the external collision; its internal overlap is
        // then resolved by moving the first clip down before searching above.
        let runs = super::super::selected_runs(&project, &selected).unwrap();
        assert_eq!(destinations(&project, &selected, 10, &runs).unwrap(), vec![(1, 2), (2, 1)]);
    }

    #[test]
    fn preserves_original_layers_when_possible_and_rejects_duration_overflow() {
        let project = project(vec![vec![item(1, 0, 1)]]);
        let selected = BTreeSet::from([1]);
        let runs = super::super::selected_runs(&project, &selected).unwrap();
        assert_eq!(destinations(&project, &selected, 0, &runs).unwrap(), vec![(1, 0)]);
        assert!(destinations(&project, &selected, i128::MAX, &runs).is_err());
    }
}
