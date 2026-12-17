use crate::document::{Clip, Project, Track};
use std::collections::HashMap;

// Voice, caption and mouth poses form a single placement unit. Reserve the full
// voice interval for the poses so a pause never splits one mouth run across rows.
pub(super) fn arrange(
    project: &Project, tracks: Vec<Track>, extensions: &[(u64, u64, u64)], preferred: usize,
) -> Result<(Vec<(usize, Clip)>, (u64, u64)), String> {
    let items = || tracks.iter().flat_map(|track| &track.clips);
    let mut lines = Vec::new();
    let mut mouths = std::collections::HashSet::new();
    for clip in items() {
        if clip.voice.is_some() { lines.push(clip); }
        else if let Some(group) = clip.group_id && !clip.is_caption() { mouths.insert(group); }
    }
    lines.sort_by_key(|clip| (clip.start_frame, clip.id));
    let mut groups = HashMap::with_capacity(lines.len());
    let mut occupied = [0u64; 1000];
    let mut top = preferred;
    let mut last = None;
    let available = |index: usize, start, end| project.tracks.get(index).is_none_or(|track| {
        track.clips.iter().all(|other| {
            if other.start_frame >= end { return true; }
            let duration = extensions.iter().find(|(_, id, _)| *id == other.id).map_or(other.duration_frames, |e| e.2);
            other.start_frame.saturating_add(duration) <= start
        })
    });
    for line in lines {
        let group = line.group_id.ok_or("セリフにグループがありません。")?;
        let speaker = &line.voice.as_ref().unwrap().character;
        let first = project.voice_characters.get(speaker).and_then(|p| p.defaults())
            .map_or(preferred, |defaults| preferred.max(usize::from(defaults.layer)));
        let height = if mouths.contains(&group) { 3 } else { 2 };
        let limit = occupied.len() + 1 - height;
        let start = line.start_frame;
        let end = start.checked_add(line.duration_frames).ok_or("セリフがタイムラインの範囲を超えます。")?;
        let row = (first..limit).chain(0..first.min(limit)).find(|&row| (row..row + height)
            .all(|i| occupied[i] <= start && available(i, start, end))).ok_or("セリフを配置できる空きレイヤーがありません。")?;
        occupied[row..row + height].fill(end);
        groups.insert(group, row);
        top = top.max(row + height);
        last = Some((line.id, end));
    }
    let last = last.ok_or("セリフがありません。")?;
    let mut clips = Vec::with_capacity(tracks.iter().map(|track| track.clips.len()).sum());
    for item in tracks.into_iter().flat_map(|track| track.clips) {
        let row = if let Some(group) = item.group_id {
            let row = *groups.get(&group).ok_or("セリフと連動するアイテムが見つかりません。")?;
            row + if item.voice.is_some() { 0 } else if item.is_caption() { 1 } else { 2 }
        } else {
            // Continuous bases span multiple groups and must stay independently editable.
            let end = item.start_frame.saturating_add(item.duration_frames);
            let index = (top..occupied.len()).chain(0..top.min(occupied.len()))
                .find(|&i| (occupied[i] == 0 || item.is_caption() && i >= top && occupied[i] <= item.start_frame) && available(i, item.start_frame, end))
                .ok_or("立ち絵を配置できる空きレイヤーがありません。")?;
            occupied[index] = end;
            index
        };
        clips.push((row, item));
    }
    Ok((clips, last))
}

#[test]
fn speaker_rows_keep_caption_pairs_together_across_gaps_and_simultaneous_lines() {
    use crate::document::{clip, ClipKind, History, VoiceLine};
    let mut project = Project::sample();
    project.tracks = (1..=6).map(Track::empty_layer).collect();
    project.tracks[2].clips.push(clip(1, "障害物", 0, 10, ClipKind::Text));
    project.voice_characters = serde_json::from_str(r#"{"A":{"style":3,"defaults":{"layer":2}},"B":{"style":4,"defaults":{"layer":6}}}"#).unwrap();
    let mut tracks = vec![Track::empty_layer(7), Track::empty_layer(8)];
    for (group, start, name) in [(1, 0, "A"), (2, 0, "A"), (3, 10, "A"), (4, 20, "B")] {
        let mut voice = clip(group * 2, name, start, 10, ClipKind::Audio);
        voice.voice = Some(VoiceLine { source: Default::default(), character: name.into(), text: name.into(), spoken_text: name.into(), speaker: 3,
            custom_style: false, custom_reading: false, custom_tuning: Default::default(), tuning: None, timed_duration: None, pronounce: None });
        voice.group_id = Some(group);
        let mut caption = clip(group * 2 + 1, name, start, 10, ClipKind::Text);
        caption.group_id = Some(group);
        tracks[0].clips.push(voice);
        tracks[1].clips.push(caption);
    }
    let mut history = History::default();
    let last = super::place_tracks(&mut project, &mut history, tracks, false, 1).unwrap();
    assert_eq!(last, (8, 30));
    for (group, row) in [(1, 3), (2, 5), (3, 2), (4, 6)] {
        for offset in 0..2 {
            assert!(project.tracks[row + offset].clips.iter().any(|c| c.id == group * 2 + offset as u64));
        }
    }
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks.iter().flat_map(|row| &row.clips).map(|c| c.id).collect::<Vec<_>>(), [1]);
}
