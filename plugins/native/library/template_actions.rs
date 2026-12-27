use crate::{clip_template::Template, clip_selection};
use gpui::{Context, PathPromptOptions, Window};
use std::path::{Path, PathBuf};

use super::{Gallery, schedule_autosave};

const SAVE_ERROR: &str = "テンプレートを保存できませんでした";
const INSERT_ERROR: &str = "テンプレートを挿入できませんでした";

pub(super) fn save(view: &mut Gallery, _window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("library")) { return; }
    let result = Template::capture(&view.project, &clip_selection::selected(view));
    save_as(view, result, "clip.svvmt", Template::save, cx);
}

pub(super) fn save_scene(view: &mut Gallery, index: usize, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("library")) { return; }
    let result = crate::scene_template::capture(&view.project, view.active_scene_index, index);
    save_as(view, result, "scene.svvms", crate::scene_template::save, cx);
}

fn save_as<T: Send + 'static>(view: &mut Gallery, result: Result<T, String>, filename: &'static str,
    save: fn(T, &Path) -> Result<(), String>, cx: &mut Context<Gallery>) {
    let template = match result {
        Ok(template) => template,
        Err(error) => {
            view.status = SAVE_ERROR;
            view.scenario_error = Some(error);
            cx.notify();
            return;
        }
    };
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    let folder = view.project_path.as_deref().and_then(Path::parent)
        .filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let receiver = cx.prompt_for_new_path(folder, Some(filename));
    cx.spawn(async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut path))) => {
                if path.extension().is_none() { path.set_extension(Path::new(filename).extension().unwrap()); }
                cx.background_executor().spawn(async move { save(template, &path) }).await
            }
            Ok(Ok(None)) => return,
            Ok(Err(error)) => Err(error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        let _ = this.update(cx, |view, cx| {
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation {
                return;
            }
            match result {
                Ok(()) => {
                    view.scenario_error = None;
                    view.status = "テンプレートを保存しました";
                }
                Err(error) => {
                    view.status = SAVE_ERROR;
                    view.scenario_error = Some(error);
                }
            }
            cx.notify();
        });
    }).detach();
}

pub(super) fn insert(view: &mut Gallery, _window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("library")) { return; }
    open(view, Import::Clips, None, cx);
}

pub(super) fn insert_scene(view: &mut Gallery, _window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("library")) { return; }
    open(view, Import::Scene, None, cx);
}

pub(super) fn add_effects(view: &mut Gallery, _window: &mut Window, cx: &mut Context<Gallery>) {
    if !(view.packages.enabled("library")) { return; }
    open(view, Import::Effects, None, cx);
}

#[derive(Clone, Copy)]
enum Import { Clips, Effects, Scene }
enum Loaded { Clips(Template), Scene(crate::document::Project) }

pub(super) fn insert_path(view: &mut Gallery, path: PathBuf, effects_only: bool, cx: &mut Context<Gallery>) {
    let mode = if effects_only { Import::Effects }
        else if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("svvms")) { Import::Scene }
        else { Import::Clips };
    open(view, mode, Some(path), cx);
}

fn open(view: &mut Gallery, mode: Import, path: Option<PathBuf>, cx: &mut Context<Gallery>) {
    let targets = matches!(mode, Import::Effects).then(|| clip_selection::explicit_selection(view));
    let preferred = match mode {
        Import::Clips => crate::insertion_layer(view, None),
        Import::Effects | Import::Scene => 0,
    };
    let side = view.transition_effect_side;
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    let frame = view.project.current_frame;
    let receiver = path.is_none().then(|| cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(match mode {
            Import::Effects => "効果だけを追加 (*.svvmt)",
            Import::Clips => "テンプレートを挿入 (*.svvmt)",
            Import::Scene => "シーンテンプレートを挿入 (*.svvms)",
        }.into()),
    }));
    cx.spawn(async move |this, cx| {
        let selected = match receiver {
            None => Ok(path),
            Some(receiver) => match receiver.await {
                Ok(Ok(paths)) => Ok(paths.and_then(|mut paths| paths.pop())),
                Ok(Err(error)) => Err(error.to_string()),
                Err(error) => Err(error.to_string()),
            }
        };
        let result = match selected {
            Ok(Some(path)) => {
                cx.background_executor().spawn(async move {
                    match mode {
                        Import::Effects => Template::read(&path).map(Loaded::Clips),
                        Import::Clips => Template::load(&path).map(Loaded::Clips),
                        Import::Scene => crate::scene_template::load(&path).map(Loaded::Scene),
                    }
                }).await
            }
            Ok(None) => return,
            Err(error) => Err(error),
        };
        let _ = this.update(cx, |view, cx| {
            if view.project_key != key || view.active_scene_index != scene || view.autosave_generation != generation {
                return;
            }
            let result = result.and_then(|template| {
                let template = match template {
                    Loaded::Clips(clips) => clips,
                    Loaded::Scene(scene) => {
                        let count = crate::insert_scene_template(&mut view.project, &mut view.history, scene)?;
                        view.active_scene_index = view.project.selected_timeline_index;
                        view.scene_windows.insert(view.active_scene_index, count);
                        if let Some(copy) = &mut view.clipboard { copy.insert_scenes(view.active_scene_index, count); }
                        super::reset_scene_local_state(view);
                        return Ok(());
                    }
                };
                if let Some(targets) = &targets {
                    if *targets != clip_selection::explicit_selection(view) || side != view.transition_effect_side {
                        return Err("選択が変わったため効果の追加を中止しました".into());
                    }
                    return template.effects(&view.project, side)?.paste(&mut view.project, &mut view.history, targets, side, true);
                }
                let clips = template.place_items(&view.project, frame)?;
                crate::item_placement::add(&mut view.project, &mut view.history, preferred, clips)?;
                Ok(())
            });
            match result {
                Ok(()) => {
                    view.scenario_error = None;
                    view.status = match mode {
                        Import::Effects => "テンプレートの効果を追加しました",
                        Import::Clips => "テンプレートを挿入しました",
                        Import::Scene => "シーンテンプレートを挿入しました",
                    };
                    schedule_autosave(view, cx);
                    super::restart_playback_from_cursor(view, cx);
                }
                Err(error) => {
                    view.status = INSERT_ERROR;
                    view.scenario_error = Some(error);
                }
            }
            cx.notify();
        });
    }).detach();
}
