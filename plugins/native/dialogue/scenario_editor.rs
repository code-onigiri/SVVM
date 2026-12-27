use super::{ButtonAction, Gallery, button_click_handler, button_key_handler, file_button};
use super::dialogue::{generate_scenario, save_scenario_draft, selected_voice};
use crate::scenario;
use dynamic_aero2_for_gpui::{Palette, ThemeKind, controls, text_input::{self, TextInput}};
use gpui::{App, Context, Entity, FocusHandle, Focusable, IntoElement, Window, div, prelude::*, px, rgba};
use std::rc::Rc;

struct Row {
    character: Entity<TextInput>,
    text: Vec<Entity<TextInput>>,
}

impl Row {
    fn text(&self, cx: &App) -> String {
        self.text.iter().map(|field| field.read(cx).text()).collect::<Vec<_>>().join("\n")
    }
    fn blank(&self, cx: &App) -> bool {
        self.text.len() == 1 && self.text[0].read(cx).text().is_empty()
    }
}

pub(super) struct Edit {
    rows: Vec<Row>,
    picker: Option<usize>,
    scroll: gpui::ScrollHandle,
    continuous: bool,
    pair: Option<[String; 2]>,
    replace_all: bool,
    phrases: Vec<String>,
    missing: Vec<(String, usize)>,
    pub(super) audition: Option<(usize, gpui::Task<()>)>,
    pub(super) focus: FocusHandle,
    pub(super) error: Option<String>,
    pub(super) busy: bool,
}

impl Edit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.rows.iter().any(|row| row.character.read(cx).is_composing() || row.text.iter().any(|field| field.read(cx).is_composing()))
    }

    fn focused_row(&self, window: &Window, cx: &App) -> Option<usize> {
        self.rows.iter().position(|row| std::iter::once(&row.character).chain(&row.text)
            .any(|input| input.read(cx).focus_handle(cx).is_focused(window)))
    }

    pub(super) fn lines(&self, cx: &App) -> Option<Vec<scenario::Line>> {
        if self.is_composing(cx) { return None; }
        Some(self.rows.iter().map(|row| scenario::Line {
            character: row.character.read(cx).text().to_owned(),
            text: row.text(cx),
        }).collect())
    }
}

#[derive(Clone, Copy)]
enum RowAction { Add, InsertBefore(usize), InsertAfter(usize), Duplicate(usize), Pick(usize), Play(usize), Remove(usize), Up(usize), Down(usize), AddTextLine(usize), RemoveTextLine(usize, usize), SavePhrase(usize), UsePhrase(usize) }

fn make_row(line: scenario::Line, theme: ThemeKind, cx: &mut Context<Gallery>) -> Row {
    Row {
        character: cx.new(|cx| TextInput::new(line.character, theme, cx)),
        text: line.text.split('\n').map(|s| cx.new(|cx| TextInput::new(s.to_owned(), theme, cx))).collect(),
    }
}

// Rows can be created in the main window before the floating editor exists.
fn submit(view: &mut Gallery, _: &text_input::Submit, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.scenario_edit else { return };
    if edit.busy || edit.is_composing(cx) { return; }
    let Some(index) = edit.focused_row(window, cx) else { return };
    cx.stop_propagation();
    let row = &edit.rows[index];
    if row.character.read(cx).focus_handle(cx).is_focused(window) {
        window.focus(&row.text[0].read(cx).focus_handle(cx));
        edit.refresh_missing(&view.project, cx);
        cx.notify();
    } else if let Some(line) = row.text.iter().position(|field| field.read(cx).focus_handle(cx).is_focused(window)) {
        if let Some(next) = row.text.get(line + 1) {
            window.focus(&next.read(cx).focus_handle(cx));
        } else if !row.blank(cx) {
            row_action(view, RowAction::InsertAfter(index), window, cx);
        } else if index + 1 < edit.rows.len() {
            remove_blank(view, index, false, window, cx);
        }
    }
}

pub(super) fn open(view: &mut Gallery, lines: Vec<scenario::Line>, window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("dialogue")) { return; }
    let theme = view.theme;
    let focus = cx.focus_handle();
    let character = selected_voice(view).map_or_else(String::new, |(name, _)| name.clone());
    let lines = if lines.is_empty() { vec![scenario::Line { character, text: String::new() }] } else { lines };
    let missing = missing_speakers(lines.iter().map(|line| line.character.as_str()), &view.project);
    let rows = lines.into_iter().map(|line| make_row(line, theme, cx)).collect::<Vec<_>>();
    window.focus(&rows[0].character.read(cx).focus_handle(cx));
    view.scenario_edit = Some(Edit {
        rows, picker: None, scroll: Default::default(), continuous: false, pair: None, replace_all: false, phrases: Vec::new(), missing,
        audition: None, focus, error: None, busy: false,
    });
    view.editing = None;
    view.dialogue_menu_open = false;
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    if view.scenario_edit.as_ref().is_some_and(|edit| edit.busy) { return; }
    view.scenario_edit = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn missing_speakers<'a>(names: impl Iterator<Item = &'a str>, project: &crate::document::Project) -> Vec<(String, usize)> {
    let mut seen = std::collections::HashSet::new();
    names.enumerate().filter(|(_, name)| !project.voice_characters.contains_key(*name) && seen.insert(*name))
        .map(|(index, name)| (name.to_owned(), index)).collect()
}

impl Edit {
    pub(super) fn refresh_missing(&mut self, project: &crate::document::Project, cx: &App) {
        self.missing = missing_speakers(self.rows.iter().map(|row| row.character.read(cx).text()), project);
    }
}

#[derive(Debug, PartialEq, Eq)]
struct ProofreadIssue {
    row: usize,
    message: String,
}

fn proofread_issues(lines: &[scenario::Line]) -> Vec<ProofreadIssue> {
    let mut issues = Vec::new();
    let mut speakers = std::collections::HashMap::<String, (String, usize)>::new();
    for (row, line) in lines.iter().enumerate() {
        let mut stack = Vec::new();
        for bracket in line.text.chars() {
            match bracket {
                '(' | '（' | '[' | '［' | '「' | '『' | '{' | '｛' => stack.push(bracket),
                ')' | '）' | ']' | '］' | '」' | '』' | '}' | '｝' => {
                    let expected = match bracket { ')' => '(', '）' => '（', ']' => '[', '］' => '［', '」' => '「', '』' => '『', '}' => '{', _ => '｛' };
                    if stack.pop() != Some(expected) {
                        issues.push(ProofreadIssue { row, message: "閉じ括弧に対応する開き括弧がありません".into() });
                    }
                }
                _ => (),
            }
        }
        if !stack.is_empty() {
            issues.push(ProofreadIssue { row, message: "開き括弧が閉じられていません".into() });
        }
        let name = line.character.trim();
        if !name.is_empty() {
            let key = name.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
            if let Some((first, first_row)) = speakers.get(&key) {
                if first != name {
                    issues.push(ProofreadIssue { row, message: format!("話者表記の揺れ: 「{first}」（{}行目）", first_row + 1) });
                }
            } else {
                speakers.insert(key, (name.to_owned(), row));
            }
        }
        if row > 0 && !line.text.trim().is_empty() && line.text.trim() == lines[row - 1].text.trim() {
            issues.push(ProofreadIssue { row, message: "直前のセリフと重複しています".into() });
        }
    }
    issues
}

#[test]
fn proofread_detects_brackets_duplicates_and_speaker_variants() {
    let lines = [
        scenario::Line { character: "花 子".into(), text: "同じ（".into() },
        scenario::Line { character: "花子".into(), text: "同じ".into() },
        scenario::Line { character: "花子".into(), text: "同じ".into() },
        scenario::Line { character: "別".into(), text: "）".into() },
    ];
    let issues = proofread_issues(&lines);
    assert_eq!(issues.iter().map(|issue| (issue.row, issue.message.as_str())).collect::<Vec<_>>(), [
        (0, "開き括弧が閉じられていません"),
        (1, "話者表記の揺れ: 「花 子」（1行目）"),
        (2, "話者表記の揺れ: 「花 子」（1行目）"),
        (2, "直前のセリフと重複しています"),
        (3, "閉じ括弧に対応する開き括弧がありません"),
    ]);
}
#[test]
fn missing_speakers_list_only_first_occurrence_and_keep_draft_order() {
    let mut project = crate::document::Project::sample();
    project.voice_characters = serde_json::from_str(r#"{"A":3}"#).unwrap();
    let names = ["声2", "A", "声1", "声2", "", "A", ""];
    assert_eq!(missing_speakers(names.into_iter(), &project),
        [("声2".into(), 0), ("声1".into(), 2), (String::new(), 4)]);
}

fn delete_empty_line(view: &mut Gallery, previous: bool, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &view.scenario_edit else { return };
    if edit.busy { return; }
    if let Some(index) = edit.rows.iter().position(|row| row.blank(cx)
        && row.text[0].read(cx).focus_handle(cx).is_focused(window) && !row.text[0].read(cx).is_composing())
    {
        remove_blank(view, index, previous, window, cx);
        window.prevent_default();
        cx.stop_propagation();
    }
}

fn remove_blank(view: &mut Gallery, index: usize, previous: bool, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.scenario_edit else { return };
    if !edit.rows[index].blank(cx) || (previous && index == 0) || (!previous && index + 1 == edit.rows.len()) { return; }
    edit.audition = None;
    edit.rows.remove(index);
    edit.refresh_missing(&view.project, cx);
    edit.scroll.scroll_to_item(if previous { index - 1 } else { index });
    let target = if previous { edit.rows[index - 1].text.last().unwrap() } else { &edit.rows[index].text[0] };
    target.update(cx, |field, cx| field.set_caret(if previous { field.text().len() } else { 0 }, cx));
    window.focus(&target.read(cx).focus_handle(cx));
    edit.picker = None;
    edit.error = None;
    cx.notify();
}

fn audition(view: &mut Gallery, index: usize, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("speech") && view.packages.enabled("dialogue")) { return; }
    let Some(edit) = &mut view.scenario_edit else { return };
    if edit.busy || edit.is_composing(cx) { return; }
    edit.error = None;
    edit.picker = None;
    cx.notify();
    if edit.audition.take().is_some() { return; }
    let volume = view.preview_volume;
    if view.preview_muted || volume == 0 {
        edit.error = Some("プレビューのミュートを解除し、音量を上げてください。".into());
        return;
    }
    // Read one line at a time so edits to later lines are heard during continuous playback.
    let task = cx.spawn(async move |this, cx| {
        let mut next = index;
        let error = loop {
            let Ok(request) = this.update(cx, |view, cx| {
                let edit = view.scenario_edit.as_mut()?;
                let (playing, _) = edit.audition.as_mut()?;
                if next != index && !edit.continuous { return None; }
                let (row, text) = loop {
                    let row = edit.rows.get(next)?;
                    let text = row.text(cx);
                    if !text.trim().is_empty() { break (row, text); }
                    if !edit.continuous { return None; }
                    next += 1;
                };
                *playing = next;
                edit.scroll.scroll_to_item(next);
                cx.notify();
                let name = row.character.read(cx).text();
                let Some(profile) = view.project.voice_characters.get(name) else {
                    return Some(Err(format!("話者「{name}」が登録されていません。")));
                };
                let reading = scenario::spoken_text(&text, &view.project.pronunciation).into_owned();
                Some(Ok((reading, profile.source().clone(), profile.settings())))
            }) else { return };
            let Some(request) = request else { break None };
            let result = match request {
                Err(error) => Err(error),
                Ok((text, source, (speaker, tuning))) => {
                    let wav = cx.background_executor().spawn(async move {
                        crate::voice::audition(&source, &text, false, speaker, tuning, None)
                    }).await;
                    crate::audio::Audition::play(wav, volume, gpui::Timer::after).await
                }
            };
            if let Err(error) = result { break Some(format!("{}行目：{error}", next + 1)); }
            next += 1;
        };
        let _ = this.update(cx, |view, cx| {
            if let Some(edit) = &mut view.scenario_edit {
                edit.audition = None;
                edit.error = error;
                cx.notify();
            }
        });
    });
    edit.audition = Some((index, task));
}

fn change_pair(view: &mut Gallery, slot: Option<usize>, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &view.scenario_edit else { return };
    if edit.busy || edit.is_composing(cx) { return; }
    let project = &view.project;
    let initial = if slot.is_none() && edit.pair.is_none() {
        let Some((first, _)) = selected_voice(view) else { return };
        let Some(second) = project.voice_characters.keys().find(|name| *name != first) else { return };
        Some([first.clone(), second.clone()])
    } else { None };
    let edit = view.scenario_edit.as_mut().unwrap();
    if let Some(slot) = slot {
        let Some(pair) = &mut edit.pair else { return };
        if project.voice_characters.len() == 2 {
            pair.swap(0, 1);
        } else {
            let Some(mut next) = super::dialogue::adjacent_speaker(project, &pair[slot], false, true) else { return };
            if next == &pair[1 - slot] {
                next = super::dialogue::adjacent_speaker(project, next, false, true).unwrap();
            }
            pair[slot] = next.clone();
        }
    } else {
        edit.pair = initial;
    }
    if let Some(pair) = &edit.pair && let [row] = edit.rows.as_slice() && row.blank(cx) {
        row.character.update(cx, |input, cx| input.set_text(pair[0].clone(), cx));
        window.focus(&row.text[0].read(cx).focus_handle(cx));
        edit.refresh_missing(project, cx);
    }
    cx.notify();
}

fn next_speaker<'a>(pair: &'a [String; 2], current: &str) -> &'a str {
    &pair[usize::from(current == pair[0])]
}

fn dialogue_label(line: &str) -> Option<(&str, &str)> {
    let (at, delimiter) = line.match_indices([':', '：', ',', '，', '「', '『']).next()?;
    let name = line[..at].trim();
    let body = line[at + delimiter.len()..].trim();
    let body = match delimiter {
        "「" => body.strip_suffix('」')?,
        "『" => body.strip_suffix('』')?,
        ":" if body.starts_with("//") || name.ends_with(|c: char| c.is_ascii_digit()) && body.starts_with(|c: char| c.is_ascii_digit()) => return None,
        _ => body,
    };
    (!name.is_empty() && !body.is_empty()).then_some((name, body))
}

fn alternating_lines(input: &str, pair: &[String; 2], previous: &str) -> Vec<scenario::Line> {
    let mut next = next_speaker(pair, previous);
    input.trim_start_matches('\u{feff}').split(['\r', '\n']).map(str::trim).filter(|line| !line.is_empty()).map(|line| {
        let (character, text) = dialogue_label(line).unwrap_or((next, line));
        if pair.iter().any(|name| name == character) {
            next = next_speaker(pair, character);
        }
        scenario::Line { character: character.into(), text: text.into() }
    }).collect()
}

#[test]
fn alternating_paste_respects_explicit_speakers_and_quoted_speech() {
    let pair = ["霊夢".into(), "魔理沙".into()];
    let lines = alternating_lines("始めよう\r\n\n魔理沙「『本当？』」\n魔理沙：もう一つ\nゲスト: はい\n「時刻：10:30」\n霊夢『次』\n続き", &pair, "霊夢");
    assert_eq!(lines.iter().map(|line| (line.character.as_str(), line.text.as_str())).collect::<Vec<_>>(), [
        ("魔理沙", "始めよう"), ("魔理沙", "『本当？』"), ("魔理沙", "もう一つ"), ("ゲスト", "はい"),
        ("霊夢", "「時刻：10:30」"), ("霊夢", "次"), ("魔理沙", "続き"),
    ]);
    assert_eq!(next_speaker(&pair, ""), "霊夢");
    assert_eq!(dialogue_label("霊夢, こんにちは"), Some(("霊夢", "こんにちは")));
    assert_eq!(dialogue_label("今日は12:30から"), None);
    assert_eq!(dialogue_label("https://example.org"), None);
}

fn row_action(view: &mut Gallery, action: RowAction, window: &mut Window, cx: &mut Context<Gallery>) {
    let character = (matches!(action, RowAction::Add) && view.scenario_edit.as_ref().is_some_and(|edit| edit.pair.is_none()))
        .then(|| selected_voice(view).map_or_else(String::new, |(name, _)| name.clone()));
    let Some(edit) = &mut view.scenario_edit else { return };
    if edit.busy || edit.is_composing(cx) { return; }
    let picker = edit.picker.take();
    if !matches!(action, RowAction::Play(_)) { edit.audition = None; }
    match action {
        RowAction::Play(index) => return audition(view, index, cx),
        RowAction::Pick(index) => edit.picker = (picker != Some(index)).then_some(index),
        RowAction::SavePhrase(index) => {
            let phrase = edit.rows[index].text(cx);
            if !phrase.trim().is_empty() && !edit.phrases.contains(&phrase) { edit.phrases.push(phrase); }
        }
        RowAction::UsePhrase(index) => {
            let Some(phrase) = edit.phrases.get(index) else { return };
            let character = edit.rows.last().map_or_else(String::new, |row| row.character.read(cx).text().to_owned());
            let row = make_row(scenario::Line { character, text: phrase.clone() }, view.theme, cx);
            window.focus(&row.text[0].read(cx).focus_handle(cx));
            edit.rows.push(row);
            edit.scroll.scroll_to_item(edit.rows.len() - 1);
        }
        RowAction::Add | RowAction::InsertBefore(_) | RowAction::InsertAfter(_) | RowAction::Duplicate(_) => {
            let (at, character, text) = match action {
                RowAction::InsertBefore(i) | RowAction::InsertAfter(i) | RowAction::Duplicate(i) => {
                    let source = &edit.rows[i];
                    let at = if matches!(action, RowAction::InsertBefore(_)) { i } else { i + 1 };
                    let text = if matches!(action, RowAction::Duplicate(_)) { source.text(cx) } else { String::new() };
                    let current = source.character.read(cx).text();
                    let name = match (&edit.pair, action) {
                        (Some(pair), RowAction::InsertAfter(_)) => next_speaker(pair, current),
                        _ => current,
                    };
                    (at, name.to_owned(), text)
                }
                _ => {
                    let name = edit.pair.as_ref().map_or_else(|| character.unwrap_or_default(), |pair| {
                        next_speaker(pair, edit.rows.last().map_or("", |row| row.character.read(cx).text())).to_owned()
                    });
                    (edit.rows.len(), name, String::new())
                }
            };
            let row = make_row(scenario::Line { character, text }, view.theme, cx);
            window.focus(&row.text[0].read(cx).focus_handle(cx));
            edit.rows.insert(at, row);
            edit.scroll.scroll_to_item(at);
        }
        RowAction::Remove(index) => { edit.rows.remove(index); }
        RowAction::Up(index) if index > 0 => edit.rows.swap(index, index - 1),
        RowAction::Down(index) if index + 1 < edit.rows.len() => edit.rows.swap(index, index + 1),
        RowAction::AddTextLine(index) => {
            let field = cx.new(|cx| TextInput::new(String::new(), view.theme, cx));
            window.focus(&field.read(cx).focus_handle(cx));
            edit.rows[index].text.push(field);
        }
        RowAction::RemoveTextLine(index, line) if edit.rows[index].text.len() > 1 => {
            drop(edit.rows[index].text.remove(line));
        }
        _ => return,
    }
    edit.refresh_missing(&view.project, cx);
    edit.error = None;
    cx.notify();
}

fn action_button(label: &'static str, id: &'static str, palette: Palette, cx: &mut Context<Gallery>, action: RowAction, enabled: bool) -> gpui::Stateful<gpui::Div> {
    controls::button_with_state(id, label, palette.theme(), controls::ButtonState { enabled, ..Default::default() })
        .when(enabled, |button| {
            let callback: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| row_action(view, action.clone(), window, cx)));
            button.focusable().tab_stop(true).on_click(button_click_handler(callback.clone())).on_key_down(button_key_handler(callback))
        })
}

pub(super) fn dialog(edit: &Edit, project: &crate::document::Project, speech: bool, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    div().absolute().inset_0().occlude().bg(rgba(0x00000050)).flex().items_center().justify_center().p(px(12.))
        .child(crate::popup::movable(div().id("scenario-editor").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .w(px(760.)).max_w_full().border_1().border_color(palette.border).bg(palette.surface).shadow_sm()
            .capture_action(cx.listener(submit))
            .capture_action(cx.listener(|view, _: &text_input::Cancel, window, cx| {
                let Some(edit) = &view.scenario_edit else { return };
                if edit.is_composing(cx) || edit.rows.iter().any(|row| std::iter::once(&row.character)
                    .chain(&row.text).any(|field| field.read(cx).context_menu_open())) { return; }
                cx.stop_propagation();
                cancel(view, window, cx);
            }))
            .capture_action(cx.listener(|view, _: &text_input::Backspace, window, cx| delete_empty_line(view, true, window, cx)))
            .capture_action(cx.listener(|view, _: &text_input::Delete, window, cx| delete_empty_line(view, false, window, cx)))
            .capture_action(cx.listener(|view, _: &text_input::Paste, window, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
                {
                    let Some(edit) = &mut view.scenario_edit else { return };
                    if edit.busy || edit.is_composing(cx) { return; }
                    let tsv = text.contains('\t');
                    if !tsv && (edit.pair.is_none() || !text.contains(['\r', '\n'])) { return; }
                    let at = edit.focused_row(window, cx).unwrap_or(edit.rows.len());
                    let parsed = if tsv {
                        scenario::parse_spreadsheet(&text)
                    } else {
                        let previous = edit.rows[..at].last().map_or("", |row| row.character.read(cx).text());
                        Ok(alternating_lines(&text, edit.pair.as_ref().unwrap(), previous))
                    };
                    match parsed {
                        Ok(lines) if !lines.is_empty() => {
                            edit.audition = None;
                            let end = at + usize::from(edit.rows.get(at).is_some_and(|row| row.blank(cx)));
                            let rows = lines.into_iter().map(|line| make_row(line, view.theme, cx));
                            edit.rows.splice(at..end, rows);
                            edit.picker = None;
                            window.focus(&edit.rows[at].text[0].read(cx).focus_handle(cx));
                            edit.refresh_missing(&view.project, cx);
                            edit.error = None;
                            edit.scroll.scroll_to_item(at);
                        }
                        Ok(_) => (),
                        Err((line, reason)) => edit.error = Some(format!("貼り付けを読み込めません（{line}行目: {reason}）。")),
                    }
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .capture_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let modifiers = event.keystroke.modifiers;
                if view.shortcuts.action_for(key, modifiers) == Some(crate::shortcuts::Action::PlayPause)
                    && (modifiers.secondary() || modifiers.alt || key.starts_with('f') && key[1..].parse::<u8>().is_ok())
                    && let Some(edit) = &view.scenario_edit
                    && let Some(index) = edit.focused_row(window, cx)
                {
                    audition(view, index, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                let speaker = view.shortcuts.speaker_for(&view.project, key, modifiers);
                if speaker.is_none() && (!modifiers.secondary() || modifiers.alt
                    || !(key == "d" || (!modifiers.shift && matches!(key, "up" | "down")))) { return; }
                let Some(edit) = &mut view.scenario_edit else { return };
                if edit.busy || edit.is_composing(cx) { return; }
                let Some(index) = edit.focused_row(window, cx) else { return };
                let row = &edit.rows[index];
                let current = row.character.read(cx).text();
                if let Some(name) = speaker.or_else(|| super::dialogue::adjacent_speaker(&view.project, current, key == "up", key == "d"))
                    && name != current
                {
                    row.character.update(cx, |input, cx| input.set_text(name.clone(), cx));
                    edit.refresh_missing(&view.project, cx);
                    edit.audition = None;
                    edit.error = None;
                    cx.notify();
                }
                window.prevent_default();
                cx.stop_propagation();
            }))
            .child(controls::pane_header("シナリオ編集", theme).cursor(gpui::CursorStyle::OpenHand))
            .child(div().flex().flex_col().gap(px(6.)).p(px(12.)).text_size(px(12.))
                .child(div().flex().items_center().gap(px(16.))
                    .when(project.voice_characters.len() >= 2, |bar| bar.child(
                        super::dialog_checkbox("scenario-pair", "掛け合い", edit.pair.is_some(), palette,
                            cx.listener(|view, _, window, cx| change_pair(view, None, window, cx)))
                    ))
                    .child(super::dialog_checkbox("scenario-continuous", "連続再生", edit.continuous, palette, cx.listener(|view, _, _, cx| {
                        if let Some(edit) = &mut view.scenario_edit {
                            edit.continuous = !edit.continuous;
                            cx.notify();
                        }
                    })))
                    .child(super::dialog_checkbox("scenario-replace", "話者の選択時に同名の行も変更", edit.replace_all, palette, cx.listener(|view, _, _, cx| {
                        if let Some(edit) = &mut view.scenario_edit {
                            edit.replace_all = !edit.replace_all;
                            cx.notify();
                        }
                    }))))
                .when_some(edit.pair.as_ref(), |body, pair| body.child(
                    div().flex().items_center().gap(px(6.))
                        .children(pair.iter().enumerate().map(|(slot, name)| {
                            file_button(format!("{}：{name}", slot + 1), ("scenario-pair-speaker", slot), palette,
                                cx.listener(move |view, _, window, cx| change_pair(view, Some(slot), window, cx)))
                        }))
                        .child("クリックで話者変更　Enter・複数行貼り付けで交互に入力（話者指定優先）")
                ))
                .when(!edit.missing.is_empty(), |body| body.child(
                    div().id("missing-speakers").flex().flex_wrap().items_center().gap(px(4.)).max_h(px(78.)).overflow_y_scroll()
                        .child(if project.voice_characters.is_empty() { "キャラクター設定で話者を登録してください。" }
                            else { "未登録の話者をまとめて変更：" })
                        .when(!project.voice_characters.is_empty(), |bar| bar.children(edit.missing.iter().map(|(name, index)| {
                            let old = name.clone();
                            let label = if old.is_empty() { "（話者なし）".to_owned() } else { old.clone() };
                            let choose: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, _, cx| {
                                let Some(edit) = &mut view.scenario_edit else { return };
                                if edit.busy || edit.is_composing(cx) { return; }
                                edit.refresh_missing(&view.project, cx);
                                if let Some(&(_, index)) = edit.missing.iter().find(|(name, _)| name == &old) {
                                    edit.audition = None;
                                    edit.replace_all = true;
                                    edit.picker = Some(index);
                                    edit.scroll.scroll_to_item(index);
                                }
                                cx.notify();
                            }));
                            controls::combo_box_trigger(("missing-character", *index), label, theme, edit.picker == Some(*index))
                                .w(px(130.)).h(px(22.)).on_click(button_click_handler(choose.clone())).on_key_down(button_key_handler(choose))
                        })))
                ))
                .child(div().id("proofread").max_h(px(92.)).overflow_y_scroll().text_size(px(11.)).text_color(palette.muted)
                    .child("校正チェック（行をクリックして移動）")
                    .children(proofread_issues(&edit.lines(cx).unwrap_or_default()).into_iter().enumerate().map(|(index, issue)| {
                        let message = format!("{}行目: {}", issue.row + 1, issue.message);
                        let row = issue.row;
                        div().id(("proofread-issue", index)).cursor(gpui::CursorStyle::PointingHand)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if let Some(edit) = &mut view.scenario_edit {
                                    edit.scroll.scroll_to_item(row);
                                    if let Some(field) = edit.rows.get(row).and_then(|row| row.text.first()) {
                                        window.focus(&field.read(cx).focus_handle(cx));
                                    }
                                    cx.notify();
                                }
                            }))
                            .child(message)
                    }))
                    .children(edit.rows.iter().enumerate().map(|(row, item)| {
                        let text = item.text(cx);
                        let chars = text.chars().count();
                        div().child(format!("{}行目: {}文字・推定{}秒", row + 1, chars, (chars as f32 / 5.0).ceil() as usize))
                    })))
                .child(div().id("scenario-rows").track_scroll(&edit.scroll).flex().flex_col().gap(px(8.)).max_h(px(420.)).overflow_y_scroll()
                    .children(edit.rows.iter().enumerate().map(|(index, row)| {
                        let playing = edit.audition.as_ref().is_some_and(|(at, _)| *at == index);
                        div().id(("scenario-row", index)).flex().flex_shrink_0().items_start().gap(px(6.))
                            .child(div().w(px(150.)).flex_shrink_0().flex().flex_col()
                                .child(div().flex().child(div().flex_1().min_w_0().child(row.character.clone()))
                                    .child(action_button("▾", "scenario-voices", palette, cx, RowAction::Pick(index),
                                        !edit.busy && !project.voice_characters.is_empty())))
                                .when(edit.picker == Some(index), |column| column.child(
                                    controls::combo_box_popup(theme).id(("scenario-picker", index)).max_h(px(150.)).overflow_y_scroll()
                                        .children(project.voice_characters.keys().enumerate().map(|(n, name)| {
                                            let selected = row.character.read(cx).text() == name;
                                            let name = name.clone();
                                            let label = name.clone();
                                            let choose: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| {
                                                let Some(edit) = &mut view.scenario_edit else { return };
                                                if edit.busy || edit.is_composing(cx) { return; }
                                                let row = &edit.rows[index];
                                                if edit.replace_all {
                                                    let old = row.character.read(cx).text().to_owned();
                                                    for other in &edit.rows {
                                                        if other.character.read(cx).text() == old {
                                                            other.character.update(cx, |input, cx| input.set_text(name.clone(), cx));
                                                        }
                                                    }
                                                    edit.replace_all = false;
                                                } else {
                                                    row.character.update(cx, |input, cx| input.set_text(name.clone(), cx));
                                                }
                                                window.focus(&row.text[0].read(cx).focus_handle(cx));
                                                edit.refresh_missing(&view.project, cx);
                                                edit.picker = None;
                                                edit.error = None;
                                                cx.notify();
                                            }));
                                            controls::combo_box_option(("scenario-speaker", n), label, selected, theme)
                                                .on_click(button_click_handler(choose.clone()))
                                                .on_key_down(button_key_handler(choose))
                                        }))
                                )))
                            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.))
                                .children(row.text.iter().enumerate().map(|(line, field)| {
                                    div().flex().gap(px(4.)).child(div().flex_1().min_w_0().child(field.clone()))
                                        .child(action_button("行削除", "scenario-remove-text-line", palette, cx, RowAction::RemoveTextLine(index, line), !edit.busy && row.text.len() > 1))
                                }))
                                .child(action_button("改行を追加", "scenario-add-text-line", palette, cx, RowAction::AddTextLine(index), !edit.busy)))
                            .child(action_button(if playing { "停止" } else { "試聴" }, "scenario-play", palette, cx, RowAction::Play(index),
                                speech && !edit.busy && (playing || edit.audition.is_none())))
                            .child(action_button("↑", "scenario-up", palette, cx, RowAction::Up(index), !edit.busy && index > 0))
                            .child(action_button("↓", "scenario-down", palette, cx, RowAction::Down(index), !edit.busy && index + 1 < edit.rows.len()))
                            .child(div().flex().flex_col().gap(px(4.))
                                .child(action_button("前に挿入", "scenario-insert-before", palette, cx, RowAction::InsertBefore(index), !edit.busy))
                                .child(action_button("後に挿入", "scenario-insert-after", palette, cx, RowAction::InsertAfter(index), !edit.busy)))
                            .child(div().flex().flex_col().gap(px(4.))
                                .child(action_button("複製", "scenario-duplicate", palette, cx, RowAction::Duplicate(index), !edit.busy))
                                .child(action_button("定型文に保存", "scenario-save-phrase", palette, cx, RowAction::SavePhrase(index), !edit.busy))
                                .child(action_button("削除", "scenario-remove", palette, cx, RowAction::Remove(index), !edit.busy)))
                    })))
                .child(div().text_color(palette.muted).child("Enter：次のセリフを挿入　Ctrl+D：話者を順に切り替え　Ctrl+↑ / ↓：前後の話者"))
                .when(!edit.phrases.is_empty(), |body| body.child(div().flex().flex_wrap().items_center().gap(px(4.))
                    .child("定型文を末尾に追加")
                    .children(edit.phrases.iter().enumerate().map(|(index, phrase)| {
                        let title = phrase.chars().take(16).collect::<String>();
                        file_button(title, ("scenario-use-phrase",index), palette,
                            cx.listener(move |view,_,window,cx| row_action(view, RowAction::UsePhrase(index), window, cx)))
                    }))))
                .child(action_button("行を追加", "scenario-add", palette, cx, RowAction::Add, !edit.busy))
                .children(edit.error.as_ref().map(|error| div().text_color(palette.foreground).child(error.clone())))
                .when(edit.busy, |body| body.child(div().text_color(palette.muted).child("処理中…")))
            )
            .child(div().flex().justify_end().gap(px(6.)).px(px(12.)).pb(px(12.))
                .child(file_button("キャンセル", "cancel-scenario", palette, cx.listener(|view, _, window, cx| cancel(view, window, cx))))
                .child(file_button("下書き保存", "save-scenario-draft", palette, cx.listener(|view, _, window, cx| {
                    save_scenario_draft(view, window, cx);
                })))
                .when(speech, |row| row.child(file_button("生成", "generate-scenario", palette, cx.listener(|view, _, window, cx| {
                    generate_scenario(view, window, cx);
                })))))))
        .when(edit.busy, |overlay| overlay.child(div().absolute().inset_0().occlude()))
}
