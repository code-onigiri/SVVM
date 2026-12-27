use crate::{document::Project, exo, scene_render};
use std::{collections::BTreeSet, path::Path};

// Only used on the detached snapshot owned by the background exporter.
pub(crate) fn save(project: &mut Project, scene: usize, mut ids: BTreeSet<u64>, file: &Path, frame: u64) -> Result<(), String> {
    if ids.is_empty() { return Err("アイテムを選択してください。".into()); }
    let timeline = if scene == 0 { &mut *project } else {
        project.additional_scenes.get_mut(scene - 1).ok_or("シーンがありません。")?
    };
    for track in &mut timeline.tracks {
        track.clips.retain(|c| ids.remove(&c.id));
    }
    if !ids.is_empty() { return Err(format!("存在しないアイテムです：{ids:?}")); }
    let ext = file.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" => {
            if !timeline.tracks.iter().filter(|t| t.visible).flat_map(|t| &t.clips).any(|c| !c.hidden && !matches!(c.kind, crate::document::ClipKind::Audio)
                && frame.checked_sub(c.start_frame).is_some_and(|t| t < c.duration_frames)) {
                return Err("指定フレームに表示できる選択アイテムがありません。".into());
            }
            scene_render::snapshot(project, scene, frame, file, ext == "png")
        }
        "exo" | "object" => {
            timeline.additional_scenes.clear();
            timeline.selected_timeline_index = 0;
            let first = timeline.tracks.iter().position(|t| !t.clips.is_empty()).ok_or("アイテムがありません。")?;
            timeline.tracks.drain(..first);
            let offset = timeline.tracks.iter().flat_map(|t| &t.clips).map(|c| c.start_frame).min().unwrap();
            for item in timeline.tracks.iter_mut().flat_map(|t| &mut t.clips) {
                let start = item.start_frame - offset;
                item.validate_move(start)?;
                item.move_to(start);
            }
            timeline.current_frame = 0;
            if ext == "exo" { exo::export(timeline, file) } else { exo::alias::export(timeline, file) }
        }
        _ => Err(".exo / .object / .png / .jpg を指定してください。".into()),
    }
}

#[test]
fn relative_positions_survive_selection_export() {
    use crate::document::{ClipKind, TrackKind, clip, track};
    let temp = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("selection.exo")).unwrap();
    let mut p = Project::sample();
    p.tracks = (1..=4).map(|i| track(i, "T", TrackKind::Text, vec![clip(i, format!("字幕{i}"), i * 10, 10, ClipKind::Text)])).collect();
    for ext in ["exo", "object"] {
        let file = temp.0.join(format!("selection.{ext}"));
        save(&mut p.clone(), 0, [2,4].into(), &file, 0).unwrap();
        let restored = if ext == "exo" { exo::import(&file, &temp.0).unwrap() } else { exo::alias::import(&file).unwrap() };
        assert_eq!(restored.tracks.iter().flat_map(|t| &t.clips).map(|c| (c.name.as_str(), c.start_frame)).collect::<Vec<_>>(), [("字幕2",0),("字幕4",20)]);
    }
}
