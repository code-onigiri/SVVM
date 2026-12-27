use crate::document::{ClipKind, EditCommand, Project, TrackKind, track, validate_clip};

pub(crate) fn edit(project: &Project, id: u64, copies: u64, delay: u64, dx: f32, dy: f32, retention: f32) -> Result<EditCommand, String> {
    let source = project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == id)
        .ok_or("複製元がありません。")?;
    duplicate(source, project.tracks.iter().map(|t| t.id).max().unwrap_or(0),
        project.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).max().unwrap_or(0),
        copies, delay, dx, dy, retention)
}

pub(crate) fn duplicate(source: &crate::document::Clip, last_track: u64, last_clip: u64,
    copies: u64, delay: u64, dx: f32, dy: f32, retention: f32) -> Result<EditCommand, String> {
    if source.preview_locked || source.hidden || matches!(source.kind, ClipKind::Audio)
        || source.layer_item.is_some() || source.transition.is_some() || source.portrait.is_some() || source.voice.is_some() {
        return Err("ロックや非表示を解除したテキスト・図形・画像・動画を選択してください。".into());
    }
    if !(1..=64).contains(&copies) || !(0.0 < retention && retention <= 100.) {
        return Err("複製は1～64個、不透明度の保持率は0より大きく100%以下にしてください。".into());
    }
    let first_track = last_track.checked_add(1).ok_or("No track IDs left")?;
    let first_clip = last_clip.checked_add(1).ok_or("No clip IDs left")?;
    let mut tracks = Vec::with_capacity(copies as usize);
    let mut alpha = 1.;
    for index in 0..copies {
        let n = index + 1;
        let start = delay.checked_mul(n).and_then(|offset| source.start_frame.checked_add(offset))
            .ok_or("複製先がタイムラインの範囲外です。")?;
        source.validate_move(start)?;
        let mut item = source.clone();
        item.id = first_clip.checked_add(index).ok_or("クリップIDの上限です。")?;
        item.group_id = None;
        item.time_anchor = None;
        item.review = None;
        item.imported_line = None;
        item.single_dialogue = false;
        item.move_to(start);
        let (x, y) = (dx * n as f32, dy * n as f32);
        item.position_x += x;
        item.position_y += y;
        alpha *= retention / 100.;
        item.opacity *= alpha;
        for key in &mut item.position_x_keyframes { key.value += x; }
        for key in &mut item.position_y_keyframes { key.value += y; }
        for key in &mut item.opacity_keyframes { key.value *= alpha; }
        validate_clip(&item)?;
        let mut layer = track(first_track.checked_add(index).ok_or("レイヤーIDの上限です。")?,
            &format!("時間差複製 {n}"), TrackKind::Mixed, vec![item]);
        layer.muted = true;
        tracks.push(layer);
    }
    Ok(EditCommand::AddTracks { tracks })
}

#[test]
fn trail_shifts_motion_without_doubling_audio() {
    use crate::document::{clip, History};
    use svvm_core::animation::Keyframe;
    let mut source = clip(9, "A", 10, 20, ClipKind::Text);
    source.position_x_keyframes = [10, 30].map(|frame| Keyframe { frame, value: frame as f32, interpolation: Default::default() }).into();
    source.group_id = Some(6);
    let mut project = Project::sample();
    project.tracks = vec![track(1, "A", TrackKind::Mixed, vec![source])];
    let mut history = History::default();
    let op = edit(&project, 9, 2, 5, -2., 3., 50.).unwrap();
    history.execute(&mut project, op).unwrap();
    let last = &project.tracks[2].clips[0];
    assert!(project.tracks[2].muted);
    assert_eq!((last.start_frame, last.position_y, last.opacity, last.group_id), (20, 6., 25., None));
    assert_eq!((last.position_x_keyframes[1].frame, last.position_x_keyframes[1].value), (40, 26.));
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks.len(), 1);
    assert!(edit(&project, 9, 2, u64::MAX, 0., 0., 50.).is_err());
}
