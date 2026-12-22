use super::{Command, Plugin, entry_path, parameters, registry, shader, valid_id};
use crate::{
    Clip, EditCommand, Gallery, Palette, Project,
    document::{ClipKind, ItemReplacement},
    file_button, inspector_row, plugin_editor, report_project_error, schedule_autosave, schedule_preview,
    selected_clip_in_project,
};
use gpui::{Context, ParentElement, Styled, Window, div, px};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, atomic::AtomicBool},
};

/// Project data references a command, never an executable path or a shader body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Effect {
    pub plugin: String,
    pub command: String,
    pub parameters: Value,
    pub enabled: bool,
}

fn supported(clip: &Clip) -> bool {
    clip.playback.percent == 100. && !clip.playback.looped && !crate::speed::animated(clip)
}

impl Effect {
    pub(crate) fn new(plugin: &Plugin, cmd: &Command, values: Value) -> Result<Self, String> {
        if cmd.kind != "shader" || cmd.generator || !plugin.enabled {
            return Err("素材用のシェーダーを選択してください。".into());
        }
        Ok(Self {
            plugin: plugin.manifest.plugin.id.clone(),
            command: cmd.id.clone(),
            parameters: parameters(cmd, &values)?,
            enabled: true,
        })
    }

    pub(crate) fn valid_for(&self, clip: &Clip) -> bool {
        matches!(clip.kind, ClipKind::Image | ClipKind::Video)
            && clip.source.is_some()
            && clip.scene_ref.is_none()
            && clip.shape.is_none()
            && clip.portrait.is_none()
            && valid_id(&self.plugin)
            && valid_id(&self.command)
            && self.parameters.as_object().is_some_and(|p| p.len() <= 64)
    }

    fn resolve(&self) -> Result<(Plugin, Command), String> {
        let plugin = registry::enabled(&self.plugin)?;
        let cmd = plugin
            .manifest
            .commands
            .iter()
            .find(|c| c.id == self.command && c.kind == "shader" && !c.generator)
            .ok_or_else(|| format!("映像エフェクトがありません: {} / {}", self.plugin, self.command))?;
        let command = cmd.clone();
        Ok((plugin, command))
    }

    pub(crate) fn attach(self, project: &Project, id: u64) -> Result<EditCommand, String> {
        let clip = project
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .find(|c| c.id == id)
            .ok_or("画像または動画を選択してください。")?;
        if !self.valid_for(clip) || !supported(clip) {
            return Err("通常速度でループしない画像または動画ファイルを選択してください。".into());
        }
        Ok(replace(id, Some(self)))
    }
}

fn replace(id: u64, effect: Option<Effect>) -> EditCommand {
    EditCommand::ReplaceItemFields {
        changes: vec![(id, ItemReplacement::PluginEffect(effect))],
    }
}

fn source_size(path: &Path) -> Result<[u32; 2], String> {
    // Avoid spawning ffprobe for every scrub or slider event. Bound the cache to recent sources.
    type Entry = (PathBuf, std::time::SystemTime, u64, [u32; 2]);
    static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    let meta = path.metadata().map_err(|e| e.to_string())?;
    let modified = meta.modified().map_err(|e| e.to_string())?;
    if let Some((_, _, _, size)) = CACHE
        .lock()
        .unwrap()
        .iter()
        .find(|(p, m, len, _)| p == path && *m == modified && *len == meta.len())
    {
        return Ok(*size);
    }
    let (_, _, dimensions) = crate::media_import::probe_import_media(path)?;
    let (w, h) = dimensions.ok_or("素材サイズを取得できません。")?;
    let size = [w as u32, h as u32];
    let mut cache = CACHE.lock().unwrap();
    if cache.len() >= 32 {
        cache.remove(0);
    }
    cache.push((path.to_owned(), modified, meta.len(), size));
    Ok(size)
}

pub(crate) fn render_effect(
    clip: &Clip,
    project: &Project,
    assets: &Path,
    first: u64,
    frames: u64,
    preview: bool,
    cancel: &AtomicBool,
    required: bool,
) -> Result<Option<PathBuf>, String> {
    let Some(effect) = clip.plugin_effect.as_ref().filter(|e| e.enabled) else {
        return Ok(None);
    };
    let (plugin, command) = match effect.resolve() {
        Ok(pair) => pair,
        Err(_) if !required => return Ok(None),
        Err(e) => return Err(e),
    };
    if !supported(clip) {
        return Err("プラグイン映像エフェクトは通常速度・ループなしの素材に対応しています。".into());
    }
    let source = Path::new(clip.source.as_deref().ok_or("エフェクトの元ファイルがありません。")?);
    let fps = [project.frame_rate_num, project.frame_rate_den];
    let source_offset =
        clip.source_start_frame.saturating_add(first) as f64 * f64::from(fps[1]) / f64::from(fps[0]);
    let output = assets.join(format!("plugin-{}.{}", clip.id, if preview { "pam" } else { "mov" }));
    shader::render_span(
        &entry_path(&plugin, &command)?,
        &parameters(&command, &effect.parameters)?,
        Some(source),
        &output,
        source_size(source)?,
        fps,
        frames,
        source_offset,
        matches!(clip.kind, ClipKind::Video),
        first,
        clip.duration_frames,
        cancel,
    )?;
    Ok(Some(output))
}

pub(crate) fn preview_plugin_effect(
    view: &mut Gallery,
    plugin: &Plugin,
    command: &Command,
    params: Value,
    cx: &mut Context<Gallery>,
) {
    let Some((_, clip)) = selected_clip_in_project(view) else {
        return;
    };
    if !clip
        .plugin_effect
        .as_ref()
        .is_some_and(|e| e.enabled && e.plugin == plugin.manifest.plugin.id && e.command == command.id)
    {
        return;
    }
    let Ok(effect) = Effect::new(plugin, command, params) else {
        return;
    };
    view.plugin_preview = Some((view.active_scene_index, clip.id, effect));
    schedule_preview(view, cx);
}

pub(crate) fn clear_plugin_preview(view: &mut Gallery, cx: &mut Context<Gallery>) {
    if view.plugin_preview.take().is_some() {
        schedule_preview(view, cx);
    }
}

fn commit(view: &mut Gallery, command: EditCommand, cx: &mut Context<Gallery>) -> Result<(), String> {
    view.history.execute(&mut view.project, command)?;
    view.status = "プラグイン映像エフェクトを変更しました（Ctrl+Z で元に戻す）";
    schedule_autosave(view, cx);
    cx.notify();
    Ok(())
}

pub(crate) fn apply_plugin_effect(
    view: &mut Gallery,
    plugin: &Plugin,
    command: &Command,
    params: Value,
    window: &mut Window,
    cx: &mut Context<Gallery>,
) {
    let result: Result<(), String> = (|| {
        let id = view.selected_clip.ok_or("画像または動画を選択してください。")?;
        let effect = Effect::new(plugin, command, params)?;
        let (active, current) = effect.resolve()?;
        if active.manifest != plugin.manifest || &current != command {
            return Err("プラグインが変更されました。メニューを開き直してください。".into());
        }
        commit(view, effect.attach(&view.project, id)?, cx)
    })();
    plugin_editor::cancel(view, window, cx);
    if let Err(error) = result {
        report_project_error(view, "映像エフェクトを適用できませんでした", error);
    }
    cx.notify();
}

pub(crate) fn inspector(effect: &Effect, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    inspector_row()
        .gap(px(4.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(format!("{} / {}", effect.plugin, effect.command)),
        )
        .child(file_button(
            if effect.enabled { "無効化" } else { "有効化" },
            "plugin-toggle",
            palette,
            cx.listener(|view, _, _, cx| change(view, false, cx)),
        ))
        .child(file_button(
            "編集…",
            "plugin-reopen",
            palette,
            cx.listener(|view, _, window, cx| {
                let Some(effect) = selected_clip_in_project(view).and_then(|(_, c)| c.plugin_effect.as_ref())
                else {
                    return;
                };
                match effect.resolve() {
                    Ok((plugin, command)) => plugin_editor::configure(view, plugin, command, window, cx),
                    Err(error) => {
                        report_project_error(view, "映像エフェクトを開けませんでした", error);
                        cx.notify();
                    }
                }
            }),
        ))
        .child(file_button(
            "削除",
            "plugin-remove",
            palette,
            cx.listener(|view, _, _, cx| change(view, true, cx)),
        ))
}

fn change(view: &mut Gallery, remove: bool, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else {
        return;
    };
    let effect = if remove {
        None
    } else {
        clip.plugin_effect.clone().map(|mut e| {
            e.enabled = !e.enabled;
            e
        })
    };
    if let Err(error) = commit(view, replace(clip.id, effect), cx) {
        report_project_error(view, "映像エフェクトを変更できませんでした", error);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{History, clip};

    #[test]
    fn shader_round_trip_undo_and_missing_plugin_fallback() {
        let mut project = crate::empty_timeline("test".into(), [64, 64], [30, 1], 0, 48000);
        let mut image = clip(1, "image", 0, 10, ClipKind::Image);
        image.source = Some("input.png".into());
        project.tracks[0].clips.push(image);
        let original = serde_json::to_value(&project).unwrap();
        let effect = Effect {
            plugin: "missing.example.test".into(),
            command: "tint".into(),
            parameters: serde_json::json!({"strength":{"from":0,"to":1}}),
            enabled: true,
        };
        let mut history = History::default();
        let edit = effect.clone().attach(&project, 1).unwrap();
        history.execute(&mut project, edit).unwrap();
        let restored: Project = serde_json::from_value(serde_json::to_value(&project).unwrap()).unwrap();
        let image = &restored.tracks[0].clips[0];
        assert_eq!(image.plugin_effect.as_ref(), Some(&effect));
        let render = |required| {
            render_effect(
                image,
                &restored,
                Path::new("."),
                0,
                1,
                true,
                &AtomicBool::new(false),
                required,
            )
        };
        assert!(render(false).unwrap().is_none());
        assert!(render(true).is_err());
        history.undo(&mut project).unwrap();
        assert_eq!(serde_json::to_value(project).unwrap(), original);
    }
}
