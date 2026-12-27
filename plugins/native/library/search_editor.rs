use super::{Gallery, file_button, reveal_search_hit, schedule_autosave};
use crate::{document::EditCommand, item_search::{Field, Match, Query}};
use dynamic_aero2_for_gpui::{Palette, controls, text_input::{TextInput, TextInputEvent}};
use gpui::{App, Context, Entity, FocusHandle, Focusable, IntoElement, Subscription, Window, div, prelude::*, px, rgba};

pub(super) struct Edit {
    pub(super) focus: FocusHandle,
    query: Entity<TextInput>,
    replacement: Entity<TextInput>,
    _subscriptions: Vec<Subscription>,
    replace: bool,
    case_sensitive: bool,
    regex: bool,
    fields: Vec<Field>,
    matches: Vec<Match>,
    selected: Option<usize>,
    error: Option<String>,
    searched: Option<(String, Query)>,
    scene: String,
    generation: Option<gpui::Task<()>>,
    progress: (usize, usize),
}

impl Edit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.query.read(cx).is_composing() || self.replacement.read(cx).is_composing()
    }

    fn clear_results(&mut self) {
        self.searched = None;
        self.matches.clear();
        self.selected = None;
        self.error = None;
    }
}

pub(super) fn open(view: &mut Gallery, replace: bool, window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("library")) { return; }
    let theme = view.theme;
    let query = cx.new(|cx| TextInput::new(String::new(), theme, cx));
    let replacement = cx.new(|cx| TextInput::new(String::new(), theme, cx));
    let subscriptions = [query.clone(), replacement.clone()].into_iter().map(|input| {
        cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
            TextInputEvent::Submit => search(view, cx),
            TextInputEvent::Cancel => cancel(view, window, cx),
        })
    }).collect();
    let focus = cx.focus_handle();
    let query_focus = query.read(cx).focus_handle(cx);
    let scene = view.project.scene(view.active_scene_index).map_or_else(String::new, |scene| scene.title.clone());
    view.search_edit = Some(Edit {
        focus, query, replacement, _subscriptions: subscriptions,
        replace, case_sensitive: false, regex: false,
        fields: if replace { vec![Field::Text, Field::Remark] } else { vec![Field::Text, Field::Remark, Field::Dialogue] },
        matches: Vec::new(), selected: None, error: None, searched: None, scene,
        generation: None, progress: (0, 0),
    });
    view.editing = None;
    view.dialogue_menu_open = false;
    window.focus(&query_focus);
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.search_edit = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn search(view: &mut Gallery, cx: &mut Context<Gallery>) {
    let Some(edit) = view.search_edit.as_mut() else { return };
    if edit.generation.is_some() || edit.is_composing(cx) { return; }
    let pattern = edit.query.read(cx).text().to_owned();
    edit.clear_results();
    match Query::new(&pattern, edit.regex, edit.case_sensitive) {
        Ok(query) => {
            edit.matches = query.find(&view.project, &edit.fields);
            edit.searched = Some((pattern, query));
        }
        Err(error) => edit.error = Some(error),
    }
    cx.notify();
}

fn toggle_case(view: &mut Gallery, cx: &mut Context<Gallery>) {
    if let Some(edit) = view.search_edit.as_mut() {
        edit.case_sensitive = !edit.case_sensitive;
        edit.clear_results();
        cx.notify();
    }
}

fn toggle_regex(view: &mut Gallery, cx: &mut Context<Gallery>) {
    if let Some(edit) = view.search_edit.as_mut() {
        edit.regex = !edit.regex;
        edit.clear_results();
        cx.notify();
    }
}

fn toggle_field(view: &mut Gallery, field: Field, cx: &mut Context<Gallery>) {
    let Some(edit) = view.search_edit.as_mut() else { return };
    if let Some(index) = edit.fields.iter().position(|selected| *selected == field) {
        edit.fields.remove(index);
    } else {
        edit.fields.push(field);
    }
    edit.clear_results();
    cx.notify();
}

fn select_hit(view: &mut Gallery, index: usize, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.search_edit.as_mut() else { return };
    if !edit.searched.as_ref().is_some_and(|(pattern, _)| pattern == edit.query.read(cx).text()) {
        search(view, cx);
        return;
    }
    let Some(hit) = edit.matches.get(index) else { return };
    let id = hit.clip_id;
    let side = hit.effect_slot().and_then(|(side, _)| side);
    edit.selected = Some(index);
    reveal_search_hit(view, id, window, cx);
    if let Some(side) = side { crate::effect_editor::select_transition_side(view, side); }
}

fn replace(view: &mut Gallery, all: bool, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = view.search_edit.as_ref() else { return };
    if edit.generation.is_some() || edit.is_composing(cx) { return; }
    let Some((pattern, query)) = &edit.searched else { return };
    if pattern != edit.query.read(cx).text() {
        search(view, cx);
        return;
    }
    let hits = if all {
        edit.matches.as_slice()
    } else {
        edit.matches.get(edit.selected.unwrap_or(0))
            .map_or(&[][..], std::slice::from_ref)
    };
    let to = edit.replacement.read(cx).text();
    let plan = match crate::item_search::voice::plan(&view.project, query, hits, to) {
        Ok(plan) => plan,
        Err(error) => return failed(view, error, cx),
    };
    if plan.requests.is_empty() {
        if plan.changes.is_empty() { return; }
        return apply(view, plan.changes, Vec::new(), cx);
    }
    let Some(path) = view.project_path.clone() else {
        return failed(view, "先にプロジェクトを保存してください。".into(), cx);
    };
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    let edit = view.search_edit.as_mut().unwrap();
    window.focus(&edit.focus);
    edit.progress = (0, plan.requests.len());
    edit.error = None;
    // Closing the dialog drops the task, along with any uncommitted WAVs.
    edit.generation = Some(cx.spawn(async move |this, cx| {
        let mut audio = Vec::with_capacity(plan.requests.len());
        for (id, request, text) in plan.requests {
            let directory = super::dialogue::generated_voice_directory(&path);
            let result = cx.background_executor().spawn(async move {
                request.synthesize(text, &directory)
            }).await;
            match result {
                Ok(prepared) => audio.push((id, prepared)),
                Err(error) => {
                    let _ = this.update(cx, |view, cx| failed(view, error, cx));
                    return;
                }
            }
            let more = this.update(cx, |view, cx| {
                if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation {
                    failed(view, "プロジェクトが変更されたため、置換を中止しました。".into(), cx);
                    return false;
                }
                let Some(edit) = view.search_edit.as_mut() else { return false };
                edit.progress.0 = audio.len();
                cx.notify();
                true
            });
            if !matches!(more, Ok(true)) { return; }
        }
        let _ = this.update(cx, |view, cx| apply(view, plan.changes, audio, cx));
    }));
    cx.notify();
}

fn failed(view: &mut Gallery, error: String, cx: &mut Context<Gallery>) {
    if let Some(edit) = &mut view.search_edit {
        edit.generation = None;
        edit.error = Some(error);
        cx.notify();
    }
}

fn apply(
    view: &mut Gallery, changes: Vec<(u64, crate::document::ItemReplacement)>,
    mut audio: Vec<(u64, crate::scenario::PreparedScenario)>, cx: &mut Context<Gallery>,
) {
    use crate::document::ItemReplacement;
    let restart = !audio.is_empty() || changes.iter().any(|(_, change)| match change {
        ItemReplacement::Effect(_, effect) => effect.is_audio(),
        ItemReplacement::Source(_) => true,
        _ => false,
    });
    let result = (|| {
        let mut commands = Vec::with_capacity(audio.len() + 1);
        // Each request saw the same highest clip ID. Reserve disjoint IDs for new mouth runs.
        let mut last_id = if audio.len() > 1 {
            view.project.tracks.iter().flat_map(|track| &track.clips).map(|clip| clip.id).max()
        } else { None };
        for (id, prepared) in &mut audio {
            if let Some(last) = &mut last_id { prepared.assign_pose_ids(last)?; }
            let mut command = prepared.retake(&view.project, *id, false)?;
            // A manually edited subtitle is not the spoken line. Keep its rich text intact.
            if let EditCommand::ReplaceClips { insert, .. } = &mut command {
                let voice = view.project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == *id).unwrap();
                let (_, caption) = crate::regenerate::editor_pair(&view.project, voice)
                    .ok_or("字幕と音声のグループを確認してください。")?;
                if caption.name != voice.voice.as_ref().unwrap().text
                    && let Some((_, next)) = insert.iter_mut().find(|(_, c)| c.id == caption.id)
                {
                    next.clone_from(caption);
                }
            }
            commands.push(command);
        }
        if !changes.is_empty() { commands.push(EditCommand::ReplaceItemFields { changes }); }
        let command = if commands.len() == 1 { commands.pop().unwrap() } else { EditCommand::Batch(commands) };
        view.history.execute(&mut view.project, command)
    })();
    if let Err(error) = result { return failed(view, error, cx); }
    if !audio.is_empty() {
        let exists = |id| view.project.tracks.iter().any(|t| t.clips.iter().any(|c| c.id == id));
        view.selected_clip = view.selected_clip.filter(|&id| exists(id));
        view.extra_clips.retain(|&id| exists(id));
    }
    for (_, prepared) in audio { prepared.keep_audio(); }
    if let Some(edit) = &mut view.search_edit { edit.generation = None; }
    if restart { super::restart_playback_from_cursor(view, cx); }
    view.status = "アイテムを置換しました（Ctrl+Z で元に戻す）";
    schedule_autosave(view, cx);
    search(view, cx);
}

pub(super) fn dialog(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let toggle = |id, label, checked, action: std::rc::Rc<super::ButtonAction>| {
        controls::check_box(id, label, checked, theme).focusable().tab_stop(true)
            .focus(|style| style.border_dashed().border_color(palette.foreground))
            .on_click(super::button_click_handler(action.clone()))
            .on_key_down(super::button_key_handler(action))
    };
    let options = [Field::Text, Field::Remark, Field::Dialogue, Field::Pronunciation, Field::Character,
        Field::Source, Field::Shape, Field::VisualEffect, Field::AudioEffect];
    let results = div().id("search-results").flex().flex_col().gap(px(5.)).max_h(px(300.)).overflow_y_scroll()
        .children(edit.matches.iter().enumerate().map(|(index, hit)| {
            let selected = edit.selected == Some(index);
            let activate: std::rc::Rc<super::ButtonAction> =
                std::rc::Rc::new(cx.listener(move |view, _, window, cx| select_hit(view, index, window, cx)));
            div().id(("search-hit", index)).flex().items_start().gap(px(8.)).p(px(5.)).flex_shrink_0()
                .border_1().border_color(if selected { palette.foreground } else { palette.border })
                .focusable().tab_stop(true).focus(|style| style.border_dashed().border_color(palette.foreground))
                .on_click(super::button_click_handler(activate.clone()))
                .on_key_down(super::button_key_handler(activate))
                .child(div().w(px(167.)).flex_shrink_0().text_color(palette.muted)
                    .child(match hit.effect_slot() {
                        Some((side, slot)) => {
                            let label = match side {
                                Some(crate::document::TransitionSide::Before) => "切替前",
                                Some(crate::document::TransitionSide::After) => "切替後",
                                None if hit.is_face() => "表情エフェクト",
                                None if hit.field == Field::AudioEffect => "音声エフェクト",
                                None => "映像エフェクト",
                            };
                            format!("{label} #{slot} · {}f", hit.frame)
                        }
                        None if hit.is_face() => format!("表情画像 · {}f", hit.frame),
                        None => format!("{} · {}f", hit.field.label(), hit.frame),
                    }))
                .child(div().min_w_0().truncate().child(hit.value.clone()))
        }));
    let footer = div().flex().justify_end().gap(px(6.))
        .child(file_button("閉じる", "cancel-search-edit", palette, cx.listener(|view, _, window, cx| cancel(view, window, cx))))
        .when(edit.replace, |footer| footer
            .child(file_button("選択を置換", "replace-selected", palette, cx.listener(|view, _, window, cx| replace(view, false, window, cx))))
            .child(file_button("すべて置換", "replace-all", palette, cx.listener(|view, _, window, cx| replace(view, true, window, cx)))))
        .child(file_button("検索", "run-search", palette, cx.listener(|view, _, _, cx| search(view, cx))));
    div().absolute().inset_0().occlude().bg(rgba(0x00000050)).flex().items_center().justify_center().p(px(12.))
        .child(crate::popup::movable(div().id("search-editor").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .w(px(650.)).max_w_full().border_1().border_color(palette.border).bg(palette.surface).shadow_sm()
            .child(controls::pane_header(if edit.replace { "検索と置換" } else { "検索" }, theme).cursor(gpui::CursorStyle::OpenHand))
            .when(edit.generation.is_some(), |panel| panel.child(div().flex().items_center().justify_between().p(px(12.))
                .child(format!("音声を再生成中… {}/{}", edit.progress.0, edit.progress.1))
                .child(file_button("中止", "cancel-replacement", palette, cx.listener(|view, _, window, cx| cancel(view, window, cx))))))
            .when(edit.generation.is_none(), |panel| panel.child(div().flex().flex_col().gap(px(8.)).p(px(12.)).text_size(px(12.))
                .child(div().text_color(palette.muted).child(format!("対象シーン：{}", edit.scene)))
                .child(div().flex().items_center().gap(px(8.)).child(div().w(px(90.)).child("検索文字列"))
                    .child(div().flex_1().child(edit.query.clone())))
                .when(edit.replace, |body| body.child(div().flex().items_center().gap(px(8.))
                    .child(div().w(px(90.)).child("置換後")).child(div().flex_1().child(edit.replacement.clone()))))
                .child(div().flex().flex_wrap().gap(px(8.))
                    .child(toggle("search-case", "大文字小文字を区別", edit.case_sensitive,
                        std::rc::Rc::new(cx.listener(|view, _, _, cx| toggle_case(view, cx)))))
                    .child(toggle("search-regex", "正規表現", edit.regex,
                        std::rc::Rc::new(cx.listener(|view, _, _, cx| toggle_regex(view, cx)))))
                    .children(options.into_iter().map(|field| {
                        toggle(field.label(), field.label(), edit.fields.contains(&field),
                            std::rc::Rc::new(cx.listener(move |view, _, _, cx| toggle_field(view, field, cx))))
                    })))
                .when(edit.replace && edit.fields.iter().any(|f| matches!(f, Field::Dialogue | Field::Pronunciation | Field::Character)),
                    |body| body.child(div().text_color(palette.muted).child("ボイスは長さを維持して再生成します。話者には登録済みのキャラクター名を指定してください。")))
                .child(div().text_color(palette.muted).child(format!("{} 件", edit.matches.len())))
                .when(edit.searched.is_some(), |body| body.child(results))
                .children(edit.error.as_ref().map(|error| div().text_color(palette.foreground).child(error.clone()))))
            .child(footer))))
}
