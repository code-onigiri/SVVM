use super::{Gallery, file_button, schedule_autosave, selected_clip_in_project, toggle_playback};
use crate::{document::EditCommand, relink};
use dynamic_aero2_for_gpui::{Palette, controls};
use gpui::{Context, FocusHandle, IntoElement, PathPromptOptions, Window, div, prelude::*, px, rgba};
use std::{collections::BTreeSet, path::Path};

struct Row {
    asset: relink::Asset,
    scenes: String,
    changes: Vec<(usize, crate::document::MediaTarget, String)>,
}

pub(super) struct Edit {
    pub(super) focus: FocusHandle,
    pub(super) busy: bool,
    generation: u64,
    rows: Vec<Row>,
    error: Option<String>,
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    show(view, None, window, cx);
}

pub(super) fn open_selected(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if let Some(path) = selected_clip_in_project(view).and_then(|(_, clip)| clip.source.clone()) {
        show(view, Some(path), window, cx);
    }
}


pub(super) fn replace_clip_source(view: &mut Gallery, clip_id: u64, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("library")) { return; }
    let Some(asset) = selected_clip_in_project(view)
        .filter(|(_, clip)| clip.id == clip_id)
        .and_then(|(_, clip)| relink::Asset::for_active_clip(clip)) else { return };
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true, directories: false, multiple: false, prompt: Some("このアイテムの素材を選択".into()),
    });
    cx.spawn(async move |this, cx| {
        let replacement = match receiver.await {
            Ok(Ok(Some(mut paths))) => {
                let Some(path) = paths.pop() else { return };
                cx.background_executor().spawn(async move {
                    let mut changes = asset.prepare(&path)?;
                    changes.retain(|(_, _, source)| *source != asset.path);
                    Ok(changes)
                }).await
            }
            Ok(Err(error)) => Err(error.to_string()),
            _ => return,
        };
        let _ = this.update(cx, |view, cx| {
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation {
                return;
            }
            match replacement {
                Ok(changes) if changes.is_empty() => return,
                Ok(changes) => match view.history.execute(&mut view.project, EditCommand::ReplaceMediaSources { changes }) {
                    Ok(()) => {
                        view.status = "アイテムの素材を差し替えました";
                        schedule_autosave(view, cx);
                        super::restart_playback_from_cursor(view, cx);
                    }
                    Err(error) => super::report_project_error(view, "素材を差し替えられませんでした", error),
                },
                Err(error) => super::report_project_error(view, "素材を差し替えられませんでした", error),
            }
            cx.notify();
        });
    }).detach();
}
fn show(view: &mut Gallery, selected: Option<String>, window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("library")) { return; }
    if view.is_playing { toggle_playback(view, cx); }
    let focus = cx.focus_handle();
    let mut rows: Vec<_> = relink::assets(&view.project).into_iter()
        .filter(|asset| selected.as_ref().is_none_or(|path| *path == asset.path))
        .map(|asset| {
            let slots: BTreeSet<_> = asset.slots().collect();
            let scenes = slots.into_iter().filter_map(|slot| {
                let logical = if slot == 0 { view.active_scene_index }
                    else if slot == view.active_scene_index { 0 }
                    else { slot };
                view.project.scene(logical).map(|scene| scene.title.as_str())
            }).collect::<Vec<_>>().join("、");
            Row { asset, scenes, changes: Vec::new() }
        }).collect();
    let missing_only = selected.is_none();
    view.relink_edit = Some(Edit { focus: focus.clone(), busy: missing_only, generation: view.autosave_generation,
        rows: if missing_only { Vec::new() } else { std::mem::take(&mut rows) }, error: None });
    view.editing = None;
    view.dialogue_menu_open = false;
    window.focus(&focus);
    cx.notify();
    if missing_only {
        cx.spawn_in(window, async move |this, cx| {
            let rows = cx.background_executor().spawn(async move {
                rows.retain(|row| !Path::new(&row.asset.path).is_file());
                rows
            }).await;
            let _ = this.update_in(cx, |view, _, cx| {
                let Some(edit) = view.relink_edit.as_mut().filter(|edit| edit.focus == focus) else { return };
                edit.rows = rows;
                edit.busy = false;
                cx.notify();
            });
        }).detach();
    }
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if view.relink_edit.as_ref().is_some_and(|edit| edit.busy) { return; }
    view.relink_edit = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn choose(view: &mut Gallery, index: usize, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.relink_edit.as_mut().filter(|edit| !edit.busy) else { return };
    let asset = edit.rows[index].asset.clone();
    let focus = edit.focus.clone();
    edit.busy = true;
    edit.error = None;
    window.focus(&focus);
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true, directories: false, multiple: false, prompt: Some("代替素材を選択".into()),
    });
    cx.notify();
    cx.spawn_in(window, async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut paths))) => match paths.pop() {
                Some(path) => cx.background_executor().spawn(async move { asset.prepare(&path) }).await.map(Some),
                None => Ok(None),
            },
            Ok(Ok(None)) => Ok(None),
            Ok(Err(error)) => Err(error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        let _ = this.update_in(cx, |view, window, cx| {
            let Some(edit) = view.relink_edit.as_mut().filter(|edit| edit.focus == focus) else { return };
            edit.busy = false;
            let row = &mut edit.rows[index];
            match result {
                Ok(Some(changes)) => {
                    row.changes = changes;
                    if row.changes.first().is_some_and(|(_, _, source)| *source == row.asset.path) {
                        row.changes.clear();
                        edit.error = Some("同じパスのため変更はありません。".into());
                    }
                }
                Ok(None) => (),
                Err(error) => edit.error = Some(format!("{} の代替素材を使用できません: {error}", row.asset.path)),
            }
            window.focus(&focus);
            cx.notify();
        });
    }).detach();
}

fn apply(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.relink_edit.as_mut().filter(|edit| !edit.busy) else { return };
    if edit.generation != view.autosave_generation {
        edit.error = Some("プロジェクトが変更されました。画面を開き直してください。".into());
        cx.notify();
        return;
    }
    let changes: Vec<_> = edit.rows.iter_mut().flat_map(|row| std::mem::take(&mut row.changes)).collect();
    if changes.is_empty() { return; }
    match view.history.execute(&mut view.project, EditCommand::ReplaceMediaSources { changes }) {
        Ok(()) => {
            view.relink_edit = None;
            window.focus(&view.focus_handle);
            schedule_autosave(view, cx);
            view.status = "素材を再リンクしました";
        }
        Err(error) => edit.error = Some(format!("素材を再リンクできませんでした: {error}")),
    }
    cx.notify();
}

pub(super) fn dialog(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let pending = edit.rows.iter().any(|row| !row.changes.is_empty());
    let rows = div().id("relink-rows").flex().flex_col().gap(px(9.)).max_h(px(420.)).overflow_y_scroll()
        .children(edit.rows.iter().enumerate().map(|(index, row)| {
            div().id(("relink-source", index)).flex().items_start().gap(px(8.)).flex_shrink_0()
                .child(file_button("選択…", "relink-asset", palette, cx.listener(move |view, _, window, cx| choose(view, index, window, cx))))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
                    .child(div().truncate().child(row.asset.path.clone()))
                    .child(div().truncate().text_color(palette.muted).child(format!("{} クリップ：{}", row.asset.count(), row.scenes)))
                    .children(row.changes.first().map(|(_, _, source)| div().truncate().child(format!("→ {source}")))))
        }));
    let footer = div().flex().justify_end().gap(px(6.)).px(px(12.)).pb(px(12.))
        .child(file_button("キャンセル", "cancel-relink", palette, cx.listener(|view, _, window, cx| cancel(view, window, cx))))
        .when(pending, |footer| footer.child(file_button("適用", "apply-relink", palette, cx.listener(|view, _, window, cx| apply(view, window, cx)))))
        .when(!pending, |footer| footer.child(controls::button_with_state("apply-relink", "適用", theme,
            controls::ButtonState { enabled: false, ..Default::default() })));
    div().absolute().inset_0().occlude().bg(rgba(0x00000050)).flex().items_center().justify_center().p(px(12.))
        .child(crate::popup::movable(div().id("relink-editor").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .w(px(650.)).max_w_full().border_1().border_color(palette.border).bg(palette.surface).shadow_sm()
            .child(controls::pane_header("素材を再リンク", theme).cursor(gpui::CursorStyle::OpenHand))
            .child(div().flex().flex_col().gap(px(8.)).p(px(12.)).text_size(px(12.))
                .child("代替ファイルを選び、適用すると全シーンの参照が更新されます。")
                .child(rows)
                .when(edit.rows.is_empty() && !edit.busy, |body| body.child("欠落素材はありません。"))
                .children(edit.error.as_ref().map(|error| div().text_color(palette.foreground).child(error.clone())))
                .when(edit.busy, |body| body.child(div().text_color(palette.muted).child("処理中…"))))
            .child(footer)))
        .when(edit.busy, |overlay| overlay.child(div().absolute().inset_0().occlude()))
}
