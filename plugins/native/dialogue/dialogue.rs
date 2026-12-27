use super::*;

pub(super) fn selected_voice(view: &Gallery) -> Option<(&String, &document::VoiceProfile)> {
    let characters = &view.project.voice_characters;
    view.dialogue_character.as_ref().and_then(|name| characters.get_key_value(name))
        .or_else(|| characters.first_key_value())
}

fn adjacent_line(project: &Project, selected: Option<u64>, forward: bool, review: bool) -> Option<(u64, usize, u64)> {
    let lines = || project.tracks.iter().enumerate().filter(|(_, t)| t.visible)
        .flat_map(|(layer, t)| t.clips.iter()
            .filter(|c| !c.hidden && if review { c.is_caption() } else { c.voice.is_some() })
            .map(move |c| ((c.start_frame, layer, c.id), c)));
    // Keep the selected caption as the anchor even after marking it complete:
    // the next pending caption may start at exactly the same frame.
    let frame = project.current_frame;
    let anchor = selected.and_then(|id| lines().map(|(key, _)| key)
        .find(|&(start, _, clip)| start == frame && clip == id));
    let candidates = lines().filter(|(_, c)| !review || matches!(
        c.review.as_ref().map(|r| r.stage), Some(document::Stage::要確認 | document::Stage::素材待ち)
    )).map(|(key, _)| key);
    if forward {
        candidates.filter(|line| anchor.map_or(line.0 >= frame, |at| *line > at)).min()
    } else {
        candidates.filter(|line| anchor.map_or(line.0 < frame, |at| *line < at)).max()
    }
}

pub(super) fn jump_line(view: &mut Gallery, forward: bool, review: bool, window: &Window, cx: &mut Context<Gallery>) -> Result<(), &'static str> {
    if !view.packages.enabled("dialogue") { return Err("セリフ機能が無効です"); }
    let (frame, layer, id) = adjacent_line(&view.project, view.selected_clip, forward, review)
        .ok_or(match (review, forward) {
            (true, true) => "次の要確認・素材待ち字幕はありません",
            (true, false) => "前の要確認・素材待ち字幕はありません",
            (false, true) => "次のセリフはありません",
            (false, false) => "前のセリフはありません",
        })?;
    select_only(view, Some(id));
    set_playhead(view, frame, cx);
    reveal_playhead(view, window);
    view.reveal_layer(layer);
    view.status = if review { "要確認・素材待ちの字幕を選択しました" } else { "セリフを選択しました" };
    Ok(())
}

#[test]
fn review_navigation_skips_hidden_and_completed_captions_without_losing_the_anchor() {
    use crate::document::{clip, Review, Stage::*, Track};
    let caption = |id, stage| {
        let mut c = clip(id, "字幕", 10, 15, ClipKind::Text);
        c.review = Some(Box::new(Review { stage, ..Default::default() }));
        c
    };
    let mut p = Project::sample();
    p.tracks = (1..=5).map(Track::empty_layer).collect();
    p.tracks[0].clips = vec![caption(1, 要確認)];
    p.tracks[1].clips = vec![caption(2, 完了)];
    p.tracks[2].clips = vec![caption(3, 素材待ち)];
    p.tracks[3].clips = vec![caption(4, 要確認)];
    p.tracks[3].visible = false;
    p.tracks[4].clips = vec![caption(5, 要確認)];
    p.tracks[4].clips[0].hidden = true;
    p.current_frame = 10;
    assert_eq!(adjacent_line(&p, None, true, true), Some((10, 0, 1)));
    assert_eq!(adjacent_line(&p, Some(2), true, true), Some((10, 2, 3)));
    assert_eq!(adjacent_line(&p, Some(2), false, true), Some((10, 0, 1)));
    assert_eq!(adjacent_line(&p, Some(3), true, true), None);
    assert_eq!(adjacent_line(&p, Some(1), false, true), None);
}

#[test]
fn dialogue_navigation_visits_simultaneous_speakers_and_skips_hidden_lines() {
    use crate::document::{clip, Track};
    let line = |id, frame| {
        let mut c = clip(id, "声", frame, 15, ClipKind::Audio);
        c.voice = Some(serde_json::from_str(r#"{"character":"A","speaker":0,"text":"声","spoken_text":"声"}"#).unwrap());
        c
    };
    let mut p = Project::sample();
    p.tracks = (1..=3).map(Track::empty_layer).collect();
    p.tracks[0].clips = vec![line(7, 40), line(9, 10), line(6, 15), clip(8, "BGM", 11, 1, ClipKind::Audio)];
    p.tracks[0].clips[2].hidden = true;
    p.tracks[1].clips = vec![line(3, 10)];
    p.tracks[2].clips = vec![line(4, 20)];
    p.tracks[2].visible = false;
    p.current_frame = 10;
    assert_eq!(adjacent_line(&p, None, true, false), Some((10, 0, 9)));
    assert_eq!(adjacent_line(&p, Some(9), false, false), None);
    assert_eq!(adjacent_line(&p, Some(9), true, false), Some((10, 1, 3)));
    assert_eq!(adjacent_line(&p, Some(3), false, false), Some((10, 0, 9)));
    assert_eq!(adjacent_line(&p, Some(3), true, false), Some((40, 0, 7)));
    p.current_frame = 12;
    assert_eq!(adjacent_line(&p, Some(9), false, false), Some((10, 1, 3)));
    p.current_frame = 40;
    assert_eq!(adjacent_line(&p, Some(7), true, false), None);
}

pub(super) fn adjacent_speaker<'a>(project: &'a Project, current: &str, previous: bool, wrap: bool) -> Option<&'a String> {
    use std::ops::Bound::{Excluded, Unbounded};
    let voices = &project.voice_characters;
    let first = voices.first_key_value()?.0;
    let current = match voices.get_key_value(current) {
        Some((name, _)) => name,
        None if wrap => first,
        None => return Some(first),
    };
    if previous {
        voices.range::<String, _>((Unbounded, Excluded(current))).next_back().map(|(name, _)| name)
    } else {
        voices.range::<String, _>((Excluded(current), Unbounded)).next().map(|(name, _)| name)
            .or_else(|| wrap.then_some(first))
    }
}

#[test]
fn scenario_speaker_navigation_handles_unknown_names_and_list_edges() {
    let mut project = Project::sample();
    project.voice_characters.clear();
    assert_eq!(adjacent_speaker(&project, "", false, true), None);
    project.voice_characters = serde_json::from_str(r#"{"A":3,"B":8}"#).unwrap();
    let next = |name: &str, previous, wrap| adjacent_speaker(&project, name, previous, wrap).map(String::as_str);
    assert_eq!(next("unknown", false, true), Some("B"));
    assert_eq!(next("unknown", true, false), Some("A"));
    assert_eq!(next("B", false, false), None);
    assert_eq!(next("B", false, true), Some("A"));
    assert_eq!(next("A", true, false), None);
}

pub(super) fn change_speaker(view: &mut Gallery, previous: bool, wrap: bool, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("dialogue")) { return; }
    let Some((current, _)) = selected_voice(view) else { return };
    if let Some(name) = adjacent_speaker(&view.project, current, previous, wrap) {
        view.dialogue_character = Some(name.clone());
    }
    view.dialogue_menu_open = false;
    cx.notify();
}

pub(super) fn toggle_seek(view: &mut Gallery, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("dialogue")) { return; }
    view.seek_after_voice = !view.seek_after_voice;
    save_workspace(view);
    cx.notify();
}

pub(super) fn speaker_menu(view: &Gallery, height: f32, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let rect = view.panel_bounds[EditorPane::Dialogue as usize];
    let detached = view.detached[EditorPane::Dialogue as usize].is_some();
    let top = rect.y + if detached { 26. } else { 44. } + if !detached && view.tool_titles_visible { dock::HEADER } else { 0. };
    let below = top + 27.;
    let above = top > height - below;
    let dismiss = cx.listener(|view, _, _, cx| {
        view.dialogue_menu_open = false;
        cx.stop_propagation();
        cx.notify();
    });
    div().absolute().inset_0()
        .child(div().absolute().inset_0().occlude().on_mouse_down(MouseButton::Left, dismiss))
        .child(gpui::anchored().position(gpui::point(px(rect.x + 4.), px(if above { top } else { below })))
            .anchor(if above { gpui::Corner::BottomLeft } else { gpui::Corner::TopLeft }).snap_to_window()
            .child(controls::combo_box_popup(theme).id("dialogue-voice-menu").w(px(195.))
            .p(px(2.)).max_h(px((if above { top } else { height - below }).clamp(25., 240.))).overflow_y_scroll()
            .children(view.project.voice_characters.iter().enumerate().map(|(index, (name, profile))| {
                let name = name.clone();
                let checked = selected_voice(view).is_some_and(|(selected, _)| selected == &name);
                let label = profile.defaults().and_then(|d| d.shortcut)
                    .map_or_else(|| name.clone(), |key| format!("{name}  ({})", key.label()));
                let choose: Rc<ButtonAction> = Rc::new(cx.listener(move |this, _, _, cx| {
                    this.dialogue_character = Some(name.clone());
                    this.dialogue_menu_open = false;
                    cx.notify();
                }));
                controls::combo_box_option(("dialogue-voice", index), label, checked, theme)
                    .on_click(button_click_handler(choose.clone()))
                    .on_key_down(button_key_handler(choose))
            }))))
}

pub(super) fn editor_dialogue_bar(view: &Gallery, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let label = selected_voice(view).map_or_else(|| "話者を設定".into(), |(name, _)| name.clone());
    let rect = view.panel_bounds[EditorPane::Dialogue as usize];
    let stacked = rect.w < 640. && rect.h >= 76.;
    let toggle: Rc<ButtonAction> = Rc::new(cx.listener(|this, _, window, cx| {
        if this.project.voice_characters.is_empty() {
            character_editor::open(this, window, cx);
        } else {
            this.dialogue_menu_open = !this.dialogue_menu_open;
        }
        cx.notify();
    }));
    let speaker_width = (rect.w * 0.35).clamp(76., 144.);
    controls::toolbar(theme).id("dialogue-bar").flex_1().min_h_0().min_w_0().p(px(3.)).gap(px(3.))
        .when(stacked, |bar| bar.flex_col())
        .overflow_x_scroll()
        .child(div().flex().gap(px(3.)).flex_1().min_h_0().min_w(px(speaker_width + 96.))
            .when(stacked, |d| d.w_full()).when(!stacked, |d| d.h_full())
            .child(controls::combo_box_trigger("dialogue-speaker", label, theme, view.dialogue_menu_open)
                .w(px(speaker_width)).flex_none().h(px(22.)).text_size(px(11.))
                .on_click(button_click_handler(toggle.clone()))
                .on_key_down(button_key_handler(toggle)))
            .child(div().flex_1().min_w_0().h_full().child(view.dialogue_input.clone())))
        .child(div().flex().flex_none().items_center().gap(px(3.)).when(stacked, |row| row.w_full())
        .when(view.packages.enabled("portrait"), |row| row.child(div().w(px(118.)).flex_shrink_0().h(px(22.)).flex().text_size(px(11.))
            .child(inspector_toggle_cell("auto-portrait", "立ち絵を連結", view.auto_portrait, 66., palette,
                Rc::new(cx.listener(|view, _, _, cx| {
                    view.auto_portrait = !view.auto_portrait;
                    view.reveal_selected_layer();
                    save_workspace(view);
                    cx.notify();
                }))))))
        .when(view.packages.enabled("recording"), |row| row.child(action_button_sized("音声から…", "recorded-voice".into(), palette, 82.,
            cx.listener(|view, _, window, cx| import_recording(view, window, cx)))))
        .when(view.packages.enabled("speech"), |row| row.child(action_button_sized(if view.dialogue_busy { "処理中…" }
            else if view.seek_after_voice { "追加してシーク" } else { "追加" },
            "dialogue-add".into(), palette, 116., cx.listener(|this, _, _, cx| add_dialogue(this, cx)))))
        )
}

pub(super) fn generated_voice_directory(project_path: &Path) -> std::path::PathBuf {
    let parent = project_path.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = project_path.file_stem().and_then(|stem| stem.to_str()).unwrap_or("project");
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    parent.join(format!("{name}-voicevox-{}-{nonce}", std::process::id()))
}

pub(super) fn open_scenario_draft(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("dialogue")) { return; }
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("台本を開く (CSV / TSV / TXT / SRT / SUB / SBV / VTT / LRC / ASS / YMMP)".into()),
    });
    cx.spawn_in(window, async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut paths))) => {
                let Some(path) = paths.pop() else { return };
                cx.background_executor().spawn(async move { scenario::read(&path) }).await
            }
            Ok(Ok(None)) => return,
            Ok(Err(error)) => Err(format!("{error}")),
            Err(error) => Err(format!("{error}")),
        };
        let _ = this.update_in(cx, |view, window, cx| {
            if view.project_key != key || view.active_scene_index != scene || view.scenario_edit.is_some() {
                return;
            }
            match result {
                Ok(lines) => scenario_editor::open(view, lines, window, cx),
                Err(error) => {
                    view.status = "台本を開けませんでした";
                    view.scenario_error = Some(error);
                    cx.notify();
                }
            }
        });
    }).detach();
}

pub(super) fn save_scenario_draft(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.scenario_edit else { return };
    if edit.busy { return; }
    let Some(lines) = edit.lines(cx) else { return };
    edit.audition = None;
    edit.busy = true;
    edit.error = None;
    window.focus(&edit.focus);
    let folder = view.project_path.as_deref().and_then(Path::parent)
        .filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let receiver = cx.prompt_for_new_path(folder, Some("scenario.csv"));
    let focus = edit.focus.clone();
    cx.notify();
    cx.spawn(async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut path))) => {
                if path.extension().is_none() { path.set_extension("csv"); }
                cx.background_executor().spawn(async move { scenario::write(&path, &lines) }).await.map(|()| true)
            }
            Ok(Ok(None)) => Ok(false),
            Ok(Err(error)) => Err(format!("{error}")),
            Err(error) => Err(format!("{error}")),
        };
        let _ = this.update(cx, |view, cx| {
            let Some(edit) = view.scenario_edit.as_mut().filter(|edit| edit.focus == focus) else { return };
            edit.busy = false;
            match result {
                Ok(true) => view.status = "台本を保存しました",
                Ok(false) => (),
                Err(error) => edit.error = Some(format!("台本を保存できませんでした: {error}")),
            }
            cx.notify();
        });
    }).detach();
}

pub(super) fn generate_scenario(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("dialogue") && view.packages.enabled("speech")) { return; }
    let preferred = insertion_layer(view, None);
    let Some(edit) = &mut view.scenario_edit else { return };
    if edit.busy { return; }
    let Some(mut lines) = edit.lines(cx) else { return };
    edit.audition = None;
    lines.retain(|line| !line.text.trim().is_empty());
    if lines.is_empty() {
        edit.error = Some("セリフを入力してください。".into());
        cx.notify();
        return;
    }
    edit.refresh_missing(&view.project, cx);
    if let Some(line) = lines.iter().find(|line| !view.project.voice_characters.contains_key(&line.character)) {
        edit.error = Some(format!("話者「{}」を登録済みのキャラクターに変更してください。", line.character));
        cx.notify();
        return;
    }
    let placement = view.project_path.as_deref()
        .ok_or_else(|| "配置する前にプロジェクトを保存してください。".to_string())
        .and_then(|path| Ok((scenario::Placement::new(&view.project)?, generated_voice_directory(path))));
    let (placement, directory) = match placement {
        Ok(placement) => placement,
        Err(error) => {
            edit.error = Some(error);
            cx.notify();
            return;
        }
    };
    let speakers = view.project.voice_characters.clone();
    let frame = view.project.current_frame;
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    let focus = edit.focus.clone();
    edit.busy = true;
    window.focus(&focus);
    edit.error = None;
    view.scenario_error = None;
    cx.notify();
    cx.spawn_in(window, async move |this, cx| {
        let result = cx.background_executor().spawn(async move {
            scenario::prepare_draft(placement, lines, &speakers, frame, &directory)
        }).await;
        let _ = this.update_in(cx, |view, window, cx| {
            let Some(edit) = view.scenario_edit.as_mut().filter(|edit| edit.focus == focus) else { return };
            edit.busy = false;
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation {
                edit.error = Some("プロジェクトが変更されました。もう一度配置してください。".into());
                cx.notify();
                return;
            }
            match result.and_then(|prepared| place_dialogue(&mut view.project, &mut view.history, prepared, view.auto_portrait && view.packages.enabled("portrait"), preferred)) {
                Ok((id, end)) => {
                    view.scenario_edit = None;
                    select_only(view, Some(id));
                    view.reveal_selected_layer();
                    window.focus(&view.focus_handle);
                    if view.project.current_frame == frame { set_playhead(view, end, cx); }
                    schedule_autosave(view, cx);
                    view.status = "台本を配置しました";
                }
                Err(error) => edit.error = Some(error),
            }
            cx.notify();
        });
    }).detach();
}

pub(super) fn import_recording(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("dialogue") && view.packages.enabled("recording")) { return; }
    if view.dialogue_busy || view.dialogue_input.read(cx).is_composing() { return; }
    let Some((character, profile)) = selected_voice(view) else {
        character_editor::open(view, window, cx);
        return;
    };
    let (name, profile) = (character.clone(), profile.clone());
    let placement = match scenario::Placement::new(&view.project) {
        Ok(value) => value,
        Err(error) => { report_project_error(view, "音声を追加できませんでした", error); return; }
    };
    let draft = view.dialogue_input.read(cx).text().trim().to_owned();
    let use_path = Path::new(&draft).is_absolute();
    let picker = (!use_path).then(|| cx.prompt_for_paths(PathPromptOptions {
        files: true, directories: false, multiple: true, prompt: Some("音声をボイスとして追加".into()),
    }));
    let key = view.project_key.clone();
    let generation = view.autosave_generation;
    let scene = view.active_scene_index;
    let frame = view.project.current_frame;
    let preferred = insertion_layer(view, None);
    let seek = view.seek_after_voice;
    window.focus(&view.focus_handle);
    view.dialogue_busy = true;
    view.status = "ボイス用の音声を読み込み中…";
    cx.notify();
    cx.spawn(async move |this, cx| {
        let paths = match picker {
            None => Ok(Some(vec![std::path::PathBuf::from(&draft)])),
            Some(receiver) => match receiver.await {
                Ok(Ok(paths)) => Ok(paths),
                Ok(Err(error)) => Err(error.to_string()),
                Err(_) => Ok(None),
            },
        };
        let result = match paths {
            Ok(Some(paths)) if !paths.is_empty() => cx.background_executor().spawn(async move {
                scenario::recorded::prepare(placement, name, profile, paths, frame)
            }).await.map(Some),
            Ok(_) => Ok(None),
            Err(error) => Err(error),
        };
        let _ = this.update(cx, |view, cx| {
            view.dialogue_busy = false;
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation {
                view.status = "プロジェクトが変更されたため音声の追加を中止しました";
            } else {
                match result.and_then(|tracks| tracks.map(|mut tracks| {
                    scenario::link_dialogue(&view.project, &mut tracks)?;
                    place_tracks(&mut view.project, &mut view.history, tracks, view.auto_portrait && view.packages.enabled("portrait"), preferred)
                }).transpose()) {
                    Ok(Some((id, end))) => {
                        select_only(view, Some(id));
                        view.reveal_selected_layer();
                        if use_path {
                            view.dialogue_input.update(cx, |input, cx| {
                                if !input.is_composing() && input.text().trim() == draft { input.set_text(String::new(), cx); }
                            });
                        }
                        if seek && view.project.current_frame == frame { set_playhead(view, end, cx); }
                        view.status = "音声と字幕をボイスとして追加しました";
                        schedule_autosave(view, cx);
                    }
                    Ok(None) => view.status = "音声の追加を中止しました",
                    Err(error) => report_project_error(view, "ボイスを追加できませんでした", error),
                }
            }
            cx.notify();
        });
    }).detach();
}

pub(super) fn add_dialogue(view: &mut Gallery, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("dialogue") && view.packages.enabled("speech")) { return; }
    let input = view.dialogue_input.read(cx);
    if view.dialogue_busy || input.is_composing() { return; }
    let text = input.text().trim();
    let placement = (|| {
        let path = view.project_path.as_deref().ok_or("先に Ctrl+S でプロジェクトを保存してください。")?;
        let (character, speaker) = selected_voice(view).ok_or("ツール → キャラクター設定で話者を追加してください")?;
        if text.is_empty() { return Err("セリフを入力してください。".into()); }
        Ok((scenario::Placement::new(&view.project)?, character.clone(), speaker.clone(), generated_voice_directory(path)))
    })();
    let (placement, character, speaker, directory) = match placement {
        Ok(placement) => placement,
        Err(error) => {
            view.status = "セリフを追加できませんでした";
            view.scenario_error = Some(error);
            cx.notify();
            return;
        }
    };
    let draft = input.text().to_owned();
    let text = text.to_owned();
    let frame = view.project.current_frame;
    let preferred = insertion_layer(view, None);
    let scene = view.active_scene_index;
    let key = view.project_key.clone();
    let generation = view.autosave_generation;
    view.scenario_generation = view.scenario_generation.wrapping_add(1);
    let request = view.scenario_generation;
    let seek = view.seek_after_voice;
    view.dialogue_busy = true;
    view.status = "音声を生成中…";
    view.scenario_error = None;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let result = cx.background_executor().spawn(async move {
            scenario::prepare_dialogue(placement, character, text, speaker, None, frame, &directory)
        }).await;
        let _ = this.update(cx, |view, cx| {
            view.dialogue_busy = false;
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation
                || view.scenario_generation != request
            {
                if view.project_key == key && view.scenario_generation == request {
                    view.status = "プロジェクトが変更されたため、セリフの追加を中止しました";
                }
                cx.notify();
                return;
            }
            match result.and_then(|prepared| place_dialogue(&mut view.project, &mut view.history, prepared, view.auto_portrait && view.packages.enabled("portrait"), preferred)) {
                Ok((id, end)) => {
                    select_only(view, Some(id));
                    view.reveal_selected_layer();
                    view.dialogue_input.update(cx, |input, cx| {
                        if input.text() == draft && !input.is_composing() { input.set_text("", cx); }
                    });
                    if seek && view.project.current_frame == frame { set_playhead(view, end, cx); }
                    schedule_autosave(view, cx);
                    view.status = "セリフを追加しました";
                }
                Err(error) => {
                    view.status = "セリフを追加できませんでした";
                    view.scenario_error = Some(error);
                }
            }
            cx.notify();
        });
    }).detach();
}

fn visible_captions<'a>(project: &'a Project, selected: &BTreeSet<u64>) -> Vec<(usize, &'a Clip)> {
    let mut groups = std::collections::HashMap::new();
    for clip in project.tracks.iter().flat_map(|t| &t.clips).filter(|c| selected.contains(&c.id)) {
        let Some(group) = clip.group_id else { continue };
        let (voice, caption, blocked) = groups.entry(group).or_insert((None, None, false));
        *blocked |= clip.preview_locked;
        if clip.voice.is_some() {
            *blocked |= voice.replace((clip.start_frame, clip.duration_frames)).is_some();
        } else if clip.is_caption() {
            *blocked |= caption.replace(clip.id).is_some();
        } else if !matches!(clip.kind, ClipKind::Image) {
            *blocked = true;
        }
    }
    let mut targets = Vec::new();
    for (layer, track) in project.tracks.iter().enumerate() {
        for clip in track.clips.iter().filter(|clip| clip.is_caption() && !clip.hidden) {
            if let Some(&(Some(span), Some(id), false)) = clip.group_id.and_then(|g| groups.get(&g))
                && id == clip.id && span == (clip.start_frame, clip.duration_frames)
            {
                targets.push((layer, clip));
            }
        }
    }
    targets
}

pub(super) const RESTORE: [(&str, crate::voice_defaults::Part); 3] = [
    ("音量・パン・音声効果を既定値に戻す", crate::voice_defaults::Part::Audio),
    ("字幕を既定値に戻す", crate::voice_defaults::Part::Caption),
    ("表情を既定値に戻す", crate::voice_defaults::Part::Face),
];

pub(super) fn restore(view: &mut Gallery, part: crate::voice_defaults::Part, window: &mut Window, cx: &mut Context<Gallery>) {
    window.focus(&view.focus_handle);
    match crate::voice_defaults::restore(&view.project, &clip_selection::selected(view), part)
        .and_then(|command| view.history.execute(&mut view.project, command))
    {
        Ok(()) => {
            view.effect_rows = [0; 2];
            if part == crate::voice_defaults::Part::Audio { restart_playback_from_cursor(view, cx); }
            schedule_autosave(view, cx);
            view.status = "キャラクターの既定値に戻しました（Ctrl+Z で元に戻す）";
        }
        Err(error) => report_project_error(view, "既定値に戻せませんでした", error),
    }
    cx.notify();
}

pub(super) fn can_separate(view: &Gallery) -> bool {
    view.selected_clip.is_some() && !visible_captions(&view.project, &clip_selection::selected(view)).is_empty()
}

fn separate_edit(project: &Project, selected: &BTreeSet<u64>) -> Result<(EditCommand, BTreeSet<u64>), String> {
    let targets = visible_captions(project, selected);
    if targets.is_empty() { return Err("表示中のボイス字幕を選択してください。".into()); }
    let mut last = project.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).max().unwrap_or(0);
    let mut remove = Vec::new();
    let mut insert = Vec::new();
    let mut added = BTreeSet::new();
    for (layer, caption) in targets {
        let overlaps = |other: &Clip| other.start_frame < caption.start_frame + caption.duration_frames
            && caption.start_frame < other.start_frame + other.duration_frames;
        let dest = project.tracks[layer + 1..].iter().chain(&project.tracks[..layer])
            .find(|track| track.visible && !track.clips.iter().any(overlaps)
                && !insert.iter().any(|(id, clip)| *id == track.id && overlaps(clip)))
            .ok_or("字幕を分離できる空きレイヤーがありません。")?;
        last = last.checked_add(1).ok_or("アイテムIDが不足しています。")?;
        let source = project.tracks[layer].id;
        remove.push((source, caption.id));
        insert.push((source, Clip { hidden: true, ..caption.clone() }));
        insert.push((dest.id, Clip { id: last, group_id: None, ..caption.clone() }));
        added.insert(last);
    }
    Ok((EditCommand::ReplaceClips { remove, insert, moves: Default::default() }, added))
}

pub(super) fn separate(view: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) {
    let selected = clip_selection::selected(view);
    let caption_layers = view.project.tracks.iter().filter(|t| t.clips.iter()
        .any(|c| c.is_caption() && selected.contains(&c.id))).count();
    view.project.ensure_layer_space(caption_layers, &view.history);
    match separate_edit(&view.project, &selected).and_then(|(edit, ids)| {
        view.history.execute(&mut view.project, edit)?;
        Ok(ids)
    }) {
        Ok(ids) => {
            clip_selection::select_added(view, ids, None);
            view.reveal_selected_layer();
            schedule_autosave(view, cx);
            view.status = "字幕を独立したテキストに分離しました";
        }
        Err(error) => report_project_error(view, "字幕を分離できませんでした", error),
    }
    cx.notify();
}

#[test]
fn separate_preserves_editable_voice_and_undo_restores_only_the_original() {
    use document::{clip, Track, VoiceLine};
    let mut project = Project::sample();
    project.tracks = (1..=3).map(Track::empty_layer).collect();
    let mut audio = clip(1, "A", 5, 30, ClipKind::Audio);
    audio.group_id = Some(42);
    audio.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), speaker: 3, text: "声".into(), spoken_text: "声".into(),
    custom_style: false, custom_reading: false, custom_tuning: Default::default(),
    tuning: None, timed_duration: None, pronounce: None });
    audio.source = Some("a.wav".into());
    project.tracks[0].clips.push(audio);
    let mut caption = clip(2, "別の字幕", 5, 30, ClipKind::Text);
    caption.group_id = Some(42);
    caption.position_x = 42.;
    caption.shared_keyframes = vec![12];
    project.tracks[1].clips.push(caption);
    let mut history = History::default();
    let ids = BTreeSet::from([1, 2]);
    let (edit, added) = separate_edit(&project, &ids).unwrap();
    history.execute(&mut project, edit).unwrap();
    let original = regenerate::editor_pair(&project, &project.tracks[0].clips[0]).unwrap().1;
    assert!(original.hidden);
    let copy = &project.tracks[2].clips[0];
    assert!(added.contains(&copy.id) && !copy.hidden && copy.group_id.is_none());
    assert_eq!((copy.name.as_str(), copy.position_x, copy.shared_keyframes.as_slice()), ("別の字幕", 42., &[12][..]));
    assert!(separate_edit(&project, &ids).is_err());
    history.undo(&mut project).unwrap();
    assert!(project.tracks[2].clips.is_empty() && !project.tracks[1].clips[0].hidden);
}

pub(super) fn set_face(view: &mut Gallery, id: u64, source: Option<String>, window: &mut Window, cx: &mut Context<Gallery>) {
    window.focus(&view.focus_handle);
    let Some((_, clip)) = selected_clip_in_project(view)
        .filter(|(_, clip)| clip.id == id && clip.voice.is_some() && !clip.preview_locked) else { return };
    if clip.voice_face.as_ref().and_then(|face| face.source.as_ref()) == source.as_ref() { return; }
    let effects = clip.voice_face.as_ref().map(|face| face.effects.clone()).unwrap_or_default();
    let command = document::VoiceFace { source, effects }.edit(id);
    match view.history.execute(&mut view.project, command) {
        Ok(()) => {
            view.status = "ボイスの表情を変更しました";
            schedule_autosave(view, cx);
        }
        Err(error) => report_project_error(view, "ボイスの表情を変更できませんでした", error),
    }
    cx.notify();
}

pub(super) fn choose_face(view: &mut Gallery, id: u64, window: &mut Window, cx: &mut Context<Gallery>) {
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true, directories: false, multiple: false, prompt: Some("ボイスの表情画像を選択".into()),
    });
    cx.spawn_in(window, async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut paths))) => {
                let Some(path) = paths.pop() else { return };
                cx.background_executor().spawn(async move { crate::portrait::read(&path) }).await
            }
            Ok(Err(error)) => Err(error.to_string()),
            _ => return,
        };
        let _ = this.update_in(cx, |view, window, cx| {
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation { return; }
            match result {
                Ok(source) => set_face(view, id, Some(source), window, cx),
                Err(error) => {
                    report_project_error(view, "表情画像を読み込めませんでした", error);
                    cx.notify();
                }
            }
        });
    }).detach();
}

fn face_source(project: &Project, clip: &Clip) -> Option<(String, bool)> {
    let name = &clip.voice.as_ref()?.character;
    if let Some(path) = clip.voice_face.as_ref().and_then(|face| face.source.as_ref()) {
        return Some((path.clone(), false));
    }
    if let Some(group) = clip.group_id
        && let Some(pose) = project.tracks.iter().flat_map(|t| &t.clips)
            .find(|pose| pose.group_id == Some(group) && regenerate::generated_pose(pose)
                && pose.start_frame >= clip.start_frame && pose.start_frame < clip.start_frame + clip.duration_frames)
    {
        let path = Path::new(pose.source.as_deref()?);
        return Some((if pose.manual_pose { path.to_owned() } else { crate::lipsync::pose_path(path.parent()?, "closed.png") }
            .to_string_lossy().into_owned(), !pose.manual_pose));
    }
    project.tracks.iter().rev().filter(|t| t.visible).flat_map(|t| &t.clips)
        .find(|base| !base.hidden && base.start_frame <= clip.start_frame
            && clip.start_frame < base.start_frame + base.duration_frames
            && base.portrait.as_ref().is_some_and(|p| p.character == *name && p.role == document::PortraitRole::Base))
        .and_then(|base| base.source.clone())
        .or_else(|| Some(crate::lipsync::pose_path(Path::new(project.voice_characters.get(name)?.portrait()?), "closed.png").to_string_lossy().into_owned()))
        .map(|source| (source, false))
}

fn face_edit(project: &Project, selected: &BTreeSet<u64>) -> Result<(EditCommand, BTreeSet<u64>), String> {
    let mut next = project.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).max().unwrap_or(0);
    let mut layers: Vec<Vec<Clip>> = Vec::new();
    let mut ids = BTreeSet::new();
    for voice in project.tracks.iter().flat_map(|t| &t.clips).filter(|c| selected.contains(&c.id)) {
        let Some(line) = &voice.voice else { continue };
        let Some((source, inherited_face)) = face_source(project, voice) else { continue };
        next = next.checked_add(1).ok_or("アイテムIDが不足しています。")?;
        let mut face = document::clip(next, format!("{} 表情", line.character), voice.start_frame, voice.duration_frames, ClipKind::Image);
        face.portrait = Some(document::PortraitClip {
            character: line.character.clone(), role: document::PortraitRole::Expression, hide_when_no_speech: false,
        });
        face.follow_expressions = inherited_face;
        face.native_image_size = true;
        face.source = Some(source);
        face.preview_locked = voice.preview_locked;
        face.hidden = voice.hidden;
        face.shared_keyframes.clone_from(&voice.shared_keyframes);
        if let Some(data) = &voice.voice_face { face.effects.clone_from(&data.effects); }
        ids.insert(next);
        if let Some(layer) = layers.iter_mut().find(|row| row.last().is_none_or(|c| c.start_frame + c.duration_frames <= face.start_frame)) {
            layer.push(face);
        } else { layers.push(vec![face]); }
    }
    if layers.is_empty() { return Err("ボイスの表情画像またはキャラクターの立ち絵を指定してください。".into()); }
    Ok((EditCommand::PasteLayers { index: project.used_layers(), layers }, ids))
}

pub(super) fn create_faces(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    window.focus(&view.focus_handle);
    match face_edit(&view.project, &clip_selection::selected(view)).and_then(|(edit, ids)| {
        view.history.execute(&mut view.project, edit)?;
        Ok(ids)
    }) {
        Ok(ids) => {
            clip_selection::select_added(view, ids, None);
            view.reveal_selected_layer();
            view.status = "ボイスから表情アイテムを作成しました";
            schedule_autosave(view, cx);
        }
        Err(error) => report_project_error(view, "表情アイテムを作成できませんでした", error),
    }
    cx.notify();
}

#[test]
fn copied_face_inherits_generated_mouth_but_keeps_manual_pose_override() {
    use document::{clip, Track, VoiceLine};
    let mut project = Project::sample();
    let mut voice = clip(1, "line", 0, 10, ClipKind::Audio);
    voice.group_id = Some(7);
    voice.voice = Some(VoiceLine { source: Default::default(),
        character: "A".into(), text: "line".into(), spoken_text: "line".into(), speaker: 3,
        custom_style: false, custom_reading: false, custom_tuning: Default::default(),
        tuning: None, timed_duration: None, pronounce: None,
    });
    let mut pose = clip(2, "Mouth open", 0, 5, ClipKind::Image);
    pose.source = Some("A/open.png".into());
    pose.group_id = Some(7);
    let mut closed = clip(3, "Mouth closed", 5, 5, ClipKind::Image);
    closed.source = Some("A/closed.png".into());
    closed.group_id = Some(7);
    let mut base = clip(4, "base", 0, 10, ClipKind::Image);
    base.source = Some("A/closed.png".into());
    base.portrait = Some(document::PortraitClip {
        character: "A".into(), role: document::PortraitRole::Base, hide_when_no_speech: false,
    });
    project.tracks = vec![Track::empty_layer(1), Track::empty_layer(2), Track::empty_layer(3)];
    project.tracks[0].clips.push(voice);
    project.tracks[1].clips.extend([pose, closed]);
    project.tracks[2].clips.push(base);

    let (edit, _) = face_edit(&project, &BTreeSet::from([1])).unwrap();
    let mut copied = project.clone();
    let mut history = History::default();
    history.execute(&mut copied, edit).unwrap();
    let face = &copied.tracks[3].clips[0];
    assert_eq!(face.source.as_deref(), Some("A/closed.png"));
    assert!(face.follow_expressions && face.voice.is_none());
    let resolved = crate::portrait_timeline::resolve(&copied).unwrap();
    let base = &resolved.tracks[2].clips;
    assert_eq!(base.iter().map(|clip| clip.source.as_deref().unwrap()).collect::<Vec<_>>(),
        ["A/open.png", "A/closed.png"]);

    project.tracks[1].clips[0].manual_pose = true;
    let (edit, _) = face_edit(&project, &BTreeSet::from([1])).unwrap();
    history.execute(&mut project, edit).unwrap();
    let face = &project.tracks[3].clips[0];
    assert_eq!(face.source.as_deref(), Some("A/open.png"));
    assert!(!face.follow_expressions);
}

#[test]
fn independent_face_keeps_voice_metadata_and_never_uses_wav_as_image() {
    use document::{clip, Track, VoiceFace, VoiceLine, ClipEffect};
    let mut project = Project::sample();
    let mut audio = clip(1, "声", 20, 12, ClipKind::Audio);
    audio.source = Some("audio.wav".into());
    audio.voice = Some(VoiceLine { source: Default::default(), character: "A".into(), speaker: 3, text: "声".into(), spoken_text: "声".into(),
    custom_style: false, custom_reading: false, custom_tuning: Default::default(),
    tuning: None, timed_duration: None, pronounce: None });
    audio.shared_keyframes = vec![25];
    audio.hidden = true;
    audio.preview_locked = true;
    audio.group_id = Some(4);
    project.tracks = vec![Track::empty_layer(1)];
    project.tracks[0].clips.push(audio);
    let ids = BTreeSet::from([1]);
    assert!(face_edit(&project, &ids).is_err());
    project.tracks[0].clips[0].voice_face = Some(Box::new(VoiceFace {
        source: Some("face.png".into()),
        effects: vec![ClipEffect::GaussianBlur { blur: 6., hard_border: false }],
    }));
    let (edit, new_ids) = face_edit(&project, &ids).unwrap();
    let mut history = History::default();
    history.execute(&mut project, edit).unwrap();
    let copy = &project.tracks[1].clips[0];
    assert!(copy.is_expression() && copy.hidden && copy.preview_locked && copy.group_id.is_none());
    assert!(new_ids.contains(&copy.id));
    assert_eq!((copy.start_frame, copy.duration_frames, copy.source.as_deref()), (20, 12, Some("face.png")));
    assert_eq!(copy.shared_keyframes, [25]);
    assert_eq!(copy.effects, project.tracks[0].clips[0].voice_face.as_ref().unwrap().effects);
    history.undo(&mut project).unwrap();
    assert_eq!(project.tracks.len(), 1);
    assert_eq!(project.tracks[0].clips[0].source.as_deref(), Some("audio.wav"));
    let face = relink::assets(&project).into_iter().find(|asset| asset.path == "face.png").unwrap();
    assert_eq!(face.count(), 1);
    history.execute(&mut project, EditCommand::ReplaceMediaSources { changes: vec![
        (0, document::MediaTarget::VoiceFace(1), "new.png".into()),
        (0, document::MediaTarget::Clip(1), "new.wav".into()),
    ] }).unwrap();
    let voice = &project.tracks[0].clips[0];
    assert_eq!(voice.source.as_deref(), Some("new.wav"));
    assert_eq!(voice.voice_face.as_ref().unwrap().source.as_deref(), Some("new.png"));
    history.undo(&mut project).unwrap();
    let voice = &project.tracks[0].clips[0];
    assert_eq!(voice.voice_face.as_ref().unwrap().source.as_deref(), Some("face.png"));
    assert_eq!(voice.source.as_deref(), Some("audio.wav"));
}

pub(super) fn character_picker(
    voice: &CaptionVoiceEdit, project: &Project, palette: Palette, cx: &mut Context<Gallery>,
) -> impl IntoElement {
    let profiles = &project.voice_characters;
    let theme = palette.theme();
    div().pb(px(8.)).child(div().flex().items_center().gap(px(6.))
        .child("キャラクター")
        .child(div().flex_1().min_w_0().truncate().child(format!("{}（{}）", voice.character, voice.source.engine.label())))
        .when(!profiles.is_empty(), |row| row.child(file_button(
            if voice.choosing_character { "閉じる" } else { "変更…" }, "retake-character", palette,
            cx.listener(|view, _, _, cx| {
                let Some(edit) = &mut view.caption_edit else { return };
                if edit.generating || edit.is_composing(cx) { return; }
                let Some(voice) = &mut edit.voice else { return };
                voice.choosing_character = !voice.choosing_character;
                voice.loading_styles = None;
                voice.styles.clear();
                cx.notify();
            })))))
        .when(voice.choosing_character, |panel| {
            let original = project.tracks.iter().flat_map(|track| &track.clips)
                .find(|clip| clip.id == voice.id).and_then(|clip| clip.voice.as_ref());
            let missing = original.filter(|line| !profiles.contains_key(&line.character))
                .map(|line| (&line.character, line.speaker, &line.source));
            let choices = profiles.iter().map(|(name, profile)| (name, profile.settings().0, profile.source())).chain(missing);
            panel.child(controls::combo_box_popup(theme).id("retake-characters").max_h(px(132.)).overflow_y_scroll()
                .children(choices.enumerate().map(|(index, (name, style, source))| {
                    let selected = name == &voice.character;
                    let prior = original.filter(|line| &line.character == name);
                    let label = if prior.is_some() {
                        format!("{name}（元のキャラクター）")
                    } else if profiles[name].portrait().is_some() {
                        format!("{name}（口パク立ち絵あり）")
                    } else { format!("{name}（口パク立ち絵なし）") };
                    let restore = prior.filter(|line| &line.source == source)
                        .map(|line| (line.custom_style.then_some(line.speaker), line.custom_tuning));
                    let source = source.clone();
                    let name = name.clone();
                    let choose: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| {
                        let Some(edit) = &mut view.caption_edit else { return };
                        if edit.generating || edit.is_composing(cx) { return; }
                        let Some(voice) = &mut edit.voice else { return };
                        voice.choosing_character = false;
                        if voice.character != name {
                            edit.audition = None;
                            edit.error = None;
                            voice.character.clone_from(&name);
                            voice.default_style = style;
                            let (pinned, tuning) = restore.unwrap_or_default();
                            if source != voice.source {
                                voice.source.clone_from(&source);
                                for (field, value) in [
                                    (&voice.speed, tuning.speed), (&voice.pitch, tuning.pitch),
                                    (&voice.intonation, tuning.intonation), (&voice.volume, tuning.volume),
                                    (&voice.timing[0], tuning.pre_phoneme_length), (&voice.timing[1], tuning.post_phoneme_length),
                                    (&voice.timing[2], tuning.pause_length_scale), (&voice.timing[3], tuning.additional_time),
                                ] {
                                    field.update(cx, |input, cx| input.set_text(value.map_or_else(String::new, |v| v.to_string()), cx));
                                }
                            }
                            for (field, value) in [
                                (&voice.style, pinned.map(|id| id.to_string())),
                                (&voice.morphing[0], tuning.morphing_style_id.map(|id| id.to_string())),
                                (&voice.morphing[1], tuning.morphing_rate.map(|rate| rate.to_string())),
                            ] {
                                field.update(cx, |input, cx| input.set_text(value.unwrap_or_default(), cx));
                            }
                        }
                        window.focus(&voice.style.read(cx).focus_handle(cx));
                        cx.notify();
                    }));
                    controls::combo_box_option(("retake-character-option", index), label, selected, theme)
                        .flex_shrink_0().focusable().tab_stop(true)
                        .on_click(button_click_handler(choose.clone())).on_key_down(button_key_handler(choose))
                })))
        })
}

pub(super) fn toggle_styles(
    view: &mut Gallery, morphing: bool, cx: &mut Context<Gallery>,
) {
    let Some(edit) = view.caption_edit.as_mut() else { return };
    if edit.generating || edit.is_composing(cx) { return; }
    let Some(voice) = &mut edit.voice else { return };
    if voice.loading_styles.is_some() { return; }
    voice.choosing_character = false;
    let close = !voice.styles.is_empty() && voice.morph_base.is_some() == morphing;
    voice.styles.clear();
    cx.notify();
    if close { return; }
    edit.error = None;
    let style = if morphing {
        let Some(id) = voice.base_style(cx) else {
            edit.error = Some("元のスタイルIDを正しく入力してください。".into());
            return;
        };
        id
    } else { voice.default_style };
    voice.morph_base = morphing.then_some(style);
    let source = voice.source.clone();
    voice.loading_styles = Some(cx.spawn(async move |this, cx| {
        let result = cx.background_executor().spawn(async move {
            if morphing { voice::morphing_styles(&source, style) } else { voice::speaker_styles(&source, style) }
        }).await;
        let _ = this.update(cx, |view, cx| {
            let Some(edit) = &mut view.caption_edit else { return };
            let Some(voice) = &mut edit.voice else { return };
            voice.loading_styles = None;
            match result {
                Ok(styles) => voice.styles = styles,
                Err(error) => edit.error = Some(format!("スタイル一覧を取得できません。{error}")),
            }
            cx.notify();
        });
    }));
}

pub(super) fn select_style(view: &mut Gallery, morphing: bool, value: String, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.caption_edit else { return };
    if edit.generating || edit.is_composing(cx) { return; }
    let Some(voice) = &mut edit.voice else { return };
    voice.loading_styles = None;
    voice.styles.clear();
    if morphing && value != "-1" && voice.morph_base != voice.base_style(cx) {
        edit.error = Some("元のスタイルが変わりました。モーフィング先の一覧を開き直してください。".into());
        cx.notify();
        return;
    }
    let field = if morphing { &voice.morphing[0] } else { &voice.style };
    field.update(cx, |input, cx| input.set_text(value, cx));
    window.focus(&field.read(cx).focus_handle(cx));
    edit.error = None;
    cx.notify();
}

pub(super) fn audition_caption(
    view: &mut Gallery, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Gallery>,
) {
    let Some(edit) = view.caption_edit.as_mut() else { return };
    if edit.audition.take().is_some() {
        cx.notify();
        return;
    }
    if edit.generating || edit.is_composing(cx) { return; }
    let volume = view.preview_volume;
    let request = if view.preview_muted || volume == 0 {
        Err("プレビューのミュートを解除し、音量を上げてください。".into())
    } else {
        caption_retake(&view.project, edit, cx)
    };
    let (request, text) = match request {
        Ok(pair) => pair,
        Err(error) => { edit.error = Some(error); cx.notify(); return; }
    };
    edit.error = None;
    edit.audition = Some(cx.spawn(async move |this, cx| {
        let wav = cx.background_executor().spawn(async move { request.audition(&text) }).await;
        let result = audio::Audition::play(wav, volume, gpui::Timer::after).await;
        let _ = this.update(cx, |view, cx| {
            if let Some(edit) = &mut view.caption_edit {
                edit.audition = None;
                edit.error = result.err();
                cx.notify();
            }
        });
    }));
    cx.notify();
}

pub(super) fn regenerate_caption(
    view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>,
) {
    let Some(edit) = view.caption_edit.as_mut() else { return };
    if edit.voice.is_none() || edit.generating || edit.is_composing(cx) { return; }
    let (request, text) = match caption_retake(&view.project, edit, cx) {
        Ok(pair) => pair,
        Err(error) => { edit.error = Some(error); cx.notify(); return; }
    };
    let directory = match view.project_path.as_deref() {
        Some(path) => generated_voice_directory(path),
        None => {
            edit.error = Some("先にプロジェクトを保存してください。".into());
            cx.notify();
            return;
        }
    };
    let voice_id = edit.voice.as_ref().unwrap().id;
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    let focus = edit.focus.clone();
    let selected = view.selected_clip.map(|id| {
        super::clip_selection::portrait_run(&view.project, id).map_or(id, |run| run[0].id)
    });
    let ripple = edit.ripple;
    edit.audition = None;
    edit.voice.as_mut().unwrap().loading_styles = None;
    edit.generating = true;
    edit.error = None;
    window.focus(&focus);
    cx.notify();
    cx.spawn_in(window, async move |this, cx| {
        let result = cx.background_executor().spawn(async move { request.synthesize(text, &directory) }).await;
        let _ = this.update_in(cx, |view, window, cx| {
            let Some(edit) = view.caption_edit.as_mut().filter(|edit| edit.focus == focus) else { return };
            edit.generating = false;
            let result = result.and_then(|mut prepared| {
                if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation {
                    return Err("プロジェクトが変更されました。もう一度再生成してください。".into());
                }
                let mut command = prepared.retake(&view.project, voice_id, ripple)?;
                if let EditCommand::ReplaceClips { insert, .. } = &mut command {
                    if let Some((_, caption)) = insert.iter_mut().find(|(_, c)| c.id == edit.clip_id) {
                        caption.decorations = edit.ranges.finish(&caption.name);
                        caption.hidden = edit.hidden;
                    }
                }
                view.history.execute(&mut view.project, command)?;
                prepared.keep_audio();
                Ok(())
            });
            match result {
                Ok(()) => {
                    view.caption_edit = None;
                    let selected = selected.filter(|id| view.project.tracks.iter()
                        .any(|track| track.clips.iter().any(|clip| clip.id == *id)));
                    select_only(view, selected.or(Some(voice_id)));
                    window.focus(&view.focus_handle);
                    restart_playback_from_cursor(view, cx);
                    schedule_autosave(view, cx);
                    view.status = "セリフを再生成しました（Ctrl+Z で元に戻す）";
                }
                Err(error) => {
                    edit.error = Some(error);
                    window.focus(&edit.lines[0].0.read(cx).focus_handle(cx));
                }
            }
            cx.notify();
        });
    }).detach();
}

fn caption_retake(
    project: &Project, edit: &CaptionEdit, cx: &App,
) -> Result<(scenario::Retake, String), String> {
    if edit.is_composing(cx) { return Err("入力が確定するまでお待ちください。".into()); }
    let voice = edit.voice.as_ref().ok_or("音声の再生成対象がありません。")?;
    let text = edit.text(cx);
    if text.trim().is_empty() { return Err("セリフを入力してください。".into()); }
    let tuning = voice.tuning(cx).map_err(str::to_owned)?;
    let mut request = scenario::Retake::new(
        project, voice.id, Some(voice.reading.read(cx).text()), Some(tuning), Some(voice.style.read(cx).text()),
        Some(&voice.character),
    )?;
    request.duration_lock = Some(voice.timed);
    Ok((request, text))
}

fn place_dialogue(project: &mut Project, history: &mut History, mut prepared: scenario::PreparedScenario, auto_portrait: bool, preferred: usize) -> Result<(u64, u64), String> {
    let tracks = prepared.take_tracks(project)?;
    let end = place_tracks(project, history, tracks, auto_portrait, preferred)?;
    prepared.keep_audio();
    Ok(end)
}

pub(super) fn place_tracks(project: &mut Project, history: &mut History, mut tracks: Vec<Track>, auto_portrait: bool, preferred: usize) -> Result<(u64, u64), String> {
    if auto_portrait { portrait_timeline::add_continuous(project, &mut tracks)?; }
    let durations = portrait_timeline::extensions(project, &tracks);
    let (clips, last) = placement::arrange(project, tracks, &durations, preferred)?;
    let edit = item_placement::placement_edit(project, history, clips)?;
    history.execute(project, if durations.is_empty() { edit } else {
        EditCommand::DialoguePlacement { edit: Box::new(edit), durations }
    })?;
    Ok(last)
}

mod placement;
