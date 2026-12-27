use crate::{document::EditCommand, subtitles};
use gpui::{Context, PathPromptOptions, Window};
use std::path::Path;

use super::{Gallery, schedule_autosave};

pub(super) fn import(view: &mut Gallery, _window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("text")) { return; }
    use crate::{dialogue, scenario};
    view.scenario_error = None;
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    let fps_num = view.project.frame_rate_num;
    let fps_den = view.project.frame_rate_den;
    let voice_setup = view.project_path.as_deref().filter(|_| !view.project.voice_characters.is_empty())
        .and_then(|path| scenario::Placement::new(&view.project).ok()
            .map(|placement| (placement, view.project.voice_characters.clone(), dialogue::generated_voice_directory(path))));
    let preferred = super::insertion_layer(view, None);
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("字幕を読み込む（SRT・SUB・SBV・WebVTT・LRC・ASS）".into()),
    });
    cx.spawn(async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut paths))) => {
                let Some(path) = paths.pop() else { return };
                cx.background_executor().spawn(async move {
                    let cues = subtitles::read(&path, fps_num, fps_den)?;
                    let prepared = if let Some((placement, speakers, directory)) = voice_setup {
                        scenario::prepare_recognized_subtitles(placement, cues.clone(), &speakers, &directory)?
                    } else { None };
                    Ok((path, cues, prepared))
                }).await
            }
            Ok(Ok(None)) => return,
            Ok(Err(error)) => Err(format!("{error}")),
            Err(error) => Err(format!("{error}")),
        };
        let _ = this.update(cx, |view, cx| {
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation {
                return;
            }
            let result = result.and_then(|(path, cues, prepared)| {
                if let Some(mut prepared) = prepared {
                    let tracks = prepared.take_tracks(&view.project)?;
                    let (id, _) = dialogue::place_tracks(&mut view.project, &mut view.history, tracks, view.auto_portrait, preferred)
                        .map_err(|error| error.to_string())?;
                    prepared.keep_audio();
                    super::select_only(view, Some(id));
                    view.reveal_selected_layer();
                } else {
                    let tracks = subtitles::import_tracks(&view.project, cues, &path)?;
                    view.history.execute(&mut view.project, EditCommand::AddTracks { tracks })
                        .map_err(|error| error.to_string())?;
                }
                Ok(())
            });
            match result {
                Ok(()) => {
                    view.status = "字幕を読み込みました";
                    view.scenario_error = None;
                    schedule_autosave(view, cx);
                }
                Err(error) => {
                    view.status = "字幕を読み込めませんでした";
                    view.scenario_error = Some(error);
                }
            }
            cx.notify();
        });
    }).detach();
}

pub(super) fn import_voice(view: &mut Gallery, ymmp: bool, cx: &mut Context<Gallery>) {
    if !(crate::file_menu::can_import_voice(view, ymmp)) { return; }
    use crate::{dialogue, scenario};
    let setup = (|| -> Result<_, String> {
        let path = view.project_path.as_deref().ok_or("先にプロジェクトを保存してください。")?;
        let (name, _) = dialogue::selected_voice(view).ok_or("キャラクター設定から話者を追加してください。")?;
        Ok((scenario::Placement::new(&view.project)?, name.clone(), dialogue::generated_voice_directory(path)))
    })();
    let (placement, default, directory) = match setup {
        Ok(setup) => setup,
        Err(error) => {
            view.scenario_error = Some(error);
            cx.notify();
            return;
        }
    };
    let speakers = view.project.voice_characters.clone();
    let preferred = super::insertion_layer(view, None);
    let fps = (view.project.frame_rate_num, view.project.frame_rate_den);
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true, directories: false, multiple: false,
        prompt: Some(if ymmp { "セリフを再合成するYMMPを選択" } else { "音声を生成する字幕を選択（SRT・SUB・SBV・WebVTT・LRC・ASS）" }.into()),
    });
    view.scenario_error = None;
    view.dialogue_busy = true;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut paths))) if !paths.is_empty() => {
                let path = paths.pop().unwrap();
                cx.background_executor().spawn(async move {
                    if ymmp {
                        return scenario::prepare_ymmp(placement, &path, &speakers, &directory).map(Some);
                    }
                    let cues = subtitles::read(&path, fps.0, fps.1)?;
                    scenario::prepare_subtitles(placement, cues, &default, &speakers, &directory).map(Some)
                }).await
            }
            Ok(Ok(_)) => Ok(None),
            Ok(Err(error)) => Err(error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        let _ = this.update(cx, |view, cx| {
            view.dialogue_busy = false;
            cx.notify();
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation {
                return;
            }
            let mut prepared = match result {
                Ok(Some(prepared)) => prepared,
                Ok(None) => return,
                Err(error) => { view.scenario_error = Some(error); return; }
            };
            let edit = prepared.take_tracks(&view.project)
                .and_then(|tracks| {
                    dialogue::place_tracks(&mut view.project, &mut view.history, tracks, view.auto_portrait, preferred)
                });
            match edit {
                Ok((id, _)) => {
                    prepared.keep_audio();
                    super::select_only(view, Some(id));
                    view.reveal_selected_layer();
                    schedule_autosave(view, cx);
                    view.status = if ymmp { "YMMPのセリフを再合成しました" } else { "字幕から音声を生成しました" };
                }
                Err(error) => view.scenario_error = Some(error),
            }
        });
    }).detach();
}

pub(super) fn export(view: &mut Gallery, _window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("text")) { return; }
    view.scenario_error = None;
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    let export = subtitles::Export::new(&view.project);
    let folder = view.project_path.as_deref().and_then(Path::parent)
        .filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = view.project_path.as_deref().and_then(Path::file_stem).and_then(|name| name.to_str())
        .map(|name| format!("{name}.srt")).unwrap_or_else(|| "subtitles.srt".into());
    let receiver = cx.prompt_for_new_path(folder, Some(&name));
    cx.spawn(async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut path))) => {
                if path.extension().is_none() {
                    path.set_extension("srt");
                }
                if !subtitles::supported(&path) {
                    Err("拡張子は .srt、.sub、.sbv、.vtt、.lrc、.ass のいずれかにしてください。".into())
                } else {
                    cx.background_executor().spawn(async move { export.write(&path) }).await
                }
            }
            Ok(Ok(None)) => return,
            Ok(Err(error)) => Err(format!("{error}")),
            Err(error) => Err(format!("{error}")),
        };
        let _ = this.update(cx, |view, cx| {
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation {
                return;
            }
            match result {
                Ok(()) => {
                    view.status = "字幕を書き出しました";
                    view.scenario_error = None;
                }
                Err(error) => {
                    view.status = "字幕を書き出せませんでした";
                    view.scenario_error = Some(error);
                }
            }
            cx.notify();
        });
    }).detach();
}
