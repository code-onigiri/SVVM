use gpui::Context;
use std::path::Path;

use super::{Gallery, project_for_save, report_project_error};

const SAVE_ERROR: &str = "YMM4プロジェクトを書き出せませんでした";

pub(super) fn save_copy(view: &mut Gallery, bundle: bool, cx: &mut Context<Gallery>) {
    if !view.packages.enabled("interchange") { return; }
    let project = project_for_save(&view.project, view.active_scene_index).into_owned();
    let key = view.project_key.clone();
    let scene = view.active_scene_index;
    let generation = view.autosave_generation;
    let folder = view.project_path.as_deref().and_then(Path::parent)
        .filter(|path| path.is_absolute())
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let name = view.project_path.as_deref().and_then(Path::file_stem).and_then(|name| name.to_str())
        .map(|name| format!("{name}.ymmp")).unwrap_or_else(|| "project.ymmp".into());
    let receiver = cx.prompt_for_new_path(&folder, Some(&name));
    cx.spawn(async move |this, cx| {
        let result = match receiver.await {
            Ok(Ok(Some(mut path))) => {
                if path.extension().is_none() {
                    path.set_extension("ymmp");
                }
                cx.background_executor().spawn(async move {
                    if bundle { crate::ymmp_export::write_bundle(project, &path) }
                    else { crate::ymmp_export::write(&project, &path) }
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
            match result {
                Ok(()) if bundle => view.status = "YMM4用に素材をコピーしました（音声は固定・話者設定と辞書は除外）",
                Ok(()) => view.status = "YMM4プロジェクトを書き出しました",
                Err(error) => report_project_error(view, SAVE_ERROR, error),
            }
            cx.notify();
        });
    }).detach();
}
