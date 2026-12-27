use crate::document::{EditCommand, Project};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn edit(
    project: &Project,
    ids: &BTreeSet<u64>,
    time_scale: f64,
    frame_shift: i64,
    layer_shift: i64,
    reverse_layers: bool,
) -> Result<EditCommand, String> {
    if !time_scale.is_finite() || time_scale == 0.0 {
        return Err("時間倍率には 0 以外の有限の数値を指定してください。".into());
    }
    let mut selected = Vec::with_capacity(ids.len());
    let mut groups = BTreeMap::new();
    let mut first = u64::MAX;
    let (mut top, mut bottom) = (usize::MAX, 0);
    for (layer, track) in project.tracks.iter().enumerate() {
        for clip in track.clips.iter().filter(|c| ids.contains(&c.id)) {
            if clip.preview_locked {
                return Err("ロックされたアイテムは移動できません。".into());
            }
            crate::document::validate_clip(clip)?;
            selected.push((layer, clip));
            first = first.min(clip.start_frame);
            top = top.min(layer);
            bottom = layer;
            if let Some(id) = clip.group_id {
                let bounds = groups.entry(id).or_insert((clip.start_frame, layer, layer));
                bounds.0 = bounds.0.min(clip.start_frame);
                bounds.2 = layer;
            }
        }
    }
    if ids.is_empty() || selected.len() != ids.len() {
        return Err("移動するアイテムを正しく選択してください。".into());
    }
    if !groups.is_empty() && project.tracks.iter().flat_map(|t| &t.clips).any(|c| {
        c.group_id.is_some_and(|id| groups.contains_key(&id)) && !ids.contains(&c.id)
    }) {
        return Err("グループ全体を選択してください。".into());
    }

    let mut spans = BTreeMap::<usize, Vec<(u64, u64)>>::new();
    let mut moves = Vec::with_capacity(selected.len());
    let mut remove = Vec::new();
    let mut insert = Vec::new();
    for (layer, clip) in selected {
        // Reflect each group's bounding box, not its contents, so companion layers stay in order.
        let (anchor, low, high) = clip.group_id.map_or((clip.start_frame, layer, layer), |id| groups[&id]);
        let row = if reverse_layers { top + (bottom - high) + (layer - low) } else { layer };
        let target = usize::try_from(row as i128 + i128::from(layer_shift)).ok()
            .filter(|&i| i < project.tracks.len()).ok_or("移動先のレイヤーがありません。")?;
        let dest = &project.tracks[target];
        if !dest.kind.accepts(clip.kind) {
            return Err("移動先のレイヤーに配置できない種類のアイテムです。".into());
        }
        let distance = anchor - first;
        let scaled = if time_scale.abs() == 100.0 {
            i128::from(distance) * time_scale.signum() as i128
        } else {
            (distance as f64 * time_scale / 100.0).round() as i128
        };
        let base = i128::from(first) + i128::from(frame_shift) + i128::from(clip.start_frame - anchor);
        let start = u64::try_from(base.saturating_add(scaled)).map_err(|_| "移動先が時間範囲外です。")?;
        clip.validate_move(start)?;
        spans.entry(target).or_default().push((start, start + clip.duration_frames));
        if reverse_layers && target != layer {
            let mut moved = clip.clone();
            moved.move_to(start);
            remove.push((project.tracks[layer].id, clip.id));
            insert.push((dest.id, moved));
        } else if start != clip.start_frame || target != layer {
            moves.push((clip.id, start));
        }
    }
    for (layer, mut ranges) in spans {
        ranges.sort_unstable();
        if ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
            return Err("移動するアイテム同士が重なります。".into());
        }
        for other in &project.tracks[layer].clips {
            if ids.contains(&other.id) { continue; }
            let i = ranges.partition_point(|&(_, end)| end <= other.start_frame);
            if ranges.get(i).is_some_and(|&(start, _)| start < other.start_frame.saturating_add(other.duration_frames)) {
                return Err("移動先に別のアイテムがあります。".into());
            }
        }
    }
    if !remove.is_empty() {
        Ok(EditCommand::ReplaceClips { remove, insert, moves: moves.into_iter().collect() })
    } else if moves.is_empty() {
        Err("アイテムの位置が変わりません。".into())
    } else {
        Ok(EditCommand::DragClips { moves, layers: if reverse_layers { 0 } else { layer_shift as isize } })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{clip, track, ClipKind, History, TrackKind};

    fn project() -> Project {
        let mut p = Project::sample();
        let mut a = clip(1, "a", 10, 6, ClipKind::Text);
        let mut b = clip(2, "b", 13, 3, ClipKind::Text);
        a.group_id = Some(7);
        b.group_id = Some(7);
        p.tracks = vec![
            track(9, "", TrackKind::Mixed, vec![a]),
            track(7, "", TrackKind::Mixed, vec![b]),
            track(5, "", TrackKind::Mixed, vec![clip(3, "c", 25, 5, ClipKind::Text)]),
            track(3, "", TrackKind::Mixed, vec![]),
        ];
        p
    }

    #[test]
    fn reflects_groups_as_units_and_undoes_once() {
        let mut p = project();
        let ids = BTreeSet::from([1, 2, 3]);
        let before = serde_json::to_value(&p.tracks).unwrap();
        let mut history = History::default();
        let command = edit(&p, &ids, -200.0, 20, 1, true).unwrap();
        history.execute(&mut p, command).unwrap();
        for (layer, id, start, length) in [(1usize, 3, 0, 5), (2, 1, 30, 6), (3, 2, 33, 3)] {
            let item = &p.tracks[layer].clips[0];
            assert_eq!((item.id, item.start_frame, item.duration_frames), (id, start, length));
        }
        assert!(history.undo(&mut p).unwrap());
        assert_eq!(serde_json::to_value(&p.tracks).unwrap(), before);
    }

    #[test]
    fn reflection_shifts_the_middle_layer_too() {
        let mut p = project();
        p.tracks[0].clips[0].group_id = None;
        p.tracks[1].clips[0].group_id = None;
        let command = edit(&p, &BTreeSet::from([1, 2, 3]), 100.0, 0, 1, true).unwrap();
        p.execute(command).unwrap();
        assert_eq!(p.tracks[2].clips[0].id, 2);
    }

    #[test]
    fn rounds_scaled_starts_and_rejects_collisions() {
        let mut p = project();
        let c = p.tracks[2].clips.remove(0);
        p.tracks[0].clips.push(c);
        let ids = BTreeSet::from([1, 2, 3]);
        assert!(edit(&p, &ids, 30.0, 0, 0, false).is_err());
        p.tracks[1].clips.push(clip(4, "block", 22, 1, ClipKind::Text));
        assert!(edit(&p, &ids, 50.0, 0, 1, false).is_err());
        let command = edit(&p, &ids, 50.0, -1, 1, false).unwrap();
        p.execute(command).unwrap();
        assert_eq!(p.tracks[1].clips[1].start_frame, 17);
        assert_eq!(p.tracks[2].clips[0].start_frame, 12);
    }

    #[test]
    fn rejects_partial_locked_incompatible_and_out_of_range_moves() {
        let mut p = project();
        let ids = BTreeSet::from([1, 2, 3]);
        assert!(edit(&p, &BTreeSet::from([1, 3]), 100.0, 1, 0, false).is_err());
        assert!(edit(&p, &ids, -100.0, 0, 0, false).is_err());
        assert!(edit(&p, &ids, f64::MAX, 0, 0, false).is_err());
        assert!(edit(&p, &ids, 100.0, 0, i64::MAX, false).is_err());
        p.tracks[3].kind = TrackKind::Audio;
        assert!(edit(&p, &ids, 100.0, 0, 1, false).is_err());
        p.tracks[1].clips[0].preview_locked = true;
        assert!(edit(&p, &ids, 100.0, 1, 0, false).is_err());
    }
}
