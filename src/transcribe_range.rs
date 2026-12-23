use crate::document::{ClipKind, EditCommand, Project};
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
pub(super) enum Action { Mute, Gap, Ripple }

pub(super) fn edit(project: &Project, id: u64, start: u64, end: u64, action: Action) -> Result<EditCommand, String> {
    let clip = project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == id).ok_or("対象がありません")?;
    if start >= end || start < clip.start_frame || end > clip.start_frame + clip.duration_frames {
        return Err("文字起こし区間がクリップ外です".into());
    }
    // Split recording streams retain their timeline-to-source offset, even without overlap.
    let offset = i128::from(clip.start_frame) - i128::from(clip.source_start_frame);
    let mut selected = BTreeSet::new();
    for c in project.tracks.iter().flat_map(|t| &t.clips) {
        if c.start_frame + c.duration_frames <= start || (c.start_frame >= end && !matches!(action, Action::Ripple)) {
            continue;
        }
        let linked = clip.group_id.is_some() && clip.group_id == c.group_id;
        let recording = clip.source.is_some() && c.source == clip.source && matches!(c.kind, ClipKind::Audio | ClipKind::Video)
            && i128::from(c.start_frame) - i128::from(c.source_start_frame) == offset;
        if c.id == id || (!matches!(action, Action::Mute) && (linked || recording)) {
            if c.preview_locked { return Err("連動クリップがロックされています".into()); }
            selected.insert(c.id);
        }
    }
    let mut draft = project.clone();
    let mut commands = Vec::new();
    for frame in [end, start] {
        if let Some((command, right)) = draft.split_clips(frame, Some(&selected))? {
            selected.extend(right);
            draft.execute(command.clone())?;
            commands.push(command);
        }
    }
    let mut remove = Vec::new();
    let mut moves = Vec::new();
    for track in &draft.tracks {
        for part in track.clips.iter().filter(|c| selected.contains(&c.id)) {
            if (start..end).contains(&part.start_frame) {
                if matches!(action, Action::Mute) {
                    let mut muted = part.clone();
                    muted.sound.volume = 0.;
                    muted.volume_keyframes.clear();
                    commands.push(EditCommand::ReplaceClips { remove: vec![(track.id, part.id)], insert: vec![(track.id, muted)], moves: Default::default() });
                } else { remove.push((track.id, part.id)); }
            } else if part.start_frame >= end && matches!(action, Action::Ripple) {
                moves.push((part.id, part.start_frame - (end - start)));
            }
        }
    }
    if !remove.is_empty() { commands.push(EditCommand::RemoveClips { clips: remove }); }
    if !moves.is_empty() { commands.push(EditCommand::MoveClips { moves }); }
    Ok(EditCommand::Batch(commands))
}

#[test]
fn cut_keeps_bgm_fixed_and_undo_restores_sources() {
    use crate::document::{clip, track, History, TrackKind};
    let mut p = Project::sample();
    p.tracks = ["capture.mkv", "capture.mkv", "bgm.wav"].into_iter().enumerate().map(|(i, path)| {
        let mut c = clip(i as u64 + 1, path, 0, 90, if i == 0 { ClipKind::Video } else { ClipKind::Audio });
        c.source = Some(path.into());
        track(c.id, path, TrackKind::Mixed, vec![c])
    }).collect();
    let before = serde_json::to_value(&p).unwrap();
    let mut history = History::default();
    for action in [Action::Ripple, Action::Gap, Action::Mute] {
        let command = edit(&p, 2, 10, 30, action).unwrap();
        history.execute(&mut p, command).unwrap();
        assert_eq!(p.tracks[2].clips[0].duration_frames, 90);
        match action {
            Action::Mute => assert_eq!(p.tracks[1].clips[1].sound.volume, 0.),
            _ => for t in &p.tracks[..2] {
                assert_eq!(t.clips[1].source_start_frame, 30);
                assert_eq!(t.clips[1].start_frame, if matches!(action, Action::Gap) { 30 } else { 10 });
            },
        }
        history.undo(&mut p).unwrap();
        assert_eq!(serde_json::to_value(&p).unwrap(), before);
    }
}

#[test]
fn ripple_after_mute_moves_aligned_segments_only_and_undo_restores_both_edits() {
    use crate::document::{clip, track, History, TrackKind};
    let mut p = Project::sample();
    p.tracks = [ClipKind::Video, ClipKind::Audio, ClipKind::Audio].into_iter().enumerate().map(|(i, kind)| {
        let mut c = clip(i as u64 + 1, "capture.mkv", 0, 90, kind);
        c.source = Some("capture.mkv".into());
        c.source_start_frame = if i == 2 { 11 } else { 10 };
        c.preview_locked = i == 2;
        track(c.id, "capture", TrackKind::Mixed, vec![c])
    }).collect();
    let before = serde_json::to_value(&p).unwrap();
    let mut history = History::default();
    let mute = edit(&p, 2, 40, 60, Action::Mute).unwrap();
    history.execute(&mut p, mute).unwrap();
    let muted = serde_json::to_value(&p).unwrap();

    p.tracks[1].clips[2].preview_locked = true;
    assert_eq!(edit(&p, 2, 10, 30, Action::Ripple).err().as_deref(), Some("連動クリップがロックされています"));
    assert!(edit(&p, 2, 10, 30, Action::Gap).is_ok());
    p.tracks[1].clips[2].preview_locked = false;

    let ripple = edit(&p, 2, 10, 30, Action::Ripple).unwrap();
    history.execute(&mut p, ripple).unwrap();
    let spans = |i: usize| p.tracks[i].clips.iter()
        .map(|c| (c.start_frame, c.duration_frames, c.source_start_frame)).collect::<Vec<_>>();
    assert_eq!(spans(0), [(0, 10, 10), (10, 60, 40)]);
    assert_eq!(spans(1), [(0, 10, 10), (10, 10, 40), (20, 20, 50), (40, 30, 70)]);
    assert_eq!(p.tracks[1].clips[2].sound.volume, 0.);
    assert_eq!(spans(2), [(0, 90, 11)]);

    history.undo(&mut p).unwrap();
    assert_eq!(serde_json::to_value(&p).unwrap(), muted);
    history.undo(&mut p).unwrap();
    assert_eq!(serde_json::to_value(&p).unwrap(), before);
}
