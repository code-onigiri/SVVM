use super::*;
use unicode_segmentation::UnicodeSegmentation;

pub(super) const LIMIT: usize = 24;

fn parts(mut text: &str) -> Vec<(&str, usize)> {
    let mut result = Vec::new();
    loop {
        let mut boundary = None;
        let mut count = 0;
        let mut clusters = text.grapheme_indices(true);
        for (byte, cluster) in clusters.by_ref().take(LIMIT) {
            count += 1;
            if matches!(cluster, "。" | "、" | "！" | "？" | "!" | "?" | "." | "," | "\n" | "\r\n" | "\r") {
                boundary = Some((byte + cluster.len(), count));
            }
        }
        let Some((limit, _)) = clusters.next() else {
            result.push((text, count));
            return result;
        };
        let (end, length) = boundary.unwrap_or((limit, LIMIT));
        result.push((&text[..end], length));
        text = &text[end..];
    }
}

pub(crate) fn segment_captions(project: &Project, checked: &HashSet<u64>) -> Result<EditCommand, String> {
    if checked.is_empty() {
        return Err("分割する字幕にチェックを入れてください。".into());
    }
    let mut last_id = 0;
    let mut locked = HashSet::new();
    for clip in project.tracks.iter().flat_map(|track| &track.clips) {
        last_id = last_id.max(clip.id);
        if clip.preview_locked && let Some(group) = clip.group_id {
            locked.insert(group);
        }
    }
    let mut remove = Vec::new();
    let mut insert = Vec::new();
    for track in &project.tracks {
        for clip in &track.clips {
            if !checked.contains(&clip.id) || !clip.is_caption() || clip.preview_locked
                || clip.group_id.is_some_and(|group| locked.contains(&group))
                || clip.name.contains('<') || clip.animation_frames().next().is_some()
                || clip.text_style.as_ref().is_some_and(|style| style.typewriter())
                || clip.fade != Default::default() || !clip.effects.is_empty()
                || clip.plugin_effect.is_some() || clip.transition.is_some()
                || matches!(clip.time_anchor, Some(document::TimeAnchor::Speech { .. })) {
                continue;
            }
            let segments = parts(&clip.name);
            if segments.len() < 2 || segments.len() as u64 > clip.duration_frames
                || segments.iter().any(|(text, _)| text.trim().is_empty()) {
                continue;
            }
            remove.push((track.id, clip.id));
            let mut template = clip.clone();
            template.name = String::new();
            template.decorations = Vec::new();
            let total: usize = segments.iter().map(|(_, count)| count).sum();
            let mut consumed = 0;
            let mut start = 0;
            let mut offset = 0;
            for (i, &(text, count)) in segments.iter().enumerate() {
                let mut part = template.clone();
                if i != 0 {
                    last_id = last_id.checked_add(1).ok_or("字幕のIDが不足しています")?;
                    part.id = last_id;
                }
                // Share each rounded boundary and reserve one frame per remaining part.
                consumed += count;
                let ideal = (clip.duration_frames as u128 * consumed as u128 / total as u128) as u64;
                let end = ideal.clamp(start + 1, clip.duration_frames - (segments.len() - i - 1) as u64);
                part.start_frame = clip.start_frame.checked_add(start).ok_or("字幕の開始位置が不正です")?;
                part.duration_frames = end - start;
                part.name = text.into();
                start = end;
                let next = offset + if clip.decorations.is_empty() { 0 } else { text.encode_utf16().count() };
                for decoration in &clip.decorations {
                    let left = offset.max(decoration.start);
                    let right = next.min(decoration.start + decoration.length);
                    if left < right {
                        part.decorations.push(document::TextDecoration {
                            start: left - offset, length: right - left, ..decoration.clone()
                        });
                    }
                }
                offset = next;
                insert.push((track.id, part));
            }
        }
    }
    if remove.is_empty() {
        return Err(format!("分割できる字幕がありません。{LIMIT}文字以下・ロック・タグ・アニメーション・音声固定・尺不足などは対象外です。"));
    }
    Ok(EditCommand::ReplaceClips { remove, insert, moves: Default::default() })
}

pub(super) fn split(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some(list) = &mut view.script_list else { return };
    match segment_captions(&view.project, &list.checked) {
        Ok(command) => apply(view, Ok(command), cx),
        Err(message) => {
            list.finish_message = Some(message);
            cx.notify();
        }
    }
}

#[test]
fn checked_captions_share_boundaries_and_preserve_audio_and_styles_in_one_undo() {
    use document::{History, TextDecoration, Track, clip};
    let mut project = Project::sample();
    project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2)];
    let mut audio = clip(10, "original", 5, 53, ClipKind::Audio);
    audio.group_id = Some(1);
    project.tracks[0].clips.push(audio);
    let text = format!("冒頭、{}終", "か\u{3099}".repeat(LIMIT));
    let mut caption = clip(1, &text, 5, 53, ClipKind::Text);
    caption.group_id = Some(1);
    caption.text_style = Some(Default::default());
    caption.decorations.push(TextDecoration { start: 2, length: 3, bold: true, ..Default::default() });
    project.tracks[1].clips.push(caption);
    for id in 2..=7 {
        let mut other = clip(id, &text, 60 + id * 3, 3, ClipKind::Text);
        match id {
            2 => other.preview_locked = true,
            3 => other.name.push_str("<w1>"),
            4 => other.shared_keyframes.push(other.start_frame),
            5 => other.duration_frames = 2,
            _ => {}
        }
        project.tracks[1].clips.push(other);
    }
    let original = captions(&project);
    let audio = serde_json::to_value(&project.tracks[0].clips).unwrap();
    assert!(segment_captions(&project, &HashSet::new()).is_err());
    let command = segment_captions(&project, &HashSet::from([1, 2, 3, 4, 5, 6])).unwrap();
    let mut history = History::default();
    history.execute(&mut project, command).unwrap();
    assert_eq!(serde_json::to_value(&project.tracks[0].clips).unwrap(), audio);
    let mut clips: Vec<_> = project.tracks[1].clips.iter().collect();
    clips.sort_by_key(|clip| clip.start_frame);
    assert_eq!(clips.len(), 11);
    assert_eq!(clips[0].name, "冒頭、");
    assert_eq!(clips[1].name, "か\u{3099}".repeat(LIMIT));
    assert_eq!(clips[2].name, "終");
    assert_eq!(clips[0].decorations[0].length, 1);
    assert_eq!((clips[1].decorations[0].start, clips[1].decorations[0].length), (0, 2));
    assert!(clips[..3].iter().all(|c| c.text_style.is_some() && c.group_id == Some(1)));
    for (slice, start, end) in [(&clips[..3], 5, 58), (&clips[7..10], 78, 81)] {
        let mut frame = start;
        for c in slice {
            assert_eq!(c.start_frame, frame);
            assert!(c.duration_frames > 0);
            frame += c.duration_frames;
        }
        assert_eq!(frame, end);
    }
    assert_eq!(clips[10].name, text);
    history.undo(&mut project).unwrap();
    assert_eq!(captions(&project), original);
}
