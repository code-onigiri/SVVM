use super::*;
#[path = "cloud_sync.rs"]
pub(crate) mod cloud_sync;
use crate::document::TrackKind;
use dynamic_aero2_for_gpui::text_input::TextInput;

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Stage {
    #[default] 下書き, 要確認, 素材待ち, 完了,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Review {
    stage: Stage,
    source: String,
    memo: String,
}

struct ReviewEdit {
    id: u64,
    stage: Stage,
    source: gpui::Entity<TextInput>,
    memo: gpui::Entity<TextInput>,
}

fn review(view: &mut Gallery, id: u64, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(clip) = view.project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == id) else { return };
    let data = clip.review.as_deref().cloned().unwrap_or_default();
    let Some(list) = &mut view.script_list else { return };
    let source = cx.new(|cx| TextInput::new(data.source, view.theme, cx).with_placeholder("出典URL"));
    let memo = cx.new(|cx| TextInput::new(data.memo, view.theme, cx).with_placeholder("編集メモ（読み上げません）"));
    window.focus(&memo.read(cx).focus_handle(cx));
    list.review = Some(ReviewEdit { id, stage: data.stage, source, memo });
    cx.notify();
}

fn save_review(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some(edit) = view.script_list.as_ref().and_then(|l| l.review.as_ref()) else { return };
    if edit.source.read(cx).is_composing() || edit.memo.read(cx).is_composing() { return; }
    let Some((track, c)) = view.project.tracks.iter().find_map(|t| t.clips.iter().find(|c| c.id == edit.id && c.is_caption()).map(|c|(t.id,c))) else { return };
    let mut updated = c.clone();
    updated.review = Some(Box::new(Review { stage: edit.stage,
        source: edit.source.read(cx).text().to_owned(), memo: edit.memo.read(cx).text().to_owned() }));
    let command = EditCommand::ReplaceClips { remove: vec![(track, c.id)], insert: vec![(track, updated)], moves: Default::default() };
    apply(view, Ok(command), cx);
}

use std::{collections::HashMap, rc::Rc};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct ExportedCaption {
    id: u64,
    caption: String,
}
#[derive(serde::Serialize, serde::Deserialize)]
struct DialogueFile {
    original: Vec<ExportedCaption>,
    captions: Vec<ExportedCaption>,
}

pub(super) struct List {
    pub focus: FocusHandle,
    rows: Rc<[Row]>,
    review: Option<ReviewEdit>,
    pending: Option<(ImportTarget, Merge)>,
}
struct Row {
    id: u64,
    frame: u64,
    duration: u64,
    speaker: String,
    caption: String,
    reading: String,
    editable: bool,
    stage: Stage,
}

fn rows(project: &Project) -> Vec<Row> {
    let clips = || project.tracks.iter().flat_map(|track| &track.clips);
    let mut voices = HashMap::new();
    for clip in clips() {
        if let (Some(group), Some(voice)) = (clip.group_id, &clip.voice) {
            voices
                .entry(group)
                .and_modify(|entry| *entry = None)
                .or_insert(Some((clip, voice)));
        }
    }
    let mut rows: Vec<_> = clips()
        .filter(|clip| clip.is_caption())
        .map(|clip| {
            let voice = clip
                .group_id
                .and_then(|group| voices.get(&group).copied().flatten())
                .filter(|(audio, _)| {
                    audio.start_frame == clip.start_frame
                        && audio.duration_frames == clip.duration_frames
                })
                .map(|(_, voice)| voice);
            Row {
                id: clip.id,
                frame: clip.start_frame,
                duration: clip.duration_frames,
                caption: clip.name.replace(['\r', '\n'], " "),
                editable: !clip.preview_locked,
                stage: clip.review.as_deref().map_or(Stage::default(), |r| r.stage),
                speaker: voice.map_or_else(|| "字幕".into(), |v| v.character.clone()),
                reading: voice.map_or_else(String::new, |v| v.spoken_text.clone()),
            }
        })
        .collect();
    rows.sort_by_key(|row| row.frame);
    rows
}

fn join(project: &Project, id: u64) -> Result<EditCommand, String> {
    let (track, first) = project
        .tracks
        .iter()
        .find_map(|t| t.clips.iter().find(|c| c.id == id).map(|c| (t, c)))
        .ok_or("字幕がありません")?;
    let second = track
        .clips
        .iter()
        .find(|c| c.is_caption() && c.start_frame == first.start_frame + first.duration_frames)
        .ok_or("同一レイヤーに隣接する字幕がありません")?;
    if first.preview_locked || second.preview_locked || first.group_id != second.group_id {
        return Err("ロック中または異なる音声グループの字幕です".into());
    }
    if first.id == second.id || first.start_frame.checked_add(first.duration_frames) != Some(second.start_frame) {
        return Err("字幕の区間が不正です".into());
    }
    let mut normalized = second.clone();
    normalized.id = first.id;
    normalized.name.clone_from(&first.name);
    normalized.start_frame = first.start_frame;
    normalized.duration_frames = first.duration_frames;
    normalized.source_start_frame = first.source_start_frame;
    if !second.decorations.is_empty() || second.animation_frames().next().is_some()
        || serde_json::to_value(&normalized).map_err(|e| e.to_string())? != serde_json::to_value(first).map_err(|e| e.to_string())? {
        return Err("後半の字幕に個別の装飾・キー・校正情報があります。結合前に確認してください".into());
    }
    let mut joined = first.clone();
    joined.duration_frames = joined.duration_frames.checked_add(second.duration_frames).ok_or("尺が長すぎます")?;
    if joined.name != second.name {
        joined.name.push('\n');
        joined.name.push_str(&second.name);
    }
    if joined.group_id.is_some_and(|group| project.tracks.iter().flat_map(|t| &t.clips)
        .any(|other| other.id != first.id && other.id != second.id && other.group_id == Some(group) && !other.is_caption())) {
        return Err("音声を含む字幕グループは結合できません".into());
    }
    Ok(EditCommand::ReplaceClips {
        remove: vec![(track.id, id), (track.id, second.id)],
        insert: vec![(track.id, joined)],
        moves: Default::default(),
    })
}

fn caption_split(project: &Project, id: u64, frame: u64) -> Option<EditCommand> {
    let (track, clip) = project.tracks.iter().enumerate().find_map(|(track, t)| {
        t.clips
            .iter()
            .find(|c| c.id == id && c.is_caption())
            .map(|c| (track, c))
    })?;
    if frame <= clip.start_frame || frame >= clip.start_frame.checked_add(clip.duration_frames)? {
        return None;
    }
    if clip.group_id.is_some_and(|group| project.tracks.iter().flat_map(|t| &t.clips)
        .any(|other| other.id != clip.id && other.group_id == Some(group) && !other.is_caption())) {
        return None;
    }
    let right_id = project
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .map(|c| c.id)
        .max()?
        .checked_add(1)?;
    Some(EditCommand::SplitClip {
        track_id: project.tracks[track].id,
        clip_id: id,
        frame,
        right_id,
    })
}

struct ImportTarget {
    key: String,
    scene: usize,
    generation: u64,
    local: Vec<ExportedCaption>,
}

impl ImportTarget {
    fn capture(view: &Gallery) -> Self {
        Self {
            key: view.project_key.clone(),
            scene: view.active_scene_index,
            generation: view.autosave_generation,
            local: captions(&view.project),
        }
    }

    fn matches(&self, view: &Gallery) -> bool {
        self.key == view.project_key
            && self.scene == view.active_scene_index
            && self.generation == view.autosave_generation
    }
}

struct Conflict {
    index: usize,
    base: String,
    local: String,
}

struct Merge {
    lines: Vec<ExportedCaption>,
    conflicts: Vec<Conflict>,
    keep_local_order: bool,
}

impl Merge {
    fn choose(&mut self, incoming: bool) {
        if let Some(conflict) = self.conflicts.pop() && !incoming {
            self.lines[conflict.index].caption = conflict.local;
        }
    }
}

fn merge_export(
    original: &[ExportedCaption],
    current: &[ExportedCaption],
    external: &[ExportedCaption],
) -> Result<Merge, String> {
    let ids = |lines: &[ExportedCaption]| lines.iter().map(|l| l.id).collect::<Vec<_>>();
    let base = ids(original);
    let order = ids(current);
    let keep_local_order = order != base && ids(external) == base;
    let original_ids: std::collections::HashSet<_> = original.iter().map(|line| line.id).collect();
    if original_ids.len() != original.len() {
        return Err("基準台本に重複IDがあります".into());
    }
    let current_ids: std::collections::HashSet<_> = current.iter().map(|line| line.id).collect();
    if current_ids.len() != current.len() {
        return Err("ローカル台本に重複IDがあります".into());
    }
    let original: HashMap<_, _> = original.iter().map(|line| (line.id, line)).collect();
    let local_order = current;
    let current: HashMap<_, _> = current.iter().map(|line| (line.id, line)).collect();
    let external_ids: std::collections::HashSet<_> = external.iter().map(|line| line.id).collect();
    if external_ids.len() != external.len() {
        return Err("外部台本に重複IDがあります".into());
    }
    let mut merged = Vec::new();
    let mut conflicts = Vec::new();
    for line in external {
        let Some(base) = original.get(&line.id) else {
            if current.contains_key(&line.id) {
                return Err(format!("基準外のID {} がローカルと競合しています", line.id));
            }
            merged.push(line.clone());
            continue;
        };
        let local = current
            .get(&line.id)
            .ok_or_else(|| format!("字幕ID {} はローカルで削除されています", line.id))?;
        let caption = if local.caption == base.caption {
            line.caption.clone()
        } else if line.caption == base.caption || line.caption == local.caption {
            local.caption.clone()
        } else {
            conflicts.push(Conflict {
                index: merged.len(),
                base: base.caption.clone(),
                local: local.caption.clone(),
            });
            line.caption.clone()
        };
        merged.push(ExportedCaption {
            id: line.id,
            caption,
        });
    }
    if original.keys().any(|id| !external_ids.contains(id) && current.contains_key(id)) {
        return Err("外部台本で字幕を削除できません。削除はローカルで行ってください".into());
    }
    for line in local_order {
        if !original.contains_key(&line.id) {
            if external_ids.contains(&line.id) {
                return Err(format!("追加ID {} が競合しています", line.id));
            }
            merged.push(line.clone());
        }
    }
    if order != base && !keep_local_order && ids(&merged) != order {
        return Err("台本の順番または追加行が競合しています".into());
    }
    conflicts.reverse();
    Ok(Merge { lines: merged, conflicts, keep_local_order })
}

fn captions(project: &Project) -> Vec<ExportedCaption> {
    let mut clips: Vec<_> = project
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| c.is_caption())
        .collect();
    clips.sort_by_key(|c| c.start_frame);
    clips
        .into_iter()
        .map(|c| ExportedCaption {
            id: c.id,
            caption: c.name.clone(),
        })
        .collect()
}

fn import_edit(project: &Project, current: &[ExportedCaption], merge: Merge) -> Result<EditCommand, String> {
    if !merge.conflicts.is_empty() {
        return Err("字幕の競合を解決してください".into());
    }
    let mut merged = merge.lines;
    if merge.keep_local_order {
        let positions: HashMap<_, _> = current.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
        merged.sort_by_key(|c| positions[&c.id]);
    }
    let clips: HashMap<_, _> = project
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(move |c| (c.id, (t.id, c))))
        .collect();
    let mut insert = Vec::new();
    let mut remove = Vec::new();
    let mut moves = HashMap::new();
    let reordered = merged.iter().map(|c| c.id).ne(current.iter().map(|c| c.id));
    let mut frame = current
        .first()
        .map_or(0, |line| clips[&line.id].1.start_frame);
    for (i, line) in merged.into_iter().enumerate() {
        if line.caption.trim().is_empty() {
            return Err("空の字幕は追加できません".into());
        }
        if let Some(&(track, c)) = clips.get(&line.id) {
            if !c.is_caption() {
                return Err("字幕以外とIDが重複しています".into());
            }
            let start = if reordered { frame } else { c.start_frame };
            if start != c.start_frame || line.caption != c.name {
                if c.preview_locked {
                    return Err("ロック中の字幕があります".into());
                }
                if start != c.start_frame
                    && let Some(group) = c.group_id
                {
                    for (_, other) in clips
                        .values()
                        .filter(|(_, x)| x.group_id == Some(group) && x.id != c.id)
                    {
                        if other.preview_locked
                            || other.is_caption()
                            || other.start_frame != c.start_frame
                            || other.duration_frames != c.duration_frames
                        {
                            return Err("複合グループを並べ替えられません".into());
                        }
                        moves.insert(other.id, start);
                    }
                }
                let mut edited = c.clone();
                if line.caption != c.name {
                    edited.decorations = crate::document::remap_decorations(&c.name, &line.caption, &c.decorations);
                    crate::caption_layout::refit_dialogue(&mut edited, &line.caption, project.width, project.height);
                    edited.name = line.caption;
                }
                if start != c.start_frame {
                    edited.validate_move(start)?;
                    edited.move_to(start);
                }
                remove.push((track, c.id));
                insert.push((track, edited));
            }
            frame = start
                .checked_add(c.duration_frames)
                .ok_or("尺が長すぎます")?;
        } else {
            let track = project
                .tracks
                .iter()
                .find(|t| {
                    matches!(t.kind, TrackKind::Text) || t.clips.iter().any(|c| c.is_caption())
                })
                .ok_or("字幕レイヤーがありません")?;
            let duration =
                (2 * u64::from(project.frame_rate_num)).div_ceil(u64::from(project.frame_rate_den));
            insert.push((
                track.id,
                document::clip(line.id, line.caption, frame, duration, ClipKind::Text),
            ));
            frame = frame.checked_add(duration).ok_or("尺が長すぎます")?;
        }
        if reordered && let Some((l, r)) = current.get(i).zip(current.get(i + 1)) {
            let left = clips[&l.id].1;
            let gap = clips[&r.id]
                .1
                .start_frame
                .checked_sub(left.start_frame + left.duration_frames)
                .ok_or("重複字幕は並べ替えできません")?;
            frame = frame.checked_add(gap).ok_or("尺が長すぎます")?;
        }
    }
    if insert.is_empty() {
        return Err("変更はありません".into());
    }
    if remove.is_empty() {
        return Ok(EditCommand::AddClips { clips: insert });
    }
    Ok(EditCommand::ReplaceClips { remove, insert, moves })
}

fn apply(view: &mut Gallery, result: Result<EditCommand, String>, cx: &mut Context<Gallery>) {
    match result.and_then(|cmd| view.history.execute(&mut view.project, cmd)) {
        Ok(()) => {
            schedule_autosave(view, cx);
            if let Some(list) = &mut view.script_list {
                list.rows = rows(&view.project).into();
                list.review = None;
            }
        }
        Err(e) => report_project_error(view, "字幕を更新できませんでした", e),
    }
    cx.notify();
}

fn resolve(view: &mut Gallery, id: u64, incoming: bool, cx: &mut Context<Gallery>) {
    let Some(list) = &mut view.script_list else { return };
    let Some((_, merge)) = &mut list.pending else { return };
    if merge.conflicts.last().is_none_or(|c| merge.lines[c.index].id != id) {
        return;
    }
    merge.choose(incoming);
    let Some((target, merge)) = list.pending.take() else { return };
    if !target.matches(view) {
        view.status = "編集内容が変わりました。台本を再度読み込んでください";
        cx.notify();
        return;
    }
    finish_import(view, target, merge, cx);
}

fn finish_import(view: &mut Gallery, target: ImportTarget, merge: Merge, cx: &mut Context<Gallery>) {
    if merge.conflicts.is_empty() {
        if captions(&view.project) != target.local {
            view.status = "字幕が変わりました。台本を再度読み込んでください";
            cx.notify();
            return;
        }
        if merge.lines == target.local {
            view.status = "字幕に変更はありません";
            cx.notify();
            return;
        }
        let edit = import_edit(&view.project, &target.local, merge);
        apply(view, edit, cx);
    } else if let Some(list) = &mut view.script_list {
        list.pending = Some((target, merge));
        cx.notify();
    }
}

fn import_file(view: &mut Gallery, target: ImportTarget, file: Result<DialogueFile, String>, cx: &mut Context<Gallery>) {
    match file.and_then(|file| merge_export(&file.original, &target.local, &file.captions)) {
        Ok(merge) => finish_import(view, target, merge, cx),
        Err(error) => apply(view, Err(error), cx),
    }
}

fn sync(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>, export: bool) {
    let receiver = if export {
        cx.prompt_for_new_path(std::path::Path::new("."), Some("dialogue.json"))
    } else {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("JSON台本を読み込む".into()),
        });
        let Some(list) = &view.script_list else { return };
        let rows = Rc::downgrade(&list.rows);
        let target = ImportTarget::capture(view);
        cx.spawn_in(window, async move |this, cx| {
            let result = match receiver.await {
                Ok(Ok(Some(mut paths))) => {
                    let Some(path) = paths.pop() else { return };
                    cx.background_executor()
                        .spawn(async move {
                            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
                            serde_json::from_slice::<DialogueFile>(&bytes)
                                .map_err(|e| e.to_string())
                        })
                        .await
                }
                Ok(Ok(None)) => return,
                Ok(Err(e)) => Err(e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let _ = this.update_in(cx, |view, _, cx| {
                if view.script_list.as_ref().is_none_or(|list| {
                    list.pending.is_some() || !rows.ptr_eq(&Rc::downgrade(&list.rows))
                }) {
                    return;
                }
                if !target.matches(view) {
                    view.status = "編集内容が変わりました。台本を再度読み込んでください";
                    cx.notify();
                    return;
                }
                import_file(view, target, result, cx);
            });
        })
        .detach();
        return;
    };
    let current = captions(&view.project);
    let key = view.project_key.clone();
    cx.spawn_in(window, async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(path))) => {
                cx.background_executor()
                    .spawn(async move {
                        std::fs::write(
                            path,
                            serde_json::to_vec_pretty(&DialogueFile {
                                original: current.clone(),
                                captions: current,
                            })
                            .map_err(|e| e.to_string())?,
                        )
                        .map_err(|e| e.to_string())
                    })
                    .await
            }
            Ok(Ok(None)) => return,
            Ok(Err(error)) => Err(error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        let _ = this.update_in(cx, |view, _, cx| {
            if view.project_key != key {
                return;
            }
            match result {
                Ok(()) => view.status = "セリフをJSONに書き出しました",
                Err(error) => report_project_error(view, "JSON書き出しに失敗しました", error),
            }
            cx.notify();
        });
    })
    .detach();
}

fn reorder(view: &mut Gallery, index: usize, down: bool, cx: &mut Context<Gallery>) {
    let Some(list) = view.script_list.as_ref() else {
        return;
    };
    let other = if down {
        index + 1
    } else {
        index.checked_sub(1).unwrap_or(usize::MAX)
    };
    let Some((first, second)) = list.rows.get(index).zip(list.rows.get(other)) else {
        return;
    };
    let (left, right) = if first.frame < second.frame {
        (first, second)
    } else {
        (second, first)
    };
    if !left.editable || !right.editable || right.frame < left.frame.saturating_add(left.duration) {
        return;
    }
    let pair = |id| {
        let caption = view
            .project
            .tracks
            .iter()
            .flat_map(|track| &track.clips)
            .find(|clip| clip.id == id)?;
        let Some(group) = caption.group_id else {
            return (!caption.preview_locked).then(|| vec![caption]);
        };
        let members: Vec<_> = view
            .project
            .tracks
            .iter()
            .flat_map(|track| &track.clips)
            .filter(|clip| clip.group_id == Some(group))
            .collect();
        if members.len() != 2
            || members.iter().filter(|clip| clip.is_caption()).count() != 1
            || members.iter().filter(|clip| clip.voice.is_some()).count() != 1
            || members.iter().any(|clip| {
                clip.preview_locked
                    || clip.start_frame != caption.start_frame
                    || clip.duration_frames != caption.duration_frames
            })
        {
            return None;
        }
        Some(members)
    };
    let (Some(a), Some(b)) = (pair(left.id), pair(right.id)) else {
        view.status = "ロック中または複合グループのため並べ替えられません";
        cx.notify();
        return;
    };
    if a.iter().any(|x| b.iter().any(|y| x.id == y.id)) {
        return;
    }
    let gap = right.frame - left.frame - left.duration;
    let Some(a_start) = left
        .frame
        .checked_add(right.duration)
        .and_then(|f| f.checked_add(gap))
    else {
        return;
    };
    let mut moves = HashMap::new();
    for clip in b {
        moves.insert(clip.id, left.frame);
    }
    for clip in a {
        moves.insert(clip.id, a_start);
    }
    if let Err(error) = view.history.execute(
        &mut view.project,
        EditCommand::MoveClips {
            moves: moves.into_iter().collect(),
        },
    ) {
        report_project_error(view, "セリフを並べ替えられませんでした", error);
    } else {
        schedule_autosave(view, cx);
        if let Some(list) = view.script_list.as_mut() {
            list.rows = rows(&view.project).into();
        }
    }
    cx.notify();
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let focus = cx.focus_handle();
    window.focus(&focus);
    view.script_list = Some(List {
        focus,
        rows: rows(&view.project).into(),
        review: None,
        pending: None,
    });
    cx.notify();
}

pub(super) fn dialog(list: &List, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let panel = div()
        .size_full()
        .flex()
        .flex_col()
        .bg(palette.surface)
        .p(px(10.))
        .gap(px(8.))
        .text_size(px(12.))
        .id("script-list")
        .track_focus(&list.focus)
        .tab_group()
        .child(controls::pane_header("セリフ・字幕一覧", palette.theme()));
    if let Some((_, merge)) = &list.pending && let Some(conflict) = merge.conflicts.last() {
        let line = &merge.lines[conflict.index];
        let id = line.id;
        return panel
            .child(format!("字幕 ID {} の変更が競合しています（残り{}件）", line.id, merge.conflicts.len()))
            .child(div().id("caption-versions").flex_1().min_h_0().overflow_y_scroll()
                .child(div().text_color(palette.muted).child(format!("書き出し時：{}", conflict.base)))
                .child(div().child(format!("ローカル：{}", conflict.local)))
                .child(div().child(format!("外部：{}", line.caption))))
            .child("すべて選ぶと台本の変更をまとめて反映します。")
            .child(div().flex().gap(px(6.))
                .child(file_button("ローカルを残す", "keep-local", palette,
                    cx.listener(move |view, _, _, cx| resolve(view, id, false, cx))))
                .child(file_button("外部を使う", "use-incoming", palette,
                    cx.listener(move |view, _, _, cx| resolve(view, id, true, cx))))
                .child(file_button("読み込みを中止", "cancel-merge", palette,
                    cx.listener(|view, _, _, cx| {
                        if let Some(list) = &mut view.script_list {
                            list.pending = None;
                            cx.notify();
                        }
                    }))));
    }
    let rows = list.rows.clone();
    let count = rows.len();
    let items = gpui::uniform_list(
        "script-lines",
        count,
        cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
            range
                .map(|i| {
                    let row = &rows[i];
                    let id = row.id;
                    let action = |edit| {
                        move |view: &mut Gallery,
                              _: &gpui::ClickEvent,
                              window: &mut Window,
                              cx: &mut Context<Gallery>| {
                            view.script_list = None;
                            reveal_search_hit(view, id, window, cx);
                            if edit && view.selected_clip == Some(id) {
                                focus_item_text_edit(view, window, cx);
                            }
                            cx.notify();
                        }
                    };
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(34.))
                        .border_b_1()
                        .border_color(palette.border)
                        .child(
                            div()
                                .w(px(100.))
                                .child(format!("{} / {}f", row.frame, row.duration)),
                        )
                        .child(div().w(px(100.)).truncate().child(row.speaker.clone()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(row.caption.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(palette.muted)
                                .child(row.reading.clone()),
                        )
                        .child(
                            div()
                                .id(("script-line", i))
                                .child(file_button(format!("{:?}", row.stage), "review", palette, cx.listener(move |view, _, window, cx| review(view, id, window, cx))))
                                .child(file_button(
                                    "移動",
                                    "jump-line",
                                    palette,
                                    cx.listener(action(false)),
                                ))
                                .when(row.editable, |line| {
                                    line.child(file_button(
                                        "↑",
                                        "script-up",
                                        palette,
                                        cx.listener(move |view, _, _, cx| {
                                            reorder(view, i, false, cx)
                                        }),
                                    ))
                                    .child(file_button(
                                        "↓",
                                        "script-down",
                                        palette,
                                        cx.listener(move |view, _, _, cx| {
                                            reorder(view, i, true, cx)
                                        }),
                                    ))
                                    .child(file_button(
                                        "編集",
                                        "edit-line",
                                        palette,
                                        cx.listener(action(true)),
                                    ))
                                    .child(file_button(
                                        "分割",
                                        "split-caption",
                                        palette,
                                        cx.listener(move |view, _, _, cx| {
                                            apply(
                                                view,
                                                caption_split(
                                                    &view.project,
                                                    id,
                                                    view.project.current_frame,
                                                )
                                                .ok_or("再生位置を字幕内に移動してください".into()),
                                                cx,
                                            );
                                        }),
                                    ))
                                    .child(file_button(
                                        "結合",
                                        "join-caption",
                                        palette,
                                        cx.listener(move |view, _, _, cx| {
                                            apply(view, join(&view.project, id), cx);
                                        }),
                                    ))
                                })
                                .flex()
                                .w(px(404.))
                                .flex_shrink_0(),
                        )
                })
                .collect()
        }),
    )
    .w_full()
    .flex_1()
    .min_h_0();
    panel
        .when_some(list.review.as_ref(), |panel, edit| {
            panel.child(div().flex().items_center().gap(px(4.))
                .child(format!("ID {}", edit.id))
                .child(file_button(format!("{:?}",edit.stage), "stage", palette, cx.listener(|view,_,_,cx| {
                    if let Some(edit) = view.script_list.as_mut().and_then(|l| l.review.as_mut()) {
                        use Stage::*;
                        edit.stage = match edit.stage { 下書き => 要確認, 要確認 => 素材待ち, 素材待ち => 完了, 完了 => 下書き };
                        cx.notify();
                    }
                })))
                .child(div().flex_1().child(edit.source.clone()))
                .child(div().flex_1().child(edit.memo.clone()))
                .child(file_button("保存", "save-review", palette, cx.listener(|view,_,_,cx| save_review(view,cx)))))
        })
        .child(
            div()
                .flex()
                .gap(px(6.))
                .child(file_button(
                    "JSON書き出し",
                    "dialogue-export",
                    palette,
                    cx.listener(|view, _, window, cx| sync(view, window, cx, true)),
                ))
                .child(file_button(
                    "JSON読み込み",
                    "dialogue-import",
                    palette,
                    cx.listener(|view, _, window, cx| sync(view, window, cx, false)),
                ))
                .child(file_button(
                    "JSON貼り付け", "dialogue-paste", palette,
                    cx.listener(|view, _, _, cx| {
                        let file = cx.read_from_clipboard().and_then(|item| item.text())
                            .ok_or_else(|| "クリップボードに台本がありません".to_owned())
                            .and_then(|text| serde_json::from_str(&text).map_err(|e| format!("台本JSON: {e}")));
                        import_file(view, ImportTarget::capture(view), file, cx);
                    }),
                )),
        )
        .child(
            div()
                .flex()
                .gap(px(6.))
                .text_color(palette.muted)
                .child(div().w(px(100.)).child("開始 / 尺 (f)"))
                .child(div().w(px(100.)).child("話者"))
                .child(div().flex_1().child("字幕"))
                .child(div().flex_1().child("読み"))
                .child(
                    div()
                        .w(px(404.))
                        .flex_shrink_0()
                        .child(format!("全{count}件")),
                ),
        )
        .when(count == 0, |panel| {
            panel.child("このシーンには字幕がありません。")
        })
        .child(items)
}

pub(super) fn anchor_row(clip: &Clip, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
    use document::CaptionAnchor::*;
    let (label, next) = match clip.caption_anchor {
        None => ("既定", Some(Start)),
        Some(Start) => ("先頭基準", Some(End)),
        Some(End) => ("末尾基準", Some(Ratio)),
        Some(Ratio) => ("区間に比例", None),
    };
    inspector_row()
        .child(
            div()
                .w(px(INSPECTOR_LABEL_WIDTH))
                .text_right()
                .child("尺変更時のキー"),
        )
        .child(div().w(px(12.)))
        .child(file_button(
            label,
            "caption-anchor",
            palette,
            cx.listener(move |view, _, _, cx| {
                let Some((track, clip)) = selected_clip_in_project(view) else {
                    return;
                };
                let mut updated = clip.clone();
                updated.caption_anchor = next;
                let edit = EditCommand::ReplaceClips {
                    remove: vec![(track, clip.id)],
                    insert: vec![(track, updated)],
                    moves: Default::default(),
                };
                if let Err(error) = view.history.execute(&mut view.project, edit) {
                    report_project_error(view, "追従方法を変更できませんでした", error);
                } else {
                    schedule_autosave(view, cx);
                }
                cx.notify();
            }),
        ))
}

pub(super) fn bounce(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some((_, base)) = selected_clip_in_project(view) else {
        return;
    };
    match portrait_timeline::speech_bounce(&view.project, base)
        .and_then(|command| view.history.execute(&mut view.project, command))
    {
        Ok(()) => {
            schedule_autosave(view, cx);
            view.status = "発話に合わせて位置 Y のキーを追加しました";
        }
        Err(error) => report_project_error(view, "バウンスを追加できませんでした", error),
    }
    cx.notify();
}

#[test]
fn script_keeps_identical_captions_distinct_and_in_time_order() {
    let mut project = Project::sample();
    project.tracks.truncate(1);
    project.tracks[0].clips = vec![
        document::clip(1, "同文", 90, 30, ClipKind::Text),
        document::clip(2, "同文", 0, 90, ClipKind::Text),
        document::clip(3, "画像", 0, 5, ClipKind::Image),
    ];
    assert_eq!(
        rows(&project)
            .iter()
            .map(|r| (r.id, r.duration))
            .collect::<Vec<_>>(),
        [(2, 90), (1, 30)]
    );
}
#[test]
fn external_caption_merge_preserves_local_edits_and_rejects_delete_conflicts() {
    let base = vec![ExportedCaption {
        id: 1,
        caption: "base".into(),
    }];
    let local = vec![ExportedCaption {
        id: 1,
        caption: "local".into(),
    }];
    let external = vec![
        ExportedCaption {
            id: 1,
            caption: "base".into(),
        },
        ExportedCaption {
            id: 2,
            caption: "new".into(),
        },
    ];
    assert_eq!(
        merge_export(&base, &local, &external).unwrap().lines[0].caption,
        "local"
    );
    assert!(merge_export(&base, &local, &[]).is_err());
}
#[test]
fn mixed_conflict_choices_and_automatic_changes_undo_together() {
    let mut project = Project::sample();
    project.tracks.truncate(1);
    project.tracks[0].clips = vec![
        document::clip(1, "local", 0, 20, ClipKind::Text),
        document::clip(2, "local", 20, 20, ClipKind::Text),
        document::clip(3, "base", 40, 20, ClipKind::Text),
    ];
    let local = captions(&project);
    let lines = |text: &str| (1..=3).map(|id| ExportedCaption {
        id, caption: text.into(),
    }).collect::<Vec<_>>();
    let mut merge = merge_export(&lines("base"), &local, &lines("external")).unwrap();
    assert_eq!(merge.conflicts.len(), 2);
    merge.choose(false);
    merge.choose(true);
    let edit = import_edit(&project, &local, merge).unwrap();
    let mut history = document::History::default();
    history.execute(&mut project, edit).unwrap();
    let mut expected = lines("external");
    expected[0] = local[0].clone();
    assert_eq!(captions(&project), expected);
    history.undo(&mut project).unwrap();
    assert_eq!(captions(&project), local);
}

#[test]
fn caption_split_is_limited_to_caption_interior_and_keeps_audio_untouched() {
    let mut project = Project::sample();
    let base = vec![ExportedCaption { id: 1, caption: "base".into() }];
    assert!(merge_export(&base, &[ExportedCaption { id: 9, caption: "local".into() }],
        &[ExportedCaption { id: 9, caption: "foreign".into() }]).is_err());
    assert!(merge_export(&[ExportedCaption { id: 1, caption: "x".into() },
        ExportedCaption { id: 1, caption: "y".into() }], &[], &[]).is_err());
    assert!(merge_export(&[], &[], &[ExportedCaption { id: 1, caption: "x".into() },
        ExportedCaption { id: 1, caption: "y".into() }]).is_err());
    project.tracks.truncate(1);
    project.tracks[0].clips = vec![document::clip(1, "caption", 0, 20, ClipKind::Text)];
    assert!(caption_split(&project, 1, 10).is_some());
    assert!(caption_split(&project, 1, 0).is_none());
    assert_eq!(project.tracks[0].clips[0].duration_frames, 20);
    let split = caption_split(&project, 1, 10).unwrap();
    project.execute(split).unwrap();
    project.tracks[0].clips[1].position_x = 50.;
    assert!(join(&project, 1).is_err());
    project.tracks[0].clips[1].position_x = project.tracks[0].clips[0].position_x;
    project.execute(join(&project, 1).unwrap()).unwrap();
    assert_eq!(project.tracks[0].clips[0].duration_frames, 20);
    let original = captions(&project);
    let mut changed = original.clone();
    changed[0].caption = "text\nchanged".into();
    changed.insert(
        0,
        ExportedCaption {
            id: 3,
            caption: "new".into(),
        },
    );
    let merge = merge_export(&original, &original, &changed).unwrap();
    let edit = import_edit(&project, &original, merge).unwrap();
    project.execute(edit).unwrap();
    assert_eq!(
        captions(&project)
            .iter()
            .map(|c| c.caption.as_str())
            .collect::<Vec<_>>(),
        ["new", "text\nchanged"]
    );
}
