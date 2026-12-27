use crate::document::{CaptionAnchor, ClipKind, Project, TimeAnchor, Track, TrackKind, clip, track};
use std::{collections::HashMap, path::{Component, Path}};

pub(crate) fn build(project: &Project, file: &Path, x: f32, y: f32, scale: f32) -> Result<Vec<Track>, String> {
    if !(0.0 < scale && scale <= 100_000.0 && x.abs() <= 100_000.0 && y.abs() <= 100_000.0) {
        return Err("画像の位置と拡大率を確認してください。".into());
    }
    let mut voices: Vec<_> = project.tracks.iter().flat_map(|t| &t.clips)
        .filter_map(|c| c.voice.as_ref().map(|v| (c, v.character.as_str()))).collect();
    voices.sort_by_key(|(c, _)| c.start_frame);
    let base = file.parent().ok_or("ファイル名が必要です。")?;
    let mut lines = vec![None; voices.len()];
    let mut speakers = HashMap::new();
    let mut images = HashMap::new();
    for row in crate::scenario::image_table(file)? {
        let key = row.character.trim();
        let name = row.text.trim();
        let slot = if let Some(speaker) = key.strip_prefix('@') {
            if !voices.iter().any(|(_, s)| *s == speaker) { return Err(format!("話者が見つかりません：{speaker}")); }
            speakers.entry(speaker.to_owned()).or_insert(None)
        } else {
            let n = key.parse::<usize>().ok().filter(|n| (1..=voices.len()).contains(n))
                .ok_or_else(|| format!("セリフ番号が範囲外です：{key}"))?;
            &mut lines[n - 1]
        };
        if slot.is_some() || name.is_empty() {
            return Err(format!("指定が重複しているか画像名が空です：{key}"));
        }
        *slot = Some(row.text);
        let name = slot.as_deref().unwrap().trim();
        if images.contains_key(name) { continue; }
        let mut path = base.to_owned();
        for part in Path::new(name).components() {
            let Component::Normal(part) = part else { return Err(format!("表と同じフォルダー以下の相対パスを指定してください：{name}")); };
            path.push(part);
            if part.as_encoded_bytes().starts_with(b".") || path.symlink_metadata().map_err(|e| format!("{name}: {e}"))?.is_symlink() {
                return Err(format!("非表示ファイルとリンクは使用できません：{name}"));
            }
        }
        images.insert(name.to_owned(), crate::portrait::read(&path)?);
    }
    let mut tracks: Vec<Track> = Vec::new();
    let first = crate::cli::next_track_id(project)?;
    let mut id = crate::cli::next_clip_id(project)?;
    for ((voice, speaker), line) in voices.into_iter().zip(lines) {
        let Some(name) = line.as_ref().or_else(|| speakers.get(speaker)?.as_ref()) else { continue };
        let name = name.trim();
        let layer = tracks.iter().position(|t| t.clips.last().is_none_or(|c| c.start_frame + c.duration_frames <= voice.start_frame)).unwrap_or(tracks.len());
        if layer == tracks.len() {
            if layer >= 1000 { return Err("画像が同時に1000レイヤーを超えます。".into()); }
            tracks.push(track(first.checked_add(layer as u64).ok_or("レイヤーIDの上限です。")?, "台本画像", TrackKind::Mixed, vec![]));
        }
        let mut image = clip(id, name, voice.start_frame, voice.duration_frames, ClipKind::Image);
        id = id.checked_add(1).ok_or("画像IDの上限です。")?;
        image.source = Some(images[name].clone());
        image.native_image_size = true;
        image.position_x = x;
        image.position_y = y;
        image.scale = scale;
        image.time_anchor = Some(TimeAnchor::Speech { voice_id: voice.id, policy: CaptionAnchor::Start, offset: 0, duration: voice.duration_frames });
        tracks[layer].clips.push(image);
    }
    if tracks.is_empty() { return Err("配置できる画像がありません。".into()); }
    Ok(tracks)
}

#[test]
fn line_overrides_speaker_and_concurrent_voices_get_distinct_layers() {
    use std::fs;
    use crate::document::{EditCommand, History};
    let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("images.csv")).unwrap();
    let file = dir.0.join("images.csv");
    for name in ["a.ppm", "b,1.ppm"] {
        fs::write(dir.0.join(name), b"P6\n1 1\n255\nabc").unwrap();
    }
    let mut project = Project::sample();
    project.tracks = (1..=2).map(|id| {
        let mut item = clip(id, "声", 10 - id, 10, ClipKind::Audio);
        item.voice = Some(serde_json::from_value(serde_json::json!({
            "character":"霊夢","text":"声","spoken_text":"声","speaker":1
        })).unwrap());
        track(id, "声", TrackKind::Audio, vec![item])
    }).collect();
    let load = |p: &Project| build(p, &file, -20., 0., 50.);
    fs::write(&file, "@霊夢,a.ppm\n1,\"b,1.ppm\"\n").unwrap();
    let tracks = load(&project).unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].clips[0].name, "b,1.ppm");
    assert_eq!(tracks[1].clips[0].name, "a.ppm");
    assert!(matches!(tracks[0].clips[0].time_anchor, Some(TimeAnchor::Speech { voice_id: 2, .. })));
    let mut history = History::default();
    history.execute(&mut project, EditCommand::AddTracks { tracks }).unwrap();
    assert!(history.undo(&mut project).unwrap());
    assert_eq!(project.tracks.len(), 2);
    for rows in ["1,a.ppm\n1,a.ppm", "0,a.ppm", "3,a.ppm", "1,../a.ppm", "1,a.ppm,3", "@魔理沙,a.ppm"] {
        fs::write(&file, rows).unwrap();
        assert!(load(&project).is_err(), "{rows}");
    }
}
