use super::{Gallery, file_button, project_for_save, reset_scene_local_state, schedule_autosave, schedule_preview};
use crate::{document::Project, recovery};
use dynamic_aero2_for_gpui::{Palette, text_input::{TextInput, TextInputEvent}};
use gpui::{App, Context, Entity, FocusHandle, Focusable, IntoElement, PathPromptOptions, Subscription, Window, div, prelude::*, px};
use std::path::Path;

use crate::document::is_ymmp;

pub(super) fn load(path: &Path) -> Result<Project, String> {
    if is_ymmp(path) {
        crate::packages::require("interchange")?;
        crate::ymmp::import(path, Path::new(""))
    } else {
        Project::load(path)
    }
}

fn preserve_unsaved(view: &mut Gallery) -> Result<(), String> {
    if view.dirty {
        recovery::save(&project_for_save(&view.project, view.active_scene_index), &view.project_key, view.autosave_generation)?;
        view.recoveries = recovery::list();
    }
    Ok(())
}

fn replace_project(view: &mut Gallery, mut project: Project) -> Result<(), String> {
    preserve_unsaved(view)?;
    view.autosave_generation = view.autosave_generation.wrapping_add(1);
    view.active_scene_index = super::restore_active_scene(&mut project);
    view.project = project;
    discard_scene_copy(view);
    view.history = Default::default();
    view.scene_windows.clear();
    super::invalidate_media(view);
    reset_scene_local_state(view);
    view.dialogue_character = None;
    Ok(())
}

pub(super) fn load_recovery(view: &mut Gallery, path: &Path, window: &mut Window, cx: &mut Context<Gallery>) {
    view.open_menu = None;
    window.focus(&view.focus_handle);
    match Project::load(path) {
        Err(error) => super::report_project_error(view, "復旧データを読み込めませんでした", error),
        Ok(project) => match replace_project(view, project) {
            Err(error) => super::report_project_error(view, "現在のプロジェクトを復旧用に保存できませんでした", error),
            Ok(()) => {
                view.dirty = true;
                view.project_path = None;
                view.project_key = recovery::new_session_key();
                view.status = "復旧データを読み込みました";
                schedule_preview(view, cx);
            }
        },
    }
    cx.notify();
}

pub(super) fn discard_scene_copy(view: &mut Gallery) {
    // Scene indices are local to one project; ordinary media can still cross projects.
    if view.clipboard.as_ref().is_some_and(crate::clipboard::ClipCopy::references_scene) {
        view.clipboard = None;
    }
}

pub(super) struct VideoInfoEdit {
    pub(super) focus: FocusHandle,
    pub(super) create: bool,
    fields: [(Entity<TextInput>, Subscription); 5],
    error: Option<String>,
}

impl VideoInfoEdit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.fields.iter().any(|(field, _)| field.read(cx).is_composing())
    }
}

pub(super) fn create(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    open_video_info(view, true, window, cx);
}

pub(super) fn edit_video_info(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    open_video_info(view, false, window, cx);
}

fn open_video_info(view: &mut Gallery, create: bool, window: &mut Window, cx: &mut Context<Gallery>) {
    view.open_menu = None;
    view.dialogue_menu_open = false;
    let theme = view.theme;
    let (size, rate, color, audio_rate) = if create {
        let [width, height, fps] = view.new_project_video;
        ([width, height], [fps, 1], 0xff00_0000, view.new_project_audio_rate)
    } else {
        let p = &view.project;
        ([p.width, p.height], [p.frame_rate_num, p.frame_rate_den], p.background_argb, p.audio_sample_rate)
    };
    let [width, height] = size.map(|value| value.to_string());
    let [num, den] = rate;
    let fps = if den == 1 { num.to_string() } else { format!("{num}/{den}") };
    let fields = [width, height, fps, format!("#{color:08X}"), audio_rate.to_string()].map(|value| {
        let field = cx.new(|cx| TextInput::new(value, theme, cx));
        let subscription = cx.subscribe_in(&field, window, |view, _, event, window, cx| match event {
            TextInputEvent::Submit => confirm(view, window, cx),
            TextInputEvent::Cancel => cancel(view, window, cx),
        });
        (field, subscription)
    });
    window.focus(&fields[0].0.read(cx).focus_handle(cx));
    view.video_info_edit = Some(VideoInfoEdit { focus: cx.focus_handle(), create, fields, error: None });
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.video_info_edit = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn video_settings([width, height, fps]: [&str; 3]) -> Result<([u32; 2], [u32; 2]), &'static str> {
    let parse = |value: &str| crate::normalize_number(value).parse::<u32>().unwrap_or(0);
    let size = [parse(width), parse(height)];
    super::workspace::validate_video_size(size)?;
    let fps = crate::normalize_number(fps);
    let (num, den) = fps.split_once('/').unwrap_or((&fps, "1"));
    let [num, den] = [parse(num), parse(den)];
    if den == 0 || num < den || u64::from(num) > 240 * u64::from(den) {
        return Err("フレームレートは1〜240に相当する整数または分数で入力してください。");
    }
    Ok((size, [num, den]))
}

fn background_color(text: &str) -> Result<u32, &'static str> {
    crate::ymmp::parse_argb_hex(text.trim()).ok_or("背景色は #RRGGBB または #AARRGGBB で入力してください。")
}

fn confirm(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.video_info_edit else { return };
    if edit.is_composing(cx) { return; }
    let settings = video_settings(std::array::from_fn(|i| edit.fields[i].0.read(cx).text()))
        .and_then(|(size, rate)| {
            let background = background_color(edit.fields[3].0.read(cx).text())?;
            let audio_rate = crate::normalize_number(edit.fields[4].0.read(cx).text()).parse().ok()
                .filter(|&rate| crate::document::valid_audio_sample_rate(rate))
                .ok_or("音声サンプルレートは8000〜192000 Hzで指定してください。")?;
            Ok((size, rate, background, audio_rate))
        });
    let (size @ [width, height], rate @ [num, den], background, audio_rate) = match settings {
        Ok(settings) => settings,
        Err(error) => {
            edit.error = Some(error.into());
            cx.notify();
            return;
        }
    };
    if !edit.create {
        let previous_rate = [view.project.frame_rate_num, view.project.frame_rate_den];
        let result = view.project.timeline_video_edit(size, rate, background, audio_rate)
            .and_then(|command| command.map(|command| view.history.execute(&mut view.project, command)).transpose());
        match result {
            Ok(changed) => {
                cancel(view, window, cx);
                if changed.is_some() {
                    super::retime_timeline_cursor(view, previous_rate);
                    super::restart_playback_from_cursor(view, cx);
                    view.status = "動画設定を適用しました";
                    schedule_autosave(view, cx);
                }
            }
            Err(error) => {
                if let Some(edit) = &mut view.video_info_edit { edit.error = Some(error); }
                cx.notify();
            }
        }
        return;
    }
    let project = crate::workspace::with_characters(super::empty_timeline("無題".into(), size, rate, background, audio_rate));
    match replace_project(view, project) {
        Ok(()) => {
            view.project_path = None;
            view.project_key = recovery::new_session_key();
            view.dirty = false;
            view.status = "新規プロジェクトを作成しました";
            let video = if den == 1 { [width, height, num] } else { view.new_project_video };
            if view.new_project_video != video || view.new_project_audio_rate != audio_rate {
                view.new_project_video = video;
                view.new_project_audio_rate = audio_rate;
                super::save_workspace(view);
            }
            window.focus(&view.focus_handle);
            schedule_preview(view, cx);
        }
        Err(error) => {
            if let Some(edit) = &mut view.video_info_edit {
                edit.error = Some(format!("編集中のプロジェクトを保護できませんでした: {error}"));
            }
        }
    }
    cx.notify();
}

pub(super) fn dialog(edit: &VideoInfoEdit, dirty: bool, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let presets = [("1920×1080", "1920", "1080"), ("1080×1920", "1080", "1920"), ("3840×2160", "3840", "2160")]
        .into_iter().map(|(label, width, height)| file_button(label, label, palette,
            cx.listener(move |view, _, _, cx| {
                if let Some(edit) = &mut view.video_info_edit {
                    for ((field, _), value) in edit.fields.iter().zip([width, height]) {
                        field.update(cx, |input, cx| input.set_text(value, cx));
                    }
                    edit.error = None;
                    cx.notify();
                }
            })));
    let transparent = file_button("透明", "transparent-project-background", palette, cx.listener(|view, _, _, cx| {
        if let Some(edit) = &mut view.video_info_edit {
            edit.fields[3].0.update(cx, |input, cx| input.set_text("#00000000", cx));
            edit.error = None;
            cx.notify();
        }
    }));
    div().absolute().inset_0().occlude().bg(palette.surface)
        .child(crate::popup::movable(div().id("new-project").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
            .child(div().flex().flex_col().gap(px(8.)).p(px(12.)).text_size(px(12.))
                .child(div().flex().gap(px(6.)).children(presets))
                .children(["幅 (px)", "高さ (px)", "フレームレート (fps)"].into_iter().zip(&edit.fields[..3]).map(|(label, (field, _))| {
                    let bounds = match label {
                        "幅 (px)" | "高さ (px)" => Some((2., 8192.)),
                        "フレームレート (fps)" => Some((1., 240.)),
                        _ => None,
                    };
                    div().flex().items_center().gap(px(8.)).child(div().w(px(138.)).child(label))
                        .child(div().flex_1().when_some(bounds, |row, (min, max)| row.on_scroll_wheel(crate::wheel::field(cx, field, min, max, if max == 8192. { 2. } else { 1. }))).child(field.clone()))
                }))
                .child(div().flex().items_center().gap(px(8.)).child(div().w(px(138.)).child("背景色"))
                    .child(div().flex_1().child(edit.fields[3].0.clone())).child(transparent))
                .child(div().flex().items_center().gap(px(8.))
                    .child(div().w(px(138.)).child("音声 (Hz)"))
                    .child(div().flex_1().on_scroll_wheel(crate::wheel::field(cx, &edit.fields[4].0, 8000., 192000., 100.)).child(edit.fields[4].0.clone()))
                    .children(["44100", "48000"].map(|rate| file_button(rate, rate, palette,
                        cx.listener(move |view, _, _, cx| {
                            if let Some(edit) = &mut view.video_info_edit {
                                edit.fields[4].0.update(cx, |input, cx| input.set_text(rate, cx));
                                edit.error = None;
                                cx.notify();
                            }
                        })))))
                .when(dirty && edit.create, |body| body.child(div().text_color(palette.muted).child("未保存の編集は復旧一覧に残します。")))
                .children(edit.error.as_ref().map(|error| div().child(error.clone()))))
            .child(div().flex().justify_end().gap(px(6.)).px(px(12.)).pb(px(12.))
                .child(file_button("キャンセル", "cancel-new-project", palette, cx.listener(|view, _, window, cx| cancel(view, window, cx))))
                .child(file_button(if edit.create { "作成" } else { "適用" }, "confirm-video-info", palette, cx.listener(|view, _, window, cx| confirm(view, window, cx)))))))
}

#[cfg(test)]
mod tests {
    use super::{background_color, video_settings};

    #[test]
    fn new_project_rejects_invalid_video_settings() {
        assert_eq!(video_settings(["1080", " 1920 ", "30"]), Ok(([1080, 1920], [30, 1])));
        assert_eq!(video_settings(["1080", "1920", "30000/1001"]), Ok(([1080, 1920], [30000, 1001])));
        for fields in [["1079", "1920", "30"], ["0", "1080", "60"], ["1920", "8194", "60"], ["1920", "1080", "0"], ["1920", "1080", "241"], ["1920", "1080", "bad"], ["1920", "1080", "30/0"]] {
            assert!(video_settings(fields).is_err(), "{fields:?}");
        }
    }

    #[test]
    fn new_project_background_accepts_rgb_and_alpha() {
        assert_eq!(background_color(" #2288aa "), Ok(0xff22_88aa));
        assert_eq!(background_color("#802288aa"), Ok(0x8022_88aa));
        assert_eq!(background_color("#00000000"), Ok(0));
        for text in ["#000", "#+01234", "#XY22AABB", ""] {
            assert!(background_color(text).is_err(), "{text}");
        }
    }
}

pub(super) fn convert_file(format: &str, input: &Path, output: &Path) -> Result<Project, String> {
    convert_with_previous(format, input, output, None)
}

pub(super) fn convert_with_previous(format: &str, input: &Path, output: &Path, previous: Option<Project>) -> Result<Project, String> {
    if output.extension().is_none_or(|ext| !ext.eq_ignore_ascii_case("json")) || std::fs::symlink_metadata(output).is_ok() {
        return Err("変換先には未使用の .json ファイルを指定してください。".into());
    }
    let staging = crate::export::TemporaryAssets::create(output)?;
    crate::packages::require(match format {
        "psd" => "portrait",
        "vvproj" | "aisp" => "speech",
        "obs" => "recording",
        _ => "interchange",
    })?;
    let assets = if matches!(format, "psd" | "vvproj" | "aisp") {
        let dir = std::path::absolute(output).map_err(|e| e.to_string())?.with_added_extension("assets");
        std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Some(crate::export::TemporaryAssets(dir))
    } else { None };
    let project = match format {
        "ymmp" => crate::ymmp::import(input, output)?,
        "aup" => crate::exo::aup::import(input)?,
        "aup2" => crate::exo::import_aup2(input)?,
        "psd" => if let Some(mut project) = previous {
            crate::psd::refresh(&mut project, input, &assets.as_ref().unwrap().0)?;
            project
        } else { crate::psd::import(input, &assets.as_ref().unwrap().0)? },
        "obs" => crate::obs::import(input, output)?,
        "exo" => crate::exo::import(input, output)?,
        "object" => crate::exo::alias::import(input)?,
        "vvproj" | "aisp" => crate::vvproj::import(input, &assets.as_ref().unwrap().0, previous, format == "aisp")?,
        _ => return Err("PSD、OBS録画、EXO/AUP/AUP2、AviUtl 2 (.object)、VOICEVOX、AivisSpeech のいずれかを選択してください。".into()),
    };
    // Conversion may run for minutes. Publish without replacing a file created meanwhile.
    let temporary = staging.0.join("project.json");
    project.save(&temporary)?;
    std::fs::hard_link(temporary, output).map_err(|e| format!("{}: {e}", output.display()))?;
    if let Some(mut assets) = assets { assets.0.clear(); }
    Ok(project)
}

pub(super) fn convert(view: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) {
    if crate::file_menu::can_convert(view) { choose_project(view, true, cx); }
}

pub(super) fn open(view: &mut Gallery, _window: &mut Window, cx: &mut Context<Gallery>) {
    choose_project(view, false, cx);
}

fn choose_project(view: &mut Gallery, convert: bool, cx: &mut Context<Gallery>) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(if convert { "変換元を選択（vvproj は音声を再合成）" } else { "SVVMまたはYMM4のプロジェクトを開く" }.into()),
    });
    let key = view.project_key.clone();
    let generation = view.autosave_generation;
    cx.spawn(async move |this, cx| {
        let selection = receiver.await.map_err(|error| error.to_string())
            .and_then(|result| result.map_err(|error| error.to_string()));
        let result = match selection {
            Ok(Some(mut paths)) => {
                let Some(path) = paths.pop() else { return };
                if convert {
                    let name = path.with_extension("svvm.json");
                    let Ok(prompt) = this.update(cx, |_, cx| cx.prompt_for_new_path(
                        path.parent().unwrap_or(Path::new(".")), name.file_name().and_then(|s| s.to_str()))) else { return };
                    let Ok(Ok(Some(output))) = prompt.await else { return };
                    let _ = this.update(cx, |view, cx| {
                        view.status = "プロジェクトを変換中…";
                        cx.notify();
                    });
                    cx.background_executor().spawn(async move {
                        let extension = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
                        let format = match extension.as_str() {
                            "mkv" | "mov" | "mp4" | "flv" | "webm" | "ts" => "obs",
                            other => other,
                        };
                        convert_file(format, &path, &output).map(|project| (output, project))
                    }).await
                } else {
                    cx.background_executor().spawn(async move {
                        let project = load(&path)?;
                        Ok((path, project))
                    }).await
                }
            }
            Ok(None) => return,
            Err(error) => Err(error),
        };
        let _ = this.update(cx, |view, cx| {
            if view.project_key != key || view.autosave_generation != generation {
                return;
            }
            match result {
                Ok((path, project)) => {
                    if let Err(error) = replace_project(view, project) {
                        super::report_project_error(view, "編集中のプロジェクトを保護できませんでした", error);
                        cx.notify();
                        return;
                    }
                    if is_ymmp(&path) {
                        view.project_path = None;
                        view.project_key = recovery::new_session_key();
                        view.status = "YMM4プロジェクトを読み込みました。編集はSVVM形式で保存できます";
                        schedule_autosave(view, cx);
                    } else {
                        view.project_key = recovery::key_for_path(Some(&path));
                        view.project_path = Some(path);
                        view.dirty = false;
                        view.status = "プロジェクトを開きました";
                        schedule_preview(view, cx);
                    }
                }
                Err(error) => super::report_project_error(view, "プロジェクトを開けませんでした", error),
            }
            cx.notify();
        });
    })
    .detach();
}
