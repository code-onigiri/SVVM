use super::{Command, Info, Project, Value, json};
use crate::document::{Clip, ClipKind};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::{Path, PathBuf}};

// A role selects both the runner and the allowed host operations; a plugin cannot
// switch runners by changing the entry's extension or the returned JSON.
const LUA_ROLES: &[(&str, &str, Option<&str>)] = &[
    ("panel", "panel", None),
    ("importer", "importer", Some("file.read")),
    ("exporter", "exporter", Some("file.write")),
    ("character", "character", None),
    ("motion", "motion", None),
    ("audio_effect", "audio.effect", Some("audio.read")),
    ("analyzer", "audio.analyze", Some("audio.read")),
    ("property", "property", None),
    ("expression", "expression", None),
    ("asset", "asset", Some("asset.read")),
    ("job", "job", Some("file.write")),
];

pub(super) fn known(capability: &str) -> bool {
    matches!(capability, "timeline.edit" | "media.generate" | "shader.effect" | "shader.transition" | "voice" | "presets")
        || LUA_ROLES.iter().any(|(_, cap, _)| *cap == capability)
}

pub(super) fn lua_kind(kind: &str) -> bool {
    LUA_ROLES.iter().any(|(role, _, _)| *role == kind)
}

impl Command {
    pub(crate) fn role(&self) -> &str {
        match self.kind.as_str() {
            "external" if self.id == "voice" => "speech",
            "external" | "lua" | "wasm" => "command",
            "shader" if self.generator => "generator",
            "shader" => "effect",
            role => role,
        }
    }
}

pub(super) fn validate(cmd: &Command, info: &Info, voice: bool) -> Result<(), String> {
    let (runner, cap, permission) = match cmd.kind.as_str() {
        "external" if cmd.id == "voice" && voice => ("process", "voice", None),
        "external" => ("process", "timeline.edit", None),
        "lua" | "wasm" => (cmd.kind.as_str(), "timeline.edit", None),
        "shader" => ("shader", "shader.effect", None),
        "transition" => ("shader", "shader.transition", None),
        kind => {
            let (_, cap, permission) = LUA_ROLES.iter().find(|(role, _, _)| *role == kind)
                .ok_or_else(|| format!("Unknown SDK v2 extension: {kind}"))?;
            ("lua", *cap, *permission)
        }
    };
    let permitted = |key: &str| info.permissions.iter().any(|p| p == key);
    let provides = |key: &str| info.capabilities.iter().any(|p| p == key);
    let edits = lua_kind(&cmd.kind) && !matches!(cmd.kind.as_str(), "analyzer" | "exporter" | "job");
    if !permitted(runner) || !provides(cap) || permission.is_some_and(|key| !permitted(key))
        || (edits && !provides("timeline.edit")) || (cmd.generator && !provides("media.generate")) {
        return Err(format!("SDK v2 command {} lacks required capability or permission ({runner}, {cap}, {permission:?})", cmd.id));
    }
    if cmd.kind == "importer" {
        let mut fields = cmd.parameters.iter().filter(|p| p.kind == "file");
        if fields.next().is_none_or(|p| p.default != "") || fields.next().is_some() {
            return Err("An importer requires exactly one file parameter with empty default".into());
        }
    }
    Ok(())
}

pub(super) fn accepts_step(role: &str, name: &str, args: &Value, selected: &[u64]) -> bool {
    match role {
        "audio_effect" => matches!(name, "svvm_set_clip_audio" | "svvm_set_clip_echo" | "svvm_set_clip_fade")
            && args["clip_id"].as_u64().is_some_and(|id| selected.contains(&id)),
        "motion" | "expression" | "property" => matches!(name, "svvm_set_transform" | "svvm_set_keyframe" | "svvm_remove_keyframe")
            && args["clip_id"].as_u64().is_some_and(|id| selected.contains(&id)),
        "asset" => name == "svvm_set_clip_remark" && args["clip_id"].as_u64().is_some_and(|id| selected.contains(&id)),
        "character" | "analyzer" | "job" | "exporter" => false,
        _ => true,
    }
}

pub(super) fn media_path(root: &Path, clip: &Clip) -> Result<PathBuf, String> {
    let path = root.join(clip.source.as_deref().ok_or("素材ファイルがありません。")?);
    let path = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
    if !path.is_file() { return Err("通常ファイルを選択してください。".into()); }
    Ok(path)
}

pub(super) fn prepare(cmd: &Command, input: &mut Value, scene: &Project, selected: &[u64], root: &Path) -> Result<(), String> {
    if !lua_kind(&cmd.kind) { return Ok(()); }
    input["role"] = json!(cmd.role());
    match cmd.kind.as_str() {
        "importer" => {
            let field = cmd.parameters.iter().find(|p| p.kind == "file").ok_or("Missing file parameter")?;
            let file = input["parameters"][&field.id].as_str().ok_or("Missing file")?;
            let path = root.join(file).canonicalize().map_err(|e| e.to_string())?;
            if !path.is_file() { return Err("Import requires a regular file".into()); }
            let mut data = String::new();
            fs::File::open(path).map_err(|e| e.to_string())?.take(1_048_577).read_to_string(&mut data).map_err(|e| e.to_string())?;
            if data.len() > 1_048_576 { return Err("Import exceeds 1 MiB".into()); }
            input["content"] = Value::String(data);
        }
        "asset" | "analyzer" | "audio_effect" => {
            let [id] = selected else { return Err("素材を1つ選択してください。".into()); };
            let clip = scene.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == *id).ok_or("選択素材がありません。")?;
            if !matches!(clip.kind, ClipKind::Audio | ClipKind::Image | ClipKind::Video) || clip.scene_ref.is_some() {
                return Err("ファイル素材を選択してください。".into());
            }
            let path = media_path(root, clip)?;
            if cmd.kind == "asset" {
                let mut hash = Sha256::new();
                let size = std::io::copy(&mut fs::File::open(path).map_err(|e| e.to_string())?, &mut hash).map_err(|e| e.to_string())?;
                input["asset"] = json!({"clip_id":id,"bytes":size,"sha256":format!("{:x}", hash.finalize())});
            } else {
                input["audio"] = audio(&path, clip, scene)?;
            }
        }
        "job" => {
            let bytes = serde_json::to_vec(&(&scene.tracks, selected, &input["parameters"])).map_err(|e| e.to_string())?;
            input["input_hash"] = json!(format!("{:x}", Sha256::digest(bytes)));
        }
        _ => {}
    }
    Ok(())
}

fn audio(path: &Path, clip: &Clip, scene: &Project) -> Result<Value, String> {
    if !matches!(clip.kind, ClipKind::Audio | ClipKind::Video) || clip.scene_ref.is_some()
        || clip.playback.looped || clip.playback.percent != 100. || crate::speed::animated(clip) {
        return Err("通常速度の音声または動画を選択してください。".into());
    }
    let seconds = f64::from(scene.frame_rate_den) / f64::from(scene.frame_rate_num);
    let duration = clip.duration_frames as f64 * seconds;
    if !duration.is_finite() || duration <= 0. || duration > 600. { return Err("解析範囲は10分以内にしてください。".into()); }
    let offset = clip.source_start_frame as f64 * seconds;
    // Decode only the explicitly selected local stream. Never hand a file handle
    // or executable path to the Lua guest, or let FFmpeg follow network URLs.
    let out = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-protocol_whitelist", "file", "-ss", &offset.to_string(), "-i"]).arg(path)
        .args(["-map", &format!("0:a:{}", clip.audio_track_index.saturating_sub(1)), "-t", &duration.to_string(),
            "-ac", "1", "-ar", "16000", "-f", "s16le", "-fs", "19200000", "pipe:1"])
        .output().map_err(|e| format!("ffmpeg: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() { return Err("選択範囲の音声をデコードできません。".into()); }
    let mut data = features(&out.stdout);
    data["source_offset_seconds"] = json!(offset);
    data["start_frame"] = json!(clip.start_frame);
    Ok(data)
}

fn features(pcm: &[u8]) -> Value {
    let mut peak = 0f64;
    let mut sum = 0.;
    let mut low = 0.;
    let mut windows = Vec::new();
    for (i, block) in pcm.chunks(3200).enumerate() {
        let mut max = 0f64;
        let mut total = 0.;
        let mut bass = 0.;
        let mut high = 0.;
        for pair in block.chunks_exact(2) {
            let sample = f64::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.;
            max = max.max(sample.abs());
            total += sample * sample;
            // Single pole crossover, 250 Hz at 16 kHz.
            low += 0.09350954 * (sample - low);
            bass += low * low;
            high += (sample - low).powi(2);
        }
        peak = peak.max(max);
        sum += total;
        let n = (block.len() / 2) as f64;
        let rms = (total / n).sqrt();
        windows.push(json!({"sample":i*1600,"peak":max,"rms":rms,"low":(bass/n).sqrt(),"high":(high/n).sqrt(),"silent":rms < 0.001}));
    }
    json!({"sample_rate":16000,"samples":pcm.len()/2,"peak":peak,"rms":(sum/(pcm.len()/2) as f64).sqrt(),"windows":windows})
}

pub(super) fn report(cmd: &Command, reply: Value, message: String, dir: &Path) -> Result<String, String> {
    if reply.get("steps").is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty)) {
        return Err(format!("{} may not edit the timeline", cmd.kind));
    }
    if cmd.kind == "analyzer" {
        let Some(data) = reply.get("analysis") else {
            return if message.is_empty() { Err("Missing analysis or message".into()) } else { Ok(message) };
        };
        let analysis = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
        if analysis.len() > 65536 { return Err("Analysis exceeds 64 KiB".into()); }
        return Ok(format!("{message}\n{analysis}"));
    }
    let output = reply["output"].as_str().ok_or("Expected UTF-8 output")?;
    let name = reply.get("filename").map_or(Some("result.txt"), Value::as_str).ok_or("Invalid filename")?;
    if !super::valid_id(name) || !matches!(name.rsplit('.').next(), Some("txt" | "json" | "csv" | "tsv" | "srt" | "vtt" | "md")) {
        return Err("Invalid output filename".into());
    }
    let path = dir.join(name);
    fs::write(&path, output).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(format!("{message}\n{}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::{Plugin, execute, parameters, parse_manifest};

    const DEMO: &str = r#"
        [plugin]
        id="org.example.studio"
        name="Studio"
        version="2"
        api_version=2
        capabilities=["panel","timeline.edit","audio.analyze","shader.transition"]
        permissions=["lua","audio.read","shader"]
        [[commands]]
        id="title"
        name="Title"
        kind="panel"
        entry="title.lua"
        layout=[{title="Caption",fields=["text"]}]
        parameters=[{id="text",name="Title",type="string",default="Caption"}]
        [[commands]]
        id="meter"
        name="Audio"
        kind="analyzer"
        entry="meter.lua"
        [[commands]]
        id="fade"
        name="Fade"
        kind="transition"
        entry="fade.wgsl"
        inputs=[{id="a",name="A",kind="texture"},{id="b",name="B",kind="texture"}]
    "#;

    #[test]
    fn registration_binds_permissions_layout_and_path_free_slots() {
        let manifest = parse_manifest(DEMO).unwrap();
        for invalid in [
            DEMO.replace("\"audio.read\",", ""),
            DEMO.replace("\"shader.transition\"", "\"shader.effect\""),
            DEMO.replace("fields=[\"text\"]", "fields=[\"text\",\"text\"]"),
            DEMO.replace("fields=[\"text\"]", "fields=[\"unknown\"]"),
            DEMO.replace("id=\"b\"", "id=\"a\""),
            DEMO.replace("kind=\"panel\"", "kind=\"other\""),
        ] {
            assert!(parse_manifest(&invalid).is_err(), "{invalid}");
        }
        let cmd = &manifest.commands[2];
        assert!(parameters(cmd, &json!({"inputs":{"b":5}})).is_ok());
        for input in [json!({"b":"file.png"}), json!({"c":5}), json!({"b":-1})] {
            assert!(parameters(cmd, &json!({"inputs":input})).is_err());
        }
    }

    #[test]
    fn panel_edits_and_analyzer_uses_only_trimmed_selected_audio() {
        let dir = std::env::temp_dir().join(crate::recovery::new_session_key());
        fs::create_dir(&dir).unwrap();
        let plugin = Plugin {manifest: parse_manifest(DEMO).unwrap(), dir: dir.clone(), enabled:true};
        let mut scene = crate::empty_timeline("Scene".into(), [64,64], [30,1], 0, 48000);
        fs::write(dir.join("title.lua"), r#"local i = ...
            return {steps={{name="svvm_add_text",arguments={track_id=i.timeline.tracks[1].id,frame=i.frame,duration=30,text=i.parameters.text}}}}"#).unwrap();
        execute(&plugin, &plugin.manifest.commands[0], &json!({}), &mut scene, &dir, 0, 12, &[]).unwrap();
        assert_eq!(scene.tracks[0].clips[0].name, "Caption");
        let meter = &plugin.manifest.commands[1];
        fs::write(dir.join("meter.lua"), r#"local i=...
            assert(i.audio.peak == 0.5 and i.audio.windows[1].silent == false)
            return {analysis={samples=i.audio.samples}}"#).unwrap();
        // Mono PCM16 WAV: 100 ms silence followed by 100 ms at half scale.
        let mut wav = Vec::from(b"RIFF".as_slice());
        wav.extend(6436u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        for n in [16u32, 0x00010001, 16000, 32000, 0x00100002] { wav.extend(n.to_le_bytes()); }
        wav.extend(b"data");
        wav.extend(6400u32.to_le_bytes());
        wav.resize(3244, 0);
        for _ in 0..1600 { wav.extend(16384i16.to_le_bytes()); }
        fs::write(dir.join("tone.wav"), wav).unwrap();
        let mut audio = crate::document::clip(33, "Tone", 42, 3, ClipKind::Audio);
        audio.source = Some("tone.wav".into());
        audio.source_start_frame = 3;
        scene.tracks[0].clips.push(audio);
        assert!(execute(&plugin, meter, &json!({}), &mut scene, &dir, 0, 0, &[]).is_err());
        let (changed, message) = execute(&plugin, meter, &json!({}), &mut scene, &dir, 0, 0, &[33]).unwrap();
        assert!(!changed && message.contains("1600"), "{message}");
        fs::write(dir.join("meter.lua"), r#"return {steps={{name="svvm_delete_clip",arguments={clip_id=33}}}}"#).unwrap();
        assert!(execute(&plugin, meter, &json!({}), &mut scene, &dir, 0, 0, &[33]).is_err());
        assert!(scene.tracks[0].clips.iter().any(|clip| clip.id == 33));
        fs::remove_dir_all(dir).unwrap();
    }
}
