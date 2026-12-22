//! Plugin API v1. Commands produce regular, undoable timeline edits, never executable project data.
pub(crate) mod catalog;
mod external;
mod host;
pub(crate) mod live;
mod lua;
pub(crate) use live::{Effect, render_effect};
pub(crate) mod registry;
mod shader;
mod wasm;
pub(crate) use host::{apply_timeline, launch_plugin};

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
    pub description: String,
    #[serde(default)]
    pub parameters: Vec<Parameter>,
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
    if info.api_version != 1 {
        return Err(format!("未対応のプラグイン API: {}", info.api_version));
    }
    if !valid_id(&info.id)
        || !label(&info.name)
        || !label(&info.version)
        || !(1..=64).contains(&manifest.commands.len())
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
            || !matches!(cmd.kind.as_str(), "external" | "wasm" | "lua" | "shader")
            || (cmd.generator && cmd.kind != "shader")
        {
            return Err(format!("無効なコマンド: {}", cmd.id));
        }
        let mut fields = HashSet::new();
        for p in &cmd.parameters {
            let number = matches!(p.kind.as_str(), "int" | "float");
            if !valid_id(&p.id)
                || !fields.insert(&p.id)
                || !label(&p.name)
                || (cmd.kind == "shader" && !number)
                || (p.kind == "file" && cmd.kind != "external")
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
        .find(|key| !command.parameters.iter().any(|p| &p.id == *key))
    {
        return Err(format!("不明なパラメーター: {k}"));
    }
    let mut result = json!({});
    for p in &command.parameters {
        let v = fields.get(&p.id).unwrap_or(&p.default);
        let ramp = command.kind == "shader"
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

fn data_root() -> Result<PathBuf, String> {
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
    let entry = entry_path(plugin, command)?;
    match command.kind.as_str() {
        "external" => external::run(&entry, input),
        "wasm" => wasm::run(&entry, input),
        "lua" => lua::run(&entry, input),
        _ => Err("このコマンドは映像素材として実行してください。".into()),
    }
}

fn shader_clip(
    plugin: &Plugin,
    cmd: &Command,
    params: &Value,
    scene: &mut Project,
    frame: u64,
    selected: Option<u64>,
    dir: &Path,
) -> Result<(), String> {
    let fps = [scene.frame_rate_num, scene.frame_rate_den];
    let rate = f64::from(fps[0]) / f64::from(fps[1]);
    let mut start = frame;
    let mut frames = (rate * 3.).round().max(1.) as u64;
    let mut offset = 0.;
    let mut layer = scene.used_layers();
    let mut source = None;
    let mut video = false;
    if let Some(id) = selected.filter(|_| !cmd.generator) {
        let (i, clip) = scene
            .tracks
            .iter()
            .enumerate()
            .find_map(|(i, t)| t.clips.iter().find(|c| c.id == id).map(|c| (i, c)))
            .ok_or("選択中の素材がありません。")?;
        if !matches!(clip.kind, ClipKind::Image | ClipKind::Video)
            || clip.scene_ref.is_some()
            || clip.shape.is_some()
            || clip.playback.percent != 100.
            || clip.playback.looped
            || crate::speed::animated(clip)
        {
            return Err("通常速度の画像か動画を選択してください。".into());
        }
        source = Some(Path::new(
            clip.source.as_deref().ok_or("画像または動画ファイルが必要です。")?,
        ));
        video = matches!(clip.kind, ClipKind::Video);
        start = clip.start_frame;
        frames = clip.duration_frames;
        offset = clip.source_start_frame as f64 / rate;
        layer = i + 1;
    }
    if !(1..=216000).contains(&frames) {
        return Err("シェーダーの処理範囲は1〜216000フレームです。".into());
    }
    let output = dir.join("render.mov");
    shader::render(
        &entry_path(plugin, cmd)?,
        params,
        source,
        &output,
        [scene.width, scene.height],
        fps,
        frames,
        offset,
        video,
    )?;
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
    if plugin.manifest.voice && command.id == "voice" {
        return Err("音声合成はキャラクター設定から使用してください。".into());
    }
    let params = parameters(command, values)?;
    let dir = root.join(format!("generated-plugin-{}", crate::recovery::new_session_key()));
    let files = matches!(command.kind.as_str(), "external" | "shader");
    if files {
        fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let result = (|| {
        let scene = if index == 0 {
            &mut *project
        } else {
            project.additional_scenes.get_mut(index - 1).ok_or("シーンがありません。")?
        };
        if command.kind == "shader" {
            shader_clip(plugin, command, &params, scene, frame, selected.first().copied(), &dir)?;
            project.validate()?;
            return Ok((true, String::new()));
        }
        // Exclude unrelated scenes without cloning their tracks into the request.
        let others = std::mem::take(&mut scene.additional_scenes);
        let timeline = serde_json::to_value(&*scene);
        scene.additional_scenes = others;
        let mut input = json!({"api_version":1,"command":command.id,"parameters":params,"frame":frame,"selected_clip":selected.first(),"selected_clips":selected,"output_dir":dir});
        input["timeline"] = timeline.map_err(|e| e.to_string())?;
        input["next_track_id"] = json!(crate::cli::next_track_id(scene).ok());
        let mut reply = run(plugin, command, &input)?;
        let message = reply["message"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(2000)
            .collect::<String>();
        if reply.get("steps").is_none() && !message.is_empty() {
            return Ok((false, message));
        }
        let steps = reply
            .get_mut("steps")
            .and_then(Value::as_array_mut)
            .ok_or("プラグインの応答に steps 配列がありません。")?;
        for step in &mut *steps {
            let name = step["name"].as_str().ok_or("編集コマンド名がありません。")?;
            if !files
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
