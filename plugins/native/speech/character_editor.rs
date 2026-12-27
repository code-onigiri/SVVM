use crate::voice::TuningFields as _;
use super::{ButtonAction, Gallery, button_click_handler, button_key_handler, file_button, schedule_autosave};
use crate::{document::{EditCommand, VoiceProfile}, voice::VoiceTuning};
use dynamic_aero2_for_gpui::{Palette, ThemeKind, controls, text_input::{TextInput, TextInputEvent}};
use gpui::{App, Context, Entity, FocusHandle, Focusable, IntoElement, Subscription, Window, div, prelude::*, px, rgba};
use std::{collections::BTreeMap, rc::Rc};
use crate::voice::Engine;

use crate::voice_defaults::{Defaults, Part};

const PARTS: [(Part, &str, &str); 3] = [
    (Part::Audio, "音声の設定をコピー", "音声設定を解除"),
    (Part::Caption, "字幕の設定をコピー", "字幕設定を解除"),
    (Part::Face, "表情の設定をコピー", "表情設定を解除"),
];

type Field = (Entity<TextInput>, Subscription);

struct Row {
    key: usize,
    name: Field,
    style: Field,
    engine: crate::voice::Engine,
    model: Field,
    voice: Field,
    layer: Option<Field>,
    color: Option<Field>,
    shortcut: Option<Field>,
    settings: Option<[Field; 11]>,
    defaults: Option<Box<Defaults>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind { Character, Pronunciation }

pub(super) struct Edit {
    rows: Vec<Row>,
    next_key: usize,
    kind: Kind,
    pub(super) focus: FocusHandle,
    error: Option<&'static str>,
    speakers: Vec<crate::voice::Speaker>,
    speakers_engine: Option<crate::voice::Engine>,
    loading: Option<gpui::Task<()>>,
    picker: Option<usize>,
    engine_picker: Option<usize>,
    choosing_folder: bool,
    copy_from: Option<(u64, Option<u64>, bool)>,
}

impl Edit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.rows.iter().any(|row| row.name.0.read(cx).is_composing() || row.style.0.read(cx).is_composing()
            || row.model.0.read(cx).is_composing() || row.voice.0.read(cx).is_composing()
            || row.layer.iter().any(|field| field.0.read(cx).is_composing())
            || row.color.iter().any(|field| field.0.read(cx).is_composing())
            || row.shortcut.iter().any(|field| field.0.read(cx).is_composing())
            || row.settings.iter().flatten().any(|field| field.0.read(cx).is_composing()))
    }
}

#[derive(Clone, Copy)]
enum Finish { Apply, Cancel }

#[derive(Clone)]
enum RowAction { Add, Duplicate(usize), Remove(usize) }

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    open_kind(view, Kind::Character, None, window, cx);
}

pub(super) fn open_pronunciation(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    open_kind(view, Kind::Pronunciation, None, window, cx);
}

fn synthesis_profile(line: &crate::document::VoiceLine, current: Option<&VoiceProfile>) -> VoiceProfile {
    let defaults = current.map_or_else(VoiceTuning::default, |profile| profile.settings().1);
    let tuning = line.custom_tuning.with_defaults(line.tuning.unwrap_or_default()).with_defaults(defaults);
    VoiceProfile::Configured {
        source: line.source.clone(), style: line.speaker, tuning, portrait: current.and_then(VoiceProfile::portrait).map(str::to_owned),
        defaults: current.and_then(VoiceProfile::defaults).cloned().map(Box::new),
    }
}

pub(super) fn from_voice(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = super::selected_clip_in_project(view) else { return };
    let pair = crate::regenerate::editor_pair(&view.project, clip);
    let audio = pair.map_or(clip, |(audio, _)| audio);
    let Some(line) = &audio.voice else { return };
    let source = (audio.id, pair.map(|(_, caption)| caption.id), audio.voice_face.is_some());
    let profile = synthesis_profile(line, view.project.voice_characters.get(&line.character));
    open_kind(view, Kind::Character, Some((line.character.clone(), profile)), window, cx);
    if let Some(edit) = &mut view.character_edit { edit.copy_from = Some(source); }
}

fn open_kind(view: &mut Gallery, kind: Kind, draft: Option<(String, VoiceProfile)>, window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("speech")) { return; }
    let theme = view.theme;
    let focus = cx.focus_handle();
    let mut edit = Edit { rows: Vec::new(), next_key: 0, kind, focus, error: None,
        speakers: Vec::new(), speakers_engine: None, loading: None, picker: None, engine_picker: None,
        choosing_folder: false, copy_from: None };
    if let Some((name, profile)) = &draft {
        edit.rows.push(make_row(0, name, &profile.settings().0.to_string(), Some(profile), theme, window, cx));
        edit.next_key = 1;
    }
    match kind {
        Kind::Character => for (name, style) in &view.project.voice_characters {
            if draft.as_ref().is_some_and(|(target, _)| target == name) { continue; }
            edit.rows.push(make_row(edit.next_key, name, &style.settings().0.to_string(), Some(style), theme, window, cx));
            edit.next_key += 1;
        },
        Kind::Pronunciation => for (name, reading) in &view.project.pronunciation {
            edit.rows.push(make_row(edit.next_key, name, reading, None, theme, window, cx));
            edit.next_key += 1;
        },
    }
    if let Some(row) = edit.rows.first() {
        window.focus(&row.name.0.read(cx).focus_handle(cx));
    } else {
        window.focus(&edit.focus);
    }
    view.character_edit = Some(edit);
    view.editing = None;
    view.dialogue_menu_open = false;
    cx.notify();
}

#[test]
fn synthesis_defaults_preserve_portrait_and_override_only_specified_parameters() {
    let current = VoiceProfile::Configured {
        source: crate::voice::Source::default(), style: 1, portrait: Some("/portrait".into()), defaults: None,
        tuning: VoiceTuning { pitch: Some(0.1), speed: Some(0.9), ..Default::default() },
    };
    let line = crate::document::VoiceLine {
        pronounce: None,
        speaker: 3, character: "A".into(), text: "声".into(), spoken_text: "こえ".into(),
        custom_style: true, custom_reading: true, timed_duration: None,
        source: Default::default(),
        tuning: Some(VoiceTuning { speed: Some(1.1), volume: Some(1.), ..Default::default() }),
        custom_tuning: VoiceTuning { volume: Some(0.), ..Default::default() },
    };
    let profile = synthesis_profile(&line, Some(&current));
    let (style, tuning) = profile.settings();
    assert_eq!((style, tuning.speed, tuning.volume, tuning.pitch), (3, Some(1.1), Some(0.), Some(0.1)));
    assert_eq!(profile.portrait(), Some("/portrait"));
    let new = synthesis_profile(&line, None);
    assert_eq!(new.settings().1.pitch, None);
    assert_eq!(new.portrait(), None);
}

fn make_row(key: usize, name: &str, style: &str, profile: Option<&VoiceProfile>, theme: ThemeKind, window: &mut Window, cx: &mut Context<Gallery>) -> Row {
    let make_input = |text: String, window: &mut Window, cx: &mut Context<Gallery>| {
        let input = cx.new(|cx| TextInput::new(text, theme, cx));
        let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
            TextInputEvent::Submit => finish(view, Finish::Apply, window, cx),
            TextInputEvent::Cancel => cancel(view, window, cx),
        });
        (input, subscription)
    };
    let source = profile.map(VoiceProfile::source).cloned().unwrap_or_default();
    Row {
        key, name: make_input(name.to_owned(), window, cx), style: make_input(style.to_owned(), window, cx),
        engine: source.engine, model: make_input(source.model, window, cx), voice: make_input(source.voice, window, cx),
        layer: profile.map(|profile| make_input(profile.defaults().map_or(0, |defaults| defaults.layer).to_string(), window, cx)),
        color: profile.map(|profile| make_input(profile.defaults().and_then(|defaults| defaults.color).map_or_else(String::new, |color| format!("#{color:08X}")), window, cx)),
        shortcut: profile.map(|profile| make_input(profile.defaults().and_then(|defaults| defaults.shortcut).map_or_else(String::new, |key| key.label()), window, cx)),
        defaults: profile.and_then(VoiceProfile::defaults).cloned().map(Box::new),
        settings: profile.map(|profile| {
            let t = profile.settings().1;
            let [speed, pitch, intonation, volume] = [t.speed, t.pitch, t.intonation, t.volume]
                .map(|value| make_input(value.map_or_else(String::new, |v| v.to_string()), window, cx));
            let [pre, post, pause] = [t.pre_phoneme_length, t.post_phoneme_length, t.pause_length_scale]
                .map(|value| make_input(value.map_or_else(String::new, |v| v.to_string()), window, cx));
            let morphing_style_id = make_input(t.morphing_style_id.map_or_else(String::new, |v| v.to_string()), window, cx);
            let morphing_rate = make_input(t.morphing_rate.map_or_else(String::new, |v| v.to_string()), window, cx);
            [speed, pitch, intonation, volume, pre, post, pause, morphing_style_id, morphing_rate,
                make_input(t.additional_time.map_or_else(String::new, |v| v.to_string()), window, cx),
                make_input(profile.portrait().unwrap_or_default().into(), window, cx)]
        }),
    }
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    finish(view, Finish::Cancel, window, cx);
}

fn finish(view: &mut Gallery, action: Finish, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.character_edit else { return };
    if matches!(action, Finish::Cancel) {
        view.character_edit = None;
        window.focus(&view.focus_handle);
        cx.notify();
        return;
    }
    if edit.choosing_folder || edit.is_composing(cx) { return; }
    match edit.kind {
        Kind::Character => {
            let mut characters = BTreeMap::new();
            for row in &edit.rows {
                let name = row.name.0.read(cx).text().to_owned();
                if name.trim().is_empty() {
                    edit.error = Some("キャラクター名を入力してください。"); cx.notify(); return;
                }
                let Ok(style) = crate::normalize_number(row.style.0.read(cx).text()).parse::<u32>() else {
                    edit.error = Some("スタイルIDは0以上の整数で入力してください。"); cx.notify(); return;
                };
                let layer = row.layer.as_ref().and_then(|field| {
                    crate::normalize_number(field.0.read(cx).text()).parse::<u16>().ok()
                });
                let Some(layer @ 0..=500) = layer else {
                    edit.error = Some("レイヤーは0〜500の整数で入力してください。"); cx.notify(); return;
                };
                let fields = row.settings.as_ref().unwrap();
                let tuning = match VoiceTuning::from_fields(std::array::from_fn(|i| fields[i].0.read(cx).text()))
                    .and_then(|tuning| tuning.with_timing(std::array::from_fn(|i| fields[i + 4].0.read(cx).text())))
                    .and_then(|tuning| tuning.with_morphing(std::array::from_fn(|i| fields[i + 7].0.read(cx).text())))
                    .and_then(|tuning| tuning.with_additional_time(fields[9].0.read(cx).text())) {
                    Ok(tuning) => tuning,
                    Err(error) => { edit.error = Some(error); cx.notify(); return; }
                };
                let path = fields.last().unwrap().0.read(cx).text().trim();
                if !path.is_empty() && !std::path::Path::new(path).is_absolute() {
                    edit.error = Some("立ち絵フォルダーは絶対パスで入力してください。"); cx.notify(); return;
                }
                let portrait = (!path.is_empty()).then(|| path.to_owned());
                let color = match row.color.as_ref().map(|field| field.0.read(cx).text().trim()).filter(|text| !text.is_empty()) {
                    Some(text) => match crate::ymmp::parse_argb_hex(text) {
                        Some(color) => Some(color),
                        None => { edit.error = Some("色は #RRGGBB または #AARRGGBB で入力してください。"); cx.notify(); return; }
                    },
                    None => None,
                };
                let shortcut_text = row.shortcut.as_ref().map(|field| field.0.read(cx).text().trim()).unwrap_or_default();
                let shortcut = if shortcut_text.is_empty() {
                    None
                } else {
                    match shortcut_text.parse::<crate::shortcuts::SpeakerKey>() {
                        Ok(key) => Some(key),
                        Err(_) => { edit.error = Some("ショートカットは Ctrl+1、Alt+1、Shift+F1 の形式で入力してください。"); cx.notify(); return; }
                    }
                };
                let previous_shortcut = row.defaults.as_ref().and_then(|defaults| defaults.shortcut);
                if let Some(key) = shortcut.filter(|key| Some(*key) != previous_shortcut) {
                    let duplicate = edit.rows.iter().filter(|other| other.key != row.key).any(|other| {
                        other.shortcut.as_ref().and_then(|field| field.0.read(cx).text().trim().parse::<crate::shortcuts::SpeakerKey>().ok()) == Some(key)
                    });
                    if duplicate || !view.shortcuts.speaker_key_available(key) {
                        edit.error = Some("ショートカットが重複しているか、エディターの操作に割り当てられています。"); cx.notify(); return;
                    }
                }
                let mut defaults = row.defaults.clone();
                if layer != 0 || defaults.is_some() {
                    defaults.get_or_insert_with(Default::default).layer = layer;
                }
                if color.is_some() || defaults.as_ref().is_some_and(|defaults| defaults.color.is_some()) {
                    defaults.get_or_insert_with(Default::default).color = color;
                }
                if shortcut != previous_shortcut {
                    if let Some(shortcut) = shortcut {
                        defaults.get_or_insert_with(Default::default).shortcut = Some(shortcut);
                    } else if let Some(defaults) = &mut defaults {
                        defaults.shortcut = None;
                    }
                }
                let defaults = defaults.filter(|d| !d.is_empty());
                let source = crate::voice::Source {
                    engine: row.engine,
                    model: row.model.0.read(cx).text().trim().to_owned(),
                    voice: row.voice.0.read(cx).text().trim().to_owned(),
                };
                if source.validate().is_err() || (source.engine == Engine::Irodori && style != 0) {
                    edit.error = Some("音声エンジンの設定を確認してください。");
                    cx.notify();
                    return;
                }
                let profile = if source.is_default() && tuning == VoiceTuning::default() && portrait.is_none() && defaults.is_none() { VoiceProfile::Style(style) }
                    else { VoiceProfile::Configured { source, style, tuning, portrait, defaults } };
                if characters.insert(name, profile).is_some() {
                    edit.error = Some("同じキャラクター名は登録できません。"); cx.notify(); return;
                }
            }
            if characters != view.project.voice_characters {
                if view.history.execute(&mut view.project, EditCommand::SetVoiceCharacters { characters }).is_err() {
                    edit.error = Some("キャラクター設定を適用できませんでした。"); cx.notify(); return;
                }
                view.status = "キャラクター設定を適用しました";
                schedule_autosave(view, cx);
            }
            crate::workspace::save_characters(view);
        }
        Kind::Pronunciation => {
            let mut pronunciation = BTreeMap::new();
            for row in &edit.rows {
                let name = row.name.0.read(cx).text().to_owned();
                let reading = row.style.0.read(cx).text().to_owned();
                if !crate::document::valid_pronunciation_value(&name) {
                    edit.error = Some("単語を1行で入力してください。"); cx.notify(); return;
                }
                if !crate::document::valid_pronunciation_value(&reading) {
                    edit.error = Some("読みを1行で入力してください。"); cx.notify(); return;
                }
                if pronunciation.insert(name, reading).is_some() {
                    edit.error = Some("同じ単語は登録できません。"); cx.notify(); return;
                }
            }
            if pronunciation != view.project.pronunciation {
                if view.history.execute(&mut view.project, EditCommand::SetPronunciation { pronunciation }).is_err() {
                    edit.error = Some("単語の読みを適用できませんでした。"); cx.notify(); return;
                }
                view.status = "Pronunciation applied";
                schedule_autosave(view, cx);
            }
        }
    }
    view.character_edit = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn choose_folder(view: &mut Gallery, field: Entity<TextInput>, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.character_edit else { return };
    if edit.choosing_folder || edit.is_composing(cx) { return; }
    edit.choosing_folder = true;
    edit.error = None;
    let focus = edit.focus.clone();
    window.focus(&focus);
    let fps = (view.project.frame_rate_num, view.project.frame_rate_den);
    let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: false, directories: true, multiple: false, prompt: Some("立ち絵フォルダーを選択".into()),
    });
    cx.notify();
    cx.spawn_in(window, async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut paths))) => cx.background_executor().spawn(async move {
                let Some(path) = paths.pop() else { return Ok(None) };
                crate::lipsync::Images::from_directory(&path, fps.0, fps.1)
                    .map_err(|_| "立ち絵を読み込めません。closed・open とまばたき画像の組（png / apng / gif）を確認してください。")?;
                path.into_os_string().into_string().map(Some).map_err(|_| "フォルダー名がUTF-8ではありません。")
            }).await,
            Ok(Ok(None)) => Ok(None),
            _ => Err("フォルダー選択画面を開けません。パスを直接入力してください。"),
        };
        let _ = this.update_in(cx, |view, window, cx| {
            let Some(edit) = view.character_edit.as_mut().filter(|edit| edit.focus == focus) else { return };
            edit.choosing_folder = false;
            match result {
                Ok(Some(path)) => field.update(cx, |input, cx| input.set_text(path, cx)),
                Ok(None) => {}
                Err(error) => edit.error = Some(error),
            }
            window.focus(&field.read(cx).focus_handle(cx));
            cx.notify();
        });
    }).detach();
}

fn import_zundamon(view: &mut Gallery, key: usize, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.character_edit else { return };
    if edit.kind != Kind::Character || edit.choosing_folder || edit.is_composing(cx) { return; }
    let Some(parent) = view.project_path.as_deref().and_then(std::path::Path::parent) else {
        edit.error = Some("先にプロジェクトを保存してください。");
        cx.notify();
        return;
    };
    let Some(field) = edit.rows.iter().find(|row| row.key == key)
        .and_then(|row| row.settings.as_ref()).and_then(|fields| fields.last()).map(|field| field.0.clone()) else { return };
    edit.choosing_folder = true;
    edit.error = None;
    let focus = edit.focus.clone();
    let parent = parent.to_owned();
    window.focus(&focus);
    let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true, directories: false, multiple: false, prompt: Some("立ち絵の PSD または ZIP を選択".into()),
    });
    cx.notify();
    cx.spawn_in(window, async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut paths))) => {
                if let Some(source) = paths.pop() {
                    cx.background_executor().spawn(async move {
                        crate::portrait::import_zundamon(&source, &parent)
                            .map_err(|_| "取り込めません。nix develop で起動し、口の差分がある PSD または ZIP を指定してください。")
                            .and_then(|path| path.into_os_string().into_string().map_err(|_| "フォルダー名がUTF-8ではありません。"))
                    }).await.map(Some)
                } else {
                    Ok(None)
                }
            }
            Ok(Ok(None)) => Ok(None),
            _ => Err("ファイル選択画面を開けません。"),
        };
        let _ = this.update_in(cx, |view, window, cx| {
            let Some(edit) = view.character_edit.as_mut().filter(|edit| edit.focus == focus) else { return };
            edit.choosing_folder = false;
            match result {
                Ok(Some(path)) => field.update(cx, |input, cx| input.set_text(path, cx)),
                Ok(None) => {}
                Err(error) => edit.error = Some(error),
            }
            window.focus(&field.read(cx).focus_handle(cx));
            cx.notify();
        });
    }).detach();
}

fn toggle_picker(view: &mut Gallery, key: usize, engine: Engine, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.character_edit else { return };
    if edit.is_composing(cx) { return; }
    edit.error = None;
    edit.engine_picker = None;
    // Dropping the task also cancels delivery of a stale catalog.
    edit.loading = None;
    if edit.picker == Some(key) {
        edit.picker = None;
    } else {
        edit.picker = Some(key);
        if edit.speakers_engine != Some(engine) {
            edit.speakers.clear();
            edit.loading = Some(cx.spawn(async move |this, cx| {
                let result = cx.background_executor().spawn(async move { crate::voice::speakers(engine) }).await;
                let _ = this.update(cx, |view, cx| {
                    let Some(edit) = &mut view.character_edit else { return };
                    edit.loading = None;
                    match result {
                        Ok(speakers) => {
                            edit.speakers = speakers;
                            edit.speakers_engine = Some(engine);
                        }
                        Err(_) => {
                            edit.picker = None;
                            edit.error = Some(if engine == Engine::Plugin {
                                "話者一覧を取得できません。プラグイン管理で音声プラグインを有効にしてください。"
                            } else { "話者一覧を取得できません。エンジンの起動と接続先を確認してください。" });
                        }
                    }
                    cx.notify();
                });
            }));
            edit.speakers_engine = None;
        }
    }
    cx.notify();
}

fn toggle_engines(view: &mut Gallery, key: usize, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.character_edit else { return };
    if edit.is_composing(cx) { return; }
    edit.loading = None;
    edit.picker = None;
    edit.engine_picker = (edit.engine_picker != Some(key)).then_some(key);
    edit.error = None;
    cx.notify();
}

fn choose_style(view: &mut Gallery, speaker: usize, style: usize, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.character_edit else { return };
    if edit.is_composing(cx) { return; }
    let Some(key) = edit.picker.take() else { return };
    let speaker = &edit.speakers[speaker];
    let id = speaker.styles[style].id;
    let source = &speaker.source;
    if let Some(row) = edit.rows.iter_mut().find(|row| row.key == key) {
        row.engine = source.engine;
        row.model.0.update(cx, |field, cx| field.set_text(source.model.clone(), cx));
        row.voice.0.update(cx, |field, cx| field.set_text(source.voice.clone(), cx));
        row.style.0.update(cx, |field, cx| field.set_text(id.to_string(), cx));
        if row.name.0.read(cx).text().trim().is_empty() {
            row.name.0.update(cx, |field, cx| field.set_text(speaker.name.clone(), cx));
        }
        window.focus(&row.name.0.read(cx).focus_handle(cx));
    } else {
        let profile = VoiceProfile::Configured {
            source: speaker.source.clone(), style: id, tuning: VoiceTuning::default(), portrait: None, defaults: None,
        };
        let row = make_row(key, &speaker.name, &id.to_string(), Some(&profile), view.theme, window, cx);
        edit.next_key += 1;
        window.focus(&row.name.0.read(cx).focus_handle(cx));
        edit.rows.push(row);
    }
    edit.error = None;
    cx.notify();
}

fn choose_engine(view: &mut Gallery, key: usize, engine: Engine, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.character_edit else { return };
    if edit.is_composing(cx) { return; }
    if key == edit.next_key { return toggle_picker(view, key, engine, cx); }
    edit.engine_picker = None;
    cx.notify();
    let Some(row) = edit.rows.iter_mut().find(|row| row.key == key) else { return };
    if row.engine == engine { return; }
    row.engine = engine;
    row.style.0.update(cx, |field, cx| field.set_text("0", cx));
    if let Some(fields) = &row.settings {
        for (input, _) in &fields[1..9] {
            input.update(cx, |field, cx| field.set_text(String::new(), cx));
        }
    }
    row.model.0.update(cx, |field, cx| field.set_text(if engine == Engine::StyleBertVits2 { "0" } else { "" }, cx));
    row.voice.0.update(cx, |field, cx| field.set_text(if engine == Engine::Irodori { "none" } else { "" }, cx));
}

fn set_default(view: &mut Gallery, index: usize, part: Part, source: Option<u64>, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.character_edit else { return };
    let row = &mut edit.rows[index];
    edit.error = None;
    if let Some(id) = source {
        let Some(clip) = view.project.tracks.iter().flat_map(|t| &t.clips).find(|clip| clip.id == id) else { return };
        if row.defaults.get_or_insert_with(Default::default).capture(part, clip).is_err() {
            edit.error = Some("このアイテムの設定をコピーできません。キーフレームと素材を確認してください。");
        }
    } else if let Some(defaults) = &mut row.defaults {
        defaults.clear(part);
    }
    cx.notify();
}

fn unique_copy_name(name: &str, exists: impl Fn(&str) -> bool) -> String {
    let base = if name.trim().is_empty() { "新しいキャラクター".into() } else { format!("{name} のコピー") };
    if !exists(&base) { return base; }
    (2..).map(|n| format!("{base} {n}")).find(|candidate| !exists(candidate)).unwrap()
}

#[test]
fn copied_character_names_skip_existing_names() {
    let names = ["A のコピー", "A のコピー 2", "A のコピー 4"];
    assert_eq!(unique_copy_name("A", |name| names.contains(&name)), "A のコピー 3");
    assert_eq!(unique_copy_name("", |_| false), "新しいキャラクター");
}

fn row_action(view: &mut Gallery, action: RowAction, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.character_edit else { return };
    edit.picker = None;
    edit.engine_picker = None;
    edit.loading = None;
    match action {
        RowAction::Add => {
            let key = edit.next_key;
            edit.next_key += 1;
            let profile = (edit.kind == Kind::Character).then_some(VoiceProfile::Style(0));
            let row = make_row(key, "", if profile.is_some() { "0" } else { "" }, profile.as_ref(), view.theme, window, cx);
            window.focus(&row.name.0.read(cx).focus_handle(cx));
            edit.rows.push(row);
        },
        RowAction::Duplicate(index) => {
            if edit.kind != Kind::Character || edit.is_composing(cx) { return; }
            let source = &edit.rows[index];
            let name = unique_copy_name(source.name.0.read(cx).text(), |candidate|
                edit.rows.iter().any(|row| row.name.0.read(cx).text() == candidate));
            let style = source.style.0.read(cx).text().to_owned();
            let source_profile = VoiceProfile::Configured {
                source: crate::voice::Source { engine: source.engine, model: source.model.0.read(cx).text().to_owned(), voice: source.voice.0.read(cx).text().to_owned() },
                style: style.parse().unwrap_or_default(), tuning: VoiceTuning::default(), portrait: None, defaults: None,
            };
            let mut row = make_row(edit.next_key, &name, &style, Some(&source_profile), view.theme, window, cx);
            edit.next_key += 1;
            row.defaults = source.defaults.clone();
            if let Some(defaults) = &mut row.defaults { defaults.shortcut = None; }
            fn fields(row: &Row) -> impl Iterator<Item = &Field> {
                row.layer.iter().chain(&row.color).chain(row.settings.iter().flatten())
            }
            for (target, original) in fields(&row).zip(fields(source)) {
                let text = original.0.read(cx).text().to_owned();
                target.0.update(cx, |field, cx| field.set_text(text, cx));
            }
            window.focus(&row.name.0.read(cx).focus_handle(cx));
            edit.rows.insert(index + 1, row);
        }
        RowAction::Remove(index) => { edit.rows.remove(index); }
    }
    edit.error = None;
    cx.notify();
}

fn action_button(label: &'static str, id: &'static str, palette: Palette, cx: &mut Context<Gallery>, action: RowAction) -> gpui::Stateful<gpui::Div> {
    let callback: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| row_action(view, action.clone(), window, cx)));
    controls::button_with_state(id, label, palette.theme(), Default::default())
        .focusable().tab_stop(true)
        .on_click(button_click_handler(callback.clone())).on_key_down(button_key_handler(callback))
}

pub(super) fn dialog(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let theme = palette.theme();
    let (title, name_label, value_label, help) = match edit.kind {
        Kind::Character => ("キャラクター設定", "キャラクター名", "スタイルID", "調声は空欄で既定値。エンジンを変更するとスタイルと話速・余韻以外の調声をリセットします。"),
        Kind::Pronunciation => ("単語の読み", "単語", "読み", "登録した単語の読みは、新しく生成する音声にのみ反映されます。字幕は変更されません。"),
    };
    div().absolute().inset_0().occlude().bg(rgba(0x00000050)).flex().items_center().justify_center().p(px(12.))
        .child(crate::popup::movable(div().id("voice-characters").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .w(px(if edit.kind == Kind::Character { 900. } else { 560. })).max_w_full().border_1().border_color(palette.border).bg(palette.surface).shadow_sm()
            .child(controls::pane_header(title, theme).cursor(gpui::CursorStyle::OpenHand))
            .child(div().flex().flex_col().gap(px(6.)).p(px(12.)).text_size(px(12.))
                .when(edit.choosing_folder, |panel| panel.child("立ち絵フォルダーを確認中…"))
                .when(!edit.choosing_folder, |panel| panel
                .child(div().text_color(palette.muted).child(help))
                    .child(div().flex().gap(px(6.)).child(div().flex_1().child(name_label))
                    .child(div().w(px(if edit.kind == Kind::Character { 84. } else { 140. })).child(value_label))
                    .when(edit.kind == Kind::Character, |header| header
                        .child(div().w(px(76.)).child("レイヤー"))
                        .child(div().w(px(60.)))
                        .children(["話速", "音高", "抑揚", "音量"].map(|label| div().w(px(76.)).child(label)))
                        .child(div().w(px(60.))))
                    .child(div().w(px(60.))))
                .child(div().id("character-rows").flex().flex_col().gap(px(6.)).max_h(px(280.)).overflow_y_scroll()
                    .children(edit.rows.iter().enumerate().map(|(index, row)| {
                        let key = row.key;
                        let engine = row.engine;
                        div().id(("character-row", row.key)).flex().flex_col().gap(px(4.)).flex_shrink_0()
                            .child(div().flex().items_center().gap(px(6.))
                                .child(div().flex_1().child(row.name.0.clone()))
                                .child(div().w(px(if row.settings.is_some() { 84. } else { 140. })).child(row.style.0.clone())
                                    .on_scroll_wheel(crate::wheel::field(cx, &row.style.0, 0., u32::MAX as f64, 1.)))
                                .when_some(row.layer.as_ref(), |fields, layer| fields.child(div().w(px(76.)).child(layer.0.clone())
                                    .on_scroll_wheel(crate::wheel::field(cx, &layer.0, 0., 500., 1.))))
                                .when(row.settings.is_some(), |fields| {
                                    let key = row.key;
                                    fields.child(file_button(if edit.picker == Some(key) { "閉じる" } else { "選択…" },
                                        "pick-character", palette, cx.listener(move |view, _, _, cx| toggle_picker(view, key, engine, cx))).w(px(60.)))
                                })
                                .children(row.settings.iter().flatten().take(4).enumerate().map(|(setting, field)| {
                                    let (min, max, step) = match setting {
                                        0 => (0.5, 2., 0.1),
                                        1 => (-0.15, 0.15, 0.01),
                                        _ => (0., 2., 0.1),
                                    };
                                    div().w(px(76.)).child(field.0.clone())
                                        .on_scroll_wheel(crate::wheel::field(cx, &field.0, min, max, step))
                                }))
                                .when(edit.kind == Kind::Character, |buttons| buttons.child(action_button(
                                    "複製", "character-duplicate", palette, cx, RowAction::Duplicate(index)).w(px(60.))))
                                .child(action_button("削除", "character-remove", palette, cx, RowAction::Remove(index)).w(px(60.))))
                            .children(row.settings.as_ref().map(|fields| div().flex().flex_col().gap(px(4.))
                                .child(div().flex().items_center().gap(px(6.))
                                    .child(div().w(px(92.)).child("音声エンジン"))
                                    .child(file_button(engine.label(), "character-engine", palette,
                                        cx.listener(move |view, _, _, cx| toggle_engines(view, key, cx))).w(px(150.)))
                                    .when(engine == Engine::StyleBertVits2, |bar| bar
                                        .child("モデルID").child(div().w(px(75.)).child(row.model.0.clone()))
                                        .child("話者名").child(div().flex_1().min_w_0().child(row.voice.0.clone())))
                                    .when(engine == Engine::Irodori, |bar| bar
                                        .child("音声名").child(div().w(px(120.)).child(row.voice.0.clone()))
                                        .child("声質の説明（none のみ）").child(div().flex_1().min_w_0().child(row.model.0.clone())))
                                    .when(engine == Engine::Plugin, |bar| bar
                                        .child("プラグインID").child(div().flex_1().min_w_0().child(row.model.0.clone()))
                                        .child("話者ID").child(div().w(px(100.)).child(row.voice.0.clone())))
                                    .when(engine == Engine::Coeiroink, |bar| bar
                                        .child("話者UUID（任意）").child(div().flex_1().min_w_0().child(row.voice.0.clone()))))
                                .when_some(row.color.as_ref(), |body, field| {
                                    let preview = crate::ymmp::parse_argb_hex(field.0.read(cx).text().trim());
                                    let input = field.0.clone();
                                    let clear = field.0.clone();
                                    body.child(div().flex().items_center().gap(px(6.))
                                        .child(div().w(px(92.)).flex_shrink_0().child("色"))
                                        .child(div().w(px(180.)).child(input))
                                        .child(div().w(px(22.)).h(px(22.)).rounded_sm().border_1().border_color(palette.border)
                                            .when_some(preview, |swatch, color| swatch.bg(rgba(color.rotate_left(8)))))
                                        .child(file_button("解除", "character-color-clear", palette, cx.listener(move |view, _, window, cx| {
                                            let Some(edit) = &mut view.character_edit else { return };
                                            if edit.is_composing(cx) { return; }
                                            clear.update(cx, |input, cx| input.set_text(String::new(), cx));
                                            edit.error = None;
                                            window.focus(&clear.read(cx).focus_handle(cx));
                                            cx.notify();
                                        }))))
                                })
                                .when_some(row.shortcut.as_ref(), |body, field| body.child(div().flex().items_center().gap(px(6.))
                                    .child(div().w(px(92.)).flex_shrink_0().child("ショートカット"))
                                    .child(div().w(px(180.)).child(field.0.clone()))
                                    .child(div().text_color(palette.muted).child("例: Ctrl+1 / 空欄で解除"))))
                                .child(div().flex().items_center().gap(px(6.))
                                    .children(["前の無音（秒）", "後の無音（秒）", "間の倍率", "モーフィングスタイルID", "モーフィング率（%）"].into_iter().zip(&fields[4..9]).enumerate().map(|(setting, (label, field))| {
                                        let setting = setting + 4;
                                        let (min, max, step) = match setting {
                                            4 | 5 => (0., 1.5, 0.1),
                                            6 => (0., 100., 0.1),
                                            7 => (-1., i32::MAX as f64, 1.),
                                            _ => (0., 100., 1.),
                                        };
                                        div().flex().flex_1().min_w_0().items_center().gap(px(4.))
                                            .child(div().w(px(92.)).flex_shrink_0().child(label))
                                            .child(div().flex_1().min_w_0().child(field.0.clone())
                                                .on_scroll_wheel(crate::wheel::field(cx, &field.0, min, max, step)))
                                    })))
                                .child({
                                    let folder = &fields.last().unwrap().0;
                                    let browse = folder.clone();
                                    let clear = folder.clone();
                                    div().flex().items_center().gap(px(6.))
                                        .child("余韻（秒）")
                                        .child(div().w(px(74.)).child(fields[9].0.clone())
                                            .on_scroll_wheel(crate::wheel::field(cx, &fields[9].0, -100_000., 100_000., 0.1)))
                                        .child("立ち絵フォルダー（任意）")
                                        .child(div().flex_1().min_w_0().child(folder.clone()))
                                        .child(file_button("参照…", "portrait-browse", palette,
                                            cx.listener(move |view, _, window, cx| choose_folder(view, browse.clone(), window, cx))))
                                        .when(edit.kind == Kind::Character, |buttons| {
                                            let key = row.key;
                                            buttons.child(file_button("ZIP/PSD取込…", "portrait-zundamon-import", palette,
                                                cx.listener(move |view, _, window, cx| import_zundamon(view, key, window, cx))))
                                        })
                                        .child(file_button("解除", "portrait-clear", palette, cx.listener(move |view, _, window, cx| {
                                            let Some(edit) = &mut view.character_edit else { return };
                                            if edit.is_composing(cx) { return; }
                                            clear.update(cx, |input, cx| input.set_text("", cx));
                                            edit.error = None;
                                            window.focus(&clear.read(cx).focus_handle(cx));
                                            cx.notify();
                                        })))
                                })
                                .when_some(edit.copy_from.filter(|_| row.key == 0), |body, (audio, caption, has_face)| {
                                    body.child(div().flex().gap(px(6.)).children(PARTS.into_iter().filter_map(|(part, label, _)| {
                                        let source = match part { Part::Audio => audio, Part::Caption => caption?, Part::Face if has_face => audio, Part::Face => return None };
                                        Some(file_button(label, label, palette, cx.listener(move |view, _, _, cx| set_default(view, index, part, Some(source), cx))))
                                    })))
                                })
                                .when_some(row.defaults.as_deref().filter(|defaults| PARTS.iter().any(|(part, _, _)| defaults.has(*part))), |body, defaults| {
                                    body.child(div().flex().items_center().gap(px(6.)).child("登録済み：")
                                        .children(PARTS.into_iter().filter(|(part, _, _)| defaults.has(*part)).map(|(part, _, label)| {
                                            file_button(label, label, palette, cx.listener(move |view, _, _, cx| set_default(view, index, part, None, cx)))
                                        })))
                                })))
                    })))
                .child(div().flex().gap(px(6.))
                    .child(action_button("追加", "character-add", palette, cx, RowAction::Add))
                    .when(edit.kind == Kind::Character, |buttons| buttons.child(file_button(
                        if edit.engine_picker == Some(edit.next_key) { "閉じる" } else { "エンジンから追加…" },
                        "add-engine-character", palette, cx.listener(|view, _, _, cx| {
                            if let Some(edit) = &view.character_edit { toggle_engines(view, edit.next_key, cx); }
                        })))))
                .when_some(edit.engine_picker, |panel, key| panel.child(div().flex().flex_wrap().gap(px(4.))
                    .children(Engine::ALL.into_iter().map(|engine| {
                        let choose: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, _, cx| choose_engine(view, key, engine, cx)));
                        controls::button_with_state(("character-engine-option", engine as usize), engine.label(), theme,
                            controls::ButtonState { selected: edit.rows.iter().any(|row| row.key == key && row.engine == engine), ..Default::default() })
                            .focusable().tab_stop(true).on_click(button_click_handler(choose.clone())).on_key_down(button_key_handler(choose))
                    }))))
                .when(edit.loading.is_some(), |body| body.child("話者一覧を取得中…"))
                .when(edit.picker.is_some() && !edit.speakers.is_empty(), |body| {
                    let target = edit.rows.iter().find(|r| Some(r.key) == edit.picker);
                    let current = target.and_then(|r| crate::normalize_number(r.style.0.read(cx).text()).parse::<u32>().ok());
                    body.child(div().child(target.map_or_else(|| "追加する話者とスタイル".to_owned(),
                        |r| format!("「{}」のスタイルを変更", r.name.0.read(cx).text()))))
                        .child(controls::combo_box_popup(theme).id("character-styles").max_h(px(180.)).overflow_y_scroll()
                            .children(edit.speakers.iter().enumerate().flat_map(|(i, speaker)| {
                                speaker.styles.iter().enumerate().map(move |(j, style)| (i, speaker, j, style))
                            }).enumerate().map(|(option, (i, speaker, j, style))| {
                                let choose: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, window, cx| {
                                    choose_style(view, i, j, window, cx);
                                }));
                                let selected = current == Some(style.id) && target.is_some_and(|row| {
                                    row.model.0.read(cx).text() == speaker.source.model
                                        && row.voice.0.read(cx).text() == speaker.source.voice
                                });
                                controls::combo_box_option(("character-style", option),
                                    format!("{} / {}（{}）", speaker.name, style.name, style.id), selected, theme)
                                    .flex_shrink_0().focusable().tab_stop(true)
                                    .focus(|s| s.border_color(palette.foreground))
                                    .on_click(button_click_handler(choose.clone())).on_key_down(button_key_handler(choose))
                            })))
                })
                .children(edit.error.map(|error| div().text_color(palette.foreground).child(error)))))
            .child(div().flex().justify_end().gap(px(6.)).px(px(12.)).pb(px(12.))
                .child(file_button("キャンセル", "cancel-voice-characters", palette, cx.listener(|view, _, window, cx| finish(view, Finish::Cancel, window, cx))))
                .when(!edit.choosing_folder, |row| row.child(file_button("適用", "apply-voice-characters", palette,
                    cx.listener(|view, _, window, cx| finish(view, Finish::Apply, window, cx))))))))
}
