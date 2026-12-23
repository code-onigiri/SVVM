use crate::document::{self, ClipKind, InterpolationMode, Keyframe, Project};
use std::{collections::BTreeMap, fs, path::Path};

fn decode_text(hex: &str) -> Result<String, String> {
    if !hex.len().is_multiple_of(4) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid EXO UTF-16 text".into());
    }
    let units = (0..hex.len()).step_by(4).map(|i| u16::from_str_radix(&hex[i..i+4], 16).unwrap().swap_bytes())
        .take_while(|&u| u != 0).collect::<Vec<_>>();
    String::from_utf16(&units).map_err(|e| e.to_string())
}

fn parse(input: &Path) -> Result<(Project, Vec<String>), String> {
    let bytes = fs::read(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let text = encoding_rs::SHIFT_JIS.decode_without_bom_handling_and_without_replacement(&bytes)
        .ok_or_else(|| format!("{}: invalid Shift-JIS EXO", input.display()))?;
    let mut sections: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut current = String::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if line.starts_with('[') && line.ends_with(']') { current = line[1..line.len()-1].to_owned(); continue; }
        if let Some((key, value)) = line.split_once('=') { sections.entry(current.clone()).or_default().insert(key.trim().into(), value.trim().into()); }
    }
    let value = |section: &str, key: &str| sections.get(section).and_then(|s| s.get(key)).map(String::as_str);
    let width = value("exedit", "width").unwrap_or("1920").parse().unwrap_or(1920);
    let height = value("exedit", "height").unwrap_or("1080").parse().unwrap_or(1080);
    let rate = value("exedit", "rate").unwrap_or("30").parse().unwrap_or(30);
    let scale = value("exedit", "scale").unwrap_or("1").parse::<u32>().unwrap_or(1).max(1);
    let mut project = Project {
        schema_version: 1, title: input.file_stem().and_then(|s| s.to_str()).unwrap_or("EXO import").into(),
        width, height, frame_rate_num: rate, frame_rate_den: scale, audio_sample_rate: 48_000,
        scale: 100., rotation: 0., position_x: 0., position_y: 0., opacity: 100.,
        background_argb: 0xff00_0000, camera: None, pronunciation: BTreeMap::new(),
        voice_characters: BTreeMap::new(), tracks: Vec::new(), additional_scenes: Vec::new(),
        selected_timeline_index: 0, current_frame: 0, grid: None, layout_xml: None,
        tool_states: None, characters: None, collapsed_groups: Vec::new(),
    };
    let mut diagnostics = Vec::new();
    let mut objects = sections.iter().filter_map(|(name, fields)| name.parse::<usize>().ok().map(|n| (n, fields))).collect::<Vec<_>>();
    objects.sort_by_key(|(n, _)| *n);
    for (id, fields) in objects {
        let start = fields.get("start").and_then(|v| v.parse::<u64>().ok()).and_then(|f| f.checked_sub(1)).ok_or("invalid EXO start")?;
        let end = fields.get("end").and_then(|v| v.parse::<u64>().ok()).filter(|&f| f > start).ok_or("invalid EXO end")?;
        let duration = end - start;
        let layer = fields.get("layer").and_then(|v| v.parse::<usize>().ok()).filter(|n| (1..=100).contains(n)).ok_or("invalid EXO layer")?;
        let mut clip = document::clip((id as u64).checked_add(1).ok_or("invalid EXO id")?, "", start, duration, ClipKind::Video);
        for (section, props) in sections.iter().filter(|(name, _)| name.starts_with(&format!("{id}."))) {
            match props.get("_name").map(String::as_str).unwrap_or("") {
                "テキスト" => { clip.kind = ClipKind::Text; clip.name = decode_text(props.get("text").ok_or("missing EXO text")?)?; }
                "画像ファイル" => { clip.kind = ClipKind::Image; clip.source = props.get("file").cloned(); }
                "動画ファイル" => { clip.kind = ClipKind::Video; clip.source = props.get("file").cloned(); }
                "音声ファイル" => { clip.kind = ClipKind::Audio; clip.source = props.get("file").cloned(); }
                "" | "標準描画" | "標準再生" => {},
                other => diagnostics.push(format!("unsupported EXO effect {other} in [{section}]")),
            }
            if let Some(path) = props.get("file") {
                let path = Path::new(path);
                clip.source = Some(if path.is_absolute() { path.to_owned() } else {
                    input.parent().unwrap_or_else(|| Path::new(".")).join(path)
                }.to_string_lossy().into_owned());
            }
            for (key, target) in [("拡大率", &mut clip.scale), ("透明度", &mut clip.opacity), ("回転", &mut clip.rotation)] {
                if let Some(s) = props.get(key) {
                    let n = s.parse::<f32>().map_err(|_| format!("unsupported {key} in [{section}]"))?;
                    *target = if key == "透明度" { 100. - n } else { n };
                }
            }
            for (axis, value, keys) in [("X", &mut clip.position_x, &mut clip.position_x_keyframes),
                ("Y", &mut clip.position_y, &mut clip.position_y_keyframes)] {
                let Some(raw) = props.get(axis) else { continue };
                let mut parts = raw.split(',');
                *value = parts.next().unwrap().parse().map_err(|_| "invalid EXO position")?;
                if let Some(last) = parts.next() {
                    if parts.next() != Some("1") || duration < 2 { diagnostics.push(format!("unsupported EXO movement in [{section}]")); continue; }
                    keys.push(Keyframe { frame: start, value: *value, interpolation: InterpolationMode::Linear });
                    keys.push(Keyframe { frame: end - 1, value: last.parse().map_err(|_| "invalid EXO target")?, interpolation: InterpolationMode::Linear });
                }
            }
        }
        while project.tracks.len() < layer { project.tracks.push(document::Track::empty_layer(project.tracks.len() as u64 + 1)); }
        project.tracks[layer.saturating_sub(1)].clips.push(clip);
    }
    if project.tracks.is_empty() { return Err("EXO contains no objects".into()); }
    for track in &mut project.tracks { track.clips.sort_by_key(|c| c.start_frame); }
    Ok((project, diagnostics))
}

pub(crate) fn import(input: &Path, _output: &Path) -> Result<Project, String> {
    let (project, diagnostics) = parse(input)?;
    if !diagnostics.is_empty() { return Err(format!("EXO import diagnostics (unsupported effects not imported):\n{}", diagnostics.join("\n"))); }
    Ok(project)
}

pub(crate) fn inspect(input: &Path) -> Result<serde_json::Value, String> {
    let (project, unsupported) = parse(input)?;
    let clips = project.tracks.iter().enumerate().flat_map(|(layer, track)| {
        track.clips.iter().map(move |clip| serde_json::json!({
            "kind": match clip.kind { ClipKind::Image => "image", ClipKind::Text => "text", ClipKind::Video => "video", ClipKind::Audio => "audio" },
            "layer": layer + 1,
            "start_frame": clip.start_frame,
            "end_frame": clip.start_frame + clip.duration_frames,
            "source": clip.source,
            "text": if matches!(clip.kind, ClipKind::Text) { Some(clip.name.as_str()) } else { None },
            "movement": {
                "x": &clip.position_x_keyframes,
                "y": &clip.position_y_keyframes
            }
        }))
    }).collect::<Vec<_>>();
    Ok(serde_json::json!({"clips": clips, "unsupported": unsupported}))
}

pub(crate) fn export(project: &Project, output: &Path) -> Result<(), String> {
    use std::fmt::Write as _;
    if output.exists() { return Err(format!("{} already exists", output.display())); }
    let mut text = format!("[exedit]\nwidth={}\nheight={}\nrate={}\nscale={}\n", project.width, project.height, project.frame_rate_num, project.frame_rate_den);
    let mut id = 0usize;
    for (layer, track) in project.tracks.iter().enumerate() {
        for clip in &track.clips {
            if clip.duration_frames == 0 || clip.start_frame > i32::MAX as u64 || clip.duration_frames > i32::MAX as u64 {
                return Err(format!("clip {} has unsupported timeline range", clip.id));
            }
            if !clip.effects.is_empty() || clip.plugin_effect.is_some() || clip.rotation != 0. || clip.scale != 100. || clip.opacity != 100.
                || !clip.scale_keyframes.is_empty() || !clip.rotation_keyframes.is_empty() || !clip.opacity_keyframes.is_empty()
                || clip.source_start_frame != 0 || clip.text_style.is_some() || layer >= 100
                || clip.voice.is_some() || clip.shape.is_some() || clip.layer_item.is_some()
                || clip.group_id.is_some() || clip.hidden || clip.flip_horizontal || !track.visible || track.muted
                || clip.clipping || clip.matte.is_some() || clip.always_on_top || !clip.remark.is_empty() {
                return Err(format!("clip {} has unsupported effects or transform", clip.id));
            }
            let name = match clip.kind { ClipKind::Text => "テキスト", ClipKind::Image => "画像ファイル", ClipKind::Video => "動画ファイル", ClipKind::Audio => "音声ファイル" };
            if !matches!(clip.kind, ClipKind::Text) && clip.source.is_none() { return Err(format!("clip {} has no media source", clip.id)); }
            if clip.source.as_deref().is_some_and(|source| source.chars().any(|c| matches!(c, '\n' | '\r'))) {
                return Err(format!("clip {} has an unsupported media path", clip.id));
            }
            if clip.name.contains('\0') || clip.name.encode_utf16().count() >= 1024 {
                return Err(format!("clip {} has unsupported text", clip.id));
            }
            let section = id;
            writeln!(text, "[{section}]\nstart={}\nend={}\nlayer={}", clip.start_frame + 1, clip.start_frame + clip.duration_frames, layer + 1).unwrap();
            if matches!(clip.kind, ClipKind::Audio) { text.push_str("audio=1\n"); }
            writeln!(text, "[{section}.0]\n_name={name}").unwrap();
            if let Some(source) = &clip.source { writeln!(text, "file={source}").unwrap(); }
            if matches!(clip.kind, ClipKind::Text) {
                text.push_str("text=");
                let start = text.len();
                for unit in clip.name.encode_utf16() { write!(text, "{:04x}", unit.swap_bytes()).unwrap(); }
                text.extend(std::iter::repeat_n('0', 4096 - (text.len() - start)));
                text.push('\n');
            }
            if !clip.position_x.is_finite() || !clip.position_y.is_finite() { return Err(format!("clip {} has invalid position", clip.id)); }
            let x = &clip.position_x_keyframes;
            let y = &clip.position_y_keyframes;
            for (axis, keys) in [("X", x), ("Y", y)] {
                if !keys.is_empty() && (keys.len() != 2 || keys[0].frame != clip.start_frame
                    || keys[1].frame != clip.start_frame + clip.duration_frames - 1
                    || keys.iter().any(|k| k.interpolation != InterpolationMode::Linear)) {
                    return Err(format!("clip {} has unsupported {axis} animation", clip.id));
                }
            }
            if matches!(clip.kind, ClipKind::Audio) {
                writeln!(text, "[{section}.1]\n_name=標準再生").unwrap();
            } else {
                writeln!(text, "[{section}.1]\n_name=標準描画").unwrap();
                for (axis, keys, value) in [("X", x, clip.position_x), ("Y", y, clip.position_y)] {
                    if keys.is_empty() { writeln!(text, "{axis}={value}").unwrap(); }
                    else { writeln!(text, "{axis}={},{},1", keys[0].value, keys[1].value).unwrap(); }
                }
            }
            id += 1;
        }
    }
    let text = text.replace('\n', "\r\n");
    let (bytes, _, had_errors) = encoding_rs::SHIFT_JIS.encode(&text);
    if had_errors { return Err("project contains text not representable in Shift-JIS".into()); }
    use std::io::Write;
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(output)
        .map_err(|e| format!("{}: {e}", output.display()))?;
    file.write_all(&bytes).map_err(|e| format!("{}: {e}", output.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_timeline_objects_and_linear_motion() {
        let text = "[exedit]\nwidth=1280\nheight=720\nrate=30\nscale=1\n[0]\nstart=5\nend=14\nlayer=2\n[0.0]\n_name=画像ファイル\nfile=sample.png\n[0.1]\n_name=標準描画\nX=10,20,1\n";
        let bytes = encoding_rs::SHIFT_JIS.encode(text).0.into_owned();
        let tmp = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("exchange.exo")).unwrap();
        let path = tmp.0.join("sample.exo");
        fs::remove_file(&path).ok();
        fs::write(&path, bytes).unwrap();
        let project = import(&path, Path::new("unused")).unwrap();
        fs::remove_file(path).ok();
        assert_eq!((project.width, project.height), (1280, 720));
        let clip = &project.tracks[1].clips[0];
        assert!(clip.source.as_deref().unwrap().ends_with("sample.png"));
        assert_eq!(clip.position_x_keyframes.iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>(), [(4, 10.), (13, 20.)]);
    }

    #[test]
    fn export_round_trips_representable_clip() {
        let mut project = Project::sample();
        project.tracks.truncate(1);
        let mut clip = document::clip(9, "字幕", 5, 10, ClipKind::Text);
        clip.position_x_keyframes = vec![
            Keyframe { frame: 5, value: -5., interpolation: InterpolationMode::Linear },
            Keyframe { frame: 14, value: 12., interpolation: InterpolationMode::Linear },
        ];
        project.tracks[0].clips = vec![clip];
        let tmp = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("exchange.exo")).unwrap();
        let path = tmp.0.join("sample.exo");
        fs::remove_file(&path).ok();
        export(&project, &path).unwrap();
        assert!(export(&project, &path).is_err());
        let imported = import(&path, &path).unwrap();
        assert_eq!((imported.width, imported.height), (project.width, project.height));
        fs::remove_file(path).ok();
        let clip = &imported.tracks[0].clips[0];
        assert_eq!((&clip.name, clip.start_frame, clip.duration_frames), (&"字幕".to_string(), 5, 10));
        assert_eq!(clip.position_x_keyframes.iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>(), [(5, -5.), (14, 12.)]);
    }

    #[test]
    fn inspect_reports_supported_clips_and_unknown_effects() {
        let tmp = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("exchange.exo")).unwrap();
        let path = tmp.0.join("inspect.exo");
        let text = "[exedit]\n[0]\nstart=2\nend=8\nlayer=1\n[0.0]\n_name=画像ファイル\nfile=sample.png\n[0.1]\n_name=謎の効果\n";
        fs::write(&path, encoding_rs::SHIFT_JIS.encode(text).0).unwrap();
        let report = inspect(&path).unwrap();
        fs::remove_file(path).ok();
        assert_eq!(report["clips"][0]["start_frame"], 1);
        assert_eq!(report["clips"][0]["end_frame"], 8);
        assert_eq!(report["clips"][0]["kind"], "image");
        assert_eq!(report["unsupported"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn rejects_unknown_effects_with_diagnostic() {
        let tmp = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("exchange.exo")).unwrap();
        let path = tmp.0.join("sample.exo");
        fs::write(&path, encoding_rs::SHIFT_JIS.encode("[exedit]\n[0]\nstart=1\nend=1\nlayer=1\n[0.0]\n_name=未知効果\n").0).unwrap();
        let error = import(&path, Path::new("unused")).unwrap_err();
        fs::remove_file(path).ok();
        assert!(error.contains("unsupported EXO effect 未知効果"));
    }
}
