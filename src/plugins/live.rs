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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stack: Vec<EffectRow>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EffectRow {
    pub plugin: String,
    pub command: String,
    pub parameters: Value,
    pub enabled: bool,
}

fn supported(clip: &Clip) -> bool {
    clip.playback.percent == 100. && !clip.playback.looped && !crate::speed::animated(clip)
}
fn effect_parameters(command: &Command, values: &Value) -> Result<Value, String> {
    let mut normalized = values.clone();
    let object = normalized.as_object_mut().ok_or("パラメーターはオブジェクトで指定してください。")?;
    let mut curves = Vec::new();
    for parameter in &command.parameters {
        let Some(value) = object.get(&parameter.id) else { continue; };
        let Some(points) = value.get("keyframes").and_then(Value::as_array) else { continue; };
        if !matches!(parameter.kind.as_str(), "int" | "float") || points.is_empty() || points.len() > 100_000 {
            return Err(format!("{} のキーフレームを確認してください。", parameter.name));
        }
        let mut previous = None;
        for point in points {
            let frame = point.get("frame").and_then(Value::as_u64).ok_or("キーフレーム位置が不正です。")?;
            let number = point.get("value").and_then(Value::as_f64).ok_or("キーフレーム値が不正です。")?;
            if !number.is_finite() || parameter.min.is_some_and(|min| number < min) || parameter.max.is_some_and(|max| number > max)
                || parameter.kind == "int" && number.fract() != 0. || previous.is_some_and(|old| frame <= old)
            {
                return Err(format!("{} のキーフレームを確認してください。", parameter.name));
            }
            previous = Some(frame);
        }
        curves.push((parameter.id.clone(), value.clone()));
        object.insert(parameter.id.clone(), points[0]["value"].clone());
    }
    let mut result = parameters(command, &normalized)?;
    if command.inputs.len() > 1 && result.get("inputs").is_none() {
        return Err("追加の入力素材を選択してください。".into());
    }
    if let Some(result) = result.as_object_mut() {
        for (key, curve) in curves { result.insert(key, curve); }
    }
    Ok(result)
}


fn input_map(params: &Value) -> Option<&serde_json::Map<String, Value>> {
    // Legacy numeric parameters named "inputs" may hold a ramp or a keyframe curve.
    params.get("inputs")?.as_object().filter(|m| {
        !m.get("keyframes").is_some_and(Value::is_array)
            && !(m.len() == 2 && m.contains_key("from") && m.contains_key("to")
                && m.values().any(|v| !v.is_u64()))
    })
}

fn bindings(params: &Value) -> impl Iterator<Item = u64> + '_ {
    input_map(params).into_iter()
        .flat_map(|map| map.values().filter_map(Value::as_u64))
}

fn references(effect: &Effect) -> impl Iterator<Item = u64> + '_ {
    std::iter::once(&effect.parameters).chain(effect.stack.iter().map(|r| &r.parameters))
        .flat_map(bindings)
}

fn material(project: &Project, id: u64) -> Result<&Clip, String> {
    project.tracks.iter().flat_map(|track| &track.clips).find(|c| c.id == id)
        .ok_or_else(|| format!("入力クリップ #{id} がありません。"))
}

fn check_cycle(project: &Project, primary: u64, params: &Value) -> Result<(), String> {
    let mut pending: Vec<_> = bindings(params).collect();
    let mut seen = std::collections::HashSet::new();
    while let Some(id) = pending.pop() {
        if id == primary {
            return Err(format!("入力クリップ #{id} の参照が循環しています。"));
        }
        if seen.insert(id) && let Some(effect) = &material(project, id)?.plugin_effect {
            pending.extend(references(effect));
        }
    }
    Ok(())
}

fn resolve_inputs(
    project: &Project, primary: &Clip, command: &Command, params: &Value,
) -> Result<Vec<shader::Source>, String> {
    if command.inputs.is_empty() {
        return Ok(Vec::new());
    }
    let mut ids = std::collections::HashSet::new();
    for id in bindings(params) {
        if !ids.insert(id) {
            return Err("入力スロットごとに別の素材を選択してください。".into());
        }
    }
    check_cycle(project, primary.id, params)?;
    let mut sources = Vec::with_capacity(command.inputs.len() - 1);
    for (index, slot) in command.inputs.iter().enumerate() {
        let clip = if index == 0 {
            primary
        } else {
            let id = params["inputs"][&slot.id].as_u64()
                .ok_or_else(|| format!("{} の入力素材を選択してください。", slot.name))?;
            material(project, id)?
        };
        let video = matches!(clip.kind, ClipKind::Video);
        if !matches!(clip.kind, ClipKind::Image | ClipKind::Video)
            || (slot.kind == "video" && !video) || (slot.kind == "image" && video)
            || !supported(clip) || clip.scene_ref.is_some() || clip.shape.is_some() || clip.portrait.is_some()
        {
            return Err(format!("{}: 入力クリップ #{} の種類・再生設定を確認してください。", slot.name, clip.id));
        }
        if index > 0 {
            let path = super::extensions::media_path(Path::new(""), clip)
                .map_err(|e| format!("{}: 入力クリップ #{}: {e}", slot.name, clip.id))?;
            sources.push(shader::Source {
                path, video,
                offset: clip.source_start_frame as f64 * f64::from(project.frame_rate_den)
                    / f64::from(project.frame_rate_num),
            });
        }
    }
    Ok(sources)
}

/// A material can be replaced outside the editor without changing the undo generation.
pub(crate) fn input_generation(project: &Project, generation: u64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    let mut changed = false;
    for scene in std::iter::once(project).chain(&project.additional_scenes) {
        for clip in scene.tracks.iter().flat_map(|t| &t.clips) {
            let Some(effect) = clip.plugin_effect.as_ref().filter(|fx| fx.has_enabled()) else { continue; };
            changed = true;
            let extras = references(effect).filter_map(|id| material(scene, id).ok());
            for input in std::iter::once(clip).chain(extras) {
                input.id.hash(&mut hash);
                input.source_start_frame.hash(&mut hash);
                input.source.hash(&mut hash);
                if let Some(path) = &input.source {
                    shader::stamp(Path::new(path)).ok().hash(&mut hash);
                }
            }
        }
    }
    if changed { generation ^ hash.finish() } else { generation }
}

fn valid_values(values: &Value) -> bool {
    values.as_object().is_some_and(|p| {
        let inputs = input_map(values);
        p.len() <= 64 + usize::from(inputs.is_some())
            && inputs.is_none_or(|slots| slots.len() <= 7 && slots.values().all(Value::is_u64))
    })
}

impl Effect {
    pub(crate) fn new(plugin: &Plugin, cmd: &Command, values: Value) -> Result<Self, String> {
        if cmd.kind != "shader" || cmd.generator || !plugin.enabled {
            return Err("素材用のシェーダーを選択してください。".into());
        }
        Ok(Self {
            plugin: plugin.manifest.plugin.id.clone(),
            command: cmd.id.clone(),
            parameters: effect_parameters(cmd, &values)?,
            enabled: true,
            stack: Vec::new(),
        })
    }

    pub(crate) fn row(&self, index: usize) -> Option<EffectRow> {
        if index == 0 {
            Some(EffectRow {
                plugin: self.plugin.clone(),
                command: self.command.clone(),
                parameters: self.parameters.clone(),
                enabled: self.enabled,
            })
        } else {
            self.stack.get(index - 1).cloned()
        }
    }

    pub(crate) fn rows(&self) -> impl Iterator<Item = EffectRow> + '_ {
        (0..=self.stack.len()).filter_map(|index| self.row(index))
    }

    pub(crate) fn set_row(&mut self, index: usize, row: EffectRow) -> bool {
        if index == 0 {
            self.plugin = row.plugin;
            self.command = row.command;
            self.parameters = row.parameters;
            self.enabled = row.enabled;
            true
        } else if let Some(target) = self.stack.get_mut(index - 1) {
            *target = row;
            true
        } else {
            false
        }
    }

    pub(crate) fn push_row(&mut self, row: EffectRow) -> bool {
        if self.stack.len() >= 63 {
            return false;
        }
        self.stack.push(row);
        true
    }

    pub(crate) fn remove_row(&mut self, index: usize) -> bool {
        if index > self.stack.len() {
            return false;
        }
        if index == 0 {
            if self.stack.is_empty() {
                return false;
            }
            let first = self.stack.remove(0);
            self.plugin = first.plugin;
            self.command = first.command;
            self.parameters = first.parameters;
            self.enabled = first.enabled;
        } else {
            self.stack.remove(index - 1);
        }
        true
    }

    pub(crate) fn move_row(&mut self, index: usize, direction: isize) -> bool {
        let target = index as isize + direction;
        if target < 0 || target > self.stack.len() as isize || index > self.stack.len() {
            return false;
        }
        if target == index as isize {
            return true;
        }
        let mut rows: Vec<_> = self.rows().collect();
        rows.swap(index, target as usize);
        let first = rows.remove(0);
        self.plugin = first.plugin;
        self.command = first.command;
        self.parameters = first.parameters;
        self.enabled = first.enabled;
        self.stack = rows;
        true
    }

    pub(crate) fn has_enabled(&self) -> bool {
        self.enabled || self.stack.iter().any(|row| row.enabled)
    }

    pub(crate) fn valid_for(&self, clip: &Clip) -> bool {
        matches!(clip.kind, ClipKind::Image | ClipKind::Video)
            && clip.source.is_some()
            && clip.scene_ref.is_none()
            && clip.shape.is_none()
            && clip.portrait.is_none()
            && valid_id(&self.plugin)
            && valid_id(&self.command)
            && valid_values(&self.parameters)
            && self.stack.len() <= 63
            && self.stack.iter().all(|row| {
                valid_id(&row.plugin)
                    && valid_id(&row.command)
                    && valid_values(&row.parameters)
            })
    }

    fn resolve_row(row: &EffectRow) -> Result<(Plugin, Command), String> {
        let plugin = registry::enabled(&row.plugin)?;
        let command = plugin
            .manifest
            .commands
            .iter()
            .find(|command| command.id == row.command && command.kind == "shader" && !command.generator)
            .ok_or_else(|| format!("映像エフェクトがありません: {} / {}", row.plugin, row.command))?
            .clone();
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
        if bindings(&self.parameters).next().is_some() {
            let (_, command) = Self::resolve_row(&self.row(0).ok_or("missing effect row")?)?;
            resolve_inputs(project, clip, &command, &self.parameters)?;
        }
        let Some(mut effect) = clip.plugin_effect.clone() else {
            return Ok(replace(id, Some(self)));
        };
        if !effect.push_row(self.row(0).ok_or("映像エフェクトがありません。")?) {
            return Err("エフェクトは64件までです。".into());
        }
        Ok(replace(id, Some(effect)))
    }
}

fn replace(id: u64, effect: Option<Effect>) -> EditCommand {
    EditCommand::ReplaceItemFields {
        changes: vec![(id, ItemReplacement::PluginEffect(effect))],
    }
}

fn source_size(path: &Path) -> Result<[u32; 2], String> {
    // Avoid spawning ffprobe for every scrub or slider event. Bound the cache to recent sources.
    type Entry = (PathBuf, shader::Stamp, [u32; 2]);
    static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    let stamp = shader::stamp(path).map_err(|e| e.to_string())?;
    if let Some((_, _, size)) = CACHE
        .lock()
        .unwrap()
        .iter()
        .find(|(p, m, _)| p == path && *m == stamp)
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
    cache.push((path.to_owned(), stamp, size));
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
    let Some(effect) = clip.plugin_effect.as_ref().filter(|effect| effect.has_enabled()) else {
        return Ok(None);
    };
    let mut passes = Vec::new();
    for row in effect.rows().filter(|row| row.enabled) {
        let (plugin, command) = match Effect::resolve_row(&row) {
            Ok(pair) => pair,
            Err(_) if !required => return Ok(None),
            Err(error) => return Err(error),
        };
        let params = effect_parameters(&command, &row.parameters)?;
        let extras = match resolve_inputs(project, clip, &command, &params) {
            Ok(inputs) => inputs,
            Err(_) if !required => return Ok(None),
            Err(error) => return Err(error),
        };
        passes.push((entry_path(&plugin, &command)?, params, extras));
    }
    if !supported(clip) {
        return Err("プラグイン映像エフェクトは通常速度・ループなしの素材に対応しています。".into());
    }
    let source = Path::new(clip.source.as_deref().ok_or("エフェクトの元ファイルがありません。")?);
    let fps = [project.frame_rate_num, project.frame_rate_den];
    let source_offset =
        clip.source_start_frame.saturating_add(first) as f64 * f64::from(fps[1]) / f64::from(fps[0]);
    let output = assets.join(format!("plugin-{}.{}", clip.id, if preview { "pam" } else { "mov" }));
    shader::render_stack_span(
        &passes,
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
    let index = view.plugin_effect_index.unwrap_or(0);
    let Ok(row_effect) = Effect::new(plugin, command, params) else {
        return;
    };
    if resolve_inputs(&view.project, clip, command, &row_effect.parameters).is_err() {
        clear_plugin_preview(view, cx);
        return;
    }
    let Some(mut row) = row_effect.row(0) else { return; };
    let mut effect = clip.plugin_effect.clone().unwrap_or(row_effect);
    if let Some(previous) = effect.row(index) {
        let frame = view.project.current_frame.saturating_sub(clip.start_frame)
            .min(clip.duration_frames.saturating_sub(1));
        merge_keyframes(&previous.parameters, &mut row.parameters, frame);
    }
    if index == effect.stack.len() + 1 {
        if !effect.push_row(row) { return; }
    } else if !effect.set_row(index, row) {
        return;
    }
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

pub(crate) fn selected_row(view: &Gallery) -> Option<EffectRow> {
    let index = view.plugin_effect_index?;
    selected_clip_in_project(view)
        .and_then(|(_, clip)| clip.plugin_effect.as_ref())
        .and_then(|effect| effect.row(index))
}

pub(crate) fn apply_row(
    view: &mut Gallery,
    plugin: &Plugin,
    command: &Command,
    params: Value,
    index: usize,
    window: &mut Window,
    cx: &mut Context<Gallery>,
) {
    let result = (|| {
        let id = view.selected_clip.ok_or("画像または動画を選択してください。")?;
        let row = Effect::new(plugin, command, params)?;
        let (active, current) = Effect::resolve_row(&row.row(0).ok_or("missing effect row")?)?;
        if active.manifest != plugin.manifest || &current != command {
            return Err("プラグインが変更されました。メニューを開き直してください。".into());
        }
        let (_, clip) = selected_clip_in_project(view).ok_or("画像または動画を選択してください。")?;
        if !row.valid_for(clip) || !supported(clip) {
            return Err("通常速度でループしない画像または動画ファイルを選択してください。".into());
        }
        resolve_inputs(&view.project, clip, command, &row.parameters)?;
        let mut effect = clip.plugin_effect.clone().unwrap_or(row.clone());
        let mut effect_row = row.row(0).ok_or("missing effect row")?;
        if let Some(previous) = effect.row(index) {
            let frame = view.project.current_frame.saturating_sub(clip.start_frame)
                .min(clip.duration_frames.saturating_sub(1));
            merge_keyframes(&previous.parameters, &mut effect_row.parameters, frame);
        }
        if index == effect.stack.len() + 1 {
            if !effect.push_row(effect_row) {
                return Err("エフェクトは64件までです。".into());
            }
        } else if !effect.set_row(index, effect_row) {
            return Err("エフェクト行がありません。".into());
        }
        commit(view, replace(id, Some(effect)), cx)
    })();
    view.plugin_effect_index = None;
    plugin_editor::cancel(view, window, cx);
    if let Err(error) = result {
        report_project_error(view, "映像エフェクトを適用できませんでした", error);
    }
    cx.notify();
}

pub(crate) fn inspector(view: &Gallery, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
    let effect = selected_clip_in_project(view).and_then(|(_, clip)| clip.plugin_effect.as_ref());
    div().flex().flex_col().gap(px(4.))
        .child(inspector_row()
            .gap(px(4.))
        .child(div().flex_1().min_w_0().truncate().child(format!("{} 件のエフェクト", effect.map_or(0, |effect| effect.stack.len() + 1))))
            .child(file_button(
                "追加…",
                "plugin-add",
                palette,
                cx.listener(|view, _, window, cx| {
                    view.plugin_effect_index = selected_clip_in_project(view)
                        .and_then(|(_, clip)| clip.plugin_effect.as_ref())
                        .map_or(Some(0), |effect| Some(effect.stack.len() + 1));
                    plugin_editor::open(view, window, cx);
                }),
            )))
        .children(effect.into_iter().flat_map(|effect| effect.rows()).enumerate().map(|(index, row)| {
            div().flex().flex_col().gap(px(2.))
                .child(inspector_row().gap(px(4.))
                .child(div().flex_1().min_w_0().truncate().text_color(if row.enabled { palette.foreground } else { palette.muted })
                    .child(format!("{} / {}", row.plugin, row.command)))
                .child(file_button(if row.enabled { "無効化" } else { "有効化" },
                    ("plugin-toggle", index), palette,
                    cx.listener(move |view, _, _, cx| change(view, index, Change::Toggle, cx))))
                .child(file_button("編集…", ("plugin-reopen", index), palette,
                    cx.listener(move |view, _, window, cx| {
                        view.plugin_effect_index = Some(index);
                        let Some(row) = selected_row(view) else { return; };
                        match Effect::resolve_row(&row) {
                            Ok((plugin, command)) => plugin_editor::configure(view, plugin, command, window, cx),
                            Err(error) => { report_project_error(view, "映像エフェクトを開けませんでした", error); cx.notify(); }
                        }
                    })))
                .child(file_button("↑", ("plugin-up", index), palette,
                    cx.listener(move |view, _, _, cx| change(view,index,Change::Up,cx))))
                .child(file_button("↓", ("plugin-down", index), palette,
                    cx.listener(move |view, _, _, cx| change(view,index,Change::Down,cx))))
                .child(file_button("削除", ("plugin-remove", index), palette,
                    cx.listener(move |view, _, _, cx| change(view,index,Change::Remove,cx)))))
                .children(row.parameters.as_object().into_iter().flat_map(|params| params.iter())
                    .filter(|(_, value)| value.is_number() || value.get("keyframes").is_some_and(Value::is_array))
                    .map(|(key, _)| {
                        let add_key = key.clone();
                        let remove_key = key.clone();
                        let name = key.clone();
                        div().flex().items_center().gap(px(4.))
                            .child(div().flex_1().truncate().text_size(px(10.)).child(name))
                            .child(file_button("KF＋", gpui::SharedString::from(format!("plugin-kf-add-{index}-{key}")), palette,
                                cx.listener(move |view, _, _, cx| keyframe(view,index,&add_key,true,cx))))
                            .child(file_button("KF−", gpui::SharedString::from(format!("plugin-kf-remove-{index}-{key}")), palette,
                                cx.listener(move |view, _, _, cx| keyframe(view,index,&remove_key,false,cx))))
                    }))
        }))
}

fn merge_keyframes(previous: &Value, current: &mut Value, frame: u64) {
    let (Some(previous), Some(current)) = (previous.as_object(), current.as_object_mut()) else { return; };
    for (key, old) in previous {
        let Some(points) = old.get("keyframes").and_then(Value::as_array) else { continue; };
        let Some(number) = current.get(key).and_then(Value::as_f64) else { continue; };
        let mut points = points.clone();
        if let Some(point) = points.iter_mut().find(|point| point["frame"].as_u64() == Some(frame)) {
            point["value"] = number.into();
        } else {
            points.push(serde_json::json!({"frame":frame,"value":number}));
            points.sort_by_key(|point| point["frame"].as_u64().unwrap_or(0));
        }
        current.insert(key.clone(), serde_json::json!({"keyframes":points}));
    }
}

pub(crate) fn parameter_at(value: &Value, frame: u64) -> Option<f64> {
    shader::parameter_at(value, frame, 0.)
}

fn keyframe(view: &mut Gallery, index: usize, key: &str, add: bool, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else { return; };
    let Some(mut effect) = clip.plugin_effect.clone() else { return; };
    let Some(mut row) = effect.row(index) else { return; };
    let frame = view.project.current_frame.saturating_sub(clip.start_frame).min(clip.duration_frames.saturating_sub(1));
    let Some(params) = row.parameters.as_object_mut() else { return; };
    let Some(value) = params.get_mut(key) else { return; };
    if !add && value.get("keyframes").is_none() { return; }
    let Some(base) = parameter_at(value, frame) else { return; };
    if add {
        if value.get("keyframes").is_none() {
            *value = serde_json::json!({"keyframes":[{"frame":0,"value":base}]});
        }
        let Some(frames) = value.get_mut("keyframes").and_then(Value::as_array_mut) else { return; };
        if let Some(point) = frames.iter_mut().find(|point| point.get("frame").and_then(Value::as_u64) == Some(frame)) {
            point["value"] = base.into();
        } else {
            frames.push(serde_json::json!({"frame":frame,"value":base}));
            frames.sort_by_key(|point| point.get("frame").and_then(Value::as_u64).unwrap_or(0));
        }
    } else if let Some(frames) = value.get_mut("keyframes").and_then(Value::as_array_mut) {
        frames.retain(|point| point.get("frame").and_then(Value::as_u64) != Some(frame));
        let empty = frames.is_empty();
        if empty { *value = base.into(); }
    }
    effect.set_row(index,row);
    if let Err(error) = commit(view,replace(clip.id,Some(effect)),cx) {
        report_project_error(view,"キーフレームを変更できませんでした",error);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Change { Toggle, Remove, Up, Down }

fn change(view: &mut Gallery, index: usize, action: Change, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = selected_clip_in_project(view) else { return; };
    let Some(mut effect) = clip.plugin_effect.clone() else { return; };
    let changed = match action {
        Change::Toggle => effect.row(index).is_some_and(|mut row| { row.enabled = !row.enabled; effect.set_row(index,row) }),
        Change::Remove => if effect.stack.is_empty() && index == 0 { false } else { effect.remove_row(index) },
        Change::Up => effect.move_row(index,-1),
        Change::Down => effect.move_row(index,1),
    };
    if !changed { return; }
    let effect = if effect.stack.is_empty() && action == Change::Remove { None } else { Some(effect) };
    if let Err(error) = commit(view, replace(clip.id,effect),cx) {
        report_project_error(view,"映像エフェクトを変更できませんでした",error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{History, clip};

    #[test]
    fn material_ids_reject_paths_missing_clips_and_indirect_cycles() {
        let mut project = crate::empty_timeline("test".into(), [64, 64], [30, 1], 0, 48000);
        let mut second = clip(2, "second", 0, 10, ClipKind::Image);
        let params = serde_json::json!({"inputs":{"mask":2}});
        assert!(!valid_values(&serde_json::json!({"inputs":{"mask":"/tmp/input.png"}})));
        assert!(check_cycle(&project, 1, &params).is_err());
        second.plugin_effect = Some(Effect {
            plugin: "test.plugin".into(), command: "blend".into(), enabled: true,
            parameters: serde_json::json!({"inputs":{"mask":1}}), stack: vec![],
        });
        project.tracks[0].clips.push(second);
        assert!(check_cycle(&project, 1, &params).unwrap_err().contains("循環"));
        project.tracks[0].clips[0].plugin_effect = None;
        check_cycle(&project, 1, &params).unwrap();
    }

    #[test]
    fn replacement_of_secondary_material_invalidates_preview() {
        let mut project = crate::empty_timeline("test".into(), [64, 64], [30, 1], 0, 48000);
        let mut first = clip(1, "first", 0, 10, ClipKind::Image);
        first.plugin_effect = Some(Effect {
            plugin: "test.plugin".into(), command: "blend".into(), enabled: true,
            parameters: serde_json::json!({"inputs":{"mask":2}}), stack: vec![],
        });
        let mut second = clip(2, "second", 0, 10, ClipKind::Image);
        let path = std::env::temp_dir().join(format!("svvm-mask-{}.pam", std::process::id()));
        std::fs::write(&path, b"old").unwrap();
        second.source = Some(path.to_string_lossy().into_owned());
        project.tracks[0].clips.extend([first, second]);
        let before = input_generation(&project, 8);
        std::fs::write(&path, b"changed").unwrap();
        assert_ne!(before, input_generation(&project, 8));
        std::fs::remove_file(path).unwrap();
    }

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
            stack: Vec::new(),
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
    #[test]
    fn effect_stack_reorders_removes_and_reads_legacy_data() {
        let mut effect: Effect = serde_json::from_value(serde_json::json!({
            "plugin":"first.plugin", "command":"first", "parameters":{}, "enabled":true
        })).unwrap();
        assert!(effect.push_row(EffectRow {
            plugin: "second.plugin".into(), command: "second".into(),
            parameters: serde_json::json!({}), enabled: true,
        }));
        assert!(effect.move_row(1, -1));
        let saved = serde_json::to_value(&effect).unwrap();
        assert_eq!(saved["stack"][0]["plugin"], "first.plugin");
        let mut effect: Effect = serde_json::from_value(saved).unwrap();
        assert_eq!(effect.plugin, "second.plugin");
        assert!(effect.remove_row(0));
        assert_eq!(effect.plugin, "first.plugin");
        assert!(effect.has_enabled());
        assert!(serde_json::to_value(effect).unwrap().get("stack").is_none());
    }

    #[test]
    fn edited_curve_updates_only_the_playhead_key() {
        let previous = serde_json::json!({"gain":{"keyframes":[
            {"frame":0,"value":0.0}, {"frame":10,"value":10.0}
        ]}});
        let mut edited = serde_json::json!({"gain":7.0});
        merge_keyframes(&previous, &mut edited, 7);
        assert_eq!(edited["gain"]["keyframes"][1]["frame"], 7);
        assert_eq!(edited["gain"]["keyframes"][1]["value"], 7.0);
        assert_eq!(edited["gain"]["keyframes"][2]["frame"], 10);
    }
}
