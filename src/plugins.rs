//! Unified plugin API v1/v2 registration and validation. Commands produce regular, undoable timeline edits, never executable project data.
pub(crate) mod catalog;
pub(crate) mod dev;
mod external;
mod host;
pub(crate) mod live;
mod lua;
pub(crate) use live::{Effect, render_effect};
pub(crate) mod registry;
mod shader;
mod wasm;
pub(crate) use host::{apply_timeline, launch_plugin, launch_with_inputs};
mod extensions;

use crate::{
    Project,
    document::{self, ClipKind},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub(crate) struct Plugin {
    pub dir: PathBuf,
    pub manifest: Manifest,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub plugin: Info,
    #[serde(default)]
    pub commands: Vec<Command>,
    #[serde(default)]
    pub voice: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Info {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api_version: u32,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Command {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub entry: String,
    #[serde(default)]
    pub generator: bool,
    #[serde(default)]
    pub inputs: Vec<Input>,
    #[serde(default)]
    pub layout: Vec<PanelGroup>,
    #[serde(default)]
    pub expose: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub parameters: Vec<Parameter>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Input {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PanelGroup {
    pub title: String,
    pub fields: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Parameter {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub default: Value,
    pub min: Option<f64>,
    pub max: Option<f64>,
    #[serde(default)]
    pub choices: Vec<String>,
}

/// Safe mode disables third-party extension execution/discovery without changing installed state.
pub(crate) fn safe_mode() -> bool {
    std::env::var_os("SVVM_SAFE_MODE").is_some_and(|value| value == "1")
}

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() <= 128
        && id.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
        })
}

fn label(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
}

pub(crate) fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let manifest: Manifest = toml::from_str(text).map_err(|e| format!("plugin.toml: {e}"))?;
    let info = &manifest.plugin;
    if !matches!(info.api_version, 1 | 2) {
        return Err(format!("未対応のプラグイン API: {}", info.api_version));
    }
    if info.api_version == 1
        && (!info.capabilities.is_empty() || !info.dependencies.is_empty()
            || !info.platforms.is_empty() || !info.permissions.is_empty())
    {
        return Err("SDK v1 manifests cannot declare SDK v2 fields".into());
    }
    if info.api_version == 2 {
        let known_permissions = ["process", "wasm", "lua", "shader", "audio.read", "asset.read", "file.read", "file.write"];
        if info.capabilities.iter().any(|v| !extensions::known(v))
            || info.permissions.iter().any(|v| !known_permissions.contains(&v.as_str()))
            || info.dependencies.iter().any(|v| !valid_id(v) || v == &info.id)
            || info.platforms.iter().any(|v| !matches!(v.as_str(), "linux" | "macos" | "any"))
            || info.capabilities.iter().collect::<HashSet<_>>().len() != info.capabilities.len()
            || info.dependencies.iter().collect::<HashSet<_>>().len() != info.dependencies.len()
            || info.platforms.iter().collect::<HashSet<_>>().len() != info.platforms.len()
            || info.permissions.iter().collect::<HashSet<_>>().len() != info.permissions.len()
        {
            return Err("invalid SDK v2 capability, dependency, platform, or permission declaration".into());
        }
        if !info.platforms.is_empty() && !info.platforms.iter().any(|v| v == "any" || v == std::env::consts::OS) {
            return Err("plugin is not supported on this platform".into());
        }
    }
    if !valid_id(&info.id)
        || !label(&info.name)
        || !label(&info.version)
        || manifest.commands.len() > 64
        || (manifest.commands.is_empty() && !(info.api_version == 2 && info.capabilities.iter().any(|cap| cap == "presets")))
    {
        return Err("プラグインの ID・名前・バージョン・コマンド数を確認してください。".into());
    }
    let mut ids = HashSet::new();
    for cmd in &manifest.commands {
        if !valid_id(&cmd.id)
            || !ids.insert(&cmd.id)
            || !label(&cmd.name)
            || !label(&cmd.entry)
            || cmd.entry.starts_with('.')
            || cmd.entry.contains(['/', '\\'])
            || cmd.parameters.len() > 64
            || (cmd.generator && cmd.kind != "shader")
            || (info.api_version == 1 && (!matches!(cmd.kind.as_str(), "external" | "wasm" | "lua" | "shader")
                || !cmd.layout.is_empty() || cmd.expose))
        {
            return Err(format!("無効なコマンド: {}", cmd.id));
        }
        if info.api_version == 2 {
            extensions::validate(cmd, info, manifest.voice)?;
        }
        let mut input_ids = HashSet::new();
        if (info.api_version == 1 && !cmd.inputs.is_empty())
            || ((!matches!(cmd.kind.as_str(), "transition" | "shader") || cmd.generator) && !cmd.inputs.is_empty())
            || cmd.inputs.len() > 8
            || (cmd.kind == "transition" && cmd.inputs.len() != 2)
            || cmd.inputs.iter().any(|input| {
                !valid_id(&input.id)
                    || !input_ids.insert(&input.id)
                    || !label(&input.name)
                    || !matches!(input.kind.as_str(), "image" | "texture" | "video")
            })
        {
            return Err(format!("無効な入力スロット: {}", cmd.id));
        }
        let mut grouped = HashSet::new();
        if cmd.layout.iter().any(|group| !label(&group.title) || group.fields.is_empty()
            || group.fields.iter().any(|id| !grouped.insert(id) || !cmd.parameters.iter().any(|p| &p.id == id))) {
            return Err(format!("無効なパネル配置: {}", cmd.id));
        }
        let mut fields = HashSet::new();
        for p in &cmd.parameters {
            let number = matches!(p.kind.as_str(), "int" | "float");
            if !valid_id(&p.id)
                || !fields.insert(&p.id)
                || !label(&p.name)
                || (matches!(cmd.kind.as_str(), "shader" | "transition") && !number)
                || (p.kind == "file" && !matches!(cmd.kind.as_str(), "external" | "importer"))
                || (!cmd.inputs.is_empty() && p.id == "inputs")
                || [p.min, p.max].into_iter().flatten().any(|n| !number || !n.is_finite())
                || p.choices.iter().any(|s| !label(s))
                || (p.kind == "choice") == p.choices.is_empty()
                || !p.accepts(&p.default)
            {
                return Err(format!("無効なパラメーター: {}.{}", cmd.id, p.id));
            }
        }
    }
    if manifest.voice
        && !manifest
            .commands
            .iter()
            .any(|c| c.id == "voice" && c.kind == "external")
    {
        return Err("音声合成には外部コマンド voice が必要です。".into());
    }
    Ok(manifest)
}

impl Parameter {
    fn accepts(&self, value: &Value) -> bool {
        match self.kind.as_str() {
            "int" | "float" => value.as_f64().is_some_and(|v| {
                v.is_finite()
                    && (self.kind != "int" || value.is_i64())
                    && self.min.is_none_or(|n| v >= n)
                    && self.max.is_none_or(|n| v <= n)
            }),
            "bool" => value.is_boolean(),
            "choice" => self.choices.iter().any(|s| value == s),
            "string" | "file" => value.as_str().is_some_and(|s| s.len() <= 65536 && !s.contains('\0')),
            "color" => value.as_str().is_some_and(|s| {
                s.len() == 7 && s.starts_with('#') && s.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
            }),
            _ => false,
        }
    }
}

pub(crate) fn parameters(command: &Command, values: &Value) -> Result<Value, String> {
    let fields = values
        .as_object()
        .ok_or("パラメーターはオブジェクトで指定してください。")?;
    if let Some(k) = fields
        .keys()
        .find(|key| !(command.inputs.len() > 1 && key.as_str() == "inputs")
            && !command.parameters.iter().any(|p| &p.id == *key))
    {
        return Err(format!("不明なパラメーター: {k}"));
    }
    let mut result = json!({});
    if command.inputs.len() > 1 && let Some(bindings) = fields.get("inputs") {
        let refs = bindings.as_object().ok_or("入力はクリップIDで指定してください。")?;
        if refs.len() != command.inputs.len() - 1
            || command.inputs[1..].iter().any(|slot| !refs.get(&slot.id).is_some_and(Value::is_u64)) {
            return Err("入力スロットとクリップIDが一致しません。".into());
        }
        result["inputs"] = bindings.clone();
    }
    for p in &command.parameters {
        let v = fields.get(&p.id).unwrap_or(&p.default);
        let ramp = matches!(command.kind.as_str(), "shader" | "transition")
            && v.as_object().is_some_and(|m| m.len() == 2)
            && p.accepts(&v["from"])
            && p.accepts(&v["to"]);
        if !p.accepts(v) && !ramp {
            return Err(format!("{} の値を確認してください。", p.name));
        }
        result[&p.id] = v.clone();
    }
    Ok(result)
}

pub(crate) fn data_root() -> Result<PathBuf, String> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join(".local/share"))
                .filter(|path| path.is_absolute())
        })
        .map(|p| p.join("svvm"))
        .ok_or_else(|| "XDG_DATA_HOME または HOME を設定してください。".into())
}

fn settings_file(plugin: &Plugin) -> Result<PathBuf, String> {
    let root = crate::workspace::config_path().ok_or("設定フォルダーがありません。")?;
    Ok(root
        .with_file_name("plugins")
        .join(format!("{}.json", plugin.manifest.plugin.id)))
}

pub(crate) fn load_parameters(plugin: &Plugin, command: &Command) -> Value {
    let data = settings_file(plugin)
        .ok()
        .and_then(|p| fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    data.and_then(|d| parameters(command, &d[&command.id]).ok())
        .unwrap_or_else(|| parameters(command, &json!({})).expect("validated plugin defaults"))
}

pub(crate) fn save_parameters(plugin: &Plugin, command: &Command, values: &Value) -> Result<(), String> {
    let path = settings_file(plugin)?;
    let mut settings: Value = match fs::read(&path) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e.to_string()),
    };
    if !settings.is_object() {
        return Err(format!("{}: 不正な設定形式", path.display()));
    }
    settings[&command.id] = parameters(command, values)?;
    crate::workspace::Workspace::write_config(
        &path,
        &serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

fn entry_path(plugin: &Plugin, command: &Command) -> Result<PathBuf, String> {
    if !plugin.enabled || !plugin.manifest.commands.contains(command) {
        return Err("プラグインが無効です。".into());
    }
    let entry = plugin.dir.join(&command.entry);
    if !entry.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err(format!("実行ファイルがありません: {}", entry.display()));
    }
    Ok(entry)
}

pub(crate) fn run(plugin: &Plugin, command: &Command, input: &Value) -> Result<Value, String> {
    if safe_mode() {
        return Err("プラグインはセーフモードでは実行できません。".into());
    }
    let entry = entry_path(plugin, command)?;
    match command.kind.as_str() {
        "external" => external::run(&entry, input),
        "wasm" => wasm::run(&entry, input),
        kind if kind == "lua" || extensions::lua_kind(kind) => lua::run(&entry, input),
        _ => Err("このコマンドは映像素材として実行してください。".into()),
    }
}

fn shader_clip(
    plugin: &Plugin,
    cmd: &Command,
    params: &Value,
    scene: &mut Project,
    frame: u64,
    selected: &[u64],
    root: &Path,
    dir: &Path,
) -> Result<(), String> {
    let fps = [scene.frame_rate_num, scene.frame_rate_den];
    let rate = f64::from(fps[0]) / f64::from(fps[1]);
    let mut start = frame;
    let mut frames = (rate * 3.).round().max(1.) as u64;
    let mut layer = scene.used_layers();
    let mut sources = Vec::new();
    let mut ids = Vec::new();
    if !cmd.generator {
        if let Some(&id) = selected.first() {
            ids.push(id);
        }
        if cmd.inputs.len() > 1 && let Some(bindings) = params.get("inputs") {
            for slot in cmd.inputs.iter().skip(1) {
                ids.push(bindings[&slot.id].as_u64().ok_or("入力クリップがありません。")?);
            }
        } else if cmd.kind == "transition" && selected.len() == 1 {
            let (track, first) = scene.tracks.iter().find_map(|track| {
                track.clips.iter().find(|clip| clip.id == selected[0]).map(|clip| (track, clip))
            }).ok_or("選択中の素材がありません。")?;
            let next = track.clips.iter().find(|clip| clip.start_frame == first.start_frame.saturating_add(first.duration_frames))
                .ok_or("隣接する素材がありません。2つの素材を選択してください。")?;
            ids.push(next.id);
        } else if !cmd.inputs.is_empty() {
            ids.extend(selected.iter().skip(1).copied());
        }
        if (!cmd.inputs.is_empty() && ids.len() != cmd.inputs.len())
            || (plugin.manifest.plugin.api_version == 2 && ids.is_empty())
            || ids.iter().collect::<HashSet<_>>().len() != ids.len() {
            return Err("入力スロットごとに別の画像か動画を選択してください。".into());
        }
    }
    for (slot, id) in ids.into_iter().enumerate() {
        let (i, clip) = scene.tracks.iter().enumerate()
            .find_map(|(i, t)| t.clips.iter().find(|c| c.id == id).map(|c| (i, c)))
            .ok_or("選択中の素材がありません。")?;
        if !matches!(clip.kind, ClipKind::Image | ClipKind::Video)
            || cmd.inputs.get(slot).is_some_and(|s| match s.kind.as_str() {
                "image" => !matches!(clip.kind, ClipKind::Image),
                "video" => !matches!(clip.kind, ClipKind::Video),
                _ => false,
            })
            || clip.scene_ref.is_some() || clip.shape.is_some()
            || clip.playback.percent != 100. || clip.playback.looped || crate::speed::animated(clip)
        {
            return Err(format!("入力{}に指定形式の通常速度の画像か動画を選択してください。", slot + 1));
        }
        let path = extensions::media_path(root, clip)?;
        if slot == 0 {
            start = clip.start_frame;
            frames = clip.duration_frames;
            layer = i + 1;
        } else {
            frames = frames.min(clip.duration_frames);
            layer = layer.max(i + 1);
        }
        sources.push(shader::Source {
            path, offset: clip.source_start_frame as f64 / rate, video: matches!(clip.kind, ClipKind::Video),
        });
    }
    if cmd.kind == "transition" {
        let duration = frames.min(rate.round().max(2.) as u64);
        if duration < 2 { return Err("切替には2フレーム以上必要です。".into()); }
        let first = scene.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == selected[0])
            .ok_or("切替元がありません。")?;
        let tail = first.duration_frames - duration;
        start += tail;
        sources[0].offset += tail as f64 / rate;
        frames = duration;
    }
    if !(1..=216000).contains(&frames) {
        return Err("シェーダーの処理範囲は1〜216000フレームです。".into());
    }
    let output = dir.join("render.mov");
    let mut uniforms;
    let params = if cmd.inputs.len() > 1 && params.get("inputs").is_some() {
        uniforms = params.clone();
        if let Some(fields) = uniforms.as_object_mut() { fields.remove("inputs"); }
        &uniforms
    } else {
        params
    };
    shader::render_sources(&entry_path(plugin, cmd)?, params, &sources, &output,
        [scene.width, scene.height], fps, frames)?;
    let id = crate::cli::next_clip_id(scene)?;
    let mut clip = document::clip(id, &cmd.name, start, frames, ClipKind::Video);
    clip.source = Some(output.to_str().ok_or("出力先には UTF-8 が必要です。")?.to_owned());
    crate::item_placement::add(scene, &mut document::History::default(), layer, vec![(0, clip)])
}

pub(crate) fn execute(
    plugin: &Plugin,
    command: &Command,
    values: &Value,
    project: &mut Project,
    root: &Path,
    index: usize,
    frame: u64,
    selected: &[u64],
) -> Result<(bool, String), String> {
    if safe_mode() {
        return Err("プラグインはセーフモードでは実行できません。".into());
    }
    if plugin.manifest.voice && command.id == "voice" {
        return Err("音声合成はキャラクター設定から使用してください。".into());
    }
    entry_path(plugin, command)?;
    let params = parameters(command, values)?;
    let dir = root.join(format!("generated-plugin-{}", crate::recovery::new_session_key()));
    let files = matches!(command.kind.as_str(), "external" | "shader" | "transition" | "exporter" | "job");
    if files {
        fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let result = (|| {
        let scene = if index == 0 {
            &mut *project
        } else {
            project.additional_scenes.get_mut(index - 1).ok_or("シーンがありません。")?
        };
        if matches!(command.kind.as_str(), "shader" | "transition") {
            shader_clip(plugin, command, &params, scene, frame, selected, root, &dir)?;
            project.validate()?;
            return Ok((true, String::new()));
        }
        // Exclude unrelated scenes without cloning their tracks into the request.
        let others = std::mem::take(&mut scene.additional_scenes);
        let timeline = serde_json::to_value(&*scene);
        scene.additional_scenes = others;
        let mut input = json!({"api_version":plugin.manifest.plugin.api_version,"command":command.id,"parameters":params,"frame":frame,"selected_clip":selected.first(),"selected_clips":selected,"output_dir":dir});
        extensions::prepare(command, &mut input, scene, selected, root)?;
        input["timeline"] = timeline.map_err(|e| e.to_string())?;
        input["next_track_id"] = json!(crate::cli::next_track_id(scene).ok());
        let mut reply = run(plugin, command, &input)?;
        let message = reply["message"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(2000)
            .collect::<String>();
        if matches!(command.kind.as_str(), "analyzer" | "exporter" | "job") {
            return extensions::report(command, reply, message, &dir).map(|message| (false, message));
        }
        if command.kind == "character" && let Some(character) = reply.get("character") {
            let character = character.as_str().filter(|name| label(name)).ok_or("Invalid character")?;
            if reply.get("steps").is_some() || selected.is_empty() { return Err("Select portrait clips and return only character".into()); }
            scene.execute(document::EditCommand::ReplaceItemFields {
                changes: selected.iter().map(|&id| (id, document::ItemReplacement::PortraitCharacter(character.to_owned()))).collect(),
            })?;
            project.validate()?;
            return Ok((true, message));
        }
        if reply.get("steps").is_none() && !message.is_empty() {
            return Ok((false, message));
        }
        let steps = reply
            .get_mut("steps")
            .and_then(Value::as_array_mut)
            .ok_or("プラグインの応答に steps 配列がありません。")?;
        for step in &mut *steps {
            let name = step["name"].as_str().ok_or("編集コマンド名がありません。")?;
            if !extensions::accepts_step(&command.kind, name, &step["arguments"], selected) {
                return Err(format!("{} から許可されていない操作: {name}", command.kind));
            }
            if command.kind != "external"
                && !matches!(
                    name,
                    "svvm_add_text"
                        | "svvm_add_shape"
                        | "svvm_set_transform"
                        | "svvm_set_keyframe"
                        | "svvm_remove_keyframe"
                        | "svvm_set_clip_remark"
                        | "svvm_set_clip_audio"
                        | "svvm_set_clip_fade"
                        | "svvm_set_clip_echo"
                        | "svvm_set_track_flags"
                        | "svvm_move_clip_track"
                        | "svvm_trim_clip"
                        | "svvm_delete_clip"
                        | "svvm_group_clips"
                        | "svvm_ungroup_clips"
                )
            {
                return Err(format!("{} から許可されていない操作: {name}", command.kind));
            }
            if name == "svvm_add_media"
                && let Some(path) = step["arguments"]["source"].as_str().map(Path::new)
                && path.starts_with(&dir)
            {
                step["arguments"]["source"] = json!(path.strip_prefix(root).map_err(|e| e.to_string())?);
            }
        }
        if steps.is_empty() {
            return Ok((false, message));
        }
        crate::cli::plugin_edit(root, project, index, &reply["steps"])?;
        Ok((true, message))
    })();
    if files {
        if result.is_err() {
            let _ = fs::remove_dir_all(&dir);
        } else {
            let _ = fs::remove_dir(&dir);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    const MANIFEST: &str = r##"[plugin]
id="org.example.test"
name="Demo"
version="1.0"
api_version=1
[[commands]]
id="draw"
name="Draw"
entry="effect.wgsl"
kind="shader"
[[commands.parameters]]
id="amount"
name="Strength"
type="float"
default=0.5
min=0
max=1
"##;
    #[test]
    fn example_commands_edit_only_the_active_scene() {
        let root = std::env::temp_dir().join(crate::recovery::new_session_key());
        fs::create_dir(&root).unwrap();
        for example in ["org.svvm.quickstart", "org.svvm.wasm-title", "org.svvm.lua-captions"] {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("plugins/examples")
                .join(example);
            let manifest = parse_manifest(&fs::read_to_string(dir.join("plugin.toml")).unwrap()).unwrap();
            let mut plugin = Plugin {
                dir,
                manifest,
                enabled: false,
            };
            let mut project = crate::empty_timeline("root".into(), [64, 64], [30, 1], 0, 48000);
            project.additional_scenes.push(project.clone());
            let args = json!({"text":"テスト字幕"});
            assert!(
                execute(
                    &plugin,
                    &plugin.manifest.commands[0],
                    &args,
                    &mut project,
                    &root,
                    1,
                    0,
                    &[]
                )
                .is_err()
            );
            plugin.enabled = true;
            execute(
                &plugin,
                &plugin.manifest.commands[0],
                &args,
                &mut project,
                &root,
                1,
                0,
                &[],
            )
            .unwrap();
            assert!(project.tracks[0].clips.is_empty());
            assert_eq!(project.additional_scenes[0].tracks[0].clips[0].name, "テスト字幕");
        }
        fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn accepts_existing_v1_manifest_and_rejects_unknown_platforms() {
        assert_eq!(parse_manifest(MANIFEST).unwrap().plugin.api_version, 1);
        let v2 = MANIFEST.replace("api_version=1", "api_version=2")
            .replace("api_version=2", r#"api_version=2
capabilities=["shader.effect"]
permissions=["shader"]"#);
        assert!(parse_manifest(&v2).is_ok());
        assert!(parse_manifest(&v2.replace("shader.effect", "host.exec")).is_err());
        assert!(parse_manifest(&v2.replace(r#"permissions=["shader"]"#, r#"permissions=["filesystem"]"#)).is_err());
    }

    #[test]
    fn permissionless_presets_pack_can_have_no_commands() {
        let manifest = r#"[plugin]
id="org.example.presets"
name="Presets"
version="1.0"
api_version=2
capabilities=["presets"]
"#;
        assert!(parse_manifest(manifest).is_ok());
        assert!(parse_manifest(&manifest.replace("capabilities=[\"presets\"]", "capabilities=[]")).is_err());
    }

    #[test]
    fn validates_sdk_v2_declarations_and_permissions() {
        let v2 = MANIFEST.replace("api_version=1", "api_version=2")
            .replace("api_version=2", r#"api_version=2
capabilities=["shader.effect"]
permissions=["shader"]
platforms=["linux","macos"]"#);
        assert!(parse_manifest(&v2).is_ok());
        for invalid in [
            v2.replace("shader.effect", "filesystem"),
            v2.replace(r#"permissions=["shader"]"#, "permissions=[]"),
            v2.replace(r#"platforms=["linux","macos"]"#, r#"platforms=["windows"]"#),
            v2.replace("api_version=2", r#"api_version=2
dependencies=["org.example.test"]"#),
        ] {
            assert!(parse_manifest(&invalid).is_err());
        }
    }

    #[test]
    fn validates_api_paths_and_shader_keys() {
        let m = parse_manifest(MANIFEST).unwrap();
        let c = &m.commands[0];
        assert_eq!(parameters(c, &json!({})).unwrap(), json!({"amount":0.5}));
        assert!(parameters(c, &json!({"amount":{"from":0,"to":1}})).is_ok());
        for args in [
            json!({"amount":{"from":0,"to":2}}),
            json!({"amount":"0"}),
            json!({"other":1}),
        ] {
            assert!(parameters(c, &args).is_err());
        }
        for invalid in [
            MANIFEST.replace("api_version=1", "api_version=2"),
            MANIFEST.replace("effect.wgsl", "../a"),
            MANIFEST.replace("org.example.test", ".."),
            MANIFEST.replace("max=1", "max=0"),
        ] {
            assert!(parse_manifest(&invalid).is_err());
        }
    }
}
