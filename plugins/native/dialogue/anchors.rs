use super::*;
use document::{CaptionAnchor, TimeAnchor};

fn eligible(clip: &Clip) -> bool {
    clip.group_id.is_none() && clip.voice.is_none() && !clip.single_dialogue
        && (clip.portrait.is_none() || clip.is_expression())
}

pub(super) fn speech_anchor(project: &Project, clip: &Clip, policy: CaptionAnchor) -> Result<TimeAnchor, String> {
    let mut voices = project.tracks.iter().flat_map(|track| &track.clips).filter(|voice| {
        voice.voice.is_some() && matches!(voice.kind, ClipKind::Audio)
            && clip.start_frame.checked_sub(voice.start_frame).is_some_and(|offset| offset < voice.duration_frames)
    });
    let voice = voices.next().ok_or("アイテムの開始位置に発話がありません。")?;
    if voices.next().is_some() { return Err("開始位置に複数の発話が重なっています。".into()); }
    if regenerate::editor_pair(project, voice).is_none() {
        return Err("発話と字幕のグループ、範囲、ロックを確認してください。".into());
    }
    Ok(TimeAnchor::Speech { voice_id: voice.id, policy, offset: clip.start_frame - voice.start_frame,
        duration: voice.duration_frames })
}

pub(super) fn row(clip: &Clip, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
    use CaptionAnchor::*;
    if !eligible(clip) && clip.time_anchor.is_none() { return div(); }
    let id = clip.id;
    let (label, next) = match clip.time_anchor {
        Some(TimeAnchor::Speech { voice_id, policy, .. }) => {
            let (label, next) = match policy {
                Start => ("先頭", End), End => ("末尾", Ratio), Ratio => ("比率", Start),
            };
            (format!("発話 #{voice_id} {label}"), next)
        }
        Some(TimeAnchor::Absolute) => ("絶対時間".into(), Start),
        None => ("発話に固定".into(), Start),
    };
    let change = move |speech: bool, fixed: Option<TimeAnchor>| cx.listener(move |view, _: &gpui::ClickEvent, _, cx| {
        let Some((track, clip)) = selected_clip_in_project(view) else { return };
        if clip.id != id { return; }
        let edit = (|| -> Result<_, String> {
            if clip.preview_locked { return Err("アイテムがロックされています。".into()); }
            if (speech || fixed.is_some()) && !eligible(clip) { return Err("グループと立ち絵の設定を確認してください。".into()); }
            let anchor = if speech { Some(speech_anchor(&view.project, clip, next)?) } else { fixed };
            let mut updated = clip.clone();
            updated.time_anchor = anchor;
            Ok(EditCommand::ReplaceClips { remove: vec![(track, id)], insert: vec![(track, updated)], moves: Default::default() })
        })();
        match edit.and_then(|edit| view.history.execute(&mut view.project, edit)) {
            Ok(()) => schedule_autosave(view, cx),
            Err(error) => report_project_error(view, "時間アンカーを変更できませんでした", error),
        }
        cx.notify();
    });
    div().flex().flex_wrap().gap_1()
        .child(file_button(label, "time-anchor", palette, change(true, None)))
        .when(clip.time_anchor != Some(TimeAnchor::Absolute), |row| row.child(file_button(
            "絶対時間", "time-absolute", palette, change(false, Some(TimeAnchor::Absolute)))))
        .when(clip.time_anchor.is_some(), |row| row.child(file_button("解除", "time-clear", palette, change(false, None))))
}

fn stale(clip: &Clip) -> String {
    format!("「{}」の時間アンカーが無効です。解除して再設定してください。", clip.name)
}

pub(super) fn speech_offset(clip: &Clip, voice: &Clip, policy: CaptionAnchor, offset: u64, duration: u64) -> Result<u64, String> {
    if !eligible(clip) || offset >= duration { return Err(stale(clip)); }
    regenerate::map_offset(offset, duration, voice.duration_frames, policy)
        .filter(|&frame| frame < voice.duration_frames && voice.start_frame.checked_add(frame) == Some(clip.start_frame))
        .ok_or_else(|| stale(clip))
}

pub(super) fn destination(project: &Project, clip: &Clip, anchor: TimeAnchor, fresh: &Clip, ripple: bool, boundary: u64, delta: i128) -> Result<u64, String> {
    let TimeAnchor::Speech { voice_id, policy, offset, duration } = anchor else {
        return if eligible(clip) { Ok(clip.start_frame) } else { Err(stale(clip)) };
    };
    let voice = project.tracks.iter().flat_map(|track| &track.clips)
        .find(|v| v.id == voice_id && v.voice.is_some() && matches!(v.kind, ClipKind::Audio)).ok_or_else(|| stale(clip))?;
    speech_offset(clip, voice, policy, offset, duration)?;
    if voice_id == fresh.id {
        regenerate::map_offset(offset, duration, fresh.duration_frames, policy)
            .filter(|&frame| frame < fresh.duration_frames)
            .and_then(|frame| voice.start_frame.checked_add(frame))
            .ok_or_else(|| format!("「{}」の固定点が発話の範囲外になります。", clip.name))
    } else if ripple && voice.start_frame >= boundary {
        u64::try_from(i128::from(clip.start_frame) + delta).map_err(|_| stale(clip))
    } else {
        Ok(clip.start_frame)
    }
}
