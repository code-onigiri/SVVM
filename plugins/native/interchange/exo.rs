pub(crate) mod alias;
pub(crate) mod aup;
mod aup2;
pub(crate) mod dll;
mod exedit;
mod patch;
pub(crate) mod script;
pub(crate) use aup2::{export_aup2, import_aup2};
mod motion;
mod sound;
mod text;

use crate::document::{self, ClipKind, Project};
#[cfg(test)]
use svvm_core::animation::{InterpolationMode, Keyframe};
use std::{collections::BTreeMap, fs, path::Path};

fn decode_text(hex: &str) -> Result<String, String> {
    if !hex.len().is_multiple_of(4) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid EXO UTF-16 text".into());
    }
    let units = (0..hex.len()).step_by(4).map(|i| u16::from_str_radix(&hex[i..i+4], 16).unwrap().swap_bytes())
        .take_while(|&u| u != 0).collect::<Vec<_>>();
    String::from_utf16(&units).map_err(|e| e.to_string())
}

type Fields = BTreeMap<String, String>;
const MAX_LAYERS: usize = 1024;

fn extension(path: &Path) -> String {
    path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase()
}

pub(crate) fn inspect_file(input: &Path) -> Result<serde_json::Value, String> {
    match extension(input).as_str() {
        "aup" => aup::inspect(input),
        "aup2" => patch::inspect(input),
        "object" => alias::inspect(input),
        "anm" | "anm2" => script::inspect(input),
        "dll" | "auf" | "auf2" | "aui" | "aui2" | "auo" | "auo2" => dll::inspect(input),
        _ => inspect(input),
    }
}

pub(crate) fn patch_text(input: &Path, output: &Path, id: u64, text: &str) -> Result<(), String> {
    let format = extension(input);
    if format != extension(output) { return Err("元のプロジェクトと同じ拡張子を指定してください".into()); }
    if text.contains(['\0']) || text.contains("<?") { return Err("NULや実行コードを含む字幕は使用できません".into()); }
    match format.as_str() {
        "aup" => aup::patch(input, output, id, text),
        "aup2" => patch::aup2(input, output, id, text),
        "exo" | "object" => patch::exchange(input, output, id, text, format == "object"),
        _ => Err("AUP、AUP2、EXO または .object を指定してください".into()),
    }
}

type Objects = BTreeMap<u64, (Option<Fields>, BTreeMap<u32, Fields>)>;

fn parse(input: &Path, native: bool) -> Result<(Project, Vec<String>), String> {
    let bytes = fs::read(input).map_err(|e| format!("{}: {e}", input.display()))?;
    decode_sections(input, &decode(input, &bytes, native)?, native, false)
}

fn decode<'a>(input: &Path, bytes: &'a [u8], native: bool) -> Result<std::borrow::Cow<'a, str>, String> {
    let encoding = if native { encoding_rs::UTF_8 } else { encoding_rs::SHIFT_JIS };
    encoding.decode_without_bom_handling_and_without_replacement(bytes)
        .ok_or_else(|| format!("{}: invalid {} encoding", input.display(), encoding.name()))
}

fn decode_sections(input: &Path, text: &str, native: bool, project_file: bool) -> Result<(Project, Vec<String>), String> {
    let Sections { header, scenes, objects } = read_sections(text, native, project_file)?;
    if project_file {
        return aup2::scenes(input, header, scenes, objects);
    }
    build_scene(input, header, objects, native)
}

struct Sections {
    header: Fields,
    scenes: BTreeMap<u32, Fields>,
    objects: Objects,
}

fn read_sections(text: &str, native: bool, project_file: bool) -> Result<Sections, String> {
    let mut header = (native && !project_file).then(Fields::new);
    let mut scenes = BTreeMap::<u32, Fields>::new();
    let mut objects = Objects::new();
    let mut current = None;
    for line in text.trim_start_matches('\u{feff}').lines().filter(|s| !s.trim().is_empty() && !s.starts_with(';')) {
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let duplicate = || format!("duplicate section [{name}]");
            current = Some(if project_file && name == "project" {
                if header.is_some() { return Err(duplicate()); }
                header.insert(Fields::new())
            } else if project_file && let Some(scene) = name.strip_prefix("scene.") {
                let index = scene.parse().map_err(|_| format!("invalid scene [{name}]"))?;
                match scenes.entry(index) {
                    std::collections::btree_map::Entry::Vacant(entry) => entry.insert(Fields::new()),
                    _ => return Err(duplicate()),
                }
            } else if !project_file && name == "exedit" {
                if header.is_some() { return Err(duplicate()); }
                header.insert(Fields::new())
            } else {
                let (id, filter) = name.split_once('.').map_or((name, None), |(id, n)| (id, Some(n)));
                let id = if native && id == "Object" { 0 } else {
                    id.parse().map_err(|_| format!("invalid object section [{name}]"))?
                };
                let (object, filters) = objects.entry(id).or_default();
                if let Some(n) = filter {
                    let n = n.parse().map_err(|_| format!("invalid EXO filter [{name}]"))?;
                    match filters.entry(n) {
                        std::collections::btree_map::Entry::Vacant(entry) => entry.insert(Fields::new()),
                        _ => return Err(duplicate()),
                    }
                } else {
                    if object.is_some() { return Err(duplicate()); }
                    object.insert(Fields::new())
                }
            });
        } else {
            let (key, value) = line.split_once('=').ok_or("malformed EXO property")?;
            let fields = current.as_deref_mut().ok_or("missing EXO section")?;
            if fields.insert(key.trim().into(), value.into()).is_some() {
                return Err(format!("duplicate EXO property {key}"));
            }
        }
    }
    let header = header.ok_or(if project_file { "missing [project]" } else { "missing [exedit] header" })?;
    Ok(Sections { header, scenes, objects })
}

fn build_scene(input: &Path, header: Fields, objects: Objects, native: bool) -> Result<(Project, Vec<String>), String> {
    let number = |key: &str, default: u32| {
        header.get(key).map_or(Ok(default), |v| v.parse::<u32>().ok().filter(|n| *n > 0)
            .ok_or_else(|| format!("invalid EXO {key}")))
    };
    let width = number("width", 1920)?;
    let height = number("height", 1080)?;
    let rate = number("rate", 30)?;
    let scale = number("scale", 1)?;
    let mut project = Project {
        schema_version: 1, title: header.get("name").cloned().unwrap_or_else(|| input.file_stem().and_then(|s| s.to_str()).unwrap_or("EXO import").into()),
        width, height, frame_rate_num: rate, frame_rate_den: scale, audio_sample_rate: number("audio_rate", 48_000)?,
        scale: 100., rotation: 0., position_x: 0., position_y: 0., opacity: 100.,
        background_argb: 0xff00_0000, camera: None, pronunciation: BTreeMap::new(),
        voice_characters: BTreeMap::new(), tracks: Vec::new(), additional_scenes: Vec::new(),
        selected_timeline_index: 0, current_frame: 0, grid: None, layout_xml: None,
        tool_states: None, characters: None, collapsed_groups: Vec::new(),
    };
    let mut diagnostics = Vec::new();
    let base = std::path::absolute(input).map_err(|e| e.to_string())?;
    for (id, (fields, filters)) in objects {
        let mut fields = fields.ok_or_else(|| format!("missing EXO object [{id}]"))?;
        if native { alias::timing(&mut fields)?; }
        let start = fields.get("start").and_then(|v| v.parse::<u64>().ok()).and_then(|f| f.checked_sub(1)).ok_or("invalid EXO start")?;
        let end = fields.get("end").and_then(|v| v.parse::<u64>().ok()).filter(|&f| f > start).ok_or("invalid EXO end")?;
        let duration = end - start;
        let layer = fields.get("layer").and_then(|v| v.parse::<usize>().ok()).filter(|n| (1..=MAX_LAYERS).contains(n)).ok_or("invalid EXO layer")?;
        let mut clip = document::clip(id.checked_add(1).ok_or("invalid EXO id")?, "", start, duration, ClipKind::Video);
        if let Some(group) = fields.get("group") {
            clip.group_id = Some(group.parse::<u64>().map_err(|_| "invalid EXO group")?).filter(|g| *g != 0);
        }
        for (key, default) in [("chain","0"), ("camera","0"), ("overlay","1"), ("clipping","0"), ("clipping.upper","0")] {
            if fields.get(key).is_some_and(|v| v != default) {
                diagnostics.push(format!("unsupported EXO {key} in [{id}]"));
            }
        }
        let mut source = false;
        let fps = rate as f64 / scale as f64;
        let audio_only = native && filters.values().any(|props| props.get("effect.name").is_some_and(|n| n == "音声再生"));
        for (index, mut props) in filters {
            let section = format!("{id}.{index}");
            if native { alias::normalize(&mut props, &section, &mut diagnostics, fps)?; }
            let name = props.get("_name").ok_or_else(|| format!("missing _name in [{section}]"))?;
            if props.get("_disable").is_some_and(|v| v != "0") {
                diagnostics.push(format!("disabled EXO filter in [{section}]"));
            }
            match name.as_str() {
                "テキスト" | "画像ファイル" | "動画ファイル" | "音声ファイル" => {
                    if source { return Err(format!("multiple sources in EXO object [{id}]")); }
                    source = true;
                    clip.kind = match name.as_str() {
                        "テキスト" => ClipKind::Text,
                        "画像ファイル" => ClipKind::Image,
                        "動画ファイル" => ClipKind::Video,
                        _ => ClipKind::Audio,
                    };
                    if matches!(clip.kind, ClipKind::Text) {
                        let raw = props.get("text").ok_or("missing text")?;
                        clip.name = if native { alias::unescape(raw)? } else { decode_text(raw)? };
                        text::read(&mut clip, &props, &section, &mut diagnostics)?;
                    } else {
                        if matches!(clip.kind, ClipKind::Audio) && props.get("動画ファイルと連携").is_some_and(|s| s == "1") {
                            let video = layer.checked_sub(2).and_then(|i| project.tracks.get(i))
                                .and_then(|track| track.clips.iter().find(|c| matches!(c.kind, ClipKind::Video)
                                    && c.start_frame == start && c.duration_frames == duration))
                                .ok_or_else(|| format!("missing linked video in [{section}]"))?;
                            clip.source = video.source.clone();
                            clip.source_start_frame = video.source_start_frame;
                            clip.playback = video.playback;
                        } else {
                            let path = props.get("file").filter(|s| !s.is_empty()).ok_or_else(|| format!("missing file in [{section}]"))?;
                            clip.source = Some(media_path(base.parent().unwrap_or(Path::new(".")), path));
                            sound::read(&mut clip, &props, &section, &mut diagnostics, fps)?;
                            if audio_only { clip.kind = ClipKind::Audio; }
                        }
                        if matches!(clip.kind, ClipKind::Video) && (!native || props.get("音声付き").is_some_and(|v| v == "0")) {
                            // EXO audio is a separate object, including linked video audio.
                            clip.sound.volume = 0.;
                        }
                    }
                }
                "標準描画" => {
                    if props.get("blend").is_some_and(|v| v != "0") || props.get("Z").is_some_and(|v| v.parse::<f32>() != Ok(0.)) {
                        diagnostics.push(format!("unsupported blend or Z in [{section}]"));
                    }
                    motion::read(&mut clip, &props, &section, &mut diagnostics)?;
                }
                "標準再生" => sound::read(&mut clip, &props, &section, &mut diagnostics, fps)?,
                other => diagnostics.push(format!("unsupported EXO effect {other} in [{section}]")),
            }
        }
        if !source { diagnostics.push(format!("missing supported source in [{id}]")); }
        while project.tracks.len() < layer { project.tracks.push(document::Track::empty_layer(project.tracks.len() as u64 + 1)); }
        project.tracks[layer.saturating_sub(1)].clips.push(clip);
    }
    if project.tracks.is_empty() {
        if !header.contains_key("scene") { return Err("EXO contains no objects".into()); }
        project.tracks.push(document::Track::empty_layer(1));
    }
    for track in &mut project.tracks { track.clips.sort_by_key(|c| c.start_frame); }
    if native { aup2::separate_audio(&mut project); }
    if let Err(error) = project.validate() { diagnostics.push(error); }
    Ok((project, diagnostics))
}

fn media_path(base: &Path, path: &str) -> String {
    // Do not prefix a foreign absolute path with a Linux directory. Keep it for relinking.
    if path.starts_with("\\\\") || matches!(path.as_bytes(), [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\' | b'/', ..]) {
        return path.into();
    }
    base.join(path.replace('\\', "/")).to_string_lossy().into_owned()
}

pub(crate) fn import(input: &Path, _output: &Path) -> Result<Project, String> {
    let (project, diagnostics) = parse(input, false)?;
    if !diagnostics.is_empty() { return Err(format!("EXO import diagnostics (unsupported effects not imported):\n{}", diagnostics.join("\n"))); }
    Ok(project)
}

pub(crate) fn inspect(input: &Path) -> Result<serde_json::Value, String> {
    report(input, false)
}

fn report(input: &Path, native: bool) -> Result<serde_json::Value, String> {
    let (project, unsupported) = parse(input, native)?;
    let clips = project.tracks.iter().enumerate().flat_map(|(layer, track)| {
        track.clips.iter().map(move |clip| serde_json::json!({
            "id": clip.id,
            "kind": match clip.kind { ClipKind::Image => "image", ClipKind::Text => "text", ClipKind::Video => "video", ClipKind::Audio => "audio" },
            "layer": layer + 1,
            "start_frame": clip.start_frame,
            "end_frame": clip.start_frame + clip.duration_frames,
            "source": clip.source,
            "group": clip.group_id,
            "source_start_frame": clip.source_start_frame,
            "volume": clip.sound.volume,
            "pan": clip.sound.pan,
            "speed": clip.playback.percent,
            "style": clip.text_style,
            "transform": [clip.position_x, clip.position_y, clip.scale, clip.rotation, clip.opacity],
            "text": if matches!(clip.kind, ClipKind::Text) { Some(clip.name.as_str()) } else { None },
            "movement": {
                "x": &clip.position_x_keyframes,
                "y": &clip.position_y_keyframes,
                "scale": &clip.scale_keyframes,
                "rotation": &clip.rotation_keyframes,
                "opacity": &clip.opacity_keyframes
            }
        }))
    }).collect::<Vec<_>>();
    Ok(serde_json::json!({"clips": clips, "unsupported": unsupported,
        "width": project.width, "height": project.height, "audio_rate": project.audio_sample_rate,
        "rate": project.frame_rate_num, "scale": project.frame_rate_den}))
}

pub(crate) fn export(project: &Project, output: &Path) -> Result<(), String> {
    export_for(project, output, 100)
}

pub(crate) fn export_v2(project: &Project, output: &Path) -> Result<(), String> {
    export_for(project, output, MAX_LAYERS)
}

fn check_project(project: &Project) -> Result<(), String> {
    project.validate()?;
    if !project.additional_scenes.is_empty() { return Err("複数シーンには AUP2 を使用してください".into()); }
    check_scene(project)?;
    if project.tracks.iter().all(|t| t.clips.is_empty()) { return Err("no objects to export".into()); }
    Ok(())
}

fn check_scene(project: &Project) -> Result<(), String> {
    if project.camera.is_some() || project.scale != 100.
        || project.rotation != 0. || project.opacity != 100. || project.position_x != 0. || project.position_y != 0. {
        return Err("AviUtl: カメラやシーン変形を使わない単一シーンを指定してください。".into());
    }
    for track in &project.tracks {
        if track.clips.is_empty() { continue; }
        if !track.visible || track.muted || track.volume != 100. || track.audio != Default::default() {
            return Err(format!("unsupported mix or visibility on track {}", track.id));
        }
        for clip in &track.clips {
            if matches!(clip.kind, ClipKind::Text) && clip.name.contains("<?") {
                return Err(format!("clip {} contains executable text", clip.id));
            }
            if clip.start_frame.checked_add(clip.duration_frames).is_none_or(|n| n > i32::MAX as u64) {
                return Err(format!("clip {} has unsupported timeline range", clip.id));
            }
            if !clip.effects.is_empty() || clip.plugin_effect.is_some() || clip.voice.is_some()
                || clip.shape.is_some() || clip.layer_item.is_some() || clip.hidden || clip.flip_horizontal
                || clip.clipping || clip.matte.is_some() || clip.always_on_top || !clip.remark.is_empty()
                || !clip.blend.is_normal() || clip.fade != Default::default() || clip.echo.enabled
                || clip.depth != Default::default() || clip.scene_ref.is_some() || clip.audio_track_index != 0
                || !clip.volume_keyframes.is_empty() || !clip.pan_keyframes.is_empty() || !clip.speed_keyframes.is_empty()
                || !clip.z_keyframes.is_empty() || !clip.decorations.is_empty() || !clip.text_font_size_keyframes.is_empty()
                || !clip.text_letter_spacing_keyframes.is_empty() || !clip.text_line_height_keyframes.is_empty()
                || !clip.text_max_width_keyframes.is_empty() || clip.playback.percent <= 0. || clip.playback.preserve_pitch {
                return Err(format!("clip {} has unsupported effects or transform", clip.id));
            }
            if !matches!(clip.kind, ClipKind::Text) && clip.source.as_deref().is_none_or(|s| s.is_empty() || s.contains(['\0','\n','\r'])) {
                return Err(format!("clip {} has an invalid media path", clip.id));
            }
        }
    }
    Ok(())
}

fn encode_text(out: &mut String, value: &str) -> Result<(), String> {
    use std::fmt::Write as _;
    let start = out.len();
    for unit in value.encode_utf16() {
        if unit == 0 || out.len() - start >= 4092 {
            return Err("EXO text must fit in 1023 UTF-16 units without NUL".into());
        }
        write!(out, "{:04x}", unit.swap_bytes()).unwrap();
    }
    out.extend(std::iter::repeat_n('0', 4096 - (out.len() - start)));
    Ok(())
}

fn export_for(project: &Project, output: &Path, limit: usize) -> Result<(), String> {
    use std::fmt::Write as _;
    check_project(project)?;
    let fps = project.frame_rate_num as f64 / project.frame_rate_den as f64;
    let length = project.tracks.iter().flat_map(|t| &t.clips).map(|c| c.start_frame + c.duration_frames).max().unwrap();
    let mut text = format!("[exedit]\nwidth={}\nheight={}\nrate={}\nscale={}\nlength={length}\naudio_rate={}\naudio_ch=2\n",
        project.width, project.height, project.frame_rate_num, project.frame_rate_den, project.audio_sample_rate);
    let mut id = 0usize;
    let mut extra = 0;
    for (layer, track) in project.tracks.iter().enumerate() {
        let layer = layer + 1 + extra;
        let linked = |c: &document::Clip| matches!(c.kind, ClipKind::Video) && c.sound.volume != 0.;
        let pair = track.clips.iter().any(linked);
        if !track.clips.is_empty() && layer + usize::from(pair) > limit {
            return Err(format!("EXO layer limit exceeded ({limit})"));
        }
        extra += usize::from(pair);
        for clip in &track.clips {
            let name = match clip.kind { ClipKind::Text => "テキスト", ClipKind::Image => "画像ファイル", ClipKind::Video => "動画ファイル", ClipKind::Audio => "音声ファイル" };
            let section = id;
            let header = |text: &mut String, section, layer| {
                writeln!(text, "[{section}]\nstart={}\nend={}\nlayer={layer}\noverlay=1", clip.start_frame + 1, clip.start_frame + clip.duration_frames).unwrap();
                if let Some(group) = clip.group_id { writeln!(text, "group={group}").unwrap(); }
            };
            header(&mut text, section, layer);
            if matches!(clip.kind, ClipKind::Audio) { text.push_str("audio=1\n"); }
            writeln!(text, "[{section}.0]\n_name={name}").unwrap();
            sound::write(clip, &mut text, false, fps)?;
            if let Some(source) = &clip.source { writeln!(text, "file={source}").unwrap(); }
            if matches!(clip.kind, ClipKind::Text) {
                text::write(clip, &mut text)?;
                text.push_str("text=");
                encode_text(&mut text, &clip.name).map_err(|e| format!("clip {}: {e}", clip.id))?;
                text.push('\n');
            }
            if matches!(clip.kind, ClipKind::Audio) {
                writeln!(text, "[{section}.1]\n_name=標準再生").unwrap();
                sound::write(clip, &mut text, true, fps)?;
            } else {
                writeln!(text, "[{section}.1]\n_name=標準描画").unwrap();
                motion::write(clip, &mut text)?;
                text.push_str("blend=0\n");
            }
            id += 1;
            if linked(clip) {
                header(&mut text, id, layer + 1);
                writeln!(text, "audio=1\n[{id}.0]\n_name=音声ファイル\n動画ファイルと連携=1\nfile=\n[{id}.1]\n_name=標準再生").unwrap();
                sound::write(clip, &mut text, true, fps)?;
                id += 1;
            }
        }
    }
    let text = text.replace('\n', "\r\n");
    let (bytes, _, had_errors) = encoding_rs::SHIFT_JIS.encode(&text);
    if had_errors { return Err("project contains text not representable in Shift-JIS".into()); }
    publish(output, &bytes)
}

fn publish(output: &Path, bytes: &[u8]) -> Result<(), String> {
    let staging = crate::export::TemporaryAssets::create(output)?;
    let path = staging.0.join("exchange");
    fs::write(&path, bytes).and_then(|_| fs::hard_link(path, output))
        .map_err(|e| format!("{}: {e}", output.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linked_video_audio_plays_once_and_preserves_source_timing() {
        let mut p = Project::sample();
        p.tracks.truncate(1);
        let mut video = document::clip(1, "Movie", 10, 60, ClipKind::Video);
        video.source = Some(r"C:\movie.mp4".into());
        video.source_start_frame = 7;
        video.sound.volume = 75.;
        video.sound.pan = -25.;
        p.tracks[0].clips = vec![video];
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("linked.exo")).unwrap();
        let file = dir.0.join("video.exo");
        export(&p, &file).unwrap();
        let restored = import(&file, &file).unwrap();
        let v = &restored.tracks[0].clips[0];
        let a = &restored.tracks[1].clips[0];
        assert_eq!(v.sound.volume, 0.);
        assert_eq!((a.sound.volume, a.sound.pan), (75., -25.));
        assert_eq!((a.start_frame, a.duration_frames, a.source_start_frame), (10, 60, 7));
        assert_eq!(a.source.as_deref(), Some(r"C:\movie.mp4"));
    }

    #[test]
    fn extended_layers_require_v2_and_never_overwrite() {
        let mut p = Project::sample();
        p.tracks = (1..=101).map(document::Track::empty_layer).collect();
        p.tracks[100].clips.push(document::clip(1, "字幕", 0, 1, ClipKind::Text));
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("layers.exo")).unwrap();
        let file = dir.0.join("layers.exo");
        assert!(export(&p, &file).unwrap_err().contains("limit"));
        assert!(!file.exists());
        export_v2(&p, &file).unwrap();
        assert!(export_v2(&p, &file).is_err());
        assert_eq!(import(&file, &file).unwrap().tracks[100].clips[0].name, "字幕");
    }

    #[test]
    fn single_alias_preserves_multiline_text_style_and_motion() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("title.object")).unwrap();
        let file = dir.0.join("title.object");
        fs::write(&file, "[Object]\nframe=0,80\n[Object.0]\neffect.name=テキスト\nサイズ=62\n文字揃え=右寄せ[下]\n文字色=80aaff\nテキスト=字幕\\nA=B\\\\C\n[Object.1]\neffect.name=標準描画\nX=-10,30,直線移動,0\nZ軸回転=20\n透明度=30\n合成モード=通常\n").unwrap();
        let project = alias::import(&file).unwrap();
        let clip = &project.tracks[0].clips[0];
        assert_eq!(clip.name, "字幕\nA=B\\C");
        assert_eq!(clip.duration_frames, 81);
        assert_eq!((clip.rotation,clip.opacity), (20.,70.));
        assert_eq!(clip.position_x_keyframes[1].frame, 80);
        let style = clip.text_style.as_ref().unwrap();
        assert_eq!((style.font_size,style.fill), (62,0x80aaff));
        let out = dir.0.join("copy.object");
        alias::export(&project, &out).unwrap();
        assert_eq!(alias::inspect(&file).unwrap(), alias::inspect(&out).unwrap());
        assert!(alias::export(&project, &out).is_err());
        fs::write(&file, "[Object]\nframe=0,0\n[Object.0]\neffect.name=テキスト\nテキスト=test\n[Object.1]\neffect.name=ノイズ\n").unwrap();
        assert!(alias::import(&file).unwrap_err().contains("ノイズ"));
    }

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
