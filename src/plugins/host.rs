use super::{Command, Plugin};
use crate::{
    EditCommand, Gallery, Project, clip_selection, invalidate_media, project_for_save, retime_timeline_cursor,
    schedule_autosave, select_only,
};
use gpui::{Context, Window};
use std::path::{Path, PathBuf};

fn project_root(path: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(path) = path {
        let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
        return absolute
            .parent()
            .ok_or("プロジェクトフォルダーがありません。")?
            .canonicalize()
            .map_err(|e| e.to_string());
    }
    let dir = super::data_root()?.join("generated");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

pub(crate) fn launch_plugin(
    view: &mut Gallery,
    plugin: Plugin,
    command: Command,
    parameters: serde_json::Value,
    window: &mut Window,
    cx: &mut Context<Gallery>,
) {
    let mut selected = clip_selection::selected(view);
    if let Some(id) = view.selected_clip {
        selected.remove(&id);
    }
    let selected = view.selected_clip.into_iter().chain(selected).collect();
    launch_with_inputs(view, plugin, command, parameters, selected, window, cx);
}

pub(crate) fn launch_with_inputs(
    view: &mut Gallery,
    plugin: Plugin,
    command: Command,
    parameters: serde_json::Value,
    selected: Vec<u64>,
    window: &mut Window,
    cx: &mut Context<Gallery>,
) {
    if view.plugin_busy {
        return;
    }
    view.plugin_edit = None;
    window.focus(&view.focus_handle);
    if view.is_playing {
        crate::run_editor_command(view, crate::EditorCommand::PlayPause, window, cx);
    }
    let index = view.active_scene_index;
    // The editor already keeps the active scene in the root slot.
    enum Snapshot { Report(super::VoiceReport), Timeline(Project) }
    let snapshot = if command.voice_report {
        Snapshot::Report(super::VoiceReport::capture(&view.project, &selected))
    } else {
        Snapshot::Timeline(project_for_save(&view.project, index).into_owned())
    };
    let path = view.project_path.clone();
    let frame = view.project.current_frame;
    let key = view.project_key.clone();
    let generation = view.autosave_generation;
    view.status = "プラグインを実行しています…";
    view.plugin_busy = true;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let started = std::time::Instant::now();
        let name = command.name.clone();
        let result = cx
            .background_executor()
            .spawn(async move {
                let lease = super::runtime::Lease::start(&plugin)?;
                let mut project = match snapshot {
                    Snapshot::Timeline(project) => project,
                    Snapshot::Report(report) => {
                        let message = report.run(&plugin, &command, &parameters, frame)?;
                        return Ok::<_, String>((None, message, plugin, lease));
                    }
                };
                let root = project_root(path.as_deref())?;
                let (changed, message) = super::execute(
                    &plugin,
                    &command,
                    &parameters,
                    &mut project,
                    &root,
                    index,
                    frame,
                    &selected,
                )?;
                Ok::<_, String>((changed.then_some(project), message, plugin, lease))
            })
            .await;
        let _ = this.update(cx, |v, cx| {
            v.plugin_busy = false;
            cx.notify();
            if key != v.project_key {
                return;
            }
            let outcome = result.and_then(|(project, message, plugin, lease)| {
                lease.check(&plugin)?;
                if let Some(mut project) = project {
                    if v.active_scene_index != index
                        || v.autosave_generation != generation
                        || v.is_playing
                        || v.clip_drag.is_some()
                        || v.property_drag.is_some()
                        || v.preview_position_drag.is_some()
                        || v.mesh_ui.editing()
                        || v.inspector_number_drag.is_some()
                    {
                        return Err("実行中にタイムラインが変更されたため、結果を適用しませんでした。".into());
                    }
                    let scene = if index == 0 {
                        &mut project
                    } else {
                        &mut project.additional_scenes[index - 1]
                    };
                    apply_timeline(v, scene, cx)?;
                }
                Ok(message)
            });
            match outcome {
                Ok(report) => {
                    v.status = "プラグインの実行が完了しました";
                    let elapsed = started.elapsed().as_secs_f64();
                    v.plugin_summary = format!("{}　{name} ({elapsed:.2} 秒)", v.status).into();
                    v.plugin_report = format!("{name} ({elapsed:.2} 秒)　{}", report.message).into();
                    v.plugin_targets = if v.active_scene_index == index && v.autosave_generation == generation {
                        report.targets
                    } else {
                        Vec::new()
                    };
                    if !report.message.is_empty() {
                        v.help_page = Some(crate::HelpPage::PluginResult);
                    }
                }
                Err(error) => {
                    crate::report_project_error(v, "プラグインを実行できませんでした", format!("{name}: {error}"))
                }
            }
        });
    })
    .detach();
}

/// Publish a validated worker snapshot as one editor undo step. Don't replace the open project.
pub(crate) fn apply_timeline(
    view: &mut Gallery,
    scene: &mut Project,
    cx: &mut Context<Gallery>,
) -> Result<(), String> {
    let old_rate = [view.project.frame_rate_num, view.project.frame_rate_den];
    view.history.execute(
        &mut view.project,
        EditCommand::SetTimelineVideo {
            size: [scene.width, scene.height],
            rate: [scene.frame_rate_num, scene.frame_rate_den],
            background: scene.background_argb,
            audio_sample_rate: scene.audio_sample_rate,
            retimed_tracks: Some(std::mem::take(&mut scene.tracks)),
        },
    )?;
    retime_timeline_cursor(view, old_rate);
    select_only(view, None);
    invalidate_media(view);
    schedule_autosave(view, cx);
    Ok(())
}
